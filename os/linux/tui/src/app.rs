//! What screens share: the context (theme, modem, settings, clock state)
//! and the Screen trait.

use crate::gfx::Canvas;
use crate::input::Ev;
use crate::modem::{Call, Event, Modem, Status};
use crate::theme::Theme;
use std::path::PathBuf;
use std::time::Instant;

pub enum Nav {
    Stay,
    Push(Box<dyn Screen>),
    Replace(Box<dyn Screen>),
    Pop,
    Home,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Normal,
    Home,
    Call,
    Lock,
    Term,
    Clock,
}

pub trait Screen {
    /// Name in the status bar.
    fn title(&self) -> String;
    /// Soft key labels: left, centre (OK), right.
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), String::new(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav;
    /// Draw the body: (0,0) is the top left of the area between the bars,
    /// BODY_H high (the whole screen below the status bar when `bare`).
    fn draw(&mut self, g: &mut Canvas, cx: &Cx);
    /// Draw as a covered or leaving layer during a screen transition.
    /// Card apps override this to blit their cached frame without sending a
    /// new `Draw` request to a covered or exiting process.
    fn draw_under(&mut self, g: &mut Canvas, cx: &Cx) {
        self.draw(g, cx);
    }
    /// Move animations on by dt seconds; true while something moves.
    fn advance(&mut self, _dt: f64) -> bool {
        false
    }
    /// About four times a second.
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        Nav::Stay
    }
    fn event(&mut self, _e: &Event, _cx: &mut Cx) {}
    /// Every turn of the loop, top screen only: for a screen whose state
    /// changes outside its own calls (a card app: launcher::RemoteScreen).
    fn poll(&mut self, _cx: &mut Cx) -> Nav {
        Nav::Stay
    }
    /// Shown again (pushed, or the screen above it closed).
    fn enter(&mut self, _cx: &mut Cx) {}
    /// Leaving the screen (popped, replaced, or sent to background). Called
    /// immediately on navigation — before any exit glide animation runs.
    fn leave(&mut self, _cx: &mut Cx) {}
    /// Process id if this screen is a card app (`RemoteScreen`), so the shell
    /// can deduplicate buried screens when the same app is reopened.
    fn proc_id(&self) -> Option<i32> {
        None
    }
    fn kind(&self) -> Kind {
        Kind::Normal
    }
    /// No key bar (the body gets its height too).
    fn bare(&self) -> bool {
        false
    }
    /// Prevent automatic screen timeout sleep while active (e.g. video playback,
    /// OTA installation, active flashlight).
    fn keeps_awake(&self) -> bool {
        false
    }
    /// Comes in by rising and fading in over the screen under it, instead
    /// of sliding in from the side (the app drawer over Home, design 3.5).
    fn rises(&self) -> bool {
        false
    }
}

/// The settings, kept in <data>/settings.conf (prefs.rs, which lists every
/// field): only the values that differ from these defaults are written,
/// saves are atomic. serde only in the card apps (devlink's /settings).
#[derive(Clone)]
#[cfg_attr(feature = "apps", derive(serde::Serialize, serde::Deserialize), serde(default))]
pub struct Prefs {
    pub theme: String,
    pub brightness: u32,
    pub keylight: bool,
    /// screen off after this many seconds without keys (0 = never)
    pub timeout_s: u32,
    pub keylock: bool,
    pub calm: bool,
    pub batt_pct: bool,
    pub silent: bool,
    pub vib_ring: bool,
    pub vib_keys: bool,
    pub vib_alarm: bool,
    pub call_vol: u32,
    /// ringtone (sound::RINGTONES) and its volume 0..7
    pub ring_tone: u8,
    pub ring_vol: u32,
    pub msg_tone: u8,
    pub auto_time: bool,
    /// minutes east of UTC
    pub tz_min: i32,
    pub clock24: bool,
    pub datefmt: u8, // 0 d/m/y 1 m/d/y 2 y-m-d
    pub airplane: bool,
    pub data: bool,
    pub roaming: bool,
    /// install a staged system update without asking (apps::ota::auto_ok)
    pub auto_update: bool,
    pub call_wait: bool,
    pub caller_id: u8, // 0 network 1 show 2 hide
    pub any_key: bool,
    pub redial: bool,
    pub lock_pin: String,
    pub saver: bool,
    /// battery saver comes on at this percent (0 = never)
    pub auto_saver: u32,
    pub usb: String,
    /// Settings > Developer: what an agent on devlink may do (devsvc.rs)
    pub dev_comms: bool,
    pub dev_files: bool,
    pub dev_shell: bool,
    /// POST /run: allowed tools only (devrun.rs)
    pub dev_run: bool,
    /// the devlink service runs (`wtui-apps devlink`, port 4760)
    pub devlink: bool,
    /// Settings > SIM cards (apps/simcards.rs, docs/modem.md): names, SIM 2 on,
    /// default SIM for calls and messages (0 SIM 1, 1 SIM 2, 2 ask), data SIM (0, 1)
    pub sim1_name: String,
    pub sim2_name: String,
    pub sim2: bool,
    pub sim_call: u8,
    pub sim_sms: u8,
    pub sim_data: u8,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            theme: "Ember".into(),
            brightness: 80,
            keylight: true,
            timeout_s: 30,
            keylock: false,
            calm: false,
            batt_pct: true,
            silent: false,
            vib_ring: true,
            vib_keys: false,
            vib_alarm: true,
            call_vol: 4,
            ring_tone: 0,
            ring_vol: 6,
            msg_tone: 0,
            auto_time: true,
            tz_min: 120,
            clock24: true,
            datefmt: 0,
            airplane: false,
            data: true,
            roaming: false,
            auto_update: true,
            call_wait: true,
            caller_id: 0,
            any_key: false,
            redial: false,
            lock_pin: String::new(),
            saver: false,
            auto_saver: 15,
            usb: "net".into(),
            dev_comms: true,
            dev_files: true,
            dev_shell: false,
            dev_run: false,
            devlink: true,
            sim1_name: String::new(),
            sim2_name: String::new(),
            sim2: true,
            sim_call: 0,
            sim_sms: 0,
            sim_data: 0,
        }
    }
}

impl Prefs {
    /// Brightness in use (the battery saver caps it).
    pub fn bright(&self) -> u32 {
        let b = self.brightness.clamp(5, 100);
        if self.saver {
            b.min(30)
        } else {
            b
        }
    }
    /// Calm motion: asked for, or the battery saver.
    pub fn is_calm(&self) -> bool {
        self.calm || self.saver
    }
}

/// Alarm and timer live here so they ring with any screen open.
#[derive(Default)]
pub struct ClockState {
    pub alarm_on: bool,
    pub alarm: (u8, u8),
    pub timer_end: Option<Instant>,
    pub timer_left: u64,
    pub timer_set: u64,
    pub sw_start: Option<Instant>,
    pub sw_acc: u64,
    pub ringing: u8, // 0 no, 1 timer, 2 alarm
    pub ring_since: Option<Instant>,
}

/// `ClockState` between the processes (ipc `Status` and `Clock`): times as
/// CLOCK_MONOTONIC milliseconds (`mono_ms`), the clock both processes share,
/// so a running timer or stopwatch means the same instant in each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClockSnap {
    pub alarm_on: bool,
    pub alarm: (u8, u8),
    pub timer_end: Option<u64>,
    pub timer_left: u64,
    pub timer_set: u64,
    pub sw_start: Option<u64>,
    pub sw_acc: u64,
    pub ringing: u8,
}

impl ClockState {
    pub fn snap(&self) -> ClockSnap {
        ClockSnap {
            alarm_on: self.alarm_on,
            alarm: self.alarm,
            timer_end: self.timer_end.map(mono_ms),
            timer_left: self.timer_left,
            timer_set: self.timer_set,
            sw_start: self.sw_start.map(mono_ms),
            sw_acc: self.sw_acc,
            ringing: self.ringing,
        }
    }
    /// Take the other process's state (the core keeps `ring_since`; the
    /// ringing itself is the core's to start and stop).
    pub fn apply(&mut self, s: &ClockSnap, ringing: bool) {
        self.alarm_on = s.alarm_on;
        self.alarm = s.alarm;
        self.timer_end = s.timer_end.map(from_mono);
        self.timer_left = s.timer_left;
        self.timer_set = s.timer_set;
        self.sw_start = s.sw_start.map(from_mono);
        self.sw_acc = s.sw_acc;
        if ringing {
            self.ringing = s.ringing;
        }
    }
}

/// This process's fixed pairing of `Instant` (CLOCK_MONOTONIC on Linux) and
/// the raw monotonic clock, so an `Instant` converts to the same number every
/// time (no jitter between two reads) and back exactly.
fn mono_base() -> (Instant, u128) {
    static BASE: std::sync::OnceLock<(Instant, u128)> = std::sync::OnceLock::new();
    *BASE.get_or_init(|| {
        let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
        let i = Instant::now();
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
        (i, ts.tv_sec as u128 * 1_000_000_000 + ts.tv_nsec as u128)
    })
}
/// An instant as CLOCK_MONOTONIC milliseconds.
pub fn mono_ms(i: Instant) -> u64 {
    let (bi, bn) = mono_base();
    let ns = if i >= bi { bn + i.duration_since(bi).as_nanos() } else { bn.saturating_sub(bi.duration_since(i).as_nanos()) };
    (ns / 1_000_000) as u64
}
/// CLOCK_MONOTONIC milliseconds as an instant of this process.
pub fn from_mono(ms: u64) -> Instant {
    let (bi, bn) = mono_base();
    let ns = ms as u128 * 1_000_000;
    if ns >= bn {
        bi + std::time::Duration::from_nanos((ns - bn) as u64)
    } else {
        bi.checked_sub(std::time::Duration::from_nanos((bn - ns) as u64)).unwrap_or(bi)
    }
}

/// Pitch that shakes the speaker-vibrator hardest (tested on the phone).
pub const VIB_HZ: u32 = 175;

pub struct Cx {
    pub t: Theme,
    /// the theme and accent chosen in Settings > Appearance (<data>/theme.conf)
    pub look: crate::theme::Conf,
    /// the current settings (a copy of cfg's)
    pub prefs: Prefs,
    pub cfg: crate::prefs::Store,
    pub modem: Modem,
    pub st: Status,
    /// SIM 2 (modem::Modem::status2)
    pub st2: Status,
    pub calls: Vec<Call>,
    pub data: PathBuf,
    pub host: bool,
    pub toast: Option<String>,
    pub batt: (Option<u8>, bool),
    pub clock: ClockState,
    pub locked: bool,
    pub reqid: u32,
    /// the screen is off (timeout); the next key only wakes it
    pub asleep: bool,
    pub last_key: Instant,
    /// the speaker (ringtone, message tone, alarm)
    pub snd: crate::audio::Player,
    /// vibration running (see `vibrate`)
    pub vib_on: std::cell::Cell<bool>,
    /// notifications (missed calls, messages, ...): crate::notif
    pub notifs: crate::notif::Store,
    /// a new SMS arrived: post it when the next message list comes
    pub sms_pending: bool,
    /// the system mascot and its mood bus (crate::mascot)
    pub mascot: crate::mascot::Mood,
    /// files this process rewrote that the other side must read again
    pub outbox: Outbox,
    /// card apps running in their own processes (core only; empty in wtui-apps)
    pub apps: crate::launcher::Launcher,
    /// an outgoing dial is starting (before `calls` reflects it from AT+CLCC)
    pub dialling: bool,
    /// this is a card app's context (wtui-apps): what only the core can do
    /// goes to it through `outbox`
    pub remote: bool,
}

/// What a screen did that the other side must hear: files it rewrote
/// (`set_prefs`, `set_look`: the core tells its card apps, a card app tells
/// the core, ipc PrefsChanged / LookChanged), and in a card app the core
/// screens it asked for (`Cx::open`, ipc Open).
#[derive(Default)]
pub struct Outbox {
    pub prefs: bool,
    pub look: bool,
    pub open: Vec<(String, String)>,
}

extern "C" {
    fn tzset();
}

impl Cx {
    /// The context both processes build: settings, theme and look from
    /// `data`, the clock defaults, the speaker. The core passes the real
    /// modem and the notification store on the card; wtui-apps a proxy
    /// modem and a store kept in memory (apphost).
    pub fn new(data: PathBuf, host: bool, modem: Modem, notifs: crate::notif::Store) -> Cx {
        let cfg = Cx::open_settings(&data);
        let prefs = cfg.get().clone();
        let look = crate::theme::Conf::load(&data);
        Cx {
            notifs,
            t: Theme::from_conf(&look),
            look,
            prefs,
            cfg,
            modem,
            st: Default::default(),
            st2: Default::default(),
            calls: Vec::new(),
            data,
            host,
            toast: None,
            batt: (None, false),
            clock: ClockState { timer_set: 300, alarm: (7, 0), ..Default::default() },
            locked: false,
            reqid: 0,
            asleep: false,
            last_key: Instant::now(),
            snd: if host { crate::audio::Player::none() } else { crate::audio::Player::new(std::path::Path::new("/dev/snd/pcmC0D0p")) },
            vib_on: std::cell::Cell::new(false),
            sms_pending: false,
            mascot: crate::mascot::Mood::new(),
            outbox: Outbox::default(),
            apps: Default::default(),
            dialling: false,
            remote: false,
        }
    }
    /// Open what only the core has (`crate::apps::route`: the dialler, a
    /// call, the call log, power, the lock, another card app). In a card app
    /// it is asked of the core (ipc Open) and this screen stays.
    pub fn open(&mut self, target: &str, arg: &str) -> Nav {
        if self.remote {
            self.outbox.open.push((target.into(), arg.into()));
            return Nav::Stay;
        }
        crate::apps::route::open(self, target, arg)
    }
    /// The other process rewrote settings.conf: read it again.
    pub fn reload_prefs(&mut self) {
        self.cfg = Cx::open_settings(&self.data);
        self.prefs = self.cfg.get().clone();
        self.modem.set_sims(crate::apps::sims::sim_use(&self.prefs));
        self.apply_display();
        self.apply_tz();
    }
    /// The other process rewrote theme.conf: read it again (the core's
    /// frame loop glides to the new theme).
    pub fn reload_look(&mut self) {
        self.look = crate::theme::Conf::load(&self.data);
        self.t = Theme::from_conf(&self.look);
    }
    /// Play a ringtone/message tone with the user's volume; nothing in silent mode.
    pub fn tone(&self, kind: crate::sound::SoundKind, tone: u8) {
        use crate::sound::{Sound, SoundKind};
        let volume = match kind {
            SoundKind::Alarm => 7,
            _ if self.prefs.silent => return,
            _ => self.prefs.ring_vol.min(7) as u8,
        };
        if volume > 0 {
            self.snd.play(Sound { kind, tone, volume });
        }
    }
    pub fn path(&self, f: &str) -> PathBuf {
        self.data.join(f)
    }
    pub fn say(&mut self, s: impl Into<String>) {
        self.toast = Some(s.into());
    }
    pub fn next_id(&mut self) -> u32 {
        self.reqid += 1;
        self.reqid
    }
    /// Open <data>/settings.conf (prefs.rs; an old settings.toml is moved
    /// over); the old prefs.txt (theme, brightness, keylight) is taken over
    /// the first time.
    pub fn open_settings(data: &std::path::Path) -> crate::prefs::Store {
        let fresh = !data.join(crate::prefs::FILE).exists() && !data.join(crate::prefs::OLD_TOML).exists();
        let mut cfg = crate::prefs::Store::open(data).unwrap_or_else(|e| {
            eprintln!("wtui: {e}; defaults in use");
            crate::prefs::Store::in_memory(Prefs::default())
        });
        if fresh {
            if let Ok(old) = std::fs::read_to_string(data.join("prefs.txt")) {
                let _ = cfg.update(|p| {
                    for l in old.lines() {
                        match l.split_once('=') {
                            Some(("theme", v)) => p.theme = v.trim().into(),
                            Some(("brightness", v)) => p.brightness = v.trim().parse().unwrap_or(80),
                            Some(("keylight", v)) => p.keylight = v.trim() != "0",
                            _ => {}
                        }
                    }
                });
            }
        }
        cfg
    }
    /// Switch theme or accent: applies at once and is kept in theme.conf.
    pub fn set_look(&mut self, f: impl FnOnce(&mut crate::theme::Conf)) {
        f(&mut self.look);
        self.t = Theme::from_conf(&self.look);
        if let Err(e) = self.look.save(&self.data) {
            self.say(format!("Not saved: {e}"));
        }
        self.outbox.look = true;
    }
    /// Change settings and save them.
    pub fn set_prefs(&mut self, f: impl FnOnce(&mut Prefs)) {
        if let Err(e) = self.cfg.update(f) {
            self.say(format!("Not saved: {e}"));
        }
        self.prefs = self.cfg.get().clone();
        self.modem.set_sims(crate::apps::sims::sim_use(&self.prefs));
        self.outbox.prefs = true;
    }
    /// Backlight and keypad light from the settings. Never lights the panel
    /// or keypad while asleep (e.g. when auto Battery Saver triggers in standby).
    pub fn apply_display(&self) {
        if self.host || self.asleep {
            return;
        }
        let bl = "/sys/class/backlight/ums9117-bl/";
        if let Ok(m) = std::fs::read_to_string(format!("{bl}max_brightness")) {
            if let Ok(m) = m.trim().parse::<u32>() {
                let _ = std::fs::write(format!("{bl}brightness"), format!("{}", (m * self.prefs.bright() + 50) / 100));
            }
        }
        let kbd = self.prefs.keylight && !self.prefs.saver;
        let _ = std::fs::write("/sys/class/leds/white:kbd_backlight/brightness", if kbd { "15" } else { "0" });
    }
    /// Time zone from the settings (minutes east of UTC) for this process
    /// and the programs it starts.
    pub fn apply_tz(&self) {
        let m = self.prefs.tz_min;
        let (sign, a) = if m >= 0 { ('-', m) } else { ('+', -m) };
        std::env::set_var("TZ", format!("WOS{sign}{:02}:{:02}", a / 60, a % 60));
        unsafe { tzset() };
    }
    /// "14:05" or "2:05 PM" as the settings say.
    pub fn hm(&self) -> String {
        if self.prefs.clock24 {
            crate::clock_str("%H:%M")
        } else {
            crate::clock_str("%l:%M%p").trim().to_string()
        }
    }
    pub fn date(&self) -> String {
        crate::clock_str(match self.prefs.datefmt {
            1 => "%m/%d/%Y",
            2 => "%Y-%m-%d",
            _ => "%d/%m/%Y",
        })
    }
    /// Send an AT command; the answer comes back as Event::Done(id, ..).
    pub fn at(&mut self, cmd: &str, ms: u64) -> u32 {
        let id = self.next_id();
        self.modem.send(crate::modem::Req::Raw(id, cmd.into(), ms));
        id
    }
    /// Set KEY=value in <data>/modem.conf (read by phoned when it starts).
    pub fn modem_conf(&self, key: &str, val: &str) -> bool {
        let f = self.path("modem.conf");
        let clean: String = val
            .chars()
            .filter(|c| !c.is_control() && !c.is_whitespace() && !matches!(c, '`' | '$' | ';' | '&' | '|' | '\'' | '"' | '\\' | '<' | '>' | '(' | ')'))
            .collect();
        let mut out: String = crate::cardq::read_to_string(&f)
            .unwrap_or_default()
            .lines()
            .filter(|l| !l.starts_with(&format!("{key}=")))
            .map(|l| format!("{l}\n"))
            .collect();
        out.push_str(&format!("{key}={clean}\n"));
        crate::cardq::put(f, out, crate::cardq::When::Now).is_ok()
    }
    pub fn modem_conf_get(&self, key: &str) -> Option<String> {
        crate::cardq::read_to_string(self.path("modem.conf"))
            .ok()?
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{key}=")).map(|v| v.trim().trim_matches('"').to_string()))
    }
    pub fn name_of(&self, num: &str) -> Option<String> {
        crate::apps::contacts::name_of(self, num)
    }
    /// A short buzz (key feedback), if the settings want it.
    pub fn tick_vibe(&self) {
        if self.prefs.vib_keys && !self.prefs.silent && !self.host {
            self.snd.buzz(VIB_HZ, 40);
        }
    }
    /// Vibration. The speaker is a multi-function device: a low tone shakes
    /// it (stock vibrates the same way, MMISRVAUD_StartVibrate). The PMIC
    /// motor output is driven too, for boards that have a motor on it.
    /// Callers may say `on` every frame; the buzz runs 250 ms past the last.
    pub fn vibrate(&self, on: bool) {
        if self.host || (!on && !self.vib_on.get()) {
            return;
        }
        self.snd.buzz(VIB_HZ, if on { 250 } else { 0 });
        if on != self.vib_on.replace(on) {
            let _ = std::fs::write("/sys/class/leds/vibrator/brightness", if on { "1" } else { "0" });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn clock_times_cross_processes_exactly() {
        // an instant to milliseconds and back is the same number every time
        // (no jitter, or the core would resend Status every turn)
        let t = Instant::now() + Duration::from_millis(4321);
        let ms = mono_ms(t);
        assert_eq!(mono_ms(t), ms);
        assert_eq!(mono_ms(from_mono(ms)), ms);
        let back = from_mono(ms);
        assert!(back.max(t).duration_since(back.min(t)) < Duration::from_millis(1));
        // and agrees with the raw monotonic clock another process reads
        let mut ts: libc::timespec = unsafe { std::mem::zeroed() };
        unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
        let raw = ts.tv_sec as u64 * 1000 + ts.tv_nsec as u64 / 1_000_000;
        assert!(mono_ms(Instant::now()).abs_diff(raw) <= 2);
        // a snapshot applied elsewhere reads back the same
        let c = ClockState { alarm_on: true, alarm: (6, 45), timer_end: Some(t), timer_set: 300, sw_start: Some(Instant::now()), sw_acc: 7, ..Default::default() };
        let mut d = ClockState::default();
        d.apply(&c.snap(), false);
        assert_eq!(d.snap(), c.snap());
    }

    #[test]
    fn modem_conf_roundtrip_and_sanitizes_shell_chars() {
        let d = std::env::temp_dir().join(format!("wtui-mconf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        crate::cardq::no_sync();
        let (m, _rx) = Modem::proxy();
        let cx = Cx::new(d.clone(), true, m, crate::notif::Store::open(&d));
        assert!(cx.modem_conf("APN", "internet.net;rm -rf /"));
        assert!(cx.modem_conf("LTE", "1"));
        assert_eq!(cx.modem_conf_get("APN").as_deref(), Some("internet.netrm-rf/"));
        assert_eq!(cx.modem_conf_get("LTE").as_deref(), Some("1"));
        assert!(cx.modem_conf("LTE", "0"));
        assert_eq!(cx.modem_conf_get("LTE").as_deref(), Some("0"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
