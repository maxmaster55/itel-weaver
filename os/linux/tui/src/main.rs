//! wtui: the WeaverOS phone interface for Linux (itel IT9220), in a terminal
//! style on the 240x320 LCD.
//!
//!   wtui [--fb /dev/fb0 | --fbout FILE] [--input DEV] [--tty /dev/tty1]
//!        [--keys FIFO] [--data DIR] [--fake] [--host]
//!
//! Frames are drawn whole into a canvas and only the changed rows go to the
//! LCD. Animations use weaver-motion springs and run at up to 60 frames a
//! second while something moves; otherwise the loop sleeps until a key, the
//! modem or the next quarter second.

mod app;
mod apps;
mod gfx;
mod input;
mod modem;
mod t9;
mod theme;
mod ui;

use app::{ClockState, Cx, Kind, Nav, Screen};
use gfx::{Canvas, Rect, H, W};
use input::{Ev, Input, Key};
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use ui::{spring_screen, BODY_H, BODY_Y, KEYBAR_H, STATUS_H};
use weaver_motion::{Spring, SpringConfig};

fn arg(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

// ---------------------------------------------------------------- output

enum Out {
    /// the framebuffer mapped (writes to the mapping are what the LCD
    /// driver's deferred I/O picks up, as in the C version)
    Fb { _f: File, map: *mut u8, len: usize, stride: usize },
    File(PathBuf),
}

struct Lcd {
    out: Out,
    last: Vec<u16>,
    tty: Option<File>,
}

const KDSETMODE: libc::c_ulong = 0x4B3A;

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
        let l = Lcd { out: Out::Fb { _f: f, map: map as *mut u8, len, stride }, last: vec![1; (W * H) as usize], tty };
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
    fn invalidate(&mut self) {
        self.last.fill(1);
    }
    fn show(&mut self, px: &[u16]) {
        let w = W as usize;
        let rows: Vec<usize> = (0..H as usize).filter(|&y| px[y * w..(y + 1) * w] != self.last[y * w..(y + 1) * w]).collect();
        let (Some(&first), Some(&last)) = (rows.first(), rows.last()) else { return };
        self.last.copy_from_slice(px);
        match &mut self.out {
            Out::Fb { map, len, stride, .. } => {
                for y in first..=last {
                    let off = y * *stride;
                    if off + w * 2 > *len {
                        break;
                    }
                    unsafe { std::ptr::copy_nonoverlapping(px[y * w..].as_ptr() as *const u8, map.add(off), w * 2) };
                }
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
        self.graphics(false);
    }
}

// ---------------------------------------------------------------- shell

struct Shell {
    stack: Vec<Box<dyn Screen>>,
    leaving: Option<Box<dyn Screen>>,
    /// 0 = transition just started, 1 = done
    trans: Spring,
    pushing: bool,
    toast: Option<(String, Instant)>,
    toast_y: Spring,
    keybar_cache: (String, String, String),
}

impl Shell {
    fn top(&mut self) -> &mut Box<dyn Screen> {
        self.stack.last_mut().unwrap()
    }
    fn apply(&mut self, nav: Nav, cx: &mut Cx) {
        match nav {
            Nav::Stay => return,
            Nav::Push(mut s) => {
                s.enter(cx);
                self.stack.push(s);
                self.pushing = true;
            }
            Nav::Replace(mut s) => {
                s.enter(cx);
                let old = self.stack.pop();
                self.stack.push(s);
                self.leaving = None;
                let _ = old;
                self.pushing = true;
            }
            Nav::Pop => {
                if self.stack.len() > 1 {
                    self.leaving = self.stack.pop();
                    self.pushing = false;
                    self.top().enter(cx);
                }
            }
            Nav::Home => {
                if self.stack.len() > 1 {
                    self.leaving = self.stack.pop();
                    self.stack.truncate(1);
                    self.pushing = false;
                    self.top().enter(cx);
                }
            }
        }
        self.trans.snap(0.0);
        self.trans.set_target(1.0);
    }
    fn has(&self, k: Kind) -> bool {
        self.stack.iter().any(|s| s.kind() == k)
    }
}

fn draw_status(g: &mut Canvas, cx: &Cx, title: &str) {
    let t = &cx.t;
    g.fill(0, 0, W, STATUS_H, t.bar);
    // powerline title segment
    let tw = 6 * title.chars().count() as i32 + 8;
    g.fill(0, 0, tw, STATUS_H, t.accent);
    g.text(4, 2, title, t.on_accent);
    for i in 0..7 {
        g.vline(tw + i, i, STATUS_H - 2 * i, t.accent);
    }
    // right: signal, radio, battery, clock
    let tm = clock_str("%H:%M");
    let mut x = W - 4 - 6 * tm.len() as i32;
    g.text(x, 2, &tm, t.ink);
    x -= 22;
    ui::battery(g, t, x, 3, cx.batt.0, cx.batt.1);
    if let Some(p) = cx.batt.0 {
        let s = format!("{p}%");
        x -= 6 * s.len() as i32 + 3;
        g.text(x, 2, &s, if cx.batt.1 { t.ok } else { t.dim });
    }
    if cx.st.up {
        let r = cx.st.radio();
        x -= 6 * r.len() as i32 + 6;
        g.text(x, 2, r, t.dim);
        x -= 15;
        ui::sigbars(g, x, 2, cx.st.bars(), t.accent, t.faint);
    } else {
        g.text(x - 60, 2, "no modem", t.danger);
    }
}

fn draw_keybar(g: &mut Canvas, cx: &Cx, k: &(String, String, String)) {
    let t = &cx.t;
    let y = H - KEYBAR_H;
    g.fill(0, y, W, KEYBAR_H, t.bar);
    if !k.0.is_empty() {
        g.glyph(1, y + 2, 0x11, t.accent, &gfx::Font::Small);
        g.text(8, y + 2, &k.0, t.ink);
    }
    if !k.1.is_empty() {
        let w = 6 * k.1.chars().count() as i32 + 10;
        g.rfill(W / 2 - w / 2, y + 1, w, KEYBAR_H - 2, t.accent);
        g.text(W / 2 - w / 2 + 5, y + 2, &k.1, t.on_accent);
    }
    if !k.2.is_empty() {
        g.text_right(W - 8, y + 2, &k.2, t.ink);
        g.glyph(W - 7, y + 2, 0x10, t.accent, &gfx::Font::Small);
    }
}

pub fn clock_str(f: &str) -> String {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    let mut b = [0u8; 64];
    let c = std::ffi::CString::new(f).unwrap();
    let n = unsafe { libc::strftime(b.as_mut_ptr() as _, b.len(), c.as_ptr(), &tm) };
    String::from_utf8_lossy(&b[..n]).into_owned()
}
pub fn local_hm() -> (u8, u8, u8) {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    (tm.tm_hour as u8, tm.tm_min as u8, tm.tm_sec as u8)
}

fn battery(host: bool) -> (Option<u8>, bool) {
    if host {
        return (Some(64), false);
    }
    let cap = std::fs::read_to_string("/sys/class/power_supply/battery/capacity").ok().and_then(|s| s.trim().parse().ok());
    let st = std::fs::read_to_string("/sys/class/power_supply/battery/status").unwrap_or_default();
    (cap, st.starts_with("Charging") || st.starts_with("Full"))
}

/// Hand the screen and keypad to another program (a wapp) until it exits.
fn run_external(argv: &[String], input: &Input, lcd: &mut Lcd, cx: &mut Cx) {
    if cx.host {
        cx.say(format!("(PC test: would run {})", argv.join(" ")));
        return;
    }
    input.grab(false);
    let st = std::process::Command::new(&argv[0]).args(&argv[1..]).status();
    input.grab(true);
    lcd.graphics(true);
    lcd.invalidate();
    cx.apply_display();
    match st {
        Ok(s) if s.success() => {}
        Ok(s) => cx.say(format!("app stopped ({s})")),
        Err(e) => cx.say(format!("{}: {e}", argv[0])),
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let host = args.iter().any(|a| a == "--host");
    let fake = args.iter().any(|a| a == "--fake");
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

    let prefs = Cx::load_prefs(&data);
    let mut cx = Cx {
        t: theme::Theme::new(prefs.theme),
        prefs,
        modem: modem::Modem::start(fake),
        st: Default::default(),
        calls: Vec::new(),
        data,
        host,
        toast: None,
        batt: battery(host),
        clock: ClockState { timer_set: 300, alarm: (7, 0), ..Default::default() },
        ext: None,
        locked: false,
        reqid: 0,
    };
    apps::clock::load_alarm(&mut cx);
    cx.apply_display();

    let mut sh = Shell {
        stack: vec![Box::new(apps::home::Home::new())],
        leaving: None,
        trans: Spring::resting(1.0, spring_screen()),
        pushing: true,
        toast: None,
        toast_y: Spring::resting(0.0, SpringConfig::from_duration_bounce(0.3, 0.15).unwrap()),
        keybar_cache: Default::default(),
    };
    sh.top().enter(&mut cx);
    let mut g = Canvas::new();
    let mut last = Instant::now();
    let mut last_tick = Instant::now() - Duration::from_secs(1);
    let mut last_batt = Instant::now();
    let mut animating = true;

    loop {
        // wait for keys, or the next frame / tick
        let now_ms = |i: Instant| i.elapsed().as_millis() as u64;
        let t0 = Instant::now();
        let due = input.timers(now_ms(START.with(|s| *s)));
        let mut timeout: i32 = if animating { 16 } else { 250 };
        if let Some(d) = due {
            timeout = timeout.min(d as i32);
        }
        let mut pfd: Vec<libc::pollfd> = input.fds().iter().map(|&fd| libc::pollfd { fd, events: libc::POLLIN, revents: 0 }).collect();
        unsafe { libc::poll(pfd.as_mut_ptr(), pfd.len() as _, timeout) };
        let now = now_ms(START.with(|s| *s));
        input.read(now);
        input.timers(now);
        let _ = t0;

        // modem snapshot and events
        cx.st = cx.modem.status();
        cx.calls = cx.modem.calls();
        for e in cx.modem.events() {
            if let modem::Event::NewSms = e {
                cx.say("New message");
                cx.modem.send(modem::Req::SmsList);
            }
            if let modem::Event::Done(0, false, t) = &e {
                cx.say(t.clone());
            }
            sh.top().event(&e, &mut cx);
        }
        // an incoming call takes the screen
        if cx.calls.iter().any(|c| c.stat == 4 || c.stat == 5) && !sh.has(Kind::Call) {
            cx.locked = false;
            let nav = Nav::Push(Box::new(apps::call::CallScreen::new(None)));
            sh.apply(nav, &mut cx);
        }

        // keys
        for e in std::mem::take(&mut input.queue) {
            let kind = sh.top().kind();
            // red: home from anywhere but a call, the terminal and the lock
            if let Ev::Press(Key::End) = e {
                if !matches!(kind, Kind::Call | Kind::Term | Kind::Lock | Kind::Clock) {
                    let n = if kind == Kind::Home { Nav::Stay } else { Nav::Home };
                    sh.apply(n, &mut cx);
                    continue;
                }
            }
            if let Ev::Long(Key::End) = e {
                if !matches!(kind, Kind::Call | Kind::Home | Kind::Lock) {
                    sh.apply(Nav::Home, &mut cx);
                    continue;
                }
            }
            let nav = sh.top().key(e, &mut cx);
            sh.apply(nav, &mut cx);
            if let Some(argv) = cx.ext.take() {
                run_external(&argv, &input, &mut lcd, &mut cx);
                last = Instant::now();
            }
        }

        // ticks
        if last_tick.elapsed() >= Duration::from_millis(250) {
            last_tick = Instant::now();
            if let Some(n) = apps::clock::tick(&mut cx) {
                if !sh.has(Kind::Clock) {
                    sh.apply(Nav::Push(n), &mut cx);
                }
            }
            let nav = sh.top().tick(&mut cx);
            sh.apply(nav, &mut cx);
            if last_batt.elapsed() >= Duration::from_secs(5) {
                last_batt = Instant::now();
                cx.batt = battery(host);
            }
        }
        if cx.locked && !sh.has(Kind::Lock) {
            sh.apply(Nav::Push(Box::new(apps::lock::Lock::new())), &mut cx);
        }

        // animate
        let dt = last.elapsed().as_secs_f64().min(0.1);
        last = Instant::now();
        let mut moving = sh.trans.advance(dt);
        for s in sh.stack.iter_mut() {
            moving |= s.advance(dt);
        }
        if sh.trans.value() >= 0.999 && !sh.trans.is_active() {
            sh.leaving = None;
        }
        if let Some(t) = cx.toast.take() {
            sh.toast = Some((t, Instant::now()));
            sh.toast_y.set_target(1.0);
        }
        if sh.toast.as_ref().is_some_and(|t| t.1.elapsed() > Duration::from_millis(2600)) {
            sh.toast_y.set_target(0.0);
        }
        moving |= sh.toast_y.advance(dt);
        if sh.toast_y.value() < 0.01 && sh.toast_y.target() == 0.0 {
            sh.toast = None;
        }

        // draw
        g.reset();
        g.clear(cx.t.ground);
        let p = sh.trans.value().clamp(0.0, 1.2);
        let top_bare = sh.stack.last().unwrap().bare();
        let body = Rect::new(0, BODY_Y, W, if top_bare { H - BODY_Y } else { BODY_H });
        let n = sh.stack.len();
        let slide = |q: f64| (q * W as f64).round() as i32;
        if sh.pushing && p < 0.999 && n >= 2 {
            // the old screen eases left under the new one sliding in
            g.view(-slide(p) / 4, BODY_Y, body);
            sh.stack[n - 2].draw(&mut g, &cx);
            g.reset();
            g.fill_a(0, BODY_Y, W, body.h, cx.t.ground, (p * 140.0) as u32);
            let x = slide(1.0 - p);
            g.view(x, BODY_Y, body);
            g.fill(0, 0, W, body.h, cx.t.ground);
            sh.stack[n - 1].draw(&mut g, &cx);
            g.reset();
            g.vline(x - 1, BODY_Y, body.h, cx.t.line);
        } else if !sh.pushing && p < 0.999 && sh.leaving.is_some() {
            g.view(-slide(1.0 - p) / 4, BODY_Y, body);
            sh.stack[n - 1].draw(&mut g, &cx);
            g.reset();
            g.fill_a(0, BODY_Y, W, body.h, cx.t.ground, ((1.0 - p) * 140.0) as u32);
            let x = slide(p);
            g.view(x, BODY_Y, body);
            g.fill(0, 0, W, body.h, cx.t.ground);
            sh.leaving.as_mut().unwrap().draw(&mut g, &cx);
            g.reset();
            g.vline(x - 1, BODY_Y, body.h, cx.t.line);
        } else {
            g.view(0, BODY_Y, body);
            sh.stack[n - 1].draw(&mut g, &cx);
            g.reset();
        }
        let title = sh.stack[n - 1].title();
        draw_status(&mut g, &cx, &title);
        if !top_bare {
            let k = sh.stack[n - 1].keys(&cx);
            draw_keybar(&mut g, &cx, &k);
            sh.keybar_cache = k;
        }
        if let Some((t, _)) = &sh.toast {
            let y = H - KEYBAR_H - (sh.toast_y.value() * 22.0) as i32;
            let w = (6 * t.chars().count() as i32 + 14).min(W - 8);
            let x = (W - w) / 2;
            g.rfill(x + 2, y + 2, w, 18, 0x000000);
            g.rfill(x, y, w, 18, cx.t.sel);
            g.rbox(x, y, w, 18, cx.t.accent_soft);
            g.text_fit(x + 7, y + 4, t, ((w - 14) / 6) as usize, cx.t.ink);
        }
        lcd.show(&g.px);
        animating = moving || sh.trans.is_active();
    }
}

thread_local! {
    static START: Instant = Instant::now();
}
