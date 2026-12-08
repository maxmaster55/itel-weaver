//! FM radio: the interface (dial, seek, presets, headset hint) and a backend
//! trait. The radio is a function of the Marlin2 combo chip
//! (docs/linux.md, docs/connectivity.md). `Wcn` drives it with `wcnctl` over
//! /dev/wcn and turns on the kernel's FM audio path to the speaker
//! (ums9117-audio, sysfs "fm"); `NoDriver` is used when either is missing.
//! Presets and the last station are kept in <data>/radio.txt.

use super::arrow;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, BODY_H};

pub const MIN: u32 = 875; // 100 kHz units
pub const MAX: u32 = 1080;

/// What a radio chip driver has to do. Frequencies are in 100 kHz units.
pub trait FmBackend {
    /// Ok when the radio can play, else the reason.
    fn ready(&self) -> Result<(), String>;
    fn tune(&mut self, f100k: u32) -> Result<(), String>;
    /// Seek to the next station up or down; returns it.
    fn seek(&mut self, from: u32, up: bool) -> Result<u32, String>;
    fn mute(&mut self, on: bool);
    /// Signal 0..=4 if known.
    fn signal(&self) -> Option<u8>;
    fn headset(&self) -> Option<bool>;
}

pub struct NoDriver;

impl FmBackend for NoDriver {
    fn ready(&self) -> Result<(), String> {
        Err("FM radio driver not written yet".into())
    }
    fn tune(&mut self, _: u32) -> Result<(), String> {
        self.ready()
    }
    fn seek(&mut self, _: u32, _: bool) -> Result<u32, String> {
        Err("FM radio driver not written yet".into())
    }
    fn mute(&mut self, _: bool) {}
    fn signal(&self) -> Option<u8> {
        None
    }
    fn headset(&self) -> Option<bool> {
        None
    }
}

const WCNCTL: &str = "/bin/wcnctl";

/// The radio plays (the chip is up and tuned); cleared when it stops.
static ON_AIR: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Incremented whenever a call stops the radio so an in-flight `fm play`
/// cannot re-assert `ON_AIR` after `stop_for_call()` ran.
static CALL_GEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// PID of the active `wcnctl` child, so `Drop` / `stop_for_call` can kill a
/// 12 s bring-up instead of blocking the UI thread or exceeding `AUDIO_MS`.
static WCN_PID: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// The FM radio app's background work: on air keeps it playing after Home
/// (its screen stays in the app); Back closes the screen and stops it.
pub fn background(_cx: &mut Cx, _shown: bool) -> Option<super::card::Bg> {
    ON_AIR.load(std::sync::atomic::Ordering::Relaxed).then(|| super::card::Bg { label: "FM radio on".into(), playing: Some(true) })
}
const FM_ROUTE: &str = "/sys/bus/platform/devices/40020000.audio/fm";

fn kill_active_wcnctl() {
    let pid = WCN_PID.swap(0, std::sync::atomic::Ordering::AcqRel);
    if pid > 0 {
        unsafe { libc::kill(pid, libc::SIGKILL) };
    }
}

/// Release the FM audio path and stop the Marlin2 FM receiver before a call
/// takes the codec (called from `apphost::call_audio`). Must return well
/// inside `launcher::AUDIO_MS` so the app is not killed as `HeldAudio`.
pub fn stop_for_call() {
    use std::sync::atomic::Ordering;
    CALL_GEN.fetch_add(1, Ordering::AcqRel);
    let was = ON_AIR.swap(false, Ordering::AcqRel);
    kill_active_wcnctl();
    if was {
        let _ = std::fs::write(FM_ROUTE, "0\n");
        let _ = std::process::Command::new(WCNCTL)
            .args(["fm", "stop"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
    }
}

/// What the worker last heard from the chip.
#[derive(Default)]
struct WcnState {
    /// The chip and the audio path are up (the first `fm play` worked).
    playing: bool,
    snr: Option<u32>,
    err: Option<String>,
    busy: bool,
}

enum WcnCmd {
    Tune(u32),
    Mute(bool),
    Stop,
}

/// The Marlin2 radio through `wcnctl`. The commands run on a worker thread
/// (bringing the chip up takes about 12 s, a tune about half a second); a
/// tune that is overtaken by a newer one is skipped. Dropping it (leaving
/// the screen) stops the radio and gives the speaker back.
pub struct Wcn {
    tx: std::sync::mpsc::Sender<WcnCmd>,
    st: std::sync::Arc<std::sync::Mutex<WcnState>>,
    worker: Option<std::thread::JoinHandle<()>>,
}

fn wcnctl(args: &[&str]) -> Result<String, String> {
    use std::sync::atomic::Ordering;
    let child = std::process::Command::new(WCNCTL)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| format!("wcnctl: {e}"))?;
    let pid = child.id() as i32;
    WCN_PID.store(pid, Ordering::Release);
    let out = child.wait_with_output().map_err(|e| {
        let _ = WCN_PID.compare_exchange(pid, 0, Ordering::AcqRel, Ordering::Relaxed);
        format!("wcnctl: {e}")
    })?;
    let _ = WCN_PID.compare_exchange(pid, 0, Ordering::AcqRel, Ordering::Relaxed);
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    if out.status.success() {
        Ok(text)
    } else {
        // the last line says what went wrong
        Err(text.lines().last().unwrap_or("wcnctl failed").chars().take(36).collect())
    }
}

/// "tuned: status 0 rssi 115 snr 12 freq 100.60 MHz" -> 12
fn snr_of(text: &str) -> Option<u32> {
    let l = text.lines().find(|l| l.starts_with("tuned:"))?;
    let mut w = l.split_whitespace();
    w.find(|&x| x == "snr")?;
    w.next()?.parse().ok()
}

fn mhz(f: u32) -> String {
    format!("{}.{}", f / 10, f % 10)
}

impl Wcn {
    pub fn available() -> bool {
        std::path::Path::new("/dev/wcn").exists()
            && std::path::Path::new(WCNCTL).exists()
            && std::path::Path::new(FM_ROUTE).exists()
    }

    pub fn new() -> Self {
        let (tx, rx) = std::sync::mpsc::channel::<WcnCmd>();
        let st = std::sync::Arc::new(std::sync::Mutex::new(WcnState::default()));
        let s2 = st.clone();
        let worker = std::thread::spawn(move || {
            let set = |f: &dyn Fn(&mut WcnState)| {
                if let Ok(mut g) = s2.lock() {
                    f(&mut g)
                }
            };
            while let Ok(mut cmd) = rx.recv() {
                // only the newest of a run of tunes matters
                while let WcnCmd::Tune(_) = cmd {
                    match rx.try_recv() {
                        Ok(next) => cmd = next,
                        Err(_) => break,
                    }
                }
                set(&|g| g.busy = true);
                match cmd {
                    WcnCmd::Tune(f) => {
                        let gen = CALL_GEN.load(std::sync::atomic::Ordering::Acquire);
                        let playing = ON_AIR.load(std::sync::atomic::Ordering::Relaxed)
                            && s2.lock().map(|g| g.playing).unwrap_or(false);
                        let m = mhz(f);
                        let r = if playing { wcnctl(&["fm", "tune", &m]) } else { wcnctl(&["fm", "play", &m]) };
                        if CALL_GEN.load(std::sync::atomic::Ordering::Acquire) != gen {
                            // A call interrupted this tune: do not re-assert ON_AIR.
                            let _ = std::fs::write(FM_ROUTE, "0\n");
                            set(&|g| g.playing = false);
                            continue;
                        }
                        set(&|g| match &r {
                            Ok(t) => {
                                g.playing = true;
                                ON_AIR.store(true, std::sync::atomic::Ordering::Relaxed);
                                g.snr = snr_of(t);
                                g.err = None;
                            }
                            Err(e) => {
                                g.snr = None;
                                g.err = Some(e.clone());
                            }
                        });
                    }
                    WcnCmd::Mute(on) => {
                        let _ = wcnctl(&["fm", if on { "mute" } else { "unmute" }]);
                    }
                    WcnCmd::Stop => {
                        let _ = std::fs::write(FM_ROUTE, "0\n");
                        let _ = wcnctl(&["fm", "stop"]);
                        set(&|g| g.playing = false);
                        ON_AIR.store(false, std::sync::atomic::Ordering::Relaxed);
                        return;
                    }
                }
                set(&|g| g.busy = false);
            }
        });
        Wcn { tx, st, worker: Some(worker) }
    }
}

impl Drop for Wcn {
    fn drop(&mut self) {
        ON_AIR.store(false, std::sync::atomic::Ordering::Release);
        let _ = std::fs::write(FM_ROUTE, "0\n");
        kill_active_wcnctl();
        let _ = self.tx.send(WcnCmd::Stop);
        // Never block the UI thread in join(): the worker runs `fm stop` and
        // exits asynchronously without tripping HANG_MS / QUIT_MS.
        drop(self.worker.take());
    }
}

impl FmBackend for Wcn {
    fn ready(&self) -> Result<(), String> {
        match self.st.lock() {
            Ok(g) if g.err.is_some() => Err(g.err.clone().unwrap_or_default()),
            Ok(g) if g.busy && !g.playing => Err("starting the radio chip...".into()),
            _ => Ok(()),
        }
    }
    fn tune(&mut self, f100k: u32) -> Result<(), String> {
        self.tx.send(WcnCmd::Tune(f100k)).map_err(|_| "radio stopped".to_string())?;
        if let Ok(mut g) = self.st.lock() {
            g.busy = true;
        }
        Ok(())
    }
    fn seek(&mut self, _: u32, _: bool) -> Result<u32, String> {
        // the chip's seek event is not proven (docs/connectivity.md section 9): step instead
        Err("seek: not in this build".into())
    }
    fn mute(&mut self, on: bool) {
        let _ = self.tx.send(WcnCmd::Mute(on));
    }
    fn signal(&self) -> Option<u8> {
        // SNR in dB from the tune answer; the bar steps are a guess
        let snr = self.st.lock().ok()?.snr?;
        Some(match snr {
            0..=4 => 0,
            5..=9 => 1,
            10..=14 => 2,
            15..=19 => 3,
            _ => 4,
        })
    }
    fn headset(&self) -> Option<bool> {
        crate::headset::plugged()
    }
}

pub struct Radio {
    be: Box<dyn FmBackend>,
    f: u32,
    presets: [u32; 9],
    muted: bool,
    msg: Option<String>,
    loaded: bool,
}

fn load(cx: &Cx) -> (u32, [u32; 9]) {
    let s = crate::cardq::read_to_string(cx.path("radio.txt")).unwrap_or_default();
    let mut n = s.split_whitespace().filter_map(|x| x.parse::<u32>().ok());
    let f = n.next().filter(|f| (MIN..=MAX).contains(f)).unwrap_or(987);
    let mut p = [0u32; 9];
    for (i, v) in n.take(9).enumerate() {
        p[i] = v;
    }
    (f, p)
}

impl Radio {
    pub fn new() -> Self {
        let be: Box<dyn FmBackend> = if Wcn::available() { Box::new(Wcn::new()) } else { Box::new(NoDriver) };
        Radio { be, f: 987, presets: [0; 9], muted: false, msg: None, loaded: false }
    }
    fn save(&self, cx: &Cx) {
        let p: Vec<String> = self.presets.iter().map(|v| v.to_string()).collect();
        let _ = crate::cardq::put(cx.path("radio.txt"), format!("{} {}\n", self.f, p.join(" ")), crate::cardq::When::Lazy);
    }
    fn tune(&mut self, f: u32) {
        self.f = f.clamp(MIN, MAX);
        self.msg = self.be.tune(self.f).err();
    }
}

fn fstr(f: u32) -> String {
    format!("{}.{}", f / 10, f % 10)
}

impl Screen for Radio {
    fn title(&self) -> String {
        "FM radio".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Save".into(), if self.muted { "Unmute".into() } else { "Mute".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if !self.loaded {
            self.loaded = true;
            let (f, p) = load(cx);
            self.f = f;
            self.presets = p;
            // start playing the last station (a no-op without a driver)
            self.msg = self.be.tune(self.f).err().or_else(|| self.be.ready().err());
        }
    }
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        // the worker reports in the background: show its errors as they come
        if !matches!(self.msg.as_deref(), Some(m) if m.starts_with("seek")) {
            self.msg = self.be.ready().err();
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            match k {
                Key::Left => self.tune(if self.f <= MIN { MAX } else { self.f - 1 }),
                Key::Right => self.tune(if self.f >= MAX { MIN } else { self.f + 1 }),
                Key::Up | Key::Down => {
                    let up = k == Key::Up;
                    match self.be.seek(self.f, up) {
                        Ok(f) => self.f = f,
                        Err(m) => {
                            // no tuner: step a whole MHz so the dial can still be tried
                            self.tune(if up { (self.f + 10).min(MAX) } else { self.f.saturating_sub(10).max(MIN) });
                            self.msg = Some(m);
                        }
                    }
                }
                _ => {}
            }
            self.save(cx);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                self.muted = !self.muted;
                self.be.mute(self.muted);
            }
            Ev::Press(Key::SoftL) => {
                // first free slot, or the one the frequency is already in
                let slot = self.presets.iter().position(|&p| p == self.f).or_else(|| self.presets.iter().position(|&p| p == 0));
                match slot {
                    Some(i) => {
                        self.presets[i] = self.f;
                        cx.say(format!("Saved as {}", i + 1));
                    }
                    None => cx.say("Presets full: hold 1-9 to replace"),
                }
                self.save(cx);
            }
            Ev::Press(Key::Digit(d @ 1..=9)) => {
                let p = self.presets[d as usize - 1];
                if p != 0 {
                    self.tune(p);
                    self.save(cx);
                } else {
                    cx.say(format!("Preset {d} is empty: hold {d} to save"));
                }
            }
            Ev::Long(Key::Digit(d @ 1..=9)) => {
                self.presets[d as usize - 1] = self.f;
                cx.say(format!("{} saved as {d}", fstr(self.f)));
                self.save(cx);
            }
            Ev::Long(Key::Digit(0)) => {
                // clear the preset that matches
                for p in self.presets.iter_mut().filter(|p| **p == self.f) {
                    *p = 0;
                }
                self.save(cx);
            }
            Ev::Press(Key::SoftR) => {
                // Back explicitly stops FM playback so apphost exits cleanly
                // instead of keeping the process alive in background.
                ON_AIR.store(false, std::sync::atomic::Ordering::Release);
                return Nav::Pop;
            }
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "fm radio");
        // the big frequency
        let cell = 7;
        let ip = (self.f / 10).to_string();
        let dw = 3 * cell + 3;
        let total = ip.len() as i32 * dw + 10 + dw;
        let mut x = (W - total) / 2;
        let col = if self.muted { t.dim } else { t.accent };
        let col2 = mix(col, t.ground, 150);
        x += g.block_digits(x, 22, &ip, cell, col, col2, t.faint, true);
        g.fill(x + 1, 22 + 4 * cell, cell - 1, cell - 1, col);
        x += 10;
        g.block_digits(x, 22, &(self.f % 10).to_string(), cell, col, col2, t.faint, true);
        g.text_center(W / 2, 62, "MHz", t.dim);
        // the dial scale 87.5 .. 108.0
        let (x0, w) = (12, W - 24);
        let pos = |f: u32| x0 + ((f - MIN) as i32 * w) / (MAX - MIN) as i32;
        g.hline(x0, 92, w, t.line);
        for f in MIN..=MAX {
            let big = f % 10 == 0;
            if big || f % 5 == 0 {
                g.vline(pos(f), 92, if big { 7 } else { 4 }, t.dim);
            }
            if f % 50 == 0 && f >= 900 {
                let s = (f / 10).to_string();
                g.text(pos(f) - 3 * s.len() as i32, 102, &s, t.dim);
            }
        }
        for &p in self.presets.iter().filter(|&&p| p != 0) {
            g.fill(pos(p) - 1, 86, 3, 4, t.accent_soft);
        }
        let px = pos(self.f);
        g.fill(px - 1, 82, 3, 24, t.accent);
        // signal and headset
        let sig = self.be.signal().unwrap_or(0);
        g.text(14, 122, "signal", t.dim);
        ui::sigbars(g, 62, 120, sig, t.accent, t.faint);
        let hs = match self.be.headset() {
            Some(true) => ("headset in", t.ok),
            Some(false) => ("no headset", t.warn),
            None => ("headset: ?", t.dim),
        };
        g.text_right(W - 14, 122, hs.0, hs.1);
        // presets
        ui::divider(g, t, 6, W - 12, 142, "presets");
        for i in 0..9usize {
            let (cx0, cy) = (14 + (i as i32 % 3) * 76, 152 + (i as i32 / 3) * 14);
            let p = self.presets[i];
            let on = p == self.f && p != 0;
            g.text(cx0, cy, &format!("{}", i + 1), if on { t.accent } else { t.dim });
            g.text(cx0 + 12, cy, &if p == 0 { "--.-".to_string() } else { fstr(p) }, if on { t.accent } else if p == 0 { t.faint } else { t.ink });
        }
        ui::divider(g, t, 6, W - 12, 198, "");
        match self.be.headset() {
            Some(false) => g.text_center(W / 2, 206, "plug in the headset: it is the antenna", t.warn),
            Some(true) => g.text_center(W / 2, 206, "playing on the headset", t.dim),
            None => g.text_center(W / 2, 206, "headset cable is the antenna", t.dim),
        }
        g.text_center(W / 2, 218, "</> tune  up/dn seek  1-9 preset", t.dim);
        g.text_center(W / 2, 230, "hold 1-9 save here  Save: next slot", t.dim);
        if let Some(m) = &self.msg {
            g.fill(8, 244, W - 16, 28, t.sel);
            g.rbox(8, 244, W - 16, 28, t.warn);
            g.text_center(W / 2, 249, m, t.warn);
            g.text_center(W / 2, 260, "(the dial and presets still work)", t.dim);
        }
    }
}
