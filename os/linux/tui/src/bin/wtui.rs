//! wtui: the WeaverOS phone interface for Linux (itel IT9220), in a terminal
//! style on the 240x320 LCD.
//!
//!   wtui [--fb /dev/fb0 | --fbout FILE] [--input DEV] [--tty /dev/tty1]
//!        [--keys FIFO] [--data DIR] [--fake] [--host]
//!
//! Frames are drawn whole into a canvas and only the changed rows go to the
//! LCD. Animations use rune-motion springs and run at up to 30 frames a
//! second while something moves; otherwise the loop sleeps until a key, the
//! modem or the next quarter second.
//!
//! This is the resident core (docs/design-rune-drawer-claude.md, section 1):
//! card apps run as `wtui-apps <app>` processes (wtui::launcher), whose
//! sockets are polled here with the keypad.

use wtui::cardq;
use wtui::app::{self, Cx, Kind, Nav, Screen};
use wtui::{apps, devreq, gfx, headset, incall, input, ipc, launcher, mascot, modem, motion, notif, rtc, sound, theme, ui, usbbanner, wifi};
use wtui::local_hm;
use gfx::{Canvas, Rect, H, W};
use input::{Ev, Input, Key};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use motion::{tok, Anim};
use ui::{BODY_H, BODY_Y, KEYBAR_H, STATUS_H};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

// ---------------------------------------------------------------- output

enum Out {
    /// The framebuffer, mapped for the copy. The LCD driver (ums9117-lcd)
    /// pushes a frame to the panel 20 ms after a write() marks it dirty, but
    /// only every 200 ms for changes made through the mapping alone; so each
    /// frame also writes its first two bytes back, which marks it.
    Fb { f: File, map: *mut u8, len: usize, stride: usize, vsync: bool },
    File(PathBuf),
}

struct Lcd {
    out: Out,
    last: Vec<u16>,
    tty: Option<File>,
}

const KDSETMODE: libc::c_ulong = 0x4B3A;
const FBIOBLANK: libc::c_ulong = 0x4611;
const FB_BLANK_UNBLANK: libc::c_int = 0;
const FB_BLANK_POWERDOWN: libc::c_int = 4;
const FBIO_WAITFORVSYNC: libc::c_ulong = 0x4004_4620;
/// Frame period while something moves: the SPI panel takes about 30 ms a
/// frame, so drawing faster only shows half-pushed frames.
const FRAME_MS: i32 = 33;

impl Lcd {
    fn open(fb: &str, tty: Option<&str>) -> std::io::Result<Lcd> {
        let f = OpenOptions::new().read(true).write(true).open(fb)?;
        let stride = std::fs::read_to_string("/sys/class/graphics/fb0/stride").ok().and_then(|s| s.trim().parse().ok()).filter(|&s: &usize| s >= W as usize * 2).unwrap_or(W as usize * 2);
        let len = stride * H as usize;
        let map = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, f.as_raw_fd(), 0) };
        if map == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        let tty = tty.and_then(|p| OpenOptions::new().read(true).write(true).open(p).ok());
        let l = Lcd { out: Out::Fb { f, map: map as *mut u8, len, stride, vsync: std::env::var_os("WTUI_VSYNC").is_some() }, last: vec![1; (W * H) as usize], tty };
        l.blank(false);
        l.graphics(true);
        Ok(l)
    }
    fn file(p: &str) -> Lcd {
        Lcd { out: Out::File(p.into()), last: vec![1; (W * H) as usize], tty: None }
    }
    /// The console in graphics mode: fbcon stops drawing on our pixels.
    fn graphics(&self, on: bool) {
        if let Some(t) = &self.tty {
            unsafe { libc::ioctl(t.as_raw_fd(), KDSETMODE as _, if on { 1 } else { 0 }) };
        }
    }
    /// FBIOBLANK (`FB_BLANK_POWERDOWN` / `FB_BLANK_UNBLANK`) so `ums9117-lcd`
    /// stops pushing 153 KiB SPI frames every 200 ms while the screen sleeps.
    fn blank(&self, off: bool) {
        if let Out::Fb { f, .. } = &self.out {
            let arg = if off { FB_BLANK_POWERDOWN } else { FB_BLANK_UNBLANK };
            unsafe { libc::ioctl(f.as_raw_fd(), FBIOBLANK as _, arg) };
        }
    }
    fn invalidate(&mut self) {
        self.last.fill(1);
    }
    fn show(&mut self, px: &[u16]) {
        let w = W as usize;
        let same = |y: usize| px[y * w..(y + 1) * w] == self.last[y * w..(y + 1) * w];
        let Some(first) = (0..H as usize).find(|&y| !same(y)) else { return };
        let last = (first..H as usize).rev().find(|&y| !same(y)).unwrap_or(first);
        self.last[first * w..(last + 1) * w].copy_from_slice(&px[first * w..(last + 1) * w]);
        match &mut self.out {
            Out::Fb { f, map, len, stride, vsync } => {
                // wait for the panel push in progress (kernels whose driver
                // has FBIO_WAITFORVSYNC), so a frame is not drawn under it
                if *vsync {
                    let mut z: u32 = 0;
                    if unsafe { libc::ioctl(f.as_raw_fd(), FBIO_WAITFORVSYNC as _, &mut z) } != 0 {
                        *vsync = false;
                    }
                }
                for y in first..=last {
                    let off = y * *stride;
                    if off + w * 2 > *len {
                        break;
                    }
                    unsafe { std::ptr::copy_nonoverlapping(px[y * w..].as_ptr() as *const u8, map.add(off), w * 2) };
                }
                let off = first * *stride;
                let _ = f.write_all_at(&px[first * w].to_le_bytes(), off as u64);
            }
            Out::File(p) => {
                let b: Vec<u8> = px.iter().flat_map(|v| v.to_le_bytes()).collect();
                let tmp = p.with_extension("tmp");
                if std::fs::write(&tmp, b).is_ok() {
                    let _ = std::fs::rename(tmp, p);
                }
            }
        }
    }
}
impl Drop for Lcd {
    fn drop(&mut self) {
        self.blank(false);
        self.graphics(false);
        if let Out::Fb { map, len, .. } = &self.out {
            unsafe { libc::munmap(*map as *mut _, *len) };
        }
    }
}

// ---------------------------------------------------------------- shell

struct Shell {
    stack: Vec<Box<dyn Screen>>,
    leaving: Option<Box<dyn Screen>>,
    /// 0 = transition just started, 1 = done
    trans: Anim,
    pushing: bool,
    toast: Option<(String, Instant)>,
    toast_y: Anim,
    keybar_cache: (String, String, String),
    usb: usbbanner::UsbBanner,
    banner: notif::Banner,
    /// the rising screen, drawn here and faded in (only while one rises)
    rise: Option<Canvas>,
}

impl Shell {
    fn top(&mut self) -> &mut Box<dyn Screen> {
        self.stack.last_mut().unwrap()
    }
    fn apply(&mut self, nav: Nav, cx: &mut Cx) {
        match nav {
            Nav::Stay => return,
            Nav::Push(mut s) => {
                self.leaving = None;
                // If this card app is already buried on the stack, remove the
                // old entry (its session token was bumped in open_with, so
                // dropping it is a no-op) and bring the app cleanly to the top.
                if let Some(pid) = s.proc_id() {
                    let mut i = 1;
                    while i < self.stack.len() {
                        if self.stack[i].proc_id() == Some(pid) {
                            let mut dup = self.stack.remove(i);
                            dup.leave(cx);
                        } else {
                            i += 1;
                        }
                    }
                }
                cx.mascot.react(match s.kind() {
                    Kind::Lock => mascot::Ev::Lock,
                    Kind::Call if cx.calls.iter().any(|c| (c.stat == 4 || c.stat == 5) && c.num.is_empty()) => mascot::Ev::IncomingPrivate,
                    Kind::Call if cx.calls.iter().any(|c| c.stat == 4 || c.stat == 5) => mascot::Ev::Incoming,
                    _ => mascot::Ev::Open(s.title()),
                });
                s.enter(cx);
                self.stack.push(s);
                self.pushing = true;
            }
            Nav::Replace(mut s) => {
                self.leaving = None;
                if let Some(mut old) = self.stack.pop() {
                    old.leave(cx);
                }
                s.enter(cx);
                self.stack.push(s);
                self.pushing = true;
            }
            Nav::Pop => {
                if self.stack.len() > 1 {
                    if let Some(mut old) = self.stack.pop() {
                        old.leave(cx);
                        if old.kind() == Kind::Lock {
                            cx.mascot.react(mascot::Ev::Unlock);
                        }
                        self.leaving = Some(old);
                    }
                    self.pushing = false;
                    self.top().enter(cx);
                }
            }
            Nav::Home => {
                if self.stack.len() > 1 {
                    if let Some(mut old) = self.stack.pop() {
                        old.leave(cx);
                        self.leaving = Some(old);
                    }
                    let rest: Vec<Box<dyn Screen>> = self.stack.drain(1..).collect();
                    for mut s in rest.into_iter().rev() {
                        s.leave(cx);
                    }
                    self.pushing = false;
                    self.top().enter(cx);
                }
            }
        }
        // a page comes in on GLIDE and leaves on its shorter exit (Rune's rule)
        self.trans.snap(0.0);
        self.trans.glide(1.0, if self.pushing { tok::GLIDE } else { tok::GLIDE_EXIT });
    }
    fn has(&self, k: Kind) -> bool {
        self.stack.iter().any(|s| s.kind() == k)
    }
}

fn draw_status(g: &mut Canvas, cx: &Cx, title: &str, face: bool) {
    let t = &cx.t;
    let (r11, m11, sb13) = (&gfx::assets::R11, &gfx::assets::M11, &gfx::assets::SB13);
    g.fill(0, 0, W, STATUS_H, t.bar);
    let base = 13;
    // right first (signal, radio, battery, clock), so the title knows its
    // room; when the title needs it, the radio word and then the battery
    // percentage give way
    let tm = cx.hm();
    let n = cx.notifs.unread();
    let shell = cx.prefs.dev_shell;
    let need = gfx::tw(sb13, title) + if face { 21 } else { 6 } + if n > 0 { 14 } else { 0 } + if playing(cx).is_some() { 10 } else { 0 } + if shell { 9 } else { 0 } + if headset::plugged() == Some(true) { 12 } else { 0 } + 12;
    let pct = cx.batt.0.filter(|_| cx.prefs.batt_pct).map(|p| format!("{p}%"));
    let radio = if cx.st.up { cx.st.radio() } else { "no modem" };
    let base_w = gfx::tw(m11, &tm) + 6 + 24 + 18;
    let pct_w = pct.as_ref().map_or(0, |s| gfx::tw(m11, s) + 3);
    let radio_w = gfx::tw(r11, radio) + 5;
    let room = |w: i32| W - w >= need;
    let (show_radio, show_pct) = if room(base_w + pct_w + radio_w) {
        (true, true)
    } else if room(base_w + pct_w) {
        (false, true)
    } else {
        (false, false)
    };
    let mut x = W - 6 - gfx::tw(m11, &tm);
    g.tx(m11, x, base, &tm, t.bar_ink);
    x -= 24;
    let mut bt = *t;
    bt.ink = t.bar_ink;
    bt.dim = t.bar_dim;
    ui::battery(g, &bt, x, 5, cx.batt.0, cx.batt.1);
    if let Some(s) = pct.filter(|_| show_pct) {
        x -= gfx::tw(m11, &s) + 3;
        g.tx(m11, x, base, &s, if cx.batt.1 && t.bar == t.ground { t.ok } else { t.bar_ink });
    }
    // Wi-Fi joined: its bars, in the accent colour, before the mobile ones
    let wf = if cx.host { wifi::Status::default() } else { wifi::bar_status() };
    if wf.connected() {
        x -= 18;
        ui::sigbars(g, x, 4, wf.bars().max(1), t.accent, gfx::mix(t.bar_ink, t.bar, 70));
    }
    if cx.st.up {
        if show_radio {
            x -= radio_w;
            g.tx(r11, x, base, radio, t.bar_dim);
        }
        // two SIMs: SIM 2's bars right of SIM 1's
        if apps::sims::sim2_ready(cx) {
            x -= 18;
            ui::sigbars(g, x, 3, cx.st2.bars(), t.bar_ink, gfx::mix(t.bar_ink, t.bar, 70));
        }
        x -= 18;
        ui::sigbars(g, x, 4, cx.st.bars(), t.bar_ink, gfx::mix(t.bar_ink, t.bar, 70));
    } else if show_radio {
        x -= radio_w + 1;
        g.tx(r11, x, base, radio, t.bar_dim);
    }
    let right = x - 6;
    // left: the small mascot, then the screen's name, music, unread count
    let hs = headset::plugged() == Some(true);
    let music = if playing(cx).is_some() { 10 } else { 0 } + if shell { 9 } else { 0 } + if hs { 12 } else { 0 };
    let x0 = if face { 21 } else { 6 };
    // the count goes when the title needs the room (the dot stays)
    let count_w = 10 + gfx::tw(m11, &n.min(99).to_string());
    let show_count = n > 0 && gfx::tw(sb13, title) + count_w + music + 6 <= right - x0;
    let extra = music + if n == 0 { 0 } else if show_count { count_w } else { 8 };
    let mut x = 6;
    if face {
        let old = g.clip_local(0, 0, W, STATUS_H);
        cx.mascot.draw(g, t, 0, -1, 20, false, ui::calm());
        g.restore_clip(old);
        x = 21;
    }
    x += g.tx_fit(sb13, x, base + 1, title, (right - x - extra - 6).clamp(20, 120), t.bar_ink) + 6;
    // music keeps playing under other screens: a note (dim when paused)
    if let Some(playing) = playing(cx) {
        g.glyph(x, 4, 0x0e, if playing { t.bar_ink } else { t.bar_dim }, &gfx::Font::Small);
        x += 10;
    }
    // Settings > Developer > Agent: Linux shell is on: a $ (bright for 10 s after a command)
    if shell {
        g.tx(m11, x, base, "$", t.bar_dim);
        x += 9;
    }
    // headset in: a small pair of headphones
    if hs {
        let c = t.bar_ink;
        g.fill(x + 2, 4, 5, 1, c);
        g.fill(x + 1, 5, 1, 1, c);
        g.fill(x + 7, 5, 1, 1, c);
        g.fill(x, 6, 1, 4, c);
        g.fill(x + 8, 6, 1, 4, c);
        g.fill(x, 9, 3, 4, c);
        g.fill(x + 6, 9, 3, 4, c);
        x += 12;
    }
    // unread notifications: a dot with the count
    if n > 0 {
        g.disc(x + 3, 9, 3, t.danger);
        if show_count {
            g.tx(m11, x + 9, base, &n.min(99).to_string(), t.bar_ink);
        }
    }
}

/// The soft-key bar (Rune's): a hairline over it, quiet labels left and
/// right, the OK action as an accent button in the middle.
fn draw_keybar(g: &mut Canvas, cx: &Cx, k: &(String, String, String)) {
    let t = &cx.t;
    let m11 = &gfx::assets::M11;
    let y = H - KEYBAR_H;
    g.fill(0, y, W, KEYBAR_H, t.bar);
    g.hline(0, y, W, gfx::mix(t.bar_ink, t.bar, 20));
    let base = y + 17;
    if !k.0.is_empty() {
        g.tx_fit(m11, 10, base, &k.0, 70, t.bar_dim);
    }
    if !k.1.is_empty() {
        let w = (gfx::tw(m11, &k.1) + 28).max(60);
        ui::button(g, W / 2 - w / 2, y + 4, w, KEYBAR_H - 7, 8, t.accent, &k.1, t.on_accent);
    }
    if !k.2.is_empty() {
        let w = gfx::tw(m11, &k.2).min(70);
        g.tx_fit(m11, W - 10 - w, base, &k.2, 70, t.bar_dim);
    }
}

fn wake(cx: &mut Cx, lcd: &mut Lcd) {
    cx.asleep = false;
    cx.modem.set_asleep(false);
    cx.last_key = Instant::now();
    lcd.blank(false);
    cx.apply_display();
    lcd.invalidate();
}

fn battery(host: bool) -> (Option<u8>, bool) {
    if host {
        return (Some(64), false);
    }
    let cap = std::fs::read_to_string("/sys/class/power_supply/battery/capacity").ok().and_then(|s| s.trim().parse().ok());
    let st = std::fs::read_to_string("/sys/class/power_supply/battery/status").unwrap_or_default();
    (cap, st.starts_with("Charging") || st.starts_with("Full"))
}

static TERM: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

extern "C" fn on_term(_: libc::c_int) {
    TERM.store(true, std::sync::atomic::Ordering::Relaxed);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // `wtui mascot-bench`: time the mascot renders on this CPU and exit
    if args.get(1).map(String::as_str) == Some("mascot-bench") {
        mascot::bench();
        return;
    }
    let host = args.iter().any(|a| a == "--host");
    let fake = args.iter().any(|a| a == "--fake");
    if !host {
        stay_in_ram();
    }
    let data = PathBuf::from(arg(&args, "--data").unwrap_or_else(|| "/sdcard/.weaveros".into()));
    let mut lcd = if let Some(p) = arg(&args, "--fbout") {
        Lcd::file(&p)
    } else {
        let fb = arg(&args, "--fb").unwrap_or_else(|| "/dev/fb0".into());
        match Lcd::open(&fb, Some(&arg(&args, "--tty").unwrap_or_else(|| "/dev/tty1".into()))) {
            Ok(l) => l,
            Err(e) => {
                eprintln!("wtui: {fb}: {e}");
                std::process::exit(1);
            }
        }
    };
    let dev = if host { None } else { Some(arg(&args, "--input").unwrap_or_else(|| "/dev/input/event0".into())) };
    let fifo = arg(&args, "--keys").unwrap_or_else(|| "/tmp/wtui.keys".into());
    let mut input = Input::open(dev.as_deref(), Some(&fifo));
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) };
    // killall / usbmode restart: write what cardq holds first
    unsafe {
        libc::signal(libc::SIGTERM, on_term as extern "C" fn(libc::c_int) as libc::sighandler_t);
        libc::signal(libc::SIGINT, on_term as extern "C" fn(libc::c_int) as libc::sighandler_t);
    }
    if host {
        cardq::no_sync();
    }

    let notifs = notif::Store::open(&data);
    let mut cx = Cx::new(data.clone(), host, modem::Modem::start(fake, data), notifs);
    cx.batt = battery(host);
    cx.apply_tz();
    incall::init(&cx.modem, &cx.data);
    cx.modem.set_sims(apps::sims::sim_use(&cx.prefs));
    // the RTC keeps local time across power-offs: the clock is right from the first frame
    if !host {
        rtc::load();
        wifi::boot();
    }
    // services (devlink) connect here; on a PC the socket is in the data dir
    // (or the temp dir when that path is too long for a socket)
    let sock = if host && std::env::var_os("WTUI_SOCK").is_none() {
        let s = cx.data.join("wtui.sock");
        if s.as_os_str().len() < 100 { s } else { std::env::temp_dir().join(format!("wtui-{}.sock", std::process::id())) }
    } else {
        ipc::sock_path()
    };
    if let Err(e) = cx.apps.listen(&sock, &cx.data, host) {
        eprintln!("wtui: {}: {e}", sock.display());
    }
    // screenshots asked for by a service: (service, request id)
    let mut shots: Vec<(u32, u32)> = Vec::new();
    apps::alarm::load_alarm(&mut cx);
    cx.apply_display();

    let mut sh = Shell {
        stack: vec![Box::new(apps::home::screen())],
        leaving: None,
        trans: Anim::frac(1.0, tok::GLIDE),
        pushing: true,
        toast: None,
        toast_y: Anim::frac(0.0, tok::POP),
        keybar_cache: Default::default(),
        usb: usbbanner::UsbBanner::new(host),
        banner: notif::Banner::new(),
        rise: None,
    };
    sh.top().enter(&mut cx);
    let mut g = Canvas::new();
    let mut last = Instant::now();
    let mut last_tick = Instant::now() - Duration::from_secs(1);
    let mut last_batt = Instant::now();
    let mut last_hs = Instant::now();
    let mut last_ota = Instant::now();
    let mut ota_prompted = String::new();
    // an update the core is installing by itself (apps::ota::auto_ok), and the
    // one it tried last: a failed one waits for the next start of the interface
    let mut ota_job: Option<(String, std::sync::mpsc::Receiver<apps::ota::Step>)> = None;
    let mut ota_auto_tried = String::new();
    let mut animating = true;
    let debug = std::env::var_os("WTUI_DEBUG").is_some();
    let mut swallow: Option<Key> = None;
    let mut prev_frame = Instant::now();
    let mut roam_cut = false;
    let mut batt_warned = false;
    let mut stats = (0u64, 0u64, 0u64, 0u64);
    let mut mood_prev = MoodPrev::default();
    // theme changes glide in OKLab; `shown` is the theme the last frame used
    let mut fade = theme::Fade::new(cx.t);
    let mut shown = cx.t;
    cx.mascot.react(mascot::Ev::Boot);
    // how fast this phone draws each mascot finish (once per binary)
    mascot::start_bench(cx.data.clone());

    loop {
        // wait for keys, or the next frame / tick
        let now_ms = |i: Instant| i.elapsed().as_millis() as u64;
        let t0 = Instant::now();
        let due = input.timers(now_ms(START.with(|s| *s)));
        let mut timeout: i32 = if animating {
            (FRAME_MS - last.elapsed().as_millis() as i32).max(1)
        } else if cx.asleep {
            3000
        } else {
            250
        };
        if cx.asleep {
            if let Some(end) = cx.clock.timer_end {
                let rem = end.saturating_duration_since(Instant::now()).as_millis().min(3000) as i32;
                timeout = timeout.min(rem.max(1));
            }
        }
        if let Some(d) = due {
            timeout = timeout.min(d as i32);
        }
        // the mascot's next frame (12 fps) while it moves on screen
        let big = matches!(sh.stack.last().map(|s| s.kind()), Some(Kind::Home | Kind::Lock));
        if !cx.asleep && cx.mascot.wants_frames(big, cx.prefs.is_calm()) {
            timeout = timeout.min(83);
        }
        // card apps: their sockets wake the loop, their deadlines bound the wait
        if let Some(d) = cx.apps.timeout_ms() {
            timeout = timeout.min(d.max(1));
        }
        let mut pfd: Vec<libc::pollfd> = input
            .fds()
            .into_iter()
            .chain(cx.apps.fds())
            .chain(cx.modem.wake_fd())
            .map(|fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 })
            .collect();
        unsafe { libc::poll(pfd.as_mut_ptr(), pfd.len() as _, timeout) };
        cx.modem.drain_wake();
        let now = now_ms(START.with(|s| *s));
        input.read(now);
        input.timers(now);
        let _ = t0;

        // modem snapshot and events
        cx.st = cx.modem.status();
        cx.st2 = cx.modem.status2();
        cx.calls = cx.modem.calls();
        if !cx.calls.is_empty() || !sh.has(Kind::Call) {
            cx.dialling = false;
        }
        // card writes wait for the end of a call (cardq.rs); a sync follows it
        cardq::set_call(!cx.calls.is_empty() || cx.dialling);
        cardq::tick();
        if TERM.load(std::sync::atomic::Ordering::Relaxed) {
            break;
        }
        for e in cx.modem.events() {
            // answers to a card app's requests go back to it
            let Some(e) = cx.apps.route(e) else { continue };
            if let modem::Event::NewSms = e {
                cx.sms_pending = true;
                cx.modem.send(modem::Req::SmsList);
            }
            if let modem::Event::Sms(l) = &e {
                if std::mem::take(&mut cx.sms_pending) {
                    // the newest received message is the one that just came
                    if let Some(s) = l.iter().filter(|s| !s.mine).max_by_key(|s| s.idx) {
                        let who = cx.name_of(&s.num).unwrap_or_else(|| s.num.clone());
                        cx.notifs.post(notif::NKind::Sms, who, s.text.clone(), s.num.clone());
                    } else {
                        cx.notifs.post(notif::NKind::Sms, "New message", "", "");
                    }
                    cx.tone(sound::SoundKind::Message, cx.prefs.msg_tone);
                    if !cx.prefs.silent || cx.prefs.vib_ring {
                        cx.snd.buzz(app::VIB_HZ, 300);
                    }
                }
            }
            if let modem::Event::Done(0, false, t) = &e {
                cx.say(t.clone());
            }
            // said here, not by the screen that sent it: it may be gone by now
            if let modem::Event::SmsSent(false, t) = &e {
                cx.say(format!("Message not sent: {t}"));
            }
            cx.apps.to_services(&e);
            sh.top().event(&e, &mut cx);
        }
        // devlink (a service on the core's socket): what it asks of the core
        for (svc, id, req) in cx.apps.devs() {
            let mut body = b"200 {}".to_vec();
            match req {
                ipc::DevReq::Run(p) => {
                    if cx.asleep {
                        wake(&mut cx, &mut lcd);
                    }
                    if sh.top().kind() != Kind::Call {
                        let nav = launcher::open_fresh(&mut cx, &apps::card::WASM, &p);
                        sh.apply(nav, &mut cx);
                    }
                }
                ipc::DevReq::Home => sh.apply(Nav::Home, &mut cx),
                ipc::DevReq::CallMe { num, text } => {
                    cx.notifs.post(notif::NKind::Info, "From your computer", text.clone(), "");
                    // a text too, so the message can be read later
                    cx.modem.send(modem::Req::SmsSend(num.clone(), text.clone()));
                    if cx.asleep {
                        wake(&mut cx, &mut lcd);
                    }
                    // not over a call in progress: say it on screen instead
                    if !cx.calls.is_empty() || sh.has(Kind::Call) {
                        cx.say(text);
                    } else {
                        cx.locked = false;
                        sh.apply(Nav::Push(Box::new(apps::call::CallScreen::notify(num, text))), &mut cx);
                    }
                }
                ipc::DevReq::Shot => {
                    if cx.asleep {
                        wake(&mut cx, &mut lcd);
                    }
                    // answered with the next frame
                    shots.push((svc, id));
                    continue;
                }
                r => body = devreq::answer(&mut cx, &r).into_bytes(),
            }
            cx.apps.answer(svc, id, body);
        }
        // devlink runs while Settings > Developer has it on (and the card is in)
        cx.apps.devlink(cx.prefs.devlink, &fifo, &sock);
        // an incoming call takes the screen
        if cx.calls.iter().any(|c| c.stat == 4 || c.stat == 5) && !sh.has(Kind::Call) {
            // Light on now, also when the lock screen turned it off without
            // sleeping, and no key swallowed: the first press answers. A
            // lock stays underneath and is back after the call.
            wake(&mut cx, &mut lcd);
            swallow = None;
            // a voice take or a memo stops first: the call needs the codec
            #[cfg(feature = "apps")]
            apps::recorder::stop_for_call();
            let nav = Nav::Push(Box::new(apps::call::CallScreen::new(None)));
            sh.apply(nav, &mut cx);
        } else if cx.calls.iter().any(|c| c.stat == 4 || c.stat == 5) && sh.top().kind() != Kind::Call && sh.top().title() == "Call with" {
            // a call rang while "ask each time" waits for a SIM: drop the
            // choice (its call screen then cancels the dial and closes) so
            // the next turn opens the incoming call, ringing
            wake(&mut cx, &mut lcd);
            sh.apply(Nav::Pop, &mut cx);
        }
        // card apps: their messages, call pre-emption (the call screen is up
        // by now), time limits; then what the top screen makes of it
        launcher::pump(&mut cx);
        let nav = sh.top().poll(&mut cx);
        sh.apply(nav, &mut cx);
        // core screens an app asked for (a number to call, the lock, ...)
        for nav in launcher::opens(&mut cx) {
            if sh.top().kind() != Kind::Call {
                if cx.asleep {
                    wake(&mut cx, &mut lcd);
                }
                sh.apply(nav, &mut cx);
            }
        }

        // keys
        for e in std::mem::take(&mut input.queue) {
            if let Ev::Press(k) = e {
                cx.last_key = Instant::now();
                if cx.asleep {
                    // the first key only wakes the screen
                    wake(&mut cx, &mut lcd);
                    swallow = Some(k);
                    continue;
                }
                // A fresh press always clears any lingering wake-key swallow so
                // rolled keys or FIFO events can never get stuck swallowed.
                swallow = None;
                cx.tick_vibe();
                cx.mascot.react(mascot::Ev::Key);
            }
            if let Some(sk) = swallow {
                match e {
                    Ev::Release(k) if k == sk => {
                        swallow = None;
                        continue;
                    }
                    Ev::Repeat(k) | Ev::Long(k) if k == sk => continue,
                    _ => {}
                }
            }
            if let Ev::Press(Key::End) = e {
                if sh.banner.dismiss() {
                    continue;
                }
            }
            let kind = sh.top().kind();
            // red: home from anywhere but a call, the terminal and the lock.
            // Over a lock screen (Emergency, Power), pop back to Lock instead
            // of wiping the user's open screens underneath Lock.
            if let Ev::Press(Key::End) = e {
                if !matches!(kind, Kind::Call | Kind::Term | Kind::Lock | Kind::Clock) {
                    if cx.locked && sh.has(Kind::Lock) {
                        while sh.stack.len() > 1 && sh.top().kind() != Kind::Lock {
                            sh.apply(Nav::Pop, &mut cx);
                        }
                    } else {
                        let n = if kind == Kind::Home { Nav::Stay } else { Nav::Home };
                        sh.apply(n, &mut cx);
                    }
                    continue;
                }
            }
            // hold red: the power menu, as on any phone (not in a call)
            if let Ev::Long(Key::End) = e {
                // over the lock screen too: the lock stays underneath (Back returns to it)
                if kind != Kind::Call && sh.top().title() != "Power" {
                    sh.apply(Nav::Push(Box::new(apps::power::screen())), &mut cx);
                    continue;
                }
            }
            let nav = sh.top().key(e, &mut cx);
            sh.apply(nav, &mut cx);
        }

        // ticks
        if last_tick.elapsed() >= Duration::from_millis(250) {
            last_tick = Instant::now();
            if let Some(n) = apps::alarm::tick(&mut cx) {
                if !sh.has(Kind::Clock) {
                    sh.apply(Nav::Push(n), &mut cx);
                }
            }
            let nav = sh.top().tick(&mut cx);
            sh.apply(nav, &mut cx);
            if sh.usb.poll(host) && cx.asleep && !host {
                wake(&mut cx, &mut lcd);
            }
            if !host && last_hs.elapsed() >= Duration::from_millis(250) {
                last_hs = Instant::now();
                headset::tick(&mut cx);
            }
            let batt_every = if cx.asleep { 30 } else { 5 };
            if last_batt.elapsed() >= Duration::from_secs(batt_every) {
                last_batt = Instant::now();
                cx.batt = battery(host);
                // battery low: one alert per discharge below 15 %
                match cx.batt {
                    (Some(p), false) if p <= 15 && !batt_warned => {
                        batt_warned = true;
                        cx.notifs.post(notif::NKind::Battery, "Battery low", format!("{p}% left: plug in the charger"), "");
                    }
                    (Some(p), _) if p > 20 => batt_warned = false,
                    (_, true) => batt_warned = false,
                    _ => {}
                }
                // battery saver on by itself when low
                if let (Some(p), false) = cx.batt {
                    let at = cx.prefs.auto_saver;
                    if at > 0 && (p as u32) <= at && !cx.prefs.saver {
                        cx.set_prefs(|p| p.saver = true);
                        cx.apply_display();
                        cx.say("Battery low: saver on");
                    }
                }
                // no data abroad unless roaming is allowed
                if cx.st.creg != Some(5) || cx.prefs.roaming {
                    roam_cut = false;
                } else if cx.st.cgatt == Some(true) && !roam_cut && !host {
                    roam_cut = true;
                    apps::spawn(&format!("{} data off", apps::PHONED));
                    cx.say("Roaming: mobile data off");
                }
            }
            // Staged system updates: every 15 s awake (the prompt), every
            // 5 min asleep (an automatic install).
            if last_ota.elapsed() >= Duration::from_secs(if cx.asleep { 300 } else { 15 }) {
                last_ota = Instant::now();
                if !host {
                    if let Some(id) = apps::ota::take_rolled_back() {
                        cx.notifs.post(notif::NKind::Info, "Update rolled back", format!("{id} did not start properly. The previous system is back."), "");
                    }
                }
                let quiet = cx.calls.is_empty() && cx.clock.ringing == 0;
                if ota_job.is_some() {
                } else if !cx.asleep && !cx.locked && quiet && sh.top().kind() == Kind::Home {
                    if let Some(pkg) = apps::ota::pending_unseen(&cx.data, host) {
                        if pkg.id != ota_prompted {
                            ota_prompted = pkg.id.clone();
                            cx.notifs.post(notif::NKind::Info, "System update ready", pkg.title.clone(), apps::notifs::OTA_TAG);
                            sh.apply(Nav::Push(Box::new(apps::ota::OtaScreen::prompt(pkg))), &mut cx);
                        }
                    }
                } else if matches!(sh.top().kind(), Kind::Home | Kind::Lock) && apps::ota::auto_ok(&cx, cx.last_key.elapsed().as_secs()) {
                    if let Some(pkg) = apps::ota::load_pending(&cx.data, host).filter(|p| p.id != ota_auto_tried) {
                        ota_auto_tried = pkg.id.clone();
                        ota_job = Some((pkg.title.clone(), apps::ota::start_install(pkg, cx.data.clone(), host)));
                    }
                }
            }
            // An automatic install: woken in the middle, the owner gets its
            // screen (which takes over the channel); else its end is an alert.
            if let Some((title, rx)) = ota_job.take() {
                use std::sync::mpsc::TryRecvError;
                if !cx.asleep {
                    sh.apply(Nav::Push(Box::new(apps::ota::OtaScreen::running(rx))), &mut cx);
                } else {
                    let mut end = None;
                    loop {
                        match rx.try_recv() {
                            Ok(apps::ota::Step::Progress(_)) => {}
                            Ok(apps::ota::Step::Done(_)) => end = Some(("System updated", title.clone())),
                            Ok(apps::ota::Step::Fail(why, half)) => {
                                let keep_on = if half { " Keep the phone on and open Settings > System update." } else { "" };
                                end = Some(("Update failed", format!("{why}.{keep_on}")));
                            }
                            Err(TryRecvError::Empty) => break,
                            Err(TryRecvError::Disconnected) => {
                                end.get_or_insert(("Update failed", "the installer stopped".into()));
                                break;
                            }
                        }
                        if end.is_some() {
                            break;
                        }
                    }
                    match end {
                        Some((head, body)) => cx.notifs.post(notif::NKind::Info, head, body, apps::notifs::OTA_TAG),
                        None => ota_job = Some((title, rx)),
                    }
                }
            }
            // screen off after the timeout (not in a call, ringing, or while
            // the top screen explicitly keeps awake such as video/OTA/torch).
            // On the lock screen enter real sleep after 8 s (panel SLPIN + CPU
            // 512 MHz + modem backoff); with Battery Saver on, cap at 15 s.
            let busy = !cx.calls.is_empty() || cx.clock.ringing != 0;
            let keep_awake = sh.top().keeps_awake();
            let base_tmo = cx.prefs.timeout_s as u64;
            let tmo = if sh.top().kind() == Kind::Lock {
                if base_tmo == 0 { 8 } else { base_tmo.min(8) }
            } else if cx.prefs.saver {
                if base_tmo == 0 { 15 } else { base_tmo.min(15) }
            } else {
                base_tmo
            };
            if busy && cx.asleep {
                wake(&mut cx, &mut lcd);
            } else if !busy && !keep_awake && !cx.asleep && tmo > 0 && cx.last_key.elapsed().as_secs() >= tmo {
                cx.asleep = true;
                cx.modem.set_asleep(true);
                // a sync point: the screen going off is when a card write is cheap
                cardq::flush_async();
                lcd.blank(true);
                if !host {
                    let _ = std::fs::write("/sys/class/backlight/ums9117-bl/brightness", "0");
                    let _ = std::fs::write("/sys/class/leds/white:kbd_backlight/brightness", "0");
                }
                if cx.prefs.keylock || !cx.prefs.lock_pin.is_empty() {
                    cx.locked = true;
                }
            }
        }
        if cx.locked && !sh.has(Kind::Lock) {
            sh.apply(Nav::Push(Box::new(apps::lock::Lock::new())), &mut cx);
        }

        if let Some(n) = cx.notifs.fresh.take() {
            cx.mascot.react(match n.kind {
                notif::NKind::Sms => mascot::Ev::Sms { known: !n.title.starts_with(|c: char| c == '+' || c.is_ascii_digit()) && n.title != "New message", funny: mascot::is_funny(&n.body) },
                notif::NKind::Missed => mascot::Ev::Missed,
                notif::NKind::Battery => mascot::Ev::BattLow,
                notif::NKind::Info => mascot::Ev::Notice,
            });
            if cx.asleep && !host {
                wake(&mut cx, &mut lcd);
            }
            sh.banner.show(n);
        }
        // Nothing animates or draws while the screen is off (every wake clears
        // `asleep` first): skip spring/fade/mascot work too on idle sleep ticks.
        if cx.asleep {
            cx.toast = None;
            sh.leaving = None;
            sh.rise = None;
            animating = false;
            continue;
        }

        // animate
        // After an idle wait (no animation) the first step is one frame, not
        // the whole wait: a key then starts a motion from its beginning
        // instead of jumping into it. Later steps are capped at two frames.
        let frame = FRAME_MS as f64 / 1000.0;
        let dt = if animating { last.elapsed().as_secs_f64().min(2.0 * frame) } else { frame };
        last = Instant::now();
        let mut moving = sh.trans.advance(dt);
        if cx.t != shown && cx.t != *fade.target() {
            fade.retarget(&shown, cx.t);
        }
        let (now_t, fading) = fade.step(dt);
        cx.t = now_t;
        shown = now_t;
        moving |= fading;
        // Only the top screen drives animation (covered RemoteScreens are not
        // drawn, so polling them here would pin `animating = true` at 30 fps
        // while covered by Lock, Power, Call, or another app).
        moving |= sh.top().advance(dt);
        if sh.trans.value() >= 0.999 && !sh.trans.is_active() {
            sh.leaving = None;
            // the riser's buffer is only kept while one moves
            sh.rise = None;
        }
        if let Some(t) = cx.toast.take() {
            cx.mascot.react(if mascot::is_error(&t) { mascot::Ev::Error } else { mascot::Ev::Toast });
            sh.toast = Some((t, Instant::now()));
            sh.toast_y.glide(1.0, tok::POP);
        }
        if sh.toast.as_ref().is_some_and(|t| t.1.elapsed() > Duration::from_millis(2600)) {
            sh.toast_y.glide(0.0, tok::POP_EXIT);
        }
        moving |= sh.toast_y.advance(dt);
        moving |= sh.usb.active();
        moving |= sh.banner.active();
        if sh.toast_y.value() < 0.01 && sh.toast_y.target() == 0.0 {
            sh.toast = None;
        }

        // what the mascot reacts to: changes in calls, network, battery
        {
            let ringing = cx.calls.iter().any(|c| c.stat == 4 || c.stat == 5);
            let up = cx.calls.iter().any(|c| c.stat == 0);
            if up && !mood_prev.up {
                cx.mascot.react(mascot::Ev::CallUp);
            }
            if up && !mood_prev.up {
                mood_prev.up_at = Some(Instant::now());
            }
            if cx.calls.is_empty() && mood_prev.up {
                let long = mood_prev.up_at.take().is_some_and(|t| t.elapsed().as_secs() >= 60);
                cx.mascot.react(mascot::Ev::CallEnd { long });
            }
            if cx.st.up {
                let reg = cx.st.registered();
                if mood_prev.reg.is_some_and(|r| r != reg) {
                    cx.mascot.react(if reg { mascot::Ev::NetBack } else { mascot::Ev::NetLost });
                }
                mood_prev.reg = Some(reg);
                if let (Some(was), Some(now)) = (mood_prev.data, cx.st.cgatt) {
                    if was != now {
                        cx.mascot.react(if now { mascot::Ev::DataUp } else { mascot::Ev::DataDown });
                    }
                }
                mood_prev.data = cx.st.cgatt;
            }
            let charging = cx.batt.1;
            if charging && !mood_prev.charging {
                cx.mascot.react(mascot::Ev::Charging { low: cx.batt.0.is_some_and(|p| p < 20) });
            }
            if charging && cx.batt.0 == Some(100) && !mood_prev.full {
                cx.mascot.react(mascot::Ev::Full);
            }
            mood_prev.full = charging && cx.batt.0 == Some(100);
            mood_prev.charging = charging;
            mood_prev.up = up;
            if cx.clock.ringing != 0 && !mood_prev.alarm {
                cx.mascot.react(mascot::Ev::Alarm);
            }
            mood_prev.alarm = cx.clock.ringing != 0;
            // the Agent's requests and Claude's replies run in their apps:
            // busy while one of them has background work
            cx.mascot.agent_busy = cx.apps.background().iter().any(|b| matches!(b.0.id, "agent" | "claude"));
            // the ambient face when no reaction runs
            let (hh, _, _) = local_hm();
            let idle = cx.last_key.elapsed().as_secs();
            let low = matches!(cx.batt, (Some(p), false) if p <= 10);
            let critical = matches!(cx.batt, (Some(p), false) if p <= 5);
            let searching = cx.st.up && cx.st.creg == Some(2);
            use mascot_core::State as S;
            cx.mascot.ambient = if ringing {
                if cx.mascot.now() / 1500 % 2 == 0 { S::Bell } else { S::Excited }
            } else if cx.clock.ringing != 0 {
                S::Bell
            } else if !cx.calls.is_empty() {
                S::Listening
            } else if cx.mascot.agent_busy {
                S::Working
            } else if playing(&cx) == Some(true) {
                S::Narrating
            } else if critical {
                S::Alert
            } else if low && !cx.locked {
                S::Sad
            } else if searching && !cx.locked {
                S::Orbit
            } else if low || cx.locked || idle >= 30 {
                if idle >= 120 && !(7..23).contains(&hh) { S::Moon } else { S::Sleepy }
            } else if !(7..23).contains(&hh) && idle >= 10 {
                S::Sleepy
            } else {
                S::Idle
            };
            cx.mascot.step();
        }

        ui::set_calm(cx.prefs.is_calm());
        // draw
        let t_draw = Instant::now();
        g.reset();
        g.clear(cx.t.ground);
        let p = sh.trans.value().clamp(0.0, 1.2);
        let top_bare = sh.stack.last().unwrap().bare();
        let body = Rect::new(0, BODY_Y, W, if top_bare { H - BODY_Y } else { BODY_H });
        let n = sh.stack.len();
        let slide = |q: f64| (q * W as f64).round() as i32;
        // the screen that rises (in, or out as it leaves) instead of sliding
        let rising = if sh.pushing { n >= 2 && sh.stack[n - 1].rises() } else { sh.leaving.as_ref().is_some_and(|l| l.rises()) };
        if rising && p < 0.999 && (sh.pushing || sh.leaving.is_some()) {
            // the screen under it stays; the riser comes up 24 px and fades
            // in over it (out: sinks and fades), on the same GLIDE springs
            let (under, q) = if sh.pushing { (n - 2, p) } else { (n - 1, 1.0 - p) };
            g.view(0, BODY_Y, body);
            if sh.pushing {
                sh.stack[under].draw_under(&mut g, &cx);
            } else {
                sh.stack[under].draw(&mut g, &cx);
            }
            g.reset();
            let r = sh.rise.get_or_insert_with(Canvas::new);
            r.reset();
            r.fill(0, BODY_Y, W, body.h, cx.t.ground);
            r.view(0, BODY_Y + ((1.0 - q.min(1.0)) * 24.0).round() as i32, body);
            match (sh.pushing, sh.leaving.as_mut()) {
                (false, Some(l)) => l.draw_under(r, &cx),
                _ => sh.stack[n - 1].draw(r, &cx),
            }
            // opacity ahead of the rise (sqrt): Home is soon behind it, not through it
            g.blend_rows(r, BODY_Y, body.h, (q.clamp(0.0, 1.0).sqrt() * 255.0).round() as u32);
        } else if sh.pushing && p < 0.999 && n >= 2 {
            // the old screen eases left under the new one sliding in
            g.view(-slide(p) / 4, BODY_Y, body);
            sh.stack[n - 2].draw_under(&mut g, &cx);
            g.reset();
            g.fill_a(0, BODY_Y, W, body.h, cx.t.ground, (p * 140.0) as u32);
            let x = slide(1.0 - p);
            g.view(x, BODY_Y, body);
            g.fill(0, 0, W, body.h, cx.t.ground);
            sh.stack[n - 1].draw(&mut g, &cx);
            g.reset();
            g.vline(x - 1, BODY_Y, body.h, cx.t.edge);
        } else if !sh.pushing && p < 0.999 && sh.leaving.is_some() {
            g.view(-slide(1.0 - p) / 4, BODY_Y, body);
            sh.stack[n - 1].draw(&mut g, &cx);
            g.reset();
            g.fill_a(0, BODY_Y, W, body.h, cx.t.ground, ((1.0 - p) * 140.0) as u32);
            let x = slide(p);
            g.view(x, BODY_Y, body);
            g.fill(0, 0, W, body.h, cx.t.ground);
            sh.leaving.as_mut().unwrap().draw_under(&mut g, &cx);
            g.reset();
            g.vline(x - 1, BODY_Y, body.h, cx.t.edge);
        } else {
            g.view(0, BODY_Y, body);
            sh.stack[n - 1].draw(&mut g, &cx);
            g.reset();
        }
        let title = sh.stack[n - 1].title();
        draw_status(&mut g, &cx, &title, !matches!(sh.stack[n - 1].kind(), Kind::Home | Kind::Lock));
        if !top_bare {
            let k = sh.stack[n - 1].keys(&cx);
            draw_keybar(&mut g, &cx, &k);
            sh.keybar_cache = k;
        }
        sh.usb.draw(&mut g, &cx.t);
        sh.banner.draw(&mut g, &cx.t, &cx.mascot);
        if let Some((t, _)) = &sh.toast {
            // the mascot says it: a small face and a speech bubble
            let m11 = &gfx::assets::R11;
            let y = H - KEYBAR_H + 4 - (sh.toast_y.value() * 36.0) as i32;
            // the face and the bubble together, centred between the gutters
            let w = (gfx::tw(m11, t) + 22).min(W - 2 * ui::GUTTER - 36);
            let x = (W - 36 - w) / 2 + 36;
            g.shadow(x, y, w, 24, 12, 0x000000, 110);
            ui::bubble(&mut g, &cx.t, x, y, w, 24, y + 12);
            g.tx_fit(m11, x + 11, y + 16, t, w - 20, cx.t.ink);
            cx.mascot.draw(&mut g, &cx.t, x - 36, y - 6, 32, false, ui::calm());
        }
        let drawn = t_draw.elapsed();
        let was_animating = animating;
        lcd.show(&g.px);
        for (svc, id) in shots.drain(..) {
            let px: Vec<u8> = g.px.iter().flat_map(|v| v.to_le_bytes()).collect();
            cx.apps.answer(svc, id, px);
        }
        animating = moving || sh.trans.is_active();
        if debug && animating {
            stats.0 += 1;
            stats.1 += drawn.as_micros() as u64;
            stats.2 += t_draw.elapsed().as_micros() as u64;
            if was_animating {
                stats.3 = stats.3.max(t_draw.duration_since(prev_frame).as_millis() as u64);
            }
            if stats.0 == 30 {
                let (mn, mus) = cx.mascot.cost_us.replace((0, 0));
                eprintln!("frames: draw {} us, draw+show {} us, worst gap {} ms; mascot {} renders, {} us each", stats.1 / 30, stats.2 / 30, stats.3, mn, mus / mn.max(1));
                stats = (0, 0, 0, 0);
            }
        }
        prev_frame = t_draw;
    }
    // Clean exit on SIGTERM/SIGINT: drop screens (releasing RemoteScreen Rc
    // clones), stop and reap running card apps/services, flush any deferred
    // drawer.conf edits and cardq, then let Drop for Lcd unblank and restore
    // /dev/tty1 from KD_GRAPHICS.
    drop(sh);
    cx.apps.shutdown();
    wtui::apps::drawer::flush(&cx.data, false);
    cardq::flush();
}

/// The core's pages never go to the card's swap file, and the OOM killer
/// takes card apps first (docs/design-rune-drawer-claude.md 1.3): lock all
/// of this process's memory, now and as it grows, and lower its OOM score.
/// MCL_ONFAULT locks pages as they are first touched rather than all at
/// once, so a thread's 2 MB stack reservation does not become 2 MB of RAM;
/// a kernel without it gets plain MCL_CURRENT | MCL_FUTURE. Failing both,
/// the core runs unlocked and says so.
fn stay_in_ram() {
    const MCL_ONFAULT: libc::c_int = 4;
    let full = libc::MCL_CURRENT | libc::MCL_FUTURE;
    if unsafe { libc::mlockall(full | MCL_ONFAULT) } != 0 {
        let first = std::io::Error::last_os_error();
        if unsafe { libc::mlockall(full) } != 0 {
            eprintln!("wtui: mlockall: {first} / {}; running unlocked (pages may go to swap)", std::io::Error::last_os_error());
        } else {
            eprintln!("wtui: mlockall without MCL_ONFAULT ({first}): every mapping is resident");
        }
    }
    if std::fs::write("/proc/self/oom_score_adj", "-500").is_err() {
        eprintln!("wtui: oom_score_adj: not set");
    }
}

/// Music, an audiobook or the radio, playing (true) or paused: the note in
/// the status bar. Players are card apps with background work (launcher).
fn playing(cx: &Cx) -> Option<bool> {
    cx.apps.media()
}

/// What the mascot saw last frame, to react to changes.
#[derive(Default)]
struct MoodPrev {
    up: bool,
    reg: Option<bool>,
    data: Option<bool>,
    charging: bool,
    full: bool,
    alarm: bool,
    up_at: Option<Instant>,
}

thread_local! {
    static START: Instant = Instant::now();
}
