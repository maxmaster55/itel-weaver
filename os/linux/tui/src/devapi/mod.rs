//! The phone's services and hardware for wasm apps: lights, vibration,
//! sound (files, tones, app PCM) with live analysis (level, 16 bands, beat),
//! the microphone, calls, SMS, signal and data, contacts and the call log,
//! FM radio, alarm and timer, notifications and HTTP.
//!
//! Imports live in the wasm module "loom" (the name the SDK links against)
//! and are prefixed `dev_`, except the HTTP calls, which keep weaver-sdk's
//! `http_*` names. Everything goes through `Dev`, one per running app:
//!
//! - permission checks (manifest `"perms"`, and the owner's yes for the
//!   sensitive ones, asked by a prompt the app screen draws);
//! - things the host function can do at once (sysfs lights, the music
//!   engine, the mic thread, HTTP worker) happen there;
//! - things that need wtui's context (modem requests, the speaker thread,
//!   the call screen, the alarm) are queued and done by `frame`/`tick`,
//!   which the app screen (apps/wapps.rs) calls every frame and tick;
//! - dropping the app (closed, crashed, replaced) turns everything off and
//!   puts the lights back (`Drop`).
//!
//! Return codes shared by every call: >= 0 success (or a value), and
//! `ERR` -1, `DENIED` -2, `ASKING` -3 (the owner is being asked: try again
//! later), `LIMIT` -4 (rate limit), `BUSY` -5, `NONE` -6 (no such hardware).

pub mod callctl;
pub mod dsp;
pub mod headset;
pub mod mic;
pub mod perms;
pub mod text;
pub mod wifi;

use crate::app::{Cx, Nav};
use crate::modem::{Call, Req, Sms, Status};
use crate::wasm::{read_str, write_bytes, HostState};
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use wasmi::{Caller, Linker};

pub const ERR: i32 = -1;
pub const DENIED: i32 = -2;
pub const ASKING: i32 = -3;
pub const LIMIT: i32 = -4;
pub const BUSY: i32 = -5;
pub const NONE: i32 = -6;

const TORCH: &str = "/sys/class/leds/white:flash";
const KEYLIGHT: &str = "/sys/class/leds/white:kbd_backlight";
const VIBRATOR: &str = "/sys/class/leds/vibrator";
const BACKLIGHT: &str = "/sys/class/backlight/ums9117-bl";
/// HTTP limits.
const HTTP_MAX_BODY: usize = 64 << 10;
const HTTP_MAX_RESP: usize = 256 << 10;
/// App sound queue: at most 5 s ahead.
const VOICE_MAX: usize = 22050 * 5;

fn sysw(dir: &str, file: &str, v: &str) {
    let _ = std::fs::write(format!("{dir}/{file}"), v);
}
fn sysr(dir: &str, file: &str) -> Option<String> {
    std::fs::read_to_string(format!("{dir}/{file}")).ok().map(|s| s.trim().to_string())
}
fn max_of(dir: &str) -> u32 {
    sysr(dir, "max_brightness").and_then(|s| s.parse().ok()).unwrap_or(1).max(1)
}

/// Rate limits that outlive one app run (keyed "app/what").
static RECENT: Mutex<Option<HashMap<String, Vec<Instant>>>> = Mutex::new(None);

/// Allow at most `n` in `window` and none closer than `gap` apart.
fn rate_ok(key: &str, n: usize, window: Duration, gap: Duration) -> bool {
    let mut g = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    let v = g.get_or_insert_with(HashMap::new).entry(key.to_string()).or_default();
    v.retain(|t| t.elapsed() < window);
    if v.len() >= n || v.last().is_some_and(|t| t.elapsed() < gap) {
        return false;
    }
    v.push(Instant::now());
    true
}

/// The app's own sound: tones and PCM it pushes, played by wtui's sound
/// thread as a stream (audio.rs), so it mixes with key tones.
#[derive(Default)]
struct Voice {
    q: Mutex<VecDeque<i16>>,
    stop: AtomicBool,
}

struct VoiceSrc {
    v: Arc<Voice>,
    idle: usize,
}

impl crate::pcm::PcmSource for VoiceSrc {
    fn read(&mut self, out: &mut [i16]) -> usize {
        if self.v.stop.load(Ordering::Relaxed) {
            return 0;
        }
        let mut q = self.v.q.lock().unwrap_or_else(|e| e.into_inner());
        let n = q.len().min(out.len());
        for (o, s) in out.iter_mut().zip(q.drain(..n)) {
            *o = s;
        }
        if n == out.len() {
            self.idle = 0;
            return n;
        }
        // nothing more yet: a little silence, then end (the device closes)
        if n == 0 && self.idle > 22050 * 3 / 10 {
            return 0;
        }
        self.idle += out.len() - n;
        out[n..].fill(0);
        out.len()
    }
}

enum Act {
    Dial(String),
    Answer,
    Hangup,
    SmsSend(String, String),
    SmsList,
    Alarm(Option<(u8, u8)>),
    Timer(u64),
    Notify(String, String),
    Data(bool),
}

struct Http {
    rx: std::sync::mpsc::Receiver<Result<(u16, Vec<u8>), String>>,
    done: Option<Result<(u16, Vec<u8>), String>>,
}

#[derive(Default)]
pub struct Dev {
    pub app_id: String,
    /// wtui's data folder (<data>)
    data: PathBuf,
    declared: Vec<String>,
    /// a permission the owner is being asked about (the screen draws it)
    pub ask: Option<String>,
    host: bool,
    // lights and vibration
    torch_on: bool,
    keylight_saved: Option<String>,
    backlight_saved: Option<String>,
    /// vibration steps (on, ms) and when the current run started
    vib: Vec<(bool, u32)>,
    vib_start: Option<Instant>,
    vib_was: bool,
    pub keep_awake: bool,
    // sound
    media_started: bool,
    voice: Option<Arc<Voice>>,
    voice_st: Option<Arc<crate::pcm::StreamState>>,
    analysers: [dsp::Analyzer; 2],
    analysing: bool,
    songs: Option<Vec<PathBuf>>,
    mic: Option<mic::Mic>,
    fm: Option<crate::apps::radio::Wcn>,
    fm_freq: u32,
    // modem
    st: Status,
    calls: Vec<Call>,
    sms: Vec<Sms>,
    /// 0 none, 1 sending, 2 sent, -1 failed
    sms_state: i32,
    acts: Vec<Act>,
    // contacts and the call log, read when asked
    contacts: Vec<(String, String)>,
    calllog: Vec<(char, String, i64, u64)>,
    http: Option<Http>,
}

impl Dev {
    /// Called once the manifest is known.
    pub fn setup(&mut self, app_id: &str, wapps_dir: &str, manifest: &str) {
        self.app_id = app_id.to_string();
        self.data = Path::new(wapps_dir).parent().map_or_else(|| PathBuf::from("/tmp"), Path::to_path_buf);
        self.declared = perms::declared(manifest);
    }

    fn sandbox(&self, p: &str) -> Option<PathBuf> {
        if p.is_empty() || p.split('/').any(|c| c == "..") {
            return None;
        }
        Some(self.data.join("wapps").join(&self.app_id).join(p.trim_start_matches('/')))
    }

    /// Ok when `perm` may be used now; else the code to return.
    fn gate(&mut self, perm: &str) -> Result<(), i32> {
        if !self.declared.iter().any(|d| d == perm) {
            return Err(DENIED);
        }
        if !perms::SENSITIVE.contains(&perm) {
            return Ok(());
        }
        match perms::answer(&self.data, &self.app_id, perm) {
            Some(true) => Ok(()),
            Some(false) => Err(DENIED),
            None => {
                if self.ask.is_none() {
                    self.ask = Some(perm.to_string());
                }
                Err(ASKING)
            }
        }
    }

    /// 1 granted, 0 not asked yet, -2 denied or not declared.
    fn perm_state(&self, perm: &str) -> i32 {
        if !self.declared.iter().any(|d| d == perm) {
            return DENIED;
        }
        if !perms::SENSITIVE.contains(&perm) {
            return 1;
        }
        match perms::answer(&self.data, &self.app_id, perm) {
            Some(true) => 1,
            Some(false) => DENIED,
            None => 0,
        }
    }

    /// The owner answered the prompt.
    pub fn answer(&mut self, yes: bool) {
        if let Some(p) = self.ask.take() {
            perms::set(&self.data, &self.app_id, &p, Some(yes));
        }
    }

    // ------------------------------------------------------------ lights

    fn torch(&mut self, level: i32) -> i32 {
        if !Path::new(TORCH).exists() {
            return NONE;
        }
        let on = level > 0;
        if on != self.torch_on && !self.host {
            sysw(TORCH, "brightness", &if on { max_of(TORCH).to_string() } else { "0".into() });
        }
        self.torch_on = on;
        if on { 1000 } else { 0 }
    }

    fn keylight(&mut self, level: i32) -> i32 {
        if !Path::new(KEYLIGHT).exists() {
            return NONE;
        }
        if level < 0 {
            if let Some(v) = self.keylight_saved.take() {
                sysw(KEYLIGHT, "brightness", &v);
            }
            return 0;
        }
        if self.keylight_saved.is_none() {
            self.keylight_saved = sysr(KEYLIGHT, "brightness");
        }
        let m = max_of(KEYLIGHT) as i32;
        let v = (level.min(1000) * m + 500) / 1000;
        if !self.host {
            sysw(KEYLIGHT, "brightness", &v.to_string());
        }
        v * 1000 / m
    }

    fn backlight(&mut self, level: i32) -> i32 {
        if !Path::new(BACKLIGHT).exists() {
            return NONE;
        }
        if level < 0 {
            if let Some(v) = self.backlight_saved.take() {
                sysw(BACKLIGHT, "brightness", &v);
            }
            return 0;
        }
        if self.backlight_saved.is_none() {
            self.backlight_saved = sysr(BACKLIGHT, "brightness");
        }
        let m = max_of(BACKLIGHT) as i32;
        // never fully dark: the owner must still see the app to close it
        let v = ((level.min(1000) * m + 500) / 1000).max(m / 25).max(1);
        if !self.host {
            sysw(BACKLIGHT, "brightness", &v.to_string());
        }
        v * 1000 / m
    }

    fn vibrate(&mut self, steps: Vec<(bool, u32)>) {
        self.vib = steps;
        self.vib_start = Some(Instant::now());
    }

    /// Is the vibration pattern on now (None: finished)?
    fn vib_now(&self) -> Option<(bool, u32)> {
        let start = self.vib_start?;
        let mut t = start.elapsed().as_millis() as u32;
        for &(on, ms) in &self.vib {
            if t < ms {
                return Some((on, ms - t));
            }
            t -= ms;
        }
        None
    }

    // ------------------------------------------------------------ sound

    fn resolve_audio(&self, p: &str) -> Option<PathBuf> {
        if p.split('/').any(|c| c == "..") {
            return None;
        }
        let path = if p.starts_with("/sdcard/") { PathBuf::from(p) } else { self.sandbox(p)? };
        (path.is_file() && crate::media::is_audio(&path)).then_some(path)
    }

    fn songs(&mut self) -> &Vec<PathBuf> {
        self.songs.get_or_insert_with(|| {
            let mut out = Vec::new();
            fn walk(d: &Path, depth: u32, out: &mut Vec<PathBuf>) {
                let Ok(rd) = std::fs::read_dir(d) else { return };
                for e in rd.flatten() {
                    let p = e.path();
                    let hidden = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
                    if hidden || out.len() >= 300 {
                        continue;
                    }
                    if p.is_dir() && depth < 4 {
                        walk(&p, depth + 1, out);
                    } else if crate::media::is_audio(&p) {
                        out.push(p);
                    }
                }
            }
            walk(Path::new("/sdcard"), 0, &mut out);
            out.sort();
            out
        })
    }

    fn voice(&mut self) -> Arc<Voice> {
        self.voice.get_or_insert_with(|| Arc::new(Voice::default())).clone()
    }

    fn push_voice(&mut self, s: impl Iterator<Item = i16>) -> i32 {
        let v = self.voice();
        let mut q = v.q.lock().unwrap_or_else(|e| e.into_inner());
        let room = VOICE_MAX.saturating_sub(q.len());
        let before = q.len();
        q.extend(s.take(room));
        (q.len() - before) as i32
    }

    fn analyse(&mut self, src: i32) -> Result<dsp::Snap, i32> {
        let which = match src {
            0 => {
                self.gate("audio")?;
                0
            }
            1 => {
                self.gate("mic")?;
                if self.mic.is_none() {
                    return Err(ERR);
                }
                1
            }
            _ => return Err(ERR),
        };
        if !self.analysing {
            self.analysing = true;
            dsp::ON.store(true, Ordering::Relaxed);
        }
        Ok(self.analysers[which].poll(which))
    }

    // ------------------------------------------------------------ modem

    fn call_state(&self) -> i32 {
        // 0 idle 1 dialling 2 ringing out 3 active 4 incoming 5 held
        match self.calls.first().map(|c| c.stat) {
            None => 0,
            Some(0) => 3,
            Some(1) => 5,
            Some(2) => 1,
            Some(3) => 2,
            Some(_) => 4,
        }
    }

    fn load_contacts(&mut self) {
        let mut out: Vec<(String, String)> = Vec::new();
        for f in ["contacts.vcf", "sim.vcf"] {
            let s = std::fs::read_to_string(self.data.join(f)).unwrap_or_default();
            let mut name = String::new();
            for l in s.lines() {
                let l = l.trim_end();
                if l.starts_with("BEGIN:VCARD") {
                    name.clear();
                } else if let Some(n) = l.strip_prefix("FN:") {
                    name = n.to_string();
                } else if l.starts_with("TEL") {
                    if let Some((_, num)) = l.split_once(':') {
                        if !out.iter().any(|(_, n)| crate::apps::contacts::same(n, num)) {
                            out.push((name.clone(), num.to_string()));
                        }
                    }
                }
            }
        }
        out.sort_by_key(|c| c.0.to_lowercase());
        self.contacts = out;
    }

    fn load_calllog(&mut self) {
        let s = std::fs::read_to_string(self.data.join("calls.txt")).unwrap_or_default();
        let mut v: Vec<(char, String, i64, u64)> = s
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                Some((f.first()?.chars().next()?, f.get(1)?.to_string(), f.get(2)?.parse().ok()?, f.get(3)?.parse().ok()?))
            })
            .collect();
        v.reverse();
        v.truncate(200);
        self.calllog = v;
    }

    // ------------------------------------------------------------ wtui side

    /// Every frame, from the app screen's draw (before the app renders):
    /// take the modem snapshot, run vibration, start the app's sound, send
    /// modem requests.
    pub fn frame(&mut self, cx: &Cx) {
        self.host = cx.host;
        self.st = cx.st.clone();
        self.calls = cx.calls.clone();
        // vibration: re-armed in 250 ms pieces, so it stops soon after the app
        let now = self.vib_now();
        match now {
            Some((true, left)) => {
                if !cx.host {
                    cx.snd.buzz(crate::app::VIB_HZ, left.min(250));
                    if !self.vib_was {
                        sysw(VIBRATOR, "brightness", "1");
                    }
                }
                self.vib_was = true;
            }
            _ => {
                if self.vib_was {
                    self.vib_was = false;
                    if !cx.host {
                        cx.snd.buzz(crate::app::VIB_HZ, 0);
                        sysw(VIBRATOR, "brightness", "0");
                    }
                }
                if now.is_none() {
                    self.vib_start = None;
                }
            }
        }
        // the app's sound: a stream on the sound thread while it has samples
        if let Some(v) = &self.voice {
            let queued = !v.q.lock().map(|q| q.is_empty()).unwrap_or(true);
            let running = self.voice_st.as_ref().is_some_and(|s| !s.done.load(Ordering::Relaxed));
            if queued && !running {
                let st = crate::pcm::StreamState::new();
                st.vol.store(8, Ordering::Relaxed);
                v.stop.store(false, Ordering::Relaxed);
                if cx.snd.stream(Box::new(VoiceSrc { v: v.clone(), idle: 0 }), st.clone()) {
                    self.voice_st = Some(st);
                } else {
                    v.q.lock().map(|mut q| q.clear()).ok();
                }
            }
        }
        // modem requests that need only the modem handle
        let acts = std::mem::take(&mut self.acts);
        for a in acts {
            match a {
                Act::Answer => cx.modem.send(Req::Answer),
                Act::Hangup => cx.modem.send(Req::Hangup),
                Act::SmsSend(n, t) => cx.modem.send(Req::SmsSend(n, t)),
                Act::SmsList => cx.modem.send(Req::SmsList),
                other => self.acts.push(other),
            }
        }
    }

    /// About four times a second, from the app screen's tick: the things
    /// that change wtui (the call screen, the alarm, notifications).
    pub fn tick(&mut self, cx: &mut Cx) -> Nav {
        self.frame(cx);
        if self.keep_awake && !cx.asleep {
            cx.last_key = Instant::now();
        }
        let mut nav = Nav::Stay;
        for a in std::mem::take(&mut self.acts) {
            match a {
                Act::Dial(n) => {
                    if cx.calls.is_empty() {
                        nav = Nav::Push(Box::new(crate::apps::call::CallScreen::new(Some(n))));
                    }
                }
                Act::Alarm(a) => {
                    match a {
                        Some(hm) => {
                            cx.clock.alarm = hm;
                            cx.clock.alarm_on = true;
                        }
                        None => cx.clock.alarm_on = false,
                    }
                    let c = &cx.clock;
                    let _ = crate::cardq::put(cx.path("alarm.txt"), format!("{} {} {}\n", c.alarm_on as u8, c.alarm.0, c.alarm.1), crate::cardq::When::Now);
                }
                Act::Timer(s) => {
                    if s == 0 {
                        cx.clock.timer_end = None;
                    } else {
                        cx.clock.timer_set = s;
                        cx.clock.timer_left = s;
                        cx.clock.timer_end = Some(Instant::now() + Duration::from_secs(s));
                    }
                }
                Act::Notify(t, b) => {
                    let t = format!("{}: {t}", self.app_id);
                    cx.notifs.post(crate::notif::NKind::Info, t, b, "");
                }
                Act::Data(on) => {
                    if !cx.host {
                        crate::apps::spawn(&format!("{} data {}", crate::apps::PHONED, if on { "on" } else { "off" }));
                    }
                }
                other => self.acts.push(other),
            }
        }
        nav
    }

    /// Modem answers for the app (the app screen forwards its events).
    pub fn event(&mut self, e: &crate::modem::Event) {
        match e {
            crate::modem::Event::Sms(l) => {
                let mut v = l.clone();
                v.reverse();
                v.truncate(100);
                self.sms = v;
            }
            crate::modem::Event::SmsSent(ok, _) => {
                if self.sms_state == 1 {
                    self.sms_state = if *ok { 2 } else { -1 };
                }
            }
            _ => {}
        }
    }

    /// Turn off what the app turned on and put the lights back. Runs when
    /// the app closes or stops with an error; safe to call twice.
    pub fn shutdown(&mut self) {
        if self.torch_on {
            self.torch_on = false;
            if !self.host {
                sysw(TORCH, "brightness", "0");
            }
        }
        self.keylight(-1);
        self.backlight(-1);
        self.vib.clear();
        if self.vib_was && !self.host {
            sysw(VIBRATOR, "brightness", "0");
        }
        self.vib_was = false;
        if let Some(v) = self.voice.take() {
            v.stop.store(true, Ordering::Relaxed);
        }
        if let Some(st) = self.voice_st.take() {
            st.stop.store(true, Ordering::Relaxed);
        }
        if std::mem::take(&mut self.media_started) {
            crate::media::stop();
        }
        self.mic = None;
        self.fm = None;
        if std::mem::take(&mut self.analysing) {
            dsp::ON.store(false, Ordering::Relaxed);
            dsp::clear(0);
        }
        self.http = None;
        self.keep_awake = false;
        self.acts.clear();
    }

    /// The allow/deny question over the app (drawn by the app screen).
    pub fn draw_prompt(&self, g: &mut crate::gfx::Canvas, t: &crate::theme::Theme, name: &str) {
        let Some(p) = &self.ask else { return };
        let (x, w) = (crate::ui::GUTTER, crate::gfx::W - 2 * crate::ui::GUTTER);
        let y = 60;
        g.fill(x - 2, y - 2, w + 4, 124, t.ground);
        crate::ui::panel(g, t, x, y, w, 120, "permission");
        g.text_fit(crate::ui::CX0, y + 16, name, 34, t.ink);
        g.text(crate::ui::CX0, y + 32, "wants to", t.dim);
        let lines = crate::ui::wrap_px(&crate::gfx::assets::R11, perms::what(p), w - 24);
        for (i, l) in lines.iter().take(3).enumerate() {
            g.text(crate::ui::CX0, y + 46 + 12 * i as i32, l, t.warn);
        }
        g.text(crate::ui::CX0, y + 96, "Allow: OK    Deny: right key", t.dim);
    }
}

impl Drop for Dev {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// `platform_i32` capability numbers past weaver-sdk's (1..=14), as
/// 0 unsupported / 2 ready.
pub fn platform(cap: i32) -> i32 {
    let has = |p: &str| Path::new(p).exists();
    let ok = match cap {
        5 => has(crate::media::DEVICE),
        20 => has(TORCH),
        21 => has(KEYLIGHT),
        22 => has(BACKLIGHT),
        23 => has(VIBRATOR) || has(crate::media::DEVICE),
        24 => false, // notification LED: this phone has none
        25 => mic::Mic::available(),
        26 | 27 => true, // calls, SMS (through mocord; may be "searching")
        28 => has(crate::apps::PHONED),
        29 => crate::apps::radio::Wcn::available(),
        30 | 31 | 33 | 34 | 35 => true, // contacts, HTTP, audio analysis, alarm, notifications
        32 => false,                      // motion/light/proximity sensors: none
        36 => has(crate::headset::JACK),  // headset jack
        37 => false,                      // camera: not in this build (docs/device.md)
        38 => has(crate::wifi::WCND),      // Wi-Fi (wcnd, docs/connectivity.md)
        39 => false,                      // Bluetooth: no stack yet
        _ => return 0,
    };
    if ok { 2 } else { 0 }
}

// ---------------------------------------------------------------- imports

fn read_raw(c: &mut Caller<HostState>, ptr: i32, len: usize) -> Option<Vec<u8>> {
    if ptr < 0 {
        return None;
    }
    let mem = c.get_export("memory").and_then(wasmi::Extern::into_memory)?;
    let mut buf = vec![0u8; len];
    mem.read(&*c, ptr as usize, &mut buf).ok()?;
    Some(buf)
}

fn write_words(c: &mut Caller<HostState>, out: i32, cap: i32, w: &[i32]) -> i32 {
    let n = w.len().min(cap.max(0) as usize);
    let b: Vec<u8> = w[..n].iter().flat_map(|v| v.to_le_bytes()).collect();
    write_bytes(c, out, b.len() as i32, &b) / 4
}

fn write_str(c: &mut Caller<HostState>, out: i32, cap: i32, s: &str) -> i32 {
    // never cut a character in half
    let mut n = s.len().min(cap.max(0) as usize);
    while !s.is_char_boundary(n) {
        n -= 1;
    }
    write_bytes(c, out, cap, &s.as_bytes()[..n])
}

fn code(r: Result<i32, i32>) -> i32 {
    r.unwrap_or_else(|e| e)
}

pub fn link(l: &mut Linker<HostState>) -> Result<(), String> {
    macro_rules! def {
        ($n:literal, $f:expr) => {
            l.func_wrap("loom", $n, $f).map_err(|e| format!("link {}: {e}", $n))?;
        };
    }
    // -------- permissions, platform
    def!("dev_perm", |mut c: Caller<HostState>, p: i32, n: i32| -> i32 {
        let Some(s) = read_str(&mut c, p, n) else { return ERR };
        c.data().dev.perm_state(&s)
    });
    def!("dev_perm_request", |mut c: Caller<HostState>, p: i32, n: i32| -> i32 {
        let Some(s) = read_str(&mut c, p, n) else { return ERR };
        code(c.data_mut().dev.gate(&s).map(|_| 1))
    });
    def!("dev_has", |_c: Caller<HostState>, cap: i32| -> i32 { i32::from(platform(cap) == 2) });
    def!("dev_keep_awake", |mut c: Caller<HostState>, on: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("awake").map(|_| {
            d.keep_awake = on != 0;
            0
        }))
    });
    // -------- lights, vibration
    def!("dev_torch", |mut c: Caller<HostState>, level: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("torch").map(|_| d.torch(level)))
    });
    def!("dev_keylight", |mut c: Caller<HostState>, level: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("lights").map(|_| d.keylight(level)))
    });
    def!("dev_backlight", |mut c: Caller<HostState>, level: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("lights").map(|_| d.backlight(level)))
    });
    def!("dev_vibrate", |mut c: Caller<HostState>, ms: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("vibrate").map(|_| {
            d.vibrate(if ms > 0 { vec![(true, ms.min(5000) as u32)] } else { Vec::new() });
            0
        }))
    });
    def!("dev_vibrate_pattern", |mut c: Caller<HostState>, p: i32, n: i32| -> i32 {
        if let Err(e) = c.data_mut().dev.gate("vibrate") {
            return e;
        }
        if !(0..=32).contains(&n) {
            return ERR;
        }
        let Some(b) = read_raw(&mut c, p, n as usize * 4) else { return ERR };
        let mut total = 0u32;
        let steps: Vec<(bool, u32)> = b
            .chunks_exact(4)
            .enumerate()
            .map(|(i, w)| {
                let ms = (i32::from_le_bytes([w[0], w[1], w[2], w[3]]).clamp(0, 5000)) as u32;
                (i % 2 == 0, ms)
            })
            .take_while(|(_, ms)| {
                total += ms;
                total <= 30_000
            })
            .collect();
        c.data_mut().dev.vibrate(steps);
        0
    });
    // -------- sound
    def!("dev_audio_play", |mut c: Caller<HostState>, p: i32, n: i32| -> i32 {
        let Some(s) = read_str(&mut c, p, n) else { return ERR };
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("audio") {
            return e;
        }
        let Some(path) = d.resolve_audio(&s) else { return ERR };
        crate::media::play_list(vec![path], 0, d.host);
        d.media_started = true;
        0
    });
    def!("dev_audio_ctl", |mut c: Caller<HostState>, op: i32, arg: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("audio") {
            return e;
        }
        match op {
            1 => crate::media::toggle_pause(),
            2 => {
                crate::media::stop();
                d.media_started = false;
            }
            3 => crate::media::set_volume((arg.clamp(0, 100) as u32 + 5) / 10),
            4 => crate::media::seek_by(arg as i64),
            5 => {
                if let Some(v) = &d.voice {
                    v.q.lock().map(|mut q| q.clear()).ok();
                    v.stop.store(true, Ordering::Relaxed);
                }
            }
            _ => return ERR,
        }
        0
    });
    def!("dev_audio_i32", |mut c: Caller<HostState>, which: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("audio") {
            return e;
        }
        let s = crate::media::status();
        match which {
            1 => i32::from(s.playing),
            2 => (crate::media::status().pos_s * 1000) as i32,
            3 => (s.total_s * 1000) as i32,
            4 => (s.volume * 10) as i32,
            5 => d.voice.as_ref().map_or(0, |v| v.q.lock().map(|q| q.len() as i32 * 1000 / 22050).unwrap_or(0)),
            6 => i32::from(s.active),
            7 => d.analysers[0].cost_us.max(d.analysers[1].cost_us) as i32,
            8 => d.songs().len() as i32,
            _ => ERR,
        }
    });
    def!("dev_audio_str", |mut c: Caller<HostState>, which: i32, out: i32, cap: i32| -> i32 {
        if let Err(e) = c.data_mut().dev.gate("audio") {
            return e;
        }
        let s = crate::media::status();
        let v = match which {
            1 => s.title,
            2 => s.artist,
            3 => s.error.unwrap_or_default(),
            _ => return ERR,
        };
        write_str(&mut c, out, cap, &v)
    });
    def!("dev_audio_song", |mut c: Caller<HostState>, i: i32, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("audio") {
            return e;
        }
        let Some(p) = d.songs().get(i.max(0) as usize).map(|p| p.to_string_lossy().into_owned()).filter(|_| i >= 0) else { return 0 };
        write_str(&mut c, out, cap, &p)
    });
    def!("dev_audio_tone", |mut c: Caller<HostState>, hz: i32, ms: i32, vol: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("audio") {
            return e;
        }
        if !(20..=10_000).contains(&hz) || !(1..=5000).contains(&ms) {
            return ERR;
        }
        let n = (ms as usize * 22050 / 1000) as u32;
        let amp = vol.clamp(0, 100) as f32 / 100.0 * 12_000.0;
        let fade = 22050 / 200; // 5 ms, no clicks
        let step = std::f32::consts::TAU * hz as f32 / 22050.0;
        d.push_voice((0..n).map(move |i| {
            let env = (i.min(n - i).min(fade) as f32) / fade as f32;
            ((i as f32 * step).sin() * amp * env) as i16
        }))
    });
    def!("dev_audio_pcm", |mut c: Caller<HostState>, p: i32, n: i32, rate: i32| -> i32 {
        if let Err(e) = c.data_mut().dev.gate("audio") {
            return e;
        }
        if !(0..=VOICE_MAX as i32).contains(&n) || !(4000..=48_000).contains(&rate) {
            return ERR;
        }
        let Some(b) = read_raw(&mut c, p, n as usize * 2) else { return ERR };
        let src: Vec<i16> = b.chunks_exact(2).map(|w| i16::from_le_bytes([w[0], w[1]])).collect();
        // to 22050 Hz (nearest sample); returns input samples taken
        let out_n = (n as u64 * 22050 / rate as u64) as usize;
        let rs = src.clone();
        let took = c.data_mut().dev.push_voice((0..out_n).map(move |i| rs[(i as u64 * rate as u64 / 22050) as usize]));
        (took as u64 * rate as u64 / 22050) as i32
    });
    def!("dev_audio_analyze", |mut c: Caller<HostState>, src: i32, out: i32, cap: i32| -> i32 {
        match c.data_mut().dev.analyse(src) {
            Ok(s) => write_words(&mut c, out, cap, &s.words()),
            Err(e) => e,
        }
    });
    // -------- microphone
    def!("dev_mic_start", |mut c: Caller<HostState>| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("mic") {
            return e;
        }
        if d.mic.is_some() {
            return 0;
        }
        if !mic::Mic::available() {
            return NONE;
        }
        if d.host {
            return NONE;
        }
        match mic::Mic::start() {
            Ok(m) => {
                d.mic = Some(m);
                0
            }
            Err(e) => {
                eprintln!("wapp {}: {e}", d.app_id);
                BUSY
            }
        }
    });
    def!("dev_mic_stop", |mut c: Caller<HostState>| -> i32 {
        c.data_mut().dev.mic = None;
        0
    });
    def!("dev_mic_record", |mut c: Caller<HostState>, p: i32, n: i32| -> i32 {
        let s = read_str(&mut c, p, n).unwrap_or_default();
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("mic") {
            return e;
        }
        let Some(m) = &d.mic else { return ERR };
        if s.is_empty() {
            m.record(None);
            return 0;
        }
        let Some(path) = d.sandbox(&s) else { return ERR };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        m.record(Some(path));
        0
    });
    def!("dev_mic_i32", |mut c: Caller<HostState>, which: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("mic") {
            return e;
        }
        let Some(m) = &d.mic else { return if which == 1 { 0 } else { ERR } };
        match which {
            1 => if m.error().is_some() { ERR } else { 1 },
            2 => m.level() as i32,
            3 => i32::from(m.recording()),
            4 => (m.written() as u64 * 1000 / (mic::RATE as u64 * 2)) as i32,
            _ => ERR,
        }
    });
    // -------- calls
    def!("dev_call_dial", |mut c: Caller<HostState>, p: i32, n: i32| -> i32 {
        let Some(num) = read_str(&mut c, p, n) else { return ERR };
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        let num: String = num.chars().filter(|ch| ch.is_ascii_digit() || matches!(ch, '+' | '*' | '#')).collect();
        if !(2..=20).contains(&num.len()) {
            return ERR;
        }
        if !d.calls.is_empty() {
            return BUSY;
        }
        if !rate_ok(&format!("{}/call", d.app_id), 3, Duration::from_secs(600), Duration::from_secs(20)) {
            return LIMIT;
        }
        d.acts.push(Act::Dial(num));
        0
    });
    def!("dev_call_answer", |mut c: Caller<HostState>| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("calls").map(|_| {
            d.acts.push(Act::Answer);
            0
        }))
    });
    def!("dev_call_hangup", |mut c: Caller<HostState>| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("calls").map(|_| {
            d.acts.push(Act::Hangup);
            0
        }))
    });
    def!("dev_call_i32", |mut c: Caller<HostState>, which: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        match which {
            1 => d.call_state(),
            2 => d.calls.len() as i32,
            _ => ERR,
        }
    });
    def!("dev_call_str", |mut c: Caller<HostState>, which: i32, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        let v = match which {
            1 => d.calls.first().map(|c| c.num.clone()).unwrap_or_default(),
            _ => return ERR,
        };
        write_str(&mut c, out, cap, &v)
    });
    def!("dev_calllog_count", |mut c: Caller<HostState>| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("calls").map(|_| {
            d.load_calllog();
            d.calllog.len() as i32
        }))
    });
    def!("dev_calllog_i32", |mut c: Caller<HostState>, i: i32, which: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        let Some(r) = d.calllog.get(i.max(0) as usize).filter(|_| i >= 0) else { return ERR };
        match which {
            1 => r.0 as i32,
            2 => r.2 as i32,
            3 => r.3 as i32,
            _ => ERR,
        }
    });
    def!("dev_calllog_str", |mut c: Caller<HostState>, i: i32, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        let Some(r) = d.calllog.get(i.max(0) as usize).filter(|_| i >= 0).map(|r| r.1.clone()) else { return ERR };
        write_str(&mut c, out, cap, &r)
    });
    // -------- SMS
    def!("dev_sms_send", |mut c: Caller<HostState>, np: i32, nl: i32, tp: i32, tl: i32| -> i32 {
        let (Some(num), Some(text)) = (read_str(&mut c, np, nl), read_str(&mut c, tp, tl)) else { return ERR };
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("sms") {
            return e;
        }
        let num: String = num.chars().filter(|ch| ch.is_ascii_digit() || *ch == '+').collect();
        if !(3..=20).contains(&num.len()) || text.is_empty() || text.chars().count() > 640 {
            return ERR;
        }
        if d.sms_state == 1 {
            return BUSY;
        }
        if !rate_ok(&format!("{}/sms", d.app_id), 5, Duration::from_secs(3600), Duration::from_secs(10)) {
            return LIMIT;
        }
        d.sms_state = 1;
        d.acts.push(Act::SmsSend(num, text));
        0
    });
    def!("dev_sms_refresh", |mut c: Caller<HostState>| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("sms").map(|_| {
            d.acts.push(Act::SmsList);
            0
        }))
    });
    def!("dev_sms_i32", |mut c: Caller<HostState>, which: i32, i: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("sms") {
            return e;
        }
        match which {
            1 => d.sms_state,
            2 => d.sms.len() as i32,
            3 => d.sms.get(i.max(0) as usize).map_or(ERR, |s| i32::from(s.mine)),
            _ => ERR,
        }
    });
    def!("dev_sms_str", |mut c: Caller<HostState>, i: i32, field: i32, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("sms") {
            return e;
        }
        let Some(s) = d.sms.get(i.max(0) as usize).filter(|_| i >= 0) else { return ERR };
        let v = match field {
            1 => s.num.clone(),
            2 => s.text.clone(),
            3 => s.date.clone(),
            _ => return ERR,
        };
        write_str(&mut c, out, cap, &v)
    });
    // -------- network
    def!("dev_net_i32", |c: Caller<HostState>, which: i32| -> i32 {
        let s = &c.data().dev.st;
        match which {
            1 => if s.registered() { s.csq.filter(|&q| q <= 31).map_or(-1, |q| q as i32 * 100 / 31) } else { -1 },
            2 => s.dbm().unwrap_or(0),
            3 => i32::from(s.registered()),
            4 => i32::from(s.cgatt == Some(true)),
            5 => i32::from(s.sim == Some(true)),
            6 => i32::from(s.up),
            7 => i32::from(s.creg == Some(5)),
            _ => ERR,
        }
    });
    def!("dev_net_str", |mut c: Caller<HostState>, which: i32, out: i32, cap: i32| -> i32 {
        let s = c.data().dev.st.clone();
        let v = match which {
            1 => s.oper,
            2 => s.radio().to_string(),
            3 => s.apn,
            4 => crate::modem::reg_name(s.creg).to_string(),
            _ => return ERR,
        };
        write_str(&mut c, out, cap, &v)
    });
    def!("dev_data_set", |mut c: Caller<HostState>, on: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("net") {
            return e;
        }
        if !rate_ok(&format!("{}/data", d.app_id), 4, Duration::from_secs(600), Duration::from_secs(15)) {
            return LIMIT;
        }
        d.acts.push(Act::Data(on != 0));
        0
    });
    // -------- contacts
    def!("dev_contacts_count", |mut c: Caller<HostState>| -> i32 {
        let d = &mut c.data_mut().dev;
        code(d.gate("contacts").map(|_| {
            d.load_contacts();
            d.contacts.len() as i32
        }))
    });
    def!("dev_contact_str", |mut c: Caller<HostState>, i: i32, field: i32, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("contacts") {
            return e;
        }
        let Some(r) = d.contacts.get(i.max(0) as usize).filter(|_| i >= 0) else { return ERR };
        let v = if field == 1 { r.0.clone() } else { r.1.clone() };
        write_str(&mut c, out, cap, &v)
    });
    def!("dev_contact_add", |mut c: Caller<HostState>, np: i32, nl: i32, tp: i32, tl: i32| -> i32 {
        let (Some(name), Some(num)) = (read_str(&mut c, np, nl), read_str(&mut c, tp, tl)) else { return ERR };
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("contacts") {
            return e;
        }
        let name: String = name.chars().filter(|ch| !ch.is_control()).take(60).collect();
        let num: String = num.chars().filter(|ch| ch.is_ascii_digit() || *ch == '+').collect();
        if name.trim().is_empty() || !(3..=20).contains(&num.len()) {
            return ERR;
        }
        if !rate_ok(&format!("{}/contact", d.app_id), 20, Duration::from_secs(3600), Duration::ZERO) {
            return LIMIT;
        }
        use std::io::Write;
        let ok = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(d.data.join("contacts.vcf"))
            .and_then(|mut f| write!(f, "BEGIN:VCARD\nVERSION:3.0\nFN:{name}\nTEL:{num}\nEND:VCARD\n"))
            .is_ok();
        if ok { 0 } else { ERR }
    });
    // -------- FM radio
    def!("dev_fm_play", |mut c: Caller<HostState>, f: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("fm") {
            return e;
        }
        if !crate::apps::radio::Wcn::available() || d.host {
            return NONE;
        }
        if !(crate::apps::radio::MIN as i32..=crate::apps::radio::MAX as i32).contains(&f) {
            return ERR;
        }
        use crate::apps::radio::FmBackend;
        let fm = d.fm.get_or_insert_with(crate::apps::radio::Wcn::new);
        d.fm_freq = f as u32;
        if fm.tune(f as u32).is_ok() { 0 } else { ERR }
    });
    def!("dev_fm_stop", |mut c: Caller<HostState>| -> i32 {
        c.data_mut().dev.fm = None;
        0
    });
    def!("dev_fm_i32", |mut c: Caller<HostState>, which: i32| -> i32 {
        use crate::apps::radio::FmBackend;
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("fm") {
            return e;
        }
        let Some(fm) = &d.fm else { return 0 };
        match which {
            1 => match fm.ready() {
                Ok(()) => 2,
                Err(e) if e.starts_with("starting") => 1,
                Err(_) => ERR,
            },
            2 => fm.signal().map_or(-1, |s| s as i32),
            3 => d.fm_freq as i32,
            _ => ERR,
        }
    });
    // -------- alarm, timer, notifications
    def!("dev_alarm_set", |mut c: Caller<HostState>, h: i32, m: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("alarm") {
            return e;
        }
        if h < 0 {
            d.acts.push(Act::Alarm(None));
            return 0;
        }
        if !(0..24).contains(&h) || !(0..60).contains(&m) {
            return ERR;
        }
        d.acts.push(Act::Alarm(Some((h as u8, m as u8))));
        0
    });
    def!("dev_timer_start", |mut c: Caller<HostState>, secs: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("alarm") {
            return e;
        }
        if !(0..=24 * 3600).contains(&secs) {
            return ERR;
        }
        d.acts.push(Act::Timer(secs as u64));
        0
    });
    def!("dev_notify", |mut c: Caller<HostState>, tp: i32, tl: i32, bp: i32, bl: i32| -> i32 {
        let t = read_str(&mut c, tp, tl.min(80)).unwrap_or_default();
        let b = read_str(&mut c, bp, bl.min(400)).unwrap_or_default();
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("notify") {
            return e;
        }
        if !rate_ok(&format!("{}/notify", d.app_id), 10, Duration::from_secs(600), Duration::from_secs(2)) {
            return LIMIT;
        }
        d.acts.push(Act::Notify(t, b));
        0
    });
    // -------- HTTP (weaver-sdk's http module names)
    def!("http_start", |mut c: Caller<HostState>, up: i32, ul: i32, method: i32, bp: i32, bl: i32| -> i32 {
        let Some(url) = read_str(&mut c, up, ul.min(1024)) else { return ERR };
        if !(0..=HTTP_MAX_BODY as i32).contains(&bl) {
            return ERR;
        }
        let body = if bl > 0 { read_raw(&mut c, bp, bl as usize).unwrap_or_default() } else { Vec::new() };
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("net") {
            return e;
        }
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return ERR;
        }
        if d.http.as_ref().is_some_and(|h| h.done.is_none()) {
            return -2; // the SDK's BUSY
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let m = if method == 1 { "POST" } else { "GET" };
        let spawned = std::thread::Builder::new().name("app-http".into()).stack_size(256 * 1024).spawn(move || {
            let hdrs = [("User-Agent", "WeaverOS-app".to_string()), ("Content-Type", "application/json".to_string())];
            let r = crate::net::request(m, &url, if m == "POST" { &hdrs[..] } else { &hdrs[..1] }, &body).map(|mut r| {
                r.body.truncate(HTTP_MAX_RESP);
                (r.code, r.body)
            });
            let _ = tx.send(r);
        });
        if spawned.is_err() {
            return ERR;
        }
        d.http = Some(Http { rx, done: None });
        0
    });
    fn http_poll(d: &mut Dev) -> i32 {
        let Some(h) = d.http.as_mut() else { return -1 };
        if h.done.is_none() {
            match h.rx.try_recv() {
                Ok(r) => h.done = Some(r),
                Err(std::sync::mpsc::TryRecvError::Empty) => return 0,
                Err(_) => h.done = Some(Err("request lost".into())),
            }
        }
        match &h.done {
            Some(Ok(_)) => 1,
            _ => -1,
        }
    }
    def!("http_poll", |mut c: Caller<HostState>| -> i32 { http_poll(&mut c.data_mut().dev) });
    def!("http_status", |mut c: Caller<HostState>| -> i32 {
        let d = &mut c.data_mut().dev;
        match http_poll(d) {
            1 => d.http.as_ref().and_then(|h| h.done.as_ref()).and_then(|r| r.as_ref().ok()).map_or(-1, |r| r.0 as i32),
            0 => 0,
            _ => -1,
        }
    });
    def!("http_read", |mut c: Caller<HostState>, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        match http_poll(d) {
            0 => return -2,
            1 => {}
            _ => return -1,
        }
        let b = d.http.as_ref().and_then(|h| h.done.as_ref()).and_then(|r| r.as_ref().ok()).map(|r| r.1.clone()).unwrap_or_default();
        write_bytes(&mut c, out, cap, &b)
    });
    def!("dev_http_read_at", |mut c: Caller<HostState>, off: i32, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        match http_poll(d) {
            0 => return -2,
            1 => {}
            _ => return -1,
        }
        let b = d.http.as_ref().and_then(|h| h.done.as_ref()).and_then(|r| r.as_ref().ok()).map(|r| r.1.get(off.max(0) as usize..).unwrap_or(&[]).to_vec()).unwrap_or_default();
        write_bytes(&mut c, out, cap, &b)
    });
    def!("dev_http_len", |mut c: Caller<HostState>| -> i32 {
        let d = &mut c.data_mut().dev;
        if http_poll(d) != 1 {
            return -1;
        }
        d.http.as_ref().and_then(|h| h.done.as_ref()).and_then(|r| r.as_ref().ok()).map_or(-1, |r| r.1.len() as i32)
    });
    def!("http_error", |mut c: Caller<HostState>, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        let e = match d.http.as_ref().and_then(|h| h.done.as_ref()) {
            Some(Err(e)) => e.clone(),
            _ => String::new(),
        };
        write_str(&mut c, out, cap, &e)
    });
    headset::link(l)?;
    text::link(l)?;
    callctl::link(l)?;
    // -------- Wi-Fi, Bluetooth (wifi.rs)
    wifi::link(l)
}
