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
//! | `prefs`, `cfg` | read from settings.toml at start and on `PrefsChanged`; `set_prefs` saves and tells the core |
//! | `modem` | a proxy: `send` goes to the core (request ids are remapped there), `status*`/`calls` are the mirror |
//! | `st`, `st2`, `calls`, `batt` | mirrored from the core (`Status`), read-only |
//! | `toast` (`say`) | sent to the core, shown by it |
//! | `notifs` | in memory: `post` goes to the core's store (`Notify`); `list`/`unread` are empty here |
//! | `data`, `host`, `path`, `hm`, `date`, `modem_conf*`, `name_of` | as in the core (files on the card) |
//! | `reqid`/`next_id`/`at` | this app's own ids (the core maps them) |
//! | `snd`, `tone`, `vibrate`, `tick_vibe` | this process's own sound thread: it must let go in a call (`CallAudio`) |
//! | `clock` | NOT shared: alarm and timer live in the core (phase 2: `Clock` message) |
//! | `mascot` | NOT shared: reactions stay here and are lost (phase 2: `Mascot` message) |
//! | `locked`, `asleep`, `last_key`, `sms_pending`, `vib_on`, `apps` | core state; meaningless here |
//! | `apply_display`, `apply_tz` | work (sysfs, TZ) but belong to the core |
//!
//! Calculator (the first app moved) uses `t` only.

use crate::app::{Cx, Nav, Screen};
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
}

fn chrome(s: &dyn Screen, cx: &Cx) -> Chrome {
    Chrome { title: s.title(), keys: s.keys(cx), bare: s.bare() }
}

impl Host {
    fn send(&self, m: &FromApp) {
        if let Err(e) = ipc::send(self.sock, &m.encode(), true) {
            eprintln!("wtui-apps: send: {e}");
        }
    }
    fn top(&mut self) -> &mut Box<dyn Screen> {
        self.stack.last_mut().expect("a screen")
    }
    fn apply(&mut self, nav: Nav, cx: &mut Cx) {
        match nav {
            Nav::Stay => {}
            Nav::Push(mut s) => {
                s.enter(cx);
                self.stack.push(s);
            }
            Nav::Replace(mut s) => {
                s.enter(cx);
                self.stack.pop();
                self.stack.push(s);
            }
            Nav::Pop if self.stack.len() > 1 => {
                self.stack.pop();
                self.top().enter(cx);
            }
            Nav::Pop => self.exit = Some(false),
            Nav::Home => self.exit = Some(true),
        }
    }
    /// Advance, draw the top screen, put the changed rows in the memfd.
    fn frame(&mut self, dt: f64, cx: &mut Cx) -> FromApp {
        if self.last_tick.elapsed() >= Duration::from_millis(crate::launcher::TICK_MS) {
            self.last_tick = Instant::now();
            let nav = self.top().tick(cx);
            self.apply(nav, cx);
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
        while let Ok(r) = self.reqs.try_recv() {
            self.send(&FromApp::Modem(r));
        }
        if let Some(t) = cx.toast.take() {
            self.send(&FromApp::Toast(t));
        }
        if let Some(n) = cx.notifs.fresh.take() {
            self.send(&FromApp::Notify { kind: n.kind, title: n.title, body: n.body, arg: n.num });
        }
        if std::mem::take(&mut cx.outbox.prefs) {
            self.send(&FromApp::PrefsChanged);
        }
        if std::mem::take(&mut cx.outbox.look) {
            self.send(&FromApp::LookChanged);
        }
        if let Some(s) = self.stack.last() {
            let c = chrome(s.as_ref(), cx);
            if c != self.sent {
                self.send(&FromApp::Chrome(c.clone()));
                self.sent = c;
            }
        }
    }
}

/// Wait for the core's `Hello` (5 s).
fn hello(sock: RawFd, buf: &mut Vec<u8>) -> Result<(i32, i32, bool, String), String> {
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

/// Run `root` as a card app until it closes or the core says `Quit`.
/// Descriptors 3 and 4 must be what the core passes (ipc::FD_SOCK, FD_FB).
/// Returns the process exit code.
pub fn run(root: Box<dyn Screen>) -> i32 {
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
    let (modem, reqs) = Modem::proxy();
    let mut cx = Cx::new(data.into(), host, modem, crate::notif::Store::memory());
    cx.apply_tz();
    crate::ui::set_calm(cx.prefs.is_calm());
    let mut h = Host { sock, stack: vec![root], g: Canvas::new(), fb, reqs, sent: Chrome::default(), last_tick: Instant::now(), body_y, body_h, exit: None };
    h.top().enter(&mut cx);
    let (c, kind) = (chrome(h.stack[0].as_ref(), &cx), h.stack[0].kind());
    h.send(&FromApp::Ready { chrome: c.clone(), kind: ipc::kind_code(kind) });
    h.sent = c;
    loop {
        match ipc::recv(sock, &mut buf, true) {
            Ok(Recv::Msg) => {}
            Ok(Recv::Empty) => continue,
            Ok(Recv::Eof) => break,
            Err(e) => {
                eprintln!("wtui-apps: recv: {e}");
                break;
            }
        }
        let m = match ToApp::decode(&buf) {
            Ok(m) => m,
            Err(e) => {
                eprintln!("wtui-apps: {e}");
                break;
            }
        };
        let mut reply = None;
        match m {
            ToApp::Key(e) => {
                let nav = h.top().key(e, &mut cx);
                h.apply(nav, &mut cx);
            }
            ToApp::Draw { dt_ms } => reply = Some(h.frame(dt_ms as f64 / 1000.0, &mut cx)),
            ToApp::Status(s) => {
                cx.modem.mirror(s.st.clone(), s.st2.clone(), s.calls.clone());
                cx.st = s.st;
                cx.st2 = s.st2;
                cx.calls = s.calls;
                cx.batt = s.batt;
            }
            ToApp::ModemEvent(e) => h.top().event(&e, &mut cx),
            ToApp::PrefsChanged => cx.reload_prefs(),
            ToApp::LookChanged => cx.reload_look(),
            // no Screen hook for it yet; SIGSTOP follows
            ToApp::Pause => {}
            ToApp::Resume => h.top().enter(&mut cx),
            ToApp::CallAudio { on } => {
                crate::media::call_pause(on);
                // returns once this process's players closed the PCM (or 300 ms)
                crate::audio::call_audio(on);
                // still held: say nothing, the core kills this process
                if on && !crate::audio::CALL_GATE.held() {
                    h.send(&FromApp::AudioReleased);
                }
            }
            ToApp::Quit => break,
            ToApp::Hello { .. } => {}
        }
        // chrome before the frame it belongs to; a toast on the way out still goes
        h.flush(&mut cx);
        if let Some(r) = reply {
            h.send(&r);
        }
        if let Some(home) = h.exit {
            h.send(&FromApp::Exit { home });
            break;
        }
    }
    // screens save on the way out (Drop)
    h.stack.clear();
    0
}
