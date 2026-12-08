//! Settings. Every page is a table of items over `Prefs`, so adding an
//! option is one line: a toggle, a choice, a level, or a link to another
//! screen. Also the USB mode selector (HID only when picked and
//! confirmed), date/time entry, PIN setup, battery and about.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::{Anim, Policy};
use crate::platform::{epoch_min, DeviceInfo, Key, Platform, UsbMode, WallTime};
use crate::prefs::{CallerId, DateFormat, NetworkMode, Prefs, TIMEOUTS};
use crate::sound::{Sound, SoundKind, MESSAGE_DESCRIPTIONS, MESSAGE_TONES, RINGTONES, RING_DESCRIPTIONS};
use crate::ui::{self, Ctx, List, Row};
use crate::{Nav, PowerRequest, Screen, Sys};

pub const VERSION: &str = "WeaverOS 0.1 (it9220)";

// ---------------------------------------------------------------- engine

/// The Glowgrid themes, in `palette::THEMES` order.
const THEME_NAMES: [&str; 3] = ["Ember", "Forge", "Frost"];

pub enum Kind {
    /// On/off.
    Toggle(fn(&Prefs) -> bool, fn(&mut Prefs, bool)),
    /// One of a few named options; Left/Right or OK cycle.
    Choice(fn(&Prefs) -> usize, fn(&mut Prefs, usize), &'static [&'static str]),
    /// A number; Left/Right step it.
    Level { get: fn(&Prefs) -> i32, set: fn(&mut Prefs, i32), min: i32, max: i32, step: i32, fmt: fn(i32) -> String },
    /// Opens another screen.
    Open(fn() -> Box<dyn Screen>),
    /// Runs something; `show` gives the right-hand text.
    Act(fn(&mut Sys, &mut dyn Platform) -> Nav, fn(&Sys, &Ctx) -> String),
}

pub struct Item {
    pub title: &'static str,
    pub sub: &'static str,
    pub kind: Kind,
    /// When false the item is shown dimmed and explains why on OK.
    pub enabled: fn(&Prefs) -> bool,
    pub why: &'static str,
}

fn always(_: &Prefs) -> bool {
    true
}

fn item(title: &'static str, sub: &'static str, kind: Kind) -> Item {
    Item { title, sub, kind, enabled: always, why: "" }
}

fn when(mut i: Item, enabled: fn(&Prefs) -> bool, why: &'static str) -> Item {
    i.enabled = enabled;
    i.why = why;
    i
}

fn pct(v: i32) -> String {
    let mut s = String::new();
    let _ = write!(s, "{}%", v);
    s
}

fn of7(v: i32) -> String {
    let mut s = String::new();
    let _ = write!(s, "{} / 7", v);
    s
}

fn tz(v: i32) -> String {
    let mut s = String::from("UTC");
    if v != 0 {
        let a = v.abs();
        let _ = write!(s, "{}{}", if v < 0 { '-' } else { '+' }, a / 60);
        if a % 60 != 0 {
            let _ = write!(s, ":{:02}", a % 60);
        }
    }
    s
}

fn timeout_names() -> &'static [&'static str] {
    &["15 s", "30 s", "1 min", "2 min", "5 min", "never"]
}

/// A page of items with a spring list. Left/Right adjust, OK toggles or
/// opens, Back leaves.
pub struct Page {
    title: &'static str,
    items: Vec<Item>,
    list: List,
    nudge: Anim,
}

impl Page {
    pub fn new(title: &'static str, items: Vec<Item>) -> Self {
        Page { title, items, list: List::new(28), nudge: Anim::new(0.0, 0.25, 0.5) }
    }

    fn adjust(&mut self, dir: i32, sys: &mut Sys, p: &mut dyn Platform) -> Nav {
        let Some(it) = self.items.get(self.list.sel) else { return Nav::Stay };
        if !(it.enabled)(&sys.prefs) {
            if !it.why.is_empty() {
                sys.say(it.why);
            }
            return Nav::Stay;
        }
        match &it.kind {
            Kind::Toggle(get, set) => {
                let v = !get(&sys.prefs);
                set(&mut sys.prefs, v);
                sys.changed();
            }
            Kind::Choice(get, set, opts) => {
                let n = opts.len() as i32;
                let v = (get(&sys.prefs) as i32 + dir + n) % n;
                set(&mut sys.prefs, v as usize);
                sys.changed();
            }
            Kind::Level { get, set, min, max, step, .. } => {
                let v = get(&sys.prefs);
                // OK on a level wraps to the start once it is at the top.
                let nv = if dir == 0 {
                    if v >= *max {
                        *min
                    } else {
                        v + step
                    }
                } else {
                    (v + dir * step).clamp(*min, *max)
                };
                if nv != v {
                    set(&mut sys.prefs, nv);
                    sys.changed();
                }
            }
            Kind::Open(f) => return Nav::Push(f()),
            Kind::Act(f, _) => return f(sys, p),
        }
        self.nudge.kick(if dir < 0 { -40.0 } else { 40.0 });
        Nav::Stay
    }
}

impl Screen for Page {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if self.list.key(k, self.items.len()) {
            return Nav::Stay;
        }
        let adjustable = |it: &Item| matches!(it.kind, Kind::Choice(..) | Kind::Level { .. } | Kind::Toggle(..));
        match k {
            Key::Ok | Key::SoftL => self.adjust(
                if matches!(self.items.get(self.list.sel).map(|i| &i.kind), Some(Kind::Choice(..))) { 1 } else { 0 },
                sys,
                p,
            ),
            Key::Right => self.adjust(1, sys, p),
            Key::Left => {
                if self.items.get(self.list.sel).is_some_and(adjustable) {
                    self.adjust(-1, sys, p)
                } else {
                    Nav::Pop
                }
            }
            Key::Digit(d) if d >= 1 && (d as usize) <= self.items.len() => {
                self.list.sel = d as usize - 1;
                Nav::Stay
            }
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        let l = match self.items.get(self.list.sel).map(|i| &i.kind) {
            Some(Kind::Toggle(..)) => "Toggle",
            Some(Kind::Choice(..)) | Some(Kind::Level { .. }) => "Change",
            _ => "Open",
        };
        (l, "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, self.title, P::DIM);
        let rights: Vec<String> = self
            .items
            .iter()
            .map(|it| match &it.kind {
                Kind::Toggle(get, _) => String::from(if get(&sys.prefs) { "on" } else { "off" }),
                Kind::Choice(get, _, opts) => {
                    let mut s = String::from("< ");
                    s.push_str(opts[get(&sys.prefs) % opts.len()]);
                    s.push_str(" >");
                    s
                }
                Kind::Level { get, fmt, .. } => {
                    let mut s = String::from("< ");
                    s.push_str(&fmt(get(&sys.prefs)));
                    s.push_str(" >");
                    s
                }
                Kind::Open(_) => String::from(">"),
                Kind::Act(_, show) => show(sys, cx),
            })
            .collect();
        let rows: Vec<Row> = self
            .items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let on = (it.enabled)(&sys.prefs);
                let accent = match &it.kind {
                    _ if !on => P::DORMANT,
                    Kind::Toggle(get, _) => {
                        if get(&sys.prefs) {
                            P::ok()
                        } else {
                            P::DIM
                        }
                    }
                    Kind::Open(_) => P::accent(),
                    _ => P::INK,
                };
                Row { title: it.title, sub: it.sub, accent, right: &rights[i] }
            })
            .collect();
        let a = self.list.draw(fb, cx, ui::BODY_Y + 24, ui::BODY_H - 26, &rows);
        // A level gets a thin fill bar under the selected row.
        if let Some(Item { kind: Kind::Level { get, min, max, .. }, .. }) = self.items.get(self.list.sel) {
            let f = (get(&sys.prefs) - min) as f32 / (max - min).max(1) as f32;
            let n = self.nudge.at(cx.now, cx.policy) as i32 / 10;
            let w = W as i32 - 20;
            fb.rect(10, ui::BODY_Y + ui::BODY_H - 4, w, 2, ui::SEAM);
            fb.rect(10, ui::BODY_Y + ui::BODY_H - 4, ((w as f32 * f) as i32 + n).clamp(0, w), 2, P::accent());
        }
        a || self.nudge.active()
    }
}

// ----------------------------------------------------------------- pages

pub struct Settings;

impl Settings {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> Page {
        Page::new(
            "Settings",
            alloc::vec![
                item("Display", "brightness, text size, sleep", Kind::Open(|| Box::new(display()))),
                item("Sound", "ringtone, volumes, vibration", Kind::Open(|| Box::new(sound()))),
                item("Date & time", "auto time, zone, format", Kind::Open(|| Box::new(date_time()))),
                item("Network", "airplane, data, Wi-Fi, BT", Kind::Open(|| Box::new(network()))),
                item(
                    "Internet",
                    "mobile data link, connection test",
                    Kind::Open(|| Box::new(crate::screens::internet::Internet::new()))
                ),
                item("Calls", "waiting, caller ID", Kind::Open(|| Box::new(calls()))),
                item("Security", "phone lock, PIN", Kind::Open(|| Box::new(security()))),
                item("Battery", "saver, auto saver", Kind::Open(|| Box::new(battery()))),
                item("USB", "charge, files, keyboard, mouse", Kind::Open(|| Box::new(UsbScreen::new()))),
                item(
                    "SIM services",
                    "your carrier's SIM menu",
                    Kind::Open(|| Box::new(crate::screens::stk::Stk::new(0)))
                ),
                item("Power", "power off, restart, terminal", Kind::Open(|| Box::new(power()))),
                item("About phone", "version, IMEI, storage", Kind::Open(|| Box::new(About::new()))),
                item("Hardware test", "sound, microphone, vibration", Kind::Open(|| Box::new(hardware_test()))),
                item("Signal census", "stock signals seen (debug)", Kind::Open(|| Box::new(Census::new()))),
                item(
                    "Reset settings",
                    "alarms and contacts stay",
                    Kind::Open(|| Box::new(Confirm::new("Reset every setting to its default?", "Reset", |s| {
                        let alarms = core::mem::take(&mut s.prefs.alarms);
                        s.prefs = Prefs { alarms, ..Prefs::default() };
                        s.changed();
                        s.say("Settings reset.");
                    }))),
                ),
            ],
        )
    }
}

const MIC_TEST_FILE: &str = "/sdcard/mic-test.amr";

/// Try each piece of hardware by hand. Every row says so when the build
/// cannot drive it.
pub fn hardware_test() -> Page {
    fn none(_: &Sys, _: &Ctx) -> String {
        String::new()
    }
    Page::new(
        "Hardware test",
        alloc::vec![
            item(
                "Vibrate",
                "half a second",
                Kind::Act(
                    |s, p| {
                        if !p.vibrate(500) {
                            s.say("Not in this build.");
                        }
                        Nav::Stay
                    },
                    none,
                ),
            ),
            item(
                "Sound",
                "plays a ringtone",
                Kind::Act(
                    |s, p| {
                        let snd = crate::sound::Sound { kind: crate::sound::SoundKind::Ringtone, tone: 0, volume: 5 };
                        if !p.sound_test(snd) {
                            s.say("No sound in this build.");
                        }
                        Nav::Stay
                    },
                    none,
                ),
            ),
            item(
                "Microphone: record",
                "speak, then press Stop below",
                Kind::Act(
                    |s, p| {
                        if p.record_start(MIC_TEST_FILE) {
                            s.say("Recording. Speak now.");
                        } else {
                            s.say("Could not record: no microphone in this build, or no SD card.");
                        }
                        Nav::Stay
                    },
                    none,
                ),
            ),
            item(
                "Microphone: stop",
                "saves /sdcard/mic-test.amr",
                Kind::Act(
                    |s, p| {
                        p.record_stop();
                        match p.read_file_prefix(MIC_TEST_FILE, 6) {
                            Some(head) if head.starts_with(b"#!AMR") => s.say("Saved mic-test.amr (AMR sound file)."),
                            Some(head) if !head.is_empty() => s.say("Saved mic-test.amr, but not in AMR format."),
                            _ => s.say("Nothing was recorded."),
                        }
                        Nav::Stay
                    },
                    none,
                ),
            ),
            item(
                "Key light on",
                "full brightness",
                Kind::Act(
                    |s, p| {
                        if !p.set_key_light(15) {
                            s.say("Not in this build.");
                        }
                        Nav::Stay
                    },
                    none,
                ),
            ),
            item(
                "Key light dim",
                "lowest step",
                Kind::Act(
                    |s, p| {
                        if !p.set_key_light(1) {
                            s.say("Not in this build.");
                        }
                        Nav::Stay
                    },
                    none,
                ),
            ),
            item(
                "Key light off",
                "",
                Kind::Act(
                    |s, p| {
                        if !p.set_key_light(0) {
                            s.say("Not in this build.");
                        }
                        Nav::Stay
                    },
                    none,
                ),
            ),
        ],
    )
}

/// Power off / restart. Also opened by holding the red key.
/// The Power page (hold the red key). Also offers the host's text
/// terminal when it has one (the Linux build, `set_has_terminal`).
pub fn power() -> Page {
    let terminal = crate::HAS_TERMINAL.load(core::sync::atomic::Ordering::Relaxed);
    let mut items = alloc::vec![
        item(
            "Power off",
            "switch the phone off",
            Kind::Open(|| Box::new(Confirm::new("Switch the phone off?", "Power off", |s| {
                s.power_request = Some(PowerRequest::Off);
            }))),
        ),
        item(
            "Restart",
            "switch off and on again",
            Kind::Open(|| Box::new(Confirm::new("Restart the phone?", "Restart", |s| {
                s.power_request = Some(PowerRequest::Restart);
            }))),
        ),
    ];
    if terminal {
        items.push(item(
            "Terminal",
            "Linux shell; type exit to come back",
            Kind::Open(|| Box::new(Confirm::new("Open the terminal?", "Open", |s| {
                s.power_request = Some(PowerRequest::Terminal);
            }))),
        ));
    }
    Page::new("Power", items)
}

fn display() -> Page {
    Page::new(
        "Display",
        alloc::vec![
            item(
                "Brightness",
                "",
                Kind::Level {
                    get: |p| p.brightness as i32,
                    set: |p, v| p.brightness = v as u8,
                    min: 5,
                    max: 100,
                    step: 5,
                    fmt: pct
                },
            ),
            item(
                "Screen timeout",
                "sleep after no keys",
                Kind::Choice(
                    |p| TIMEOUTS.iter().position(|&t| t == p.screen_timeout_s).unwrap_or(1),
                    |p, i| p.screen_timeout_s = TIMEOUTS[i],
                    timeout_names(),
                ),
            ),
            item(
                "Theme",
                "colour of the lights",
                Kind::Choice(|p| p.theme as usize, |p, i| p.theme = i as u8, &THEME_NAMES)
            ),
            item(
                "Text size",
                "",
                Kind::Choice(|p| p.text_size as usize, |p, i| p.text_size = i as u8, &wp_living::text::SIZES)
            ),
            item(
                "Auto keylock",
                "lock keys when it sleeps",
                Kind::Toggle(|p| p.auto_keylock, |p, v| p.auto_keylock = v)
            ),
            item(
                "Reduce motion",
                "calmer, saves battery",
                Kind::Toggle(|p| p.reduce_motion, |p, v| p.reduce_motion = v)
            ),
            item(
                "Battery percent",
                "in the status bar",
                Kind::Toggle(|p| p.show_battery_pct, |p, v| p.show_battery_pct = v)
            ),
        ],
    )
}

fn sound() -> Page {
    let loud = |p: &Prefs| !p.silent;
    let why = "Silent mode is on.";
    Page::new(
        "Sound",
        alloc::vec![
            item("Silent mode", "no ring or tones", Kind::Toggle(|p| p.silent, |p, v| p.silent = v)),
            when(
                item(
                    "Ring volume",
                    "",
                    Kind::Level {
                        get: |p| p.ring_volume as i32,
                        set: |p, v| p.ring_volume = v as u8,
                        min: 0,
                        max: 7,
                        step: 1,
                        fmt: of7
                    }
                ),
                loud,
                why,
            ),
            when(
                item(
                    "Media volume",
                    "",
                    Kind::Level {
                        get: |p| p.media_volume as i32,
                        set: |p, v| p.media_volume = v as u8,
                        min: 0,
                        max: 7,
                        step: 1,
                        fmt: of7
                    }
                ),
                loud,
                why,
            ),
            item(
                "Alarm volume",
                "rings even when silent",
                Kind::Level {
                    get: |p| p.alarm_volume as i32,
                    set: |p, v| p.alarm_volume = v as u8,
                    min: 1,
                    max: 7,
                    step: 1,
                    fmt: of7
                },
            ),
            item(
                "Ringtone",
                "listen before choosing",
                Kind::Act(
                    |s, _| Nav::Push(Box::new(TonePicker::new(false, s.prefs.ringtone))),
                    |s, _| String::from(RINGTONES[s.prefs.ringtone as usize % RINGTONES.len()]),
                )
            ),
            item(
                "Message tone",
                "listen before choosing",
                Kind::Act(
                    |s, _| Nav::Push(Box::new(TonePicker::new(true, s.prefs.message_tone))),
                    |s, _| String::from(MESSAGE_TONES[s.prefs.message_tone as usize % MESSAGE_TONES.len()]),
                )
            ),
            item("Vibrate on ring", "", Kind::Toggle(|p| p.vibrate_on_ring, |p, v| p.vibrate_on_ring = v)),
            when(item("Keypad tones", "", Kind::Toggle(|p| p.keypad_tones, |p, v| p.keypad_tones = v)), loud, why),
        ],
    )
}

struct TonePicker {
    message: bool,
    list: List,
    playing: Option<(u32, u32)>,
}

impl TonePicker {
    fn new(message: bool, selected: u8) -> Self {
        let mut list = List::new(34);
        list.sel = selected as usize % RINGTONES.len();
        Self { message, list, playing: None }
    }
}

impl Screen for TonePicker {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        if self.list.key(k, RINGTONES.len()) {
            p.stop_sound();
            self.playing = None;
            return Nav::Stay;
        }
        match k {
            Key::SoftL => {
                p.stop_sound();
                self.playing = None;
                let kind = if self.message { SoundKind::Message } else { SoundKind::Ringtone };
                match Sound::for_prefs(kind, self.list.sel as u8, &sys.prefs) {
                    None => sys.say("Turn off silent mode and raise ring volume to listen."),
                    Some(s) if p.play_sound(s) => self.playing = Some((now, s.duration_ms())),
                    _ => sys.say("Audio is not available in this build."),
                }
            }
            Key::Ok => {
                if self.message {
                    sys.prefs.message_tone = self.list.sel as u8;
                } else {
                    sys.prefs.ringtone = self.list.sel as u8;
                }
                sys.changed();
                return Nav::Pop;
            }
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Listen", "Save", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, if self.message { "Message tone" } else { "Ringtone" }, P::DIM);
        let (names, descriptions, saved) = if self.message {
            (&MESSAGE_TONES, &MESSAGE_DESCRIPTIONS, sys.prefs.message_tone)
        } else {
            (&RINGTONES, &RING_DESCRIPTIONS, sys.prefs.ringtone)
        };
        let rows: Vec<Row> = names
            .iter()
            .enumerate()
            .map(|(i, name)| Row {
                title: name,
                sub: descriptions[i],
                accent: P::accent(),
                right: if i == saved as usize { "set" } else { "" },
            })
            .collect();
        let moving = self.list.draw(fb, cx, ui::BODY_Y + 30, ui::BODY_H - 70, &rows);
        let mut playing = false;
        if let Some((start, duration)) = self.playing {
            let elapsed = cx.now.wrapping_sub(start);
            if elapsed < duration {
                playing = true;
                text::draw(fb, 12, 262, "Playing preview", P::accent());
                fb.rect(12, 282, 216, 2, ui::SEAM);
                fb.rect(12, 282, (216 * elapsed / duration) as i32, 2, P::accent());
            } else {
                self.playing = None;
            }
        }
        if !playing {
            text::draw(fb, 12, 262, "Listen, then OK to save", P::DIM);
        }
        moving || playing
    }
}

fn date_time() -> Page {
    Page::new(
        "Date & time",
        alloc::vec![
            item("Automatic time", "from the network", Kind::Toggle(|p| p.auto_time, |p, v| p.auto_time = v)),
            when(
                item("Set date", "", Kind::Open(|| Box::new(SetWall::new(true)))),
                |p| !p.auto_time,
                "Turn off automatic time to set it by hand.",
            ),
            when(
                item("Set time", "", Kind::Open(|| Box::new(SetWall::new(false)))),
                |p| !p.auto_time,
                "Turn off automatic time to set it by hand.",
            ),
            item("Automatic time zone", "from the network", Kind::Toggle(|p| p.auto_zone, |p, v| p.auto_zone = v)),
            when(
                item(
                    "Time zone",
                    "",
                    Kind::Level {
                        get: |p| p.tz_offset_min as i32,
                        set: |p, v| p.tz_offset_min = v as i16,
                        min: -720,
                        max: 840,
                        step: 30,
                        fmt: tz
                    },
                ),
                |p| !p.auto_zone,
                "Turn off automatic time zone first.",
            ),
            item("24-hour clock", "", Kind::Toggle(|p| p.clock_24h, |p, v| p.clock_24h = v)),
            item(
                "Date format",
                "",
                Kind::Choice(
                    |p| p.date_format as usize,
                    |p, i| p.date_format = [DateFormat::Dmy, DateFormat::Mdy, DateFormat::Ymd][i],
                    &["31/12/2026", "12/31/2026", "2026-12-31"],
                ),
            ),
        ],
    )
}

fn network() -> Page {
    let radio = |p: &Prefs| !p.airplane;
    let why = "Airplane mode is on.";
    Page::new(
        "Network",
        alloc::vec![
            item("Airplane mode", "all radios off", Kind::Toggle(|p| p.airplane, |p, v| p.airplane = v)),
            when(item("Mobile data", "", Kind::Toggle(|p| p.mobile_data, |p, v| p.mobile_data = v)), radio, why),
            when(
                item(
                    "Data roaming",
                    "data outside your country",
                    Kind::Toggle(|p| p.data_roaming, |p, v| p.data_roaming = v)
                ),
                |p| !p.airplane && p.mobile_data,
                "Mobile data is off.",
            ),
            when(
                item(
                    "Network type",
                    "",
                    Kind::Choice(
                        |p| p.network_mode as usize,
                        |p, i| p.network_mode = [NetworkMode::Auto, NetworkMode::LteOnly, NetworkMode::Gsm][i],
                        &["4G/2G", "4G only", "2G only"],
                    ),
                ),
                radio,
                why,
            ),
            item(
                "SIM for calls",
                "",
                Kind::Choice(|p| p.call_sim as usize, |p, i| p.call_sim = i as u8, &["SIM 1", "SIM 2"])
            ),
            item(
                "SIM for data",
                "",
                Kind::Choice(|p| p.data_sim as usize, |p, i| p.data_sim = i as u8, &["SIM 1", "SIM 2"])
            ),
            when(item("Wi-Fi", "", Kind::Toggle(|p| p.wifi, |p, v| p.wifi = v)), radio, why),
            when(item("Bluetooth", "", Kind::Toggle(|p| p.bluetooth, |p, v| p.bluetooth = v)), radio, why),
            when(
                item("Hotspot", "share mobile data", Kind::Toggle(|p| p.hotspot, |p, v| p.hotspot = v)),
                |p| !p.airplane && p.mobile_data,
                "Hotspot needs mobile data.",
            ),
        ],
    )
}

fn calls() -> Page {
    Page::new(
        "Calls",
        alloc::vec![
            item("Call waiting", "", Kind::Toggle(|p| p.call_waiting, |p, v| p.call_waiting = v)),
            item(
                "Caller ID",
                "show my number",
                Kind::Choice(
                    |p| p.caller_id as usize,
                    |p, i| p.caller_id = [CallerId::Network, CallerId::Show, CallerId::Hide][i],
                    &["network", "show", "hide"],
                ),
            ),
            item("Any key answers", "", Kind::Toggle(|p| p.any_key_answer, |p, v| p.any_key_answer = v)),
            item("Auto redial", "when the line is busy", Kind::Toggle(|p| p.auto_redial, |p, v| p.auto_redial = v)),
        ],
    )
}

fn security() -> Page {
    Page::new(
        "Security",
        alloc::vec![
            item(
                "Phone lock",
                "PIN to unlock",
                Kind::Act(
                    |s, _| {
                        if s.prefs.phone_lock {
                            Nav::Push(Box::new(PinPad::new(PinStep::Disable)))
                        } else {
                            Nav::Push(Box::new(PinPad::new(PinStep::New)))
                        }
                    },
                    |s, _| String::from(if s.prefs.phone_lock { "on" } else { "off" }),
                ),
            ),
            when(
                item("Change PIN", "", Kind::Open(|| Box::new(PinPad::new(PinStep::Old)))),
                |p| p.phone_lock,
                "Turn on the phone lock first.",
            ),
            item(
                "Auto keylock",
                "lock keys when it sleeps",
                Kind::Toggle(|p| p.auto_keylock, |p, v| p.auto_keylock = v)
            ),
        ],
    )
}

fn battery() -> Page {
    Page::new(
        "Battery",
        alloc::vec![
            item(
                "Battery status",
                "",
                Kind::Act(
                    |_, _| Nav::Push(Box::new(BatteryScreen::new())),
                    |_, cx| match cx.battery.pct {
                        Some(v) => pct(v as i32),
                        None => String::from(">"),
                    }
                )
            ),
            item("Battery saver", "15 fps, calm motion, dim", Kind::Toggle(|p| p.saver, |p, v| p.saver = v)),
            item(
                "Auto saver at",
                "turns saver on when low",
                Kind::Level {
                    get: |p| p.auto_saver_pct as i32,
                    set: |p, v| p.auto_saver_pct = v as u8,
                    min: 0,
                    max: 50,
                    step: 5,
                    fmt: |v| if v == 0 { String::from("never") } else { pct(v) },
                },
            ),
            item(
                "Battery percent",
                "in the status bar",
                Kind::Toggle(|p| p.show_battery_pct, |p, v| p.show_battery_pct = v)
            ),
        ],
    )
}

// --------------------------------------------------------------- dialogs

/// "Are you sure?" in amber, because something is about to change.
pub struct Confirm {
    msg: &'static str,
    yes: &'static str,
    run: fn(&mut Sys),
    grow: Anim,
}

impl Confirm {
    pub fn new(msg: &'static str, yes: &'static str, run: fn(&mut Sys)) -> Self {
        let mut grow = Anim::new(0.0, 0.4, 0.25);
        grow.to(1.0);
        Confirm { msg, yes, run, grow }
    }
}

fn dialog(fb: &mut Framebuffer, cx: &Ctx, grow: &mut Anim, accent: [u8; 3], body: &str, note: &str) -> bool {
    let g = grow.at(cx.now, cx.policy);
    let h = (150.0 * g) as i32;
    let y = 170 - h / 2;
    ui::panel(fb, 14, y, W as i32 - 28, h, ui::SURFACE, 3);
    fb.rect(15, y, W as i32 - 30, 2, accent);
    if g > 0.8 {
        let cols = ((W as i32 - 28 - 20) / text::adv()) as usize;
        let n = text::wrap(Some(fb), 24, y + 14, cols, body, 0, 4, P::INK).min(4) as i32;
        let ny = (y + 18 + n * text::line()).max(y + 70);
        text::wrap(Some(fb), 24, ny, cols, note, 0, ((y + h - ny - 4) / text::line()).max(0) as usize, P::DIM);
    }
    grow.active()
}

impl Screen for Confirm {
    fn key(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        if matches!(k, Key::Ok | Key::SoftL) {
            (self.run)(sys);
        }
        Nav::Pop
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        (self.yes, "", "Cancel")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        dialog(fb, cx, &mut self.grow, P::decide(), self.msg, "")
    }
}

/// Set the date or the time by hand. Left/Right pick a field, Up/Down
/// change it, digits type it.
pub struct SetWall {
    date: bool,
    w: Option<WallTime>,
    field: usize,
    bump: Anim,
}

impl SetWall {
    pub fn new(date: bool) -> Self {
        SetWall { date, w: None, field: 0, bump: Anim::new(0.0, 0.3, 0.4) }
    }

    fn days_in(y: u16, m: u8) -> u8 {
        match m {
            2 => {
                if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 {
                    29
                } else {
                    28
                }
            }
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    fn step(&mut self, d: i32) {
        let Some(w) = &mut self.w else { return };
        if self.date {
            match self.field {
                0 => w.day = ((w.day as i32 - 1 + d).rem_euclid(Self::days_in(w.year, w.month) as i32) + 1) as u8,
                1 => w.month = ((w.month as i32 - 1 + d).rem_euclid(12) + 1) as u8,
                _ => w.year = (w.year as i32 + d).clamp(2000, 2099) as u16,
            }
            w.day = w.day.min(Self::days_in(w.year, w.month));
        } else {
            match self.field {
                0 => w.hour = (w.hour as i32 + d).rem_euclid(24) as u8,
                _ => w.minute = (w.minute as i32 + d).rem_euclid(60) as u8,
            }
            w.second = 0;
        }
    }

    fn fields(&self) -> usize {
        if self.date {
            3
        } else {
            2
        }
    }
}

/// Day of week (0 = Monday) from the date. 2000-01-01 was a Saturday.
pub fn weekday(w: &WallTime) -> u8 {
    let days = epoch_min(&WallTime { hour: 0, minute: 0, ..*w }) / 1440;
    ((days + 5) % 7) as u8
}

impl Screen for SetWall {
    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if self.w.is_none() {
            self.w = Some(p.wall());
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Up | Key::Down => {
                let d = if k == Key::Up { 1 } else { -1 };
                self.step(d);
                self.bump.kick(if d > 0 { -30.0 } else { 30.0 });
            }
            Key::Left => self.field = (self.field + self.fields() - 1) % self.fields(),
            Key::Right => self.field = (self.field + 1) % self.fields(),
            Key::Digit(n) => {
                if let Some(w) = &mut self.w {
                    let two = |v: u8| v % 10 * 10 + n;
                    match (self.date, self.field) {
                        (true, 0) => w.day = two(w.day).clamp(1, Self::days_in(w.year, w.month)),
                        (true, 1) => w.month = two(w.month).clamp(1, 12),
                        (true, _) => w.year = 2000 + (w.year % 10 * 10 + n as u16),
                        (false, 0) => w.hour = two(w.hour) % 24,
                        (false, _) => w.minute = two(w.minute) % 60,
                    }
                }
            }
            Key::Ok | Key::SoftL => {
                if let Some(mut w) = self.w {
                    w.weekday = weekday(&w);
                    if p.set_wall(w) {
                        sys.say(if self.date { "Date set." } else { "Time set." });
                    } else {
                        sys.say("This build cannot set the clock.");
                    }
                }
                return Nav::Pop;
            }
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Save", "", "Cancel")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let Some(w) = self.w else { return true };
        ui::title(fb, ui::BODY_Y + 6, if self.date { "Set date" } else { "Set time" }, P::DIM);
        let b = self.bump.at(cx.now, cx.policy) as i32 / 6;
        let mut parts: Vec<String> = Vec::new();
        let mut f = |v: u32, wdt: usize| {
            let mut s = String::new();
            let _ = write!(s, "{:0w$}", v, w = wdt);
            parts.push(s);
        };
        if self.date {
            f(w.day as u32, 2);
            f(w.month as u32, 2);
            f(w.year as u32 % 100, 2);
        } else {
            f(w.hour as u32, 2);
            f(w.minute as u32, 2);
        }
        let sep = if self.date { "/" } else { ":" };
        let n = parts.len();
        let sw = glyph::advance(2, sep) + 2;
        let total: i32 = parts.iter().map(|s| glyph::advance(2, s) + 2).sum::<i32>() + sw * (n as i32 - 1) - 2;
        let mut x = (wp_living::cells::COLS - total) / 2;
        let row = 14;
        for (i, s) in parts.iter().enumerate() {
            let on = i == self.field;
            glyph::text(fb, x, row + if on { b } else { 0 }, 2, s, if on { P::decide() } else { P::DIM });
            x += glyph::advance(2, s) + 2;
            if i < n - 1 {
                glyph::text(fb, x, row, 2, sep, ui::SEAM);
                x += sw;
            }
        }
        let mut wk = w;
        wk.weekday = weekday(&w);
        let hint = if self.date { ui::date_str(&wk, DateFormat::Dmy) } else { String::from("24-hour") };
        text::centred(fb, W as i32 / 2, 170, &hint, P::INK);
        text::centred(fb, W as i32 / 2, 196, "Left/Right field, Up/Down change", P::DIM);
        self.bump.active()
    }
}

#[derive(Clone, PartialEq, Eq)]
pub enum PinStep {
    /// Check the current PIN before changing it.
    Old,
    New,
    Repeat(String),
    /// Check the current PIN, then turn the lock off.
    Disable,
}

/// Four to eight digits, shown as cells that light up.
pub struct PinPad {
    step: PinStep,
    digits: String,
    shake: Anim,
}

impl PinPad {
    pub fn new(step: PinStep) -> Self {
        PinPad { step, digits: String::new(), shake: Anim::new(0.0, 0.35, 0.7) }
    }
}

/// Draw PIN dots as lit cells. Shared with the lock screen.
pub fn pin_dots(fb: &mut Framebuffer, cy: i32, n: usize, max: usize, shake: f32, accent: [u8; 3]) {
    let gap = 22;
    let x0 = (W as i32 - (max as i32 - 1) * gap) / 2 + shake as i32;
    for i in 0..max {
        let x = x0 + i as i32 * gap;
        if i < n {
            fb.rect(x - 6, cy - 6, 12, 12, accent);
            fb.add(x - 9, cy - 9, 18, 18, accent, 40);
        } else {
            fb.rect(x - 4, cy - 4, 8, 8, ui::SEAM);
        }
    }
}

impl Screen for PinPad {
    fn key(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Digit(d) if self.digits.len() < 8 => {
                self.digits.push((b'0' + d) as char);
                Nav::Stay
            }
            Key::SoftR => {
                if self.digits.pop().is_none() {
                    Nav::Pop
                } else {
                    Nav::Stay
                }
            }
            Key::End => Nav::Pop,
            Key::Ok | Key::SoftL => {
                let entered = core::mem::take(&mut self.digits);
                match self.step.clone() {
                    PinStep::Old | PinStep::Disable if entered != sys.prefs.lock_pin => {
                        self.shake.kick(900.0);
                        sys.say("Wrong PIN.");
                        Nav::Stay
                    }
                    PinStep::Old => Nav::Replace(Box::new(PinPad::new(PinStep::New))),
                    PinStep::Disable => {
                        sys.prefs.phone_lock = false;
                        sys.changed();
                        sys.say("Phone lock off.");
                        Nav::Pop
                    }
                    PinStep::New if entered.len() < 4 => {
                        self.shake.kick(900.0);
                        sys.say("Use 4 to 8 digits.");
                        Nav::Stay
                    }
                    PinStep::New => Nav::Replace(Box::new(PinPad::new(PinStep::Repeat(entered)))),
                    PinStep::Repeat(first) => {
                        if first == entered {
                            sys.prefs.lock_pin = first;
                            sys.prefs.phone_lock = true;
                            sys.changed();
                            sys.say("PIN set. The phone locks when it sleeps.");
                            Nav::Pop
                        } else {
                            sys.say("The PINs did not match. Try again.");
                            Nav::Replace(Box::new(PinPad::new(PinStep::New)))
                        }
                    }
                }
            }
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("OK", "", if self.digits.is_empty() { "Cancel" } else { "Del" })
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let t = match self.step {
            PinStep::Old | PinStep::Disable => "Current PIN",
            PinStep::New => "New PIN",
            PinStep::Repeat(_) => "Repeat the PIN",
        };
        ui::title(fb, ui::BODY_Y + 6, "Phone lock", P::DIM);
        text::centred(fb, W as i32 / 2, 100, t, P::INK);
        let s = self.shake.at(cx.now, cx.policy);
        self.shake.to(0.0);
        let s = libm::sinf(s / 40.0) * s / 60.0;
        pin_dots(fb, 150, self.digits.len(), self.digits.len().max(4), s, P::decide());
        text::centred(fb, W as i32 / 2, 200, "4 to 8 digits", P::DIM);
        self.shake.active()
    }
}

// ------------------------------------------------------------------- USB

fn usb_name(m: UsbMode) -> &'static str {
    match m {
        UsbMode::Charge => "Charge only",
        UsbMode::Files => "File transfer",
        UsbMode::Keyboard => "Keyboard (HID)",
        UsbMode::Mouse => "Mouse (HID)",
    }
}

/// Pick what the USB port does. HID modes need an explicit confirmation.
pub struct UsbScreen {
    list: List,
}

impl Default for UsbScreen {
    fn default() -> Self {
        Self::new()
    }
}

const USB_MODES: [(UsbMode, &str); 4] = [
    (UsbMode::Charge, "Only charge, no data"),
    (UsbMode::Files, "Browse the SD card from a PC"),
    (UsbMode::Keyboard, "Type on the computer with the keypad"),
    (UsbMode::Mouse, "Move the pointer with the arrows"),
];

impl UsbScreen {
    pub fn new() -> Self {
        UsbScreen { list: List::new(32) }
    }
}

impl Screen for UsbScreen {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if self.list.key(k, USB_MODES.len()) {
            return Nav::Stay;
        }
        match k {
            Key::Ok | Key::SoftL => {
                let m = USB_MODES[self.list.sel].0;
                if matches!(m, UsbMode::Keyboard | UsbMode::Mouse) {
                    return Nav::Push(Box::new(ConfirmHid::new(m)));
                }
                if p.set_usb_mode(m) {
                    sys.say(usb_name(m));
                } else {
                    sys.say("That USB mode is not available in this build yet.");
                }
                Nav::Stay
            }
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Select", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "USB", P::DIM);
        let rows: [Row; 4] = core::array::from_fn(|i| {
            let (m, sub) = USB_MODES[i];
            Row {
                title: usb_name(m),
                sub,
                accent: if matches!(m, UsbMode::Keyboard | UsbMode::Mouse) { P::decide() } else { P::accent() },
                right: if cx.usb == m { "*" } else { "" },
            }
        });
        let a = self.list.draw(fb, cx, ui::BODY_Y + 24, 4 * 32, &rows);
        text::wrap(Some(fb), 10, 196, (220 / text::adv()) as usize, "HID modes stay on only until you pick another mode or unplug.", 0, 4, P::DIM);
        a
    }
}

/// Amber: a person must decide. The phone is about to act as an input
/// device on whatever computer it is plugged into.
pub struct ConfirmHid {
    mode: UsbMode,
    grow: Anim,
}

impl ConfirmHid {
    pub fn new(mode: UsbMode) -> Self {
        let mut grow = Anim::new(0.0, 0.4, 0.25);
        grow.to(1.0);
        ConfirmHid { mode, grow }
    }
}

impl Screen for ConfirmHid {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Ok | Key::SoftL => {
                if p.set_usb_mode(self.mode) {
                    sys.say(if self.mode == UsbMode::Keyboard {
                        "Keyboard mode on. The keypad now types on the computer."
                    } else {
                        "Mouse mode on. Arrows move, OK clicks."
                    });
                } else {
                    sys.say("HID is not available in this build yet.");
                }
                Nav::Pop
            }
            _ => Nav::Pop,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Turn on", "", "Cancel")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let what = if self.mode == UsbMode::Keyboard { "a keyboard" } else { "a mouse" };
        let mut s = String::from("Act as ");
        s.push_str(what);
        s.push_str(" on the connected computer?");
        dialog(fb, cx, &mut self.grow, P::decide(), &s, "You can switch back in USB settings at any time.")
    }
}

// --------------------------------------------------------------- battery

pub struct BatteryScreen {
    fill: Anim,
}

impl Default for BatteryScreen {
    fn default() -> Self {
        Self::new()
    }
}

impl BatteryScreen {
    pub fn new() -> Self {
        BatteryScreen { fill: Anim::new(0.0, 0.8, 0.1) }
    }
}

impl Screen for BatteryScreen {
    fn key(&mut self, k: Key, sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::SoftL | Key::Ok => {
                sys.prefs.saver = !sys.prefs.saver;
                sys.changed();
                sys.say(if sys.prefs.saver {
                    "Battery saver on: calmer motion, 15 fps, dimmer screen."
                } else {
                    "Battery saver off."
                });
                Nav::Stay
            }
            Key::SoftR | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Saver", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Battery", P::DIM);
        let pct = cx.battery.pct;
        self.fill.to(pct.unwrap_or(0) as f32);
        let f = self.fill.at(cx.now, cx.policy);
        // A tall cell battery that fills on a spring.
        let (x0, y0, w, h) = (15, 7, 10, 22);
        let level = (f / 100.0 * (h - 2) as f32) as i32;
        for cy in y0..y0 + h {
            for cxl in x0..x0 + w {
                let edge = cy == y0 || cy == y0 + h - 1 || cxl == x0 || cxl == x0 + w - 1;
                let filled = cy >= y0 + h - 1 - level;
                let c = if edge {
                    P::DIM
                } else if filled {
                    if cx.battery.charging {
                        P::ember()
                    } else if f <= 15.0 {
                        P::DANGER
                    } else {
                        P::ok()
                    }
                } else {
                    P::DORMANT
                };
                fb.rect(cxl * 6, cy * 6, 5, 5, c);
            }
        }
        for cxl in x0 + 3..x0 + w - 3 {
            fb.rect(cxl * 6, (y0 - 1) * 6, 5, 5, P::DIM);
        }
        let mut s = String::new();
        match pct {
            Some(p) => {
                let _ = write!(s, "{}%", p);
            }
            None => s.push('?'),
        }
        glyph::text_centred(fb, 31, 1, &s, P::INK);
        let state = if cx.battery.charging {
            "charging"
        } else if pct.is_none() {
            "no fuel gauge in this build"
        } else {
            "on battery"
        };
        text::centred(fb, W as i32 / 2, 222, state, P::DIM);
        let saver = sys.prefs.saver;
        text::centred(
            fb,
            W as i32 / 2,
            240,
            if saver { "saver: on" } else { "saver: off" },
            if saver { P::ok() } else { P::DIM },
        );
        self.fill.active() || cx.policy == Policy::Full && cx.battery.charging
    }
}

// ----------------------------------------------------------- census

/// Debug page for docs/boot-flash-recovery.md: which stock signals arrive, from which task, and
/// how often. Loads on open; 5 reloads (so scrolling is not reset).
pub struct Census {
    reader: Option<crate::screens::reader::Reader>,
    reload: bool,
}

impl Default for Census {
    fn default() -> Self {
        Self::new()
    }
}

impl Census {
    pub fn new() -> Self {
        Census { reader: None, reload: true }
    }
}

impl Screen for Census {
    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if !self.reload {
            return;
        }
        self.reload = false;
        let mut body = String::from("5 = reload\n");
        body.push_str(
            &p.signal_census().unwrap_or_else(|| String::from("Not in this build: no stock OS underneath.")),
        );
        self.reader = Some(crate::screens::reader::Reader::new("Signal census", body.as_bytes()));
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        if k == Key::Digit(5) {
            self.reload = true;
            return Nav::Stay;
        }
        match &mut self.reader {
            Some(r) => r.key(k, sys, p, now),
            None => match k {
                Key::SoftR | Key::End => Nav::Pop,
                _ => Nav::Stay,
            },
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("", "Page", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        match &mut self.reader {
            Some(r) => r.draw(fb, cx, sys),
            None => false,
        }
    }
}

// ----------------------------------------------------------------- about

pub struct About {
    t0: Option<u32>,
    info: Option<DeviceInfo>,
}

impl Default for About {
    fn default() -> Self {
        Self::new()
    }
}

impl About {
    pub fn new() -> Self {
        About { t0: None, info: None }
    }
}

fn kb(v: u32) -> String {
    let mut s = String::new();
    if v >= 1024 * 1024 {
        let _ = write!(s, "{}.{} GB", v / 1048576, v % 1048576 * 10 / 1048576);
    } else if v >= 1024 {
        let _ = write!(s, "{} MB", v / 1024);
    } else {
        let _ = write!(s, "{} KB", v);
    }
    s
}

impl Screen for About {
    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if self.info.is_none() {
            self.info = Some(p.device_info());
        }
    }

    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::SoftR | Key::End | Key::Ok | Key::Left => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let t0 = *self.t0.get_or_insert(cx.now);
        let t = cx.now.wrapping_sub(t0) as f32 / 1000.0;
        glyph::text_centred(fb, 6, 1, "WEAVER", P::wire(0.5 + 0.2 * libm::sinf(t * 2.0)));
        text::centred(fb, W as i32 / 2, 80, VERSION, P::INK);
        let mut lines: Vec<(&str, String)> = Vec::new();
        if let Some(i) = &self.info {
            lines.push(("Model", i.model.clone()));
            if !i.base.is_empty() {
                lines.push(("Base", i.base.clone()));
            }
            if !i.network.is_empty() {
                lines.push(("Internet", i.network.clone()));
            }
            for (n, imei) in i.imei.iter().enumerate() {
                lines.push((if n == 0 { "IMEI 1" } else { "IMEI 2" }, imei.clone()));
            }
            for s in &i.sims {
                let mut v = String::new();
                if !s.present {
                    v.push_str("no SIM");
                } else {
                    v.push_str(s.operator.as_deref().unwrap_or("SIM"));
                    if let Some(n) = &s.number {
                        v.push(' ');
                        v.push_str(n);
                    }
                }
                lines.push((if s.slot == 0 { "SIM 1" } else { "SIM 2" }, v));
            }
            if let (Some(t), Some(f)) = (i.storage_total_kb, i.storage_free_kb) {
                let mut v = kb(f);
                v.push_str(" free of ");
                v.push_str(&kb(t));
                lines.push(("Storage", v));
            }
            if let Some(r) = i.ram_kb {
                lines.push(("RAM", kb(r)));
            }
        }
        for (n, (k, v)) in lines.iter().enumerate() {
            let y = 104 + n as i32 * (text::line() + 2);
            if y + text::line() > 266 {
                break;
            }
            let kw = text::draw(fb, 12, y, k, P::DIM);
            text::right(fb, W as i32 - 12, y, &text::fit(v, W as i32 - 12 - kw - 8), P::INK);
        }
        text::centred(fb, W as i32 / 2, 270, "Living Pixels UI - weave-core", ui::SEAM);
        cx.policy == Policy::Full
    }
}
