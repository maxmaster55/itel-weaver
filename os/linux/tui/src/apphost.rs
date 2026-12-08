//! A card app's side (wtui-apps, docs/design-rune-drawer-claude.md 1.4): the
//! same `Screen` stack the core runs, driven by the core over `ipc`, drawn
//! into the shared memfd. The core is the clock: nothing here runs unless a
//! message came (no timers in an idle app).
//!
//! # What a moved screen may use of `Cx` (the god object)
//!
//! `Cx` is built here as in the core (`Cx::new`), but its fields mean
//! different things in this process. Before moving a screen, list what it
//! touches against this table:
//!
//! | field | in wtui-apps |
//! |---|---|
//! | `t`, `look` | read from theme.conf at start and on `LookChanged`; `set_look` saves and tells the core |
//! | `prefs`, `cfg` | read from settings.conf at start and on `PrefsChanged`; `set_prefs` saves and tells the core |
//! | `modem` | a proxy: `send` goes to the core (request ids are remapped there), `status*`/`calls` are the mirror |
//! | `st`, `st2`, `calls`, `batt` | mirrored from the core (`Status`), read-only |
//! | `toast` (`say`) | sent to the core, shown by it |
//! | `notifs` | in memory: `post` goes to the core's store (`Notify`); `list`/`unread` are empty here |
//! | `data`, `host`, `path`, `hm`, `date`, `modem_conf*`, `name_of` | as in the core (files on the card) |
//! | `reqid`/`next_id`/`at` | this app's own ids (the core maps them) |
//! | `snd`, `tone`, `vibrate`, `tick_vibe` | this process's own sound thread: it must let go in a call (`CallAudio`) |
//! | `clock` | mirrored from the core (`Status`); a change made here goes back (`Clock`). Ringing is the core's |
//! | `mascot` | drawn here as in the core; `react` also goes to the core's mascot (`Mascot`) |
//! | `open` (`Cx::open`) | asks the core for a core screen or another app (`Open`, apps::route) |
//! | `locked`, `asleep`, `last_key`, `sms_pending`, `vib_on`, `apps` | core state; meaningless here (lock with `cx.open("lock", "")`) |
//! | `apply_display`, `apply_tz` | work (sysfs, TZ) but belong to the core |
//!
//! # Background work
//!
//! An app with work that outlives its screen (music playing, a reply
//! streaming) gives `card::make` a `Background` poll. While it returns Some
//! the app says `Background{on}` and the core keeps the process when its
//! screen closes (`Shown(false)`, or this side's `Exit`); opening the app
//! again re-attaches it (`Shown(true)`, a new root if its stack was empty).
//! Detached, it is polled twice a second; when the work ends it posts what
//! the poll posted (`Notify`), says `Exit` and ends.

use crate::app::{ClockSnap, Cx, Nav, Screen};
use crate::apps::card::{self, Background, Bg};
use crate::gfx::{Canvas, Rect, H, W};
use crate::ipc::{self, Chrome, FromApp, Recv, ToApp};
use crate::modem::{Modem, Req};
use std::os::fd::RawFd;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant};

/// The shared frame buffer, mapped read-write.
struct Fb {
    ptr: *mut u16,
}
impl Fb {
    fn map() -> std::io::Result<Fb> {
        let p = unsafe { libc::mmap(std::ptr::null_mut(), ipc::FB_BYTES, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, ipc::FD_FB, 0) };
        if p == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        Ok(Fb { ptr: p as *mut u16 })
    }
    fn px(&mut self) -> &mut [u16] {
        // SAFETY: FB_BYTES mapped; the core reads it only between Frame and
        // the next Draw, when this process does not write it
        unsafe { std::slice::from_raw_parts_mut(self.ptr, (W * H) as usize) }
    }
}

struct Host {
    id: String,
    arg: String,
    sock: RawFd,
    stack: Vec<Box<dyn Screen>>,
    g: Canvas,
    fb: Fb,
    reqs: Receiver<Req>,
    sent: Chrome,
    last_tick: Instant,
    body_y: i32,
    body_h: i32,
    /// the last screen closed: Some(home)
    exit: Option<bool>,
    /// the core shows this app (false: detached, background work only)
    shown: bool,
    bg_poll: Option<Background>,
    /// the background state last told to the core
    bg: Option<Bg>,
    /// the clock as last mirrored or sent
    clock: ClockSnap,
}

fn chrome(s: &dyn Screen, cx: &Cx) -> Chrome {
    Chrome { title: s.title(), keys: s.keys(cx), bare: s.bare(), keep_awake: s.keeps_awake() }
}

impl Host {
    fn send(&self, m: &FromApp) {
        if let Err(e) = ipc::send(self.sock, &m.encode(), true) {
            eprintln!("wtui-apps: send: {e}");
        }
    }
    fn apply(&mut self, nav: Nav, cx: &mut Cx) {
        if self.stack.is_empty() {
            return;
        }
        match nav {
            Nav::Stay => {}
            Nav::Push(mut s) => {
                s.enter(cx);
                self.stack.push(s);
            }
            Nav::Replace(mut s) => {
                if let Some(mut old) = self.stack.pop() {
                    old.leave(cx);
                }
                s.enter(cx);
                self.stack.push(s);
            }
            Nav::Pop if self.stack.len() > 1 => {
                if let Some(mut old) = self.stack.pop() {
                    old.leave(cx);
                }
                if let Some(s) = self.stack.last_mut() {
                    s.enter(cx);
                }
            }
            Nav::Pop => {
                if let Some(s) = self.stack.last_mut() {
                    s.leave(cx);
                }
                self.exit = Some(false);
            }
            Nav::Home => {
                for s in self.stack.iter_mut().rev() {
                    s.leave(cx);
                }
                self.exit = Some(true);
            }
        }
    }
    /// Advance, draw the top screen, put the changed rows in the memfd.
    fn frame(&mut self, dt: f64, cx: &mut Cx) -> FromApp {
        if self.last_tick.elapsed() >= Duration::from_millis(crate::launcher::TICK_MS) {
            self.last_tick = Instant::now();
            if let Some(s) = self.stack.last_mut() {
                let nav = s.tick(cx);
                self.apply(nav, cx);
            }
        }
        // a Draw sent before the core saw this app detach: nothing changed
        if self.stack.is_empty() {
            return FromApp::Frame { y0: 0, y1: 0, more: false };
        }
        let mut more = false;
        for s in self.stack.iter_mut() {
            more |= s.advance(dt);
        }
        crate::ui::set_calm(cx.prefs.is_calm());
        let h = if self.stack.last().is_some_and(|s| s.bare()) { H - self.body_y } else { self.body_h };
        let body = Rect::new(0, self.body_y, W, h);
        self.g.reset();
        self.g.fill(0, self.body_y, W, h, cx.t.ground);
        self.g.view(0, self.body_y, body);
        let top = self.stack.last_mut().expect("a screen");
        top.draw(&mut self.g, cx);
        self.g.reset();
        // only the rows that changed, so the core copies only those
        let w = W as usize;
        let (src, dst) = (&self.g.px, self.fb.px());
        let same = |y: usize| src[y * w..(y + 1) * w] == dst[y * w..(y + 1) * w];
        let rows = self.body_y as usize..(self.body_y + h) as usize;
        let (y0, y1) = match rows.clone().find(|&y| !same(y)) {
            Some(a) => (a, rows.rev().find(|&y| !same(y)).unwrap_or(a) + 1),
            None => (0, 0),
        };
        dst[y0 * w..y1 * w].copy_from_slice(&src[y0 * w..y1 * w]);
        FromApp::Frame { y0: y0 as u16, y1: y1 as u16, more }
    }
    /// What this turn changed that the core must hear: modem requests,
    /// toast, notification, saved files, new chrome.
    fn flush(&mut self, cx: &mut Cx) {
        flush(self.sock, &self.reqs, cx, &mut self.clock);
        if let Some(s) = self.stack.last() {
            let c = chrome(s.as_ref(), cx);
            if c != self.sent {
                self.send(&FromApp::Chrome(c.clone()));
                self.sent = c;
            }
        }
    }
    /// Poll the background work; tell the core when it starts, changes or
    /// ends. Returns false when this process should end (detached, no work).
    fn background(&mut self, cx: &mut Cx) -> bool {
        let Some(poll) = self.bg_poll else { return self.shown };
        let now = poll(cx, self.shown);
        if now != self.bg {
            let m = match &now {
                Some(b) => FromApp::Background { on: true, label: b.label.clone(), playing: b.playing },
                None => FromApp::Background { on: false, label: String::new(), playing: None },
            };
            self.send(&m);
            self.bg = now;
        }
        self.shown || self.bg.is_some()
    }
    /// Shown again by the core: the same stack, or a new root if it closed
    /// or was reopened with a different argument.
    fn reattach(&mut self, cx: &mut Cx, new_arg: Option<String>) {
        self.shown = true;
        self.exit = None;
        if let Some(arg) = new_arg {
            if arg != self.arg {
                for s in self.stack.iter_mut().rev() {
                    s.leave(cx);
                }
                self.stack.clear();
                self.arg = arg;
            }
        }
        if self.stack.is_empty() {
            match card::make(&self.id, &self.arg, cx) {
                Some((root, _)) => self.stack.push(root),
                None => {
                    // Never trap the user on an empty stack with no Back handler.
                    self.exit = Some(false);
                    return;
                }
            }
        }
        if let Some(s) = self.stack.last_mut() {
            s.enter(cx);
        }
        // the core shows this app's chrome again: send it whole
        self.sent = Chrome::default();
    }
}

/// What this process changed that the core must hear (apps and services
/// alike): modem requests, toast, notification, saved files, core screens
/// asked for, mascot reactions, the clock (`clock`: as last mirrored or sent).
pub(crate) fn flush(sock: RawFd, reqs: &Receiver<Req>, cx: &mut Cx, clock: &mut ClockSnap) {
    let send = |m: &FromApp| {
        if let Err(e) = ipc::send(sock, &m.encode(), true) {
            eprintln!("wtui-apps: send: {e}");
        }
    };
    while let Ok(r) = reqs.try_recv() {
        send(&FromApp::Modem(r));
    }
    if let Some(t) = cx.toast.take() {
        send(&FromApp::Toast(t));
    }
    if let Some(n) = cx.notifs.fresh.take() {
        send(&FromApp::Notify { kind: n.kind, title: n.title, body: n.body, arg: n.num });
    }
    if std::mem::take(&mut cx.outbox.prefs) {
        send(&FromApp::PrefsChanged);
    }
    if std::mem::take(&mut cx.outbox.look) {
        send(&FromApp::LookChanged);
    }
    for (target, arg) in std::mem::take(&mut cx.outbox.open) {
        send(&FromApp::Open { target, arg });
    }
    for e in cx.mascot.out.as_mut().map(std::mem::take).unwrap_or_default() {
        send(&FromApp::Mascot(e));
    }
    let c = cx.clock.snap();
    if c != *clock {
        send(&FromApp::Clock(c));
        *clock = c;
    }
}

/// Wait for the core's `Hello` (5 s).
pub(crate) fn hello(sock: RawFd, buf: &mut Vec<u8>) -> Result<(i32, i32, bool, String), String> {
    let mut p = libc::pollfd { fd: sock, events: libc::POLLIN, revents: 0 };
    if unsafe { libc::poll(&mut p, 1, crate::launcher::START_MS as i32) } != 1 {
        return Err("no Hello from the core".into());
    }
    match ipc::recv(sock, buf, true) {
        Ok(Recv::Msg) => {}
        _ => return Err("the core closed the socket".into()),
    }
    match ToApp::decode(buf) {
        Ok(ToApp::Hello { proto, body_y, body_h, host, data }) if proto == ipc::PROTO => Ok((body_y as i32, body_h as i32, host, data)),
        Ok(ToApp::Hello { proto, .. }) => Err(format!("protocol {proto}, this build speaks {}", ipc::PROTO)),
        Ok(m) => Err(format!("expected Hello, got {m:?}")),
        Err(e) => Err(e.to_string()),
    }
}

/// Run card app `id` (`card::make`) until it closes, its background work
/// ends, or the core says `Quit`. Descriptors 3 and 4 must be what the core
/// passes (ipc::FD_SOCK, FD_FB). Returns the process exit code.
pub fn run(id: &str, arg: &str) -> i32 {
    let sock = ipc::FD_SOCK;
    if unsafe { libc::fcntl(sock, libc::F_GETFD) } < 0 || unsafe { libc::fcntl(ipc::FD_FB, libc::F_GETFD) } < 0 {
        eprintln!("wtui-apps: started without the core's descriptors (the core, wtui, starts card apps)");
        return 2;
    }
    // not for programs this app starts: the core must see the socket close
    // when this process ends
    for fd in [sock, ipc::FD_FB] {
        unsafe { libc::fcntl(fd, libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    let fb = match Fb::map() {
        Ok(f) => f,
        Err(e) => {
            eprintln!("wtui-apps: frame buffer: {e}");
            return 1;
        }
    };
    let mut buf = Vec::new();
    let (body_y, body_h, host, data) = match hello(sock, &mut buf) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("wtui-apps: {e}");
            return 1;
        }
    };
    if host {
        crate::cardq::no_sync();
    }
    let (modem, reqs) = Modem::proxy();
    let mut cx = Cx::new(data.into(), host, modem, crate::notif::Store::memory());
    cx.remote = true;
    cx.mascot.out = Some(Vec::new());
    cx.apply_tz();
    // calls.conf (speed dial, replies) and in-call AT through the proxy
    crate::incall::init(&cx.modem, &cx.data);
    crate::ui::set_calm(cx.prefs.is_calm());
    let clock = cx.clock.snap();
    let Some((root, bg_poll)) = card::make(id, arg, &mut cx) else {
        // what went wrong (a wasm file that does not load) is said by the core
        let mut c = clock;
        flush(sock, &reqs, &mut cx, &mut c);
        let _ = ipc::send(sock, &FromApp::Exit { home: false }.encode(), true);
        return 2;
    };
    let mut h = Host {
        id: id.into(),
        arg: arg.into(),
        sock,
        stack: vec![root],
        g: Canvas::new(),
        fb,
        reqs,
        sent: Chrome::default(),
        last_tick: Instant::now(),
        body_y,
        body_h,
        exit: None,
        shown: true,
        bg_poll,
        bg: None,
        clock,
    };
    // background work starts with the app (the Agent's store, say), before its first screen
    h.background(&mut cx);
    h.stack[0].enter(&mut cx);
    let (c, kind) = (chrome(h.stack[0].as_ref(), &cx), h.stack[0].kind());
    h.send(&FromApp::Ready { chrome: c.clone(), kind: ipc::kind_code(kind) });
    h.sent = c;
    loop {
        // no timer in an idle app; one while background work runs
        let mut wait = if h.bg.is_some() || !h.shown { BG_POLL_MS } else { -1 };
        // a held or lazy card write (cardq) comes due without a message
        if crate::cardq::waiting() && (wait < 0 || wait > CARDQ_POLL_MS) {
            wait = CARDQ_POLL_MS;
        }
        let mut p = libc::pollfd { fd: sock, events: libc::POLLIN, revents: 0 };
        let got = unsafe { libc::poll(&mut p, 1, wait) } > 0;
        crate::cardq::tick();
        let m = if got {
            match ipc::recv(sock, &mut buf, false) {
                Ok(Recv::Msg) => {}
                Ok(Recv::Empty) => continue,
                Ok(Recv::Eof) => break,
                Err(e) => {
                    eprintln!("wtui-apps: recv: {e}");
                    break;
                }
            }
            match ToApp::decode(&buf) {
                Ok(m) => Some(m),
                Err(e) => {
                    eprintln!("wtui-apps: {e}");
                    break;
                }
            }
        } else {
            None
        };
        let mut reply = None;
        match m {
            None => {}
            Some(ToApp::Key(e)) => {
                if let Some(s) = h.stack.last_mut() {
                    let nav = s.key(e, &mut cx);
                    h.apply(nav, &mut cx);
                }
            }
            Some(ToApp::Draw { dt_ms }) => reply = Some(h.frame(dt_ms as f64 / 1000.0, &mut cx)),
            Some(ToApp::Status(s)) => {
                cx.modem.mirror(s.st.clone(), s.st2.clone(), s.calls.clone());
                cx.st = s.st;
                cx.st2 = s.st2;
                cx.calls = s.calls;
                crate::cardq::set_call(!cx.calls.is_empty());
                cx.batt = s.batt;
                cx.clock.apply(&s.clock, true);
                h.clock = cx.clock.snap();
            }
            Some(ToApp::ModemEvent(e)) => {
                if let Some(s) = h.stack.last_mut() {
                    s.event(&e, &mut cx);
                }
            }
            Some(ToApp::PrefsChanged) => cx.reload_prefs(),
            Some(ToApp::LookChanged) => cx.reload_look(),
            // a call: playing and recording stop (SIGSTOP follows); they
            // resume when it ends
            Some(ToApp::Pause) => {
                crate::cardq::set_call(true);
                call_audio(true, false)
            }
            Some(ToApp::Resume) => {
                crate::cardq::set_call(false);
                call_audio(false, false);
                if h.shown {
                    if let Some(s) = h.stack.last_mut() {
                        s.enter(&mut cx);
                    }
                }
            }
            Some(ToApp::CallAudio { on }) => {
                // returns once this process's players closed the PCM (or 300 ms)
                call_audio(on, true);
                // still held: say nothing, the core kills this process
                if on && !crate::audio::CALL_GATE.held() {
                    h.send(&FromApp::AudioReleased);
                }
            }
            Some(ToApp::Media { pause_only }) => media_key(pause_only),
            Some(ToApp::Shown(true)) => h.reattach(&mut cx, None),
            Some(ToApp::Reopen { arg }) => h.reattach(&mut cx, Some(arg)),
            Some(ToApp::Shown(false)) => {
                if h.shown {
                    h.shown = false;
                    if let Some(s) = h.stack.last_mut() {
                        s.leave(&mut cx);
                    }
                }
            }
            Some(ToApp::Quit) => {
                for s in h.stack.iter_mut().rev() {
                    s.leave(&mut cx);
                }
                break;
            }
            Some(ToApp::Hello { .. } | ToApp::DevAnswer { .. }) => {}
        }
        let keep = h.background(&mut cx);
        // chrome before the frame it belongs to; a toast on the way out still goes
        h.flush(&mut cx);
        if let Some(r) = reply {
            h.send(&r);
        }
        if let Some(home) = h.exit.take() {
            h.send(&FromApp::Exit { home });
            // background work keeps the process, without a screen
            if h.bg.is_none() {
                break;
            }
            h.stack.clear();
            h.shown = false;
        }
        if !keep {
            // detached and the work ended: say so, as a closed app does
            h.send(&FromApp::Exit { home: false });
            break;
        }
    }
    // screens save on the way out (Drop); so does an audiobook's place
    h.stack.clear();
    save_now();
    crate::cardq::flush();
    0
}

/// While card writes wait, how often the app looks at them.
const CARDQ_POLL_MS: i32 = 5000;

/// While detached with background work, how often it is polled.
const BG_POLL_MS: i32 = 500;

/// A call begins (`on`) or ends: players in this process pause (and resume
/// after), recordings stop. `gate`: also close the playback PCM now and keep
/// it closed until the call ends (audio::call_audio waits for every holder,
/// media streams included).
fn call_audio(on: bool, gate: bool) {
    crate::media::call_pause(on);
    if on {
        crate::apps::mic::stop_for_call();
        crate::apps::radio::stop_for_call();
    }
    if gate {
        crate::audio::call_audio(on);
    }
}

/// The headset button: play/pause what plays here.
fn media_key(pause_only: bool) {
    match crate::media::state() {
        Some(true) => crate::media::toggle_pause(),
        Some(false) if !pause_only => crate::media::toggle_pause(),
        _ => {}
    }
}

fn save_now() {
    crate::media::save_now();
}
