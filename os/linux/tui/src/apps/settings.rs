//! Settings: the pages of the older WeaverOS shell (os/shell settings.rs),
//! each wired to what Linux on this phone really does: sysfs for the
//! screen, keypad light and vibrator; AT commands for the radio and call
//! options; modem.conf for the modem service; the system clock and TZ.
//! Values live in <data>/settings.conf (prefs.rs); a dot marks
//! values changed from their defaults. Things this build cannot do yet say
//! why instead of pretending.

use super::setfx::*;
use super::{arrow, spawn, Field};
use crate::app::{Cx, Nav, Prefs, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::modem::Event;
use crate::motion::{tok, Anim};
use crate::theme::BASES;
use crate::ui::{self, List, BODY_H};

// ---------------------------------------------------------------- engine

pub enum Kind {
    Toggle(fn(&Prefs) -> bool, fn(&mut Prefs, bool)),
    Choice(fn(&Prefs) -> usize, fn(&mut Prefs, usize), &'static [&'static str]),
    Level { get: fn(&Prefs) -> i32, set: fn(&mut Prefs, i32), min: i32, max: i32, step: i32, fmt: fn(i32) -> String },
    Open(fn() -> Box<dyn Screen>),
    Act(fn(&mut Cx) -> Nav),
    /// a value to read (OK does nothing)
    Info(fn(&Cx) -> String),
}

pub struct Item {
    label: &'static str,
    sub: &'static str,
    kind: Kind,
    /// the settings.conf key, for the "changed" dot
    key: &'static str,
    /// side effect after a change
    then: Option<fn(&mut Cx)>,
    /// Some(reason) when it cannot be used now
    gate: Option<fn(&Cx) -> Option<&'static str>>,
    /// value shown on the right for Open / Act rows
    value: Option<fn(&Cx) -> String>,
}

pub(super) fn it(label: &'static str, sub: &'static str, key: &'static str, kind: Kind) -> Item {
    Item { label, sub, kind, key, then: None, gate: None, value: None }
}
impl Item {
    pub(super) fn then(mut self, f: fn(&mut Cx)) -> Self {
        self.then = Some(f);
        self
    }
    fn gate(mut self, f: fn(&Cx) -> Option<&'static str>) -> Self {
        self.gate = Some(f);
        self
    }
    pub(super) fn value(mut self, f: fn(&Cx) -> String) -> Self {
        self.value = Some(f);
        self
    }
}

pub struct Page {
    title: &'static str,
    items: Vec<Item>,
    list: List,
    armed: bool,
    /// each switch's thumb (0 off .. 1 on), gliding
    knobs: Vec<Anim>,
    started: bool,
}

impl Page {
    pub fn new(title: &'static str, items: Vec<Item>) -> Self {
        let mut list = List::new();
        list.n = items.len();
        let knobs = vec![Anim::frac(0.0, tok::SNAP); items.len()];
        Page { title, items, list, armed: false, knobs, started: false }
    }
    fn change(&mut self, cx: &mut Cx, dir: i32) -> Nav {
        let i = &self.items[self.list.sel];
        if let Some(why) = i.gate.and_then(|g| g(cx)) {
            cx.say(why);
            return Nav::Stay;
        }
        match &i.kind {
            Kind::Toggle(get, set) => {
                let v = !get(&cx.prefs);
                let set = *set;
                cx.set_prefs(|p| set(p, v));
            }
            Kind::Choice(get, set, names) => {
                let n = names.len() as i32;
                let v = (get(&cx.prefs) as i32 + if dir == 0 { 1 } else { dir }).rem_euclid(n) as usize;
                let set = *set;
                cx.set_prefs(|p| set(p, v));
            }
            Kind::Level { get, set, min, max, step, .. } => {
                if dir == 0 {
                    return Nav::Stay;
                }
                let v = (get(&cx.prefs) + dir * step).clamp(*min, *max);
                let set = *set;
                cx.set_prefs(|p| set(p, v));
            }
            Kind::Open(f) => return if dir >= 0 { Nav::Push(f()) } else { Nav::Stay },
            Kind::Act(f) => return if dir >= 0 { f(cx) } else { Nav::Stay },
            Kind::Info(_) => return Nav::Stay,
        }
        if let Some(t) = i.then {
            t(cx);
        }
        Nav::Stay
    }
}

fn pct(v: i32) -> String {
    format!("{v}%")
}

impl Screen for Page {
    fn title(&self) -> String {
        self.title.into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        let c = match self.items.get(self.list.sel).map(|i| &i.kind) {
            Some(Kind::Toggle(..)) => "Toggle",
            Some(Kind::Choice(..)) => "Change",
            Some(Kind::Level { .. }) => "\u{2190} \u{2192}",
            Some(Kind::Open(_)) => "Open",
            Some(Kind::Act(_)) => "OK",
            _ => "",
        };
        (String::new(), c.into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            match k {
                Key::Up | Key::Down => {
                    self.list.key(k);
                }
                Key::Left => return self.change(cx, -1),
                Key::Right => {
                    if matches!(self.items[self.list.sel].kind, Kind::Toggle(..) | Kind::Choice(..) | Kind::Level { .. }) {
                        return self.change(cx, 1);
                    }
                }
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => self.change(cx, 0),
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::Digit(d)) if d >= 1 && (d as usize) <= self.items.len() => {
                self.list.set(d as usize - 1);
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        let mut moving = self.list.advance(dt);
        for k in &mut self.knobs {
            moving |= k.advance(dt);
        }
        moving
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = cx.t;
        let _ = self.armed;
        for (k, r) in self.knobs.iter_mut().zip(&self.items) {
            if let Kind::Toggle(get, _) = r.kind {
                let on = get(&cx.prefs) as u8 as f64;
                if self.started {
                    k.set_target(on);
                } else {
                    k.snap(on);
                }
            }
        }
        self.started = true;
        let knobs = &self.knobs;
        let rows = &self.items;
        let changed: Vec<bool> = rows.iter().map(|i| !i.key.is_empty() && cx.cfg.is_set(i.key)).collect();
        let (m13, r11) = (&crate::gfx::assets::M13, &crate::gfx::assets::R11);
        self.list.draw(g, &t, ui::GUTTER, 2, W - 2 * ui::GUTTER, BODY_H - 4, 34, |g, i, y, sel| {
            let r = &rows[i];
            let off = r.gate.and_then(|f| f(cx)).is_some();
            // a row that cannot be used now: faint, a step stronger on the focus
            let ink = if !off { t.ink } else if sel { t.dim } else { t.faint };
            let lw = g.tx(m13, ui::CX0, y + 15, r.label, ink);
            if changed[i] {
                g.disc(ui::CX0 + lw + 5, y + 10, 2, t.accent_soft);
            }
            let sub: String = match (&r.kind, off) {
                (_, true) => r.gate.and_then(|f| f(cx)).unwrap_or("").into(),
                _ => r.sub.into(),
            };
            let right = ui::CX1;
            // a value written on the right: Choice and Info in M13, Open and
            // Act in R11 left of the chevron
            let text = match &r.kind {
                Kind::Choice(get, _, names) => {
                    let v = names[get(&cx.prefs).min(names.len() - 1)];
                    Some((if sel { format!("\u{2039} {v} \u{203a}") } else { v.to_string() }, m13, if sel { t.accent } else { t.ink }, right))
                }
                Kind::Info(f) => Some((f(cx), m13, t.ink, right)),
                Kind::Open(_) | Kind::Act(_) => r.value.map(|v| (v(cx), r11, t.dim, right - 10)),
                _ => None,
            };
            // room for the subtitle: what the value on the right leaves
            let rw = match &r.kind {
                Kind::Toggle(..) => ui::SWITCH_W + 4,
                Kind::Level { .. } => 64,
                _ => 0,
            };
            let mut sub_w = right - rw - 8 - ui::CX0;
            if let Some((v, f, c, x1)) = &text {
                // the value never runs into the label; centred in the row
                // when the subtitle has room beside it, else up on the
                // label's line so the subtitle keeps the row's width
                let room = x1 - (ui::CX0 + lw + 12);
                let v = if crate::gfx::tw(f, v) > room { crate::gfx::fit(f, v, room) } else { v.clone() };
                let vw = crate::gfx::tw(f, &v);
                let beside = sub.is_empty() || crate::gfx::tw(r11, &sub) + 8 + vw <= x1 - ui::CX0;
                g.tx_right(f, *x1, if beside { y + 21 } else { y + 15 }, &v, *c);
                sub_w = if beside { x1 - vw - 8 - ui::CX0 } else { x1 - ui::CX0 };
            }
            if !sub.is_empty() {
                g.tx_fit(r11, ui::CX0, y + 28, &sub, sub_w, t.dim);
            }
            match &r.kind {
                Kind::Toggle(..) => ui::switch(g, &t, right - ui::SWITCH_W, y + 9, knobs[i].value(), !off),
                Kind::Level { get, min, max, fmt, .. } => {
                    let v = get(&cx.prefs);
                    let s = fmt(v);
                    g.tx_right(m13, right, y + 15, &s, if sel { t.accent } else { t.ink });
                    ui::gauge(g, &t, right - 60, y + 21, 60, 4, (v - min) as f64 / (max - min).max(1) as f64, if off { t.faint } else { t.accent });
                }
                Kind::Open(_) | Kind::Act(_) => {
                    g.icon(right - 9, y + 10, &crate::gfx::assets::ICON_CHEVRON, if sel { t.accent } else { t.faint });
                }
                _ => {}
            }
        });
    }
}

// ---------------------------------------------------------------- effects

fn radio_off(cx: &Cx) -> Option<&'static str> {
    cx.prefs.airplane.then_some("Airplane mode is on")
}
fn data_off(cx: &Cx) -> Option<&'static str> {
    radio_off(cx).or((!cx.prefs.data).then_some("Mobile data is off"))
}
fn manual_time(cx: &Cx) -> Option<&'static str> {
    cx.prefs.auto_time.then_some("Automatic time is on")
}
fn no_pin(cx: &Cx) -> Option<&'static str> {
    cx.prefs.lock_pin.is_empty().then_some("Set a phone lock PIN first")
}

fn tz_fmt(v: i32) -> String {
    let s = if v < 0 { '-' } else { '+' };
    format!("UTC{s}{}:{:02}", v.abs() / 60, v.abs() % 60)
}
// ---------------------------------------------------------------- pages

pub fn main_page() -> Page {
    Page::new(
        "Settings",
        vec![
            it("Appearance", "theme, accent, mascot", "", Kind::Open(|| Box::new(super::appearance::Appearance::new()))).value(|cx| BASES[cx.look.base_idx()].name.into()),
            it("Display", "brightness, sleep, motion", "", Kind::Open(|| Box::new(display()))),
            it("Sound & vibration", "silent, vibration, volume", "", Kind::Open(|| Box::new(sound()))),
            it("Date & time", "clock, time zone, format", "", Kind::Open(|| Box::new(date_time()))),
            it("Network", "airplane, data, APN", "", Kind::Open(|| Box::new(network()))),
            it("Calls", "waiting, caller ID, answer", "", Kind::Open(|| Box::new(calls()))),
            it("Security", "phone lock, keylock", "", Kind::Open(|| Box::new(security()))),
            it("Battery", "saver, status", "", Kind::Open(|| Box::new(battery())))
                .value(|cx| cx.batt.0.map_or(String::new(), |p| format!("{p}%"))),
            it("Apps", "what apps may use: calls, SMS, mic, internet", "", Kind::Open(|| Box::new(super::appperms::AppPerms::new()))),
            it("Developer", "what an agent on a computer may do", "", Kind::Open(|| Box::new(developer())))
                .value(|cx| if cx.prefs.dev_shell { "shell on".into() } else { String::new() }),
            it("USB", "network, files, keyboard, mouse", "", Kind::Open(|| Box::new(Usb::new()))).value(|cx| usb_name(&cx.prefs.usb).into()),
            it("System update", "install now or later", "", Kind::Act(|cx| Nav::Push(Box::new(super::ota::OtaScreen::settings(cx))))).value(super::ota::summary),
            it("Auto update", "installs at night on the charger", "auto_update", Kind::Toggle(|p| p.auto_update, |p, v| p.auto_update = v)),
            it("About phone", "version, IMEI, storage", "", Kind::Open(|| Box::new(About::new()))),
            it("Hardware test", "vibration, lights, keys, screen", "", Kind::Open(|| Box::new(hardware()))),
            it("Operating system", "switch to the stock OS", "", Kind::Open(|| Box::new(super::ossel::OsSelect::new()))).value(|_| "WeaverOS".into()),
            it("Power", "lock, restart, power off", "", Kind::Act(|cx| cx.open("power", ""))),
            it("Reset settings", "every setting to its default", "", Kind::Open(|| Box::new(Confirm::new("Reset every setting?", reset_all)))),
        ],
    )
}

fn fx_shell(cx: &mut Cx) {
    let on = cx.prefs.dev_shell;
    crate::devsvc::audit(&cx.data, if on { "owner: Linux shell for agents ON" } else { "owner: Linux shell for agents off" });
    cx.say(if on { "Agents may run shell commands ($ in the bar)" } else { "Agent shell off" });
}

/// Settings > Developer: the scopes of devlink (devsvc.rs). The token is the
/// owner's; these say what an agent holding it may change.
fn developer() -> Page {
    Page::new(
        "Developer",
        vec![
            it("Agent link", "devlink on port 4760", "devlink", Kind::Toggle(|p| p.devlink, |p, v| p.devlink = v)),
            it("Agent link token", "for X-Token", "", Kind::Info(|cx| {
                std::fs::read_to_string(cx.path("devlink.token")).map_or("-".into(), |t| t.trim().to_string())
            })),
            it("Agent: calls & SMS", "dial, answer, send texts", "dev_comms", Kind::Toggle(|p| p.dev_comms, |p, v| p.dev_comms = v)),
            it("Agent: files", "write files on the card", "dev_files", Kind::Toggle(|p| p.dev_files, |p, v| p.dev_files = v)),
            it("Agent: Linux shell", "run commands; $ in the bar", "dev_shell", Kind::Toggle(|p| p.dev_shell, |p, v| p.dev_shell = v)).then(fx_shell),
            it("Agent: run tools", "run listed tools only", "dev_run", Kind::Toggle(|p| p.dev_run, |p, v| p.dev_run = v)),
            it("Shell log", "commands agents ran", "", Kind::Act(|cx| {
                let p = cx.path("devlink-shell.log");
                if p.exists() {
                    super::fview::open(&p, cx, None)
                } else {
                    cx.say("No commands yet");
                    Nav::Stay
                }
            })),
            it("Agent log", "everything agents changed", "", Kind::Act(|cx| {
                let p = cx.path("devlink.log");
                if p.exists() {
                    super::fview::open(&p, cx, None)
                } else {
                    cx.say("Nothing yet");
                    Nav::Stay
                }
            })),
        ],
    )
}

fn reset_all(cx: &mut Cx) {
    if let Err(e) = cx.cfg.reset_all() {
        cx.say(format!("Not reset: {e}"));
    }
    cx.prefs = cx.cfg.get().clone();
    cx.outbox.prefs = true;
    fx_look(cx);
    cx.apply_tz();
    cx.say("Settings reset");
}

fn display() -> Page {
    Page::new(
        "Display",
        vec![
            it("Brightness", "", "brightness", Kind::Level { get: |p| p.brightness as i32, set: |p, v| p.brightness = v as u32, min: 5, max: 100, step: 5, fmt: pct }).then(fx_look),
            it("Screen timeout", "screen off without keys", "timeout_s", Kind::Choice(
                |p| [15, 30, 60, 120, 300, 0].iter().position(|&t| t == p.timeout_s).unwrap_or(1),
                |p, i| p.timeout_s = [15, 30, 60, 120, 300, 0][i],
                &["15 s", "30 s", "1 min", "2 min", "5 min", "never"],
            )),
            it("Auto keylock", "lock the keys when it sleeps", "keylock", Kind::Toggle(|p| p.keylock, |p, v| p.keylock = v)),
            it("Keypad light", "", "keylight", Kind::Toggle(|p| p.keylight, |p, v| p.keylight = v)).then(fx_look),
            it("Reduce motion", "no slides, calmer lists", "calm", Kind::Toggle(|p| p.calm, |p, v| p.calm = v)),
            it("Battery percent", "in the status bar", "batt_pct", Kind::Toggle(|p| p.batt_pct, |p, v| p.batt_pct = v)),
        ],
    )
}

fn sound() -> Page {
    Page::new(
        "Sound & vibration",
        vec![
            it("Silent mode", "no buzz, no ring", "silent", Kind::Toggle(|p| p.silent, |p, v| p.silent = v)),
            it("Vibrate on ring", "", "vib_ring", Kind::Toggle(|p| p.vib_ring, |p, v| p.vib_ring = v)).gate(|cx| cx.prefs.silent.then_some("Silent mode is on")),
            it("Vibrate on keys", "a short buzz per key", "vib_keys", Kind::Toggle(|p| p.vib_keys, |p, v| p.vib_keys = v)).gate(|cx| cx.prefs.silent.then_some("Silent mode is on")),
            it("Alarm vibrates", "even when silent", "vib_alarm", Kind::Toggle(|p| p.vib_alarm, |p, v| p.vib_alarm = v)),
            it("Call volume", "earpiece, in calls", "call_vol", Kind::Level { get: |p| p.call_vol as i32, set: |p, v| p.call_vol = v as u32, min: 0, max: 7, step: 1, fmt: |v| v.to_string() }).then(fx_vol),
            it("Ringtone", "", "ring_tone", Kind::Choice(|p| p.ring_tone as usize, |p, i| p.ring_tone = i as u8, &crate::sound::RINGTONES)).then(fx_ring),
            it("Ring volume", "speaker", "ring_vol", Kind::Level { get: |p| p.ring_vol as i32, set: |p, v| p.ring_vol = v as u32, min: 0, max: 7, step: 1, fmt: |v| v.to_string() }).then(fx_ring),
            it("Message tone", "", "msg_tone", Kind::Choice(|p| p.msg_tone as usize, |p, i| p.msg_tone = i as u8, &crate::sound::MESSAGE_TONES)).then(fx_msg),
        ],
    )
}

fn date_time() -> Page {
    Page::new(
        "Date & time",
        vec![
            it("Automatic time", "from the network", "auto_time", Kind::Toggle(|p| p.auto_time, |p, v| p.auto_time = v)),
            it("Set date and time", "", "", Kind::Open(|| Box::new(SetClock::new()))).gate(manual_time).value(|cx| cx.hm()),
            it("Time zone", "", "tz_min", Kind::Level { get: |p| p.tz_min, set: |p, v| p.tz_min = v, min: -720, max: 840, step: 30, fmt: tz_fmt }).then(fx_tz),
            it("24-hour clock", "", "clock24", Kind::Toggle(|p| p.clock24, |p, v| p.clock24 = v)),
            it("Date format", "", "datefmt", Kind::Choice(|p| p.datefmt as usize, |p, i| p.datefmt = i as u8, &["31/12/2026", "12/31/2026", "2026-12-31"])),
        ],
    )
}

fn network() -> Page {
    Page::new(
        "Network",
        vec![
            it("Airplane mode", "radio off", "airplane", Kind::Toggle(|p| p.airplane, |p, v| p.airplane = v)).then(fx_airplane),
            it("SIM cards", "names, SIM 2, which SIM for what", "", Kind::Open(|| Box::new(super::simcards::page()))).value(super::simcards::summary),
            it("Mobile data", "", "data", Kind::Toggle(|p| p.data, |p, v| p.data = v)).then(fx_data).gate(radio_off),
            it("Data roaming", "data outside your country", "roaming", Kind::Toggle(|p| p.roaming, |p, v| p.roaming = v)).gate(data_off),
            it("Access point (APN)", "", "", Kind::Open(|| Box::new(Apn::new()))).value(|cx| cx.modem_conf_get("APN").unwrap_or_else(|| "default".into())),
            it("Network type", "4G/LTE beta (restarts modem)", "", Kind::Act(|cx| {
                if !cx.calls.is_empty() {
                    cx.say("End call first");
                    return Nav::Stay;
                }
                let next = cx.modem_conf_get("LTE").as_deref() != Some("1");
                if cx.modem_conf("LTE", if next { "1" } else { "0" }) {
                    if !cx.host {
                        spawn(&format!("{} restart", super::PHONED));
                    }
                    cx.say(if next { "4G/LTE beta on (restarting)" } else { "2G GSM/EDGE (restarting)" });
                } else {
                    cx.say("Could not save modem.conf");
                }
                Nav::Stay
            }))
            .value(|cx| {
                if cx.st.act == Some(7) {
                    "4G (LTE active)".into()
                } else if cx.modem_conf_get("LTE").as_deref() == Some("1") {
                    "4G/2G (LTE beta)".into()
                } else {
                    "2G (GSM/EDGE)".into()
                }
            })
            .gate(radio_off),
            it("Operators", "search the networks around", "", Kind::Act(|_| Nav::Push(Box::new(AtView::new("Operators", "AT+COPS=?", 180000))))).gate(radio_off),
            it("Network status", "signal, registration, data", "", Kind::Open(|| Box::new(super::data::Data::new()))),
            it("Restart modem", "after APN changes", "", Kind::Open(|| Box::new(Confirm::new("Restart the modem service?", |cx| {
                if !cx.host {
                    spawn(&format!("{} restart", super::PHONED));
                }
                cx.say("Modem restarting (about 30 s)");
            })))),
            it("Wi-Fi", "networks, password, status", "", Kind::Open(|| Box::new(super::wifi::Wifi::new()))).value(|_| super::wifi::state_text(&crate::wifi::bar_status())),
            it("Bluetooth", "", "", Kind::Info(|_| "no driver yet".into())),
        ],
    )
}

fn calls() -> Page {
    Page::new(
        "Calls",
        vec![
            it("Call waiting", "", "call_wait", Kind::Toggle(|p| p.call_wait, |p, v| p.call_wait = v)).then(fx_callwait).gate(radio_off),
            it("Caller ID", "show my number", "caller_id", Kind::Choice(|p| p.caller_id as usize, |p, i| p.caller_id = i as u8, &["network", "show", "hide"])).then(fx_clir),
            it("Any key answers", "", "any_key", Kind::Toggle(|p| p.any_key, |p, v| p.any_key = v)),
            it("Auto redial", "when the line is busy", "redial", Kind::Toggle(|p| p.redial, |p, v| p.redial = v)),
            it("Voicemail", "hold 1 in the dialler", "", Kind::Open(|| Box::new(super::callset::EditValue::number("Voicemail number", "voicemail", "your operator's voicemail number"))))
                .value(|_| crate::incall::voicemail().unwrap_or_else(|| "not set".into())),
            it("Speed dial", "hold 2-9 in the dialler", "", Kind::Open(|| Box::new(super::callset::SpeedDial::new()))),
            it("Quick replies", "reject a call with an SMS", "", Kind::Open(|| Box::new(super::callset::Replies::new()))),
            it("Call forwarding", "from the network", "", Kind::Open(|| Box::new(super::callset::Forwarding::new()))).gate(radio_off),
            it("Call barring", "needs the barring password", "", Kind::Open(|| Box::new(super::callset::Barring::new()))).gate(radio_off),
            it("Call log", "", "", Kind::Act(|cx| cx.open("calllog", ""))),
        ],
    )
}

fn security() -> Page {
    Page::new(
        "Security",
        vec![
            it("Phone lock", "PIN to unlock", "", Kind::Open(|| Box::new(PinSet::new()))).value(|cx| if cx.prefs.lock_pin.is_empty() { "off".into() } else { "on".into() }),
            it("Remove PIN", "", "", Kind::Open(|| Box::new(Confirm::new("Remove the phone lock PIN?", |cx| {
                cx.set_prefs(|p| p.lock_pin.clear());
                cx.say("Phone lock off");
            }))))
            .gate(no_pin),
            it("Auto keylock", "lock the keys when it sleeps", "keylock", Kind::Toggle(|p| p.keylock, |p, v| p.keylock = v)),
            it("Lock now", "", "", Kind::Act(|cx| cx.open("lock", ""))),
            it("SIM", "", "", Kind::Info(|cx| match cx.st.sim {
                Some(true) => "ready".into(),
                Some(false) => "PIN / missing".into(),
                None => "-".into(),
            })),
        ],
    )
}

fn battery() -> Page {
    Page::new(
        "Battery",
        vec![
            it("Level", "", "", Kind::Info(|cx| cx.batt.0.map_or("?".into(), |p| format!("{p}%")))),
            it("State", "", "", Kind::Info(|cx| if cx.batt.1 { "charging".into() } else { "on battery".into() })),
            it("Voltage", "", "", Kind::Info(|cx| {
                if cx.host {
                    return "3.86 V".into();
                }
                std::fs::read_to_string("/sys/class/power_supply/battery/voltage_now")
                    .ok()
                    .and_then(|s| s.trim().parse::<f64>().ok())
                    .map_or("?".into(), |uv| format!("{:.2} V", uv / 1e6))
            })),
            it("Battery saver", "dim, 15s sleep, no kbd light", "saver", Kind::Toggle(|p| p.saver, |p, v| p.saver = v)).then(fx_look),
            it("Auto saver at", "turns saver on when low", "auto_saver", Kind::Level {
                get: |p| p.auto_saver as i32,
                set: |p, v| p.auto_saver = v as u32,
                min: 0,
                max: 50,
                step: 5,
                fmt: |v| if v == 0 { "never".into() } else { pct(v) },
            }),
            it("Battery percent", "in the status bar", "batt_pct", Kind::Toggle(|p| p.batt_pct, |p, v| p.batt_pct = v)),
        ],
    )
}

fn hardware() -> Page {
    Page::new(
        "Hardware test",
        vec![
            it("Vibrate", "half a second", "", Kind::Act(|cx| {
                cx.snd.buzz(crate::app::VIB_HZ, 500);
                Nav::Stay
            })),
            it("Torch blink", "flash LED three times", "", Kind::Act(|cx| {
                if !cx.host {
                    spawn("for i in 1 2 3; do echo 1 > /sys/class/leds/white:flash/brightness; sleep 0.2; echo 0 > /sys/class/leds/white:flash/brightness; sleep 0.2; done");
                }
                Nav::Stay
            })),
            it("Key light blink", "", "", Kind::Act(|cx| {
                if !cx.host {
                    let back = if cx.prefs.keylight && !cx.prefs.saver { 15 } else { 0 };
                    spawn(&format!("L=/sys/class/leds/white:kbd_backlight/brightness; for i in 1 2 3; do echo 0 > $L; sleep 0.2; echo 15 > $L; sleep 0.2; done; echo {back} > $L"));
                }
                Nav::Stay
            })),
            it("Keypad", "shows each key", "", Kind::Open(|| Box::new(KeyTest::new()))),
            it("Screen colours", "OK for the next", "", Kind::Open(|| Box::new(Colours(0)))),
            it("Modem AT", "type a command", "", Kind::Open(|| Box::new(AtPrompt::new()))),
        ],
    )
}

// ---------------------------------------------------------------- confirm

pub struct Confirm {
    q: &'static str,
    f: fn(&mut Cx),
}
impl Confirm {
    pub fn new(q: &'static str, f: fn(&mut Cx)) -> Self {
        Confirm { q, f }
    }
}
impl Screen for Confirm {
    fn title(&self) -> String {
        "Confirm".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Yes".into(), "No".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) => {
                (self.f)(cx);
                Nav::Pop
            }
            Ev::Press(Key::SoftR) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 10, 90, W - 20, 70, "");
        g.text_center(W / 2, 112, self.q, t.ink);
        g.text_center(W / 2, 134, "OK: yes   right key: no", t.dim);
    }
}

// ---------------------------------------------------------------- USB

pub use crate::usbbanner::{usb_name, USB_MODES};
pub const USBMODE: &str = "/bin/usbmode";

pub struct Usb {
    list: List,
    armed: Option<usize>,
    pending: Option<(String, String, std::sync::mpsc::Receiver<Result<(), String>>)>,
}
impl Usb {
    pub fn new() -> Self {
        let mut list = List::new();
        list.n = USB_MODES.len();
        Usb { list, armed: None, pending: None }
    }
}
impl Screen for Usb {
    fn title(&self) -> String {
        "USB".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.pending.is_some() {
            return (String::new(), "Wait".into(), "Back".into());
        }
        (String::new(), if self.armed.is_some() { "Sure?".into() } else { "Select".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        let cur = USB_MODES.iter().position(|m| m.0 == cx.prefs.usb).unwrap_or(0);
        self.list.set(cur);
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        let done = self.pending.as_ref().and_then(|(_, _, rx)| rx.try_recv().ok());
        if let Some(res) = done {
            let Some((id, name, _)) = self.pending.take() else { return Nav::Stay };
            match res {
                Ok(()) => {
                    cx.set_prefs(|p| p.usb = id.clone());
                    cx.say(format!("USB: {name}"));
                    if matches!(id.as_str(), "keyboard" | "mouse") {
                        return Nav::Push(Box::new(super::usbhid::Hid::new(id == "mouse")));
                    }
                }
                Err(e) => cx.say(e),
            }
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Ev::Press(Key::SoftR) = e {
            return Nav::Pop;
        }
        if self.pending.is_some() {
            return Nav::Stay;
        }
        if let Some(k) = arrow(e) {
            self.list.key(k);
            self.armed = None;
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                let i = self.list.sel;
                let (id, name, _) = USB_MODES[i];
                // charge drops the PC link, files takes the card (and the
                // modem, which runs from it) away from the phone: ask twice
                if matches!(id, "charge" | "files") && cx.prefs.usb != id && self.armed != Some(i) {
                    self.armed = Some(i);
                    cx.say(if id == "files" { "Calls stop while the PC has the card" } else { "This ends the USB link to the PC" });
                    return Nav::Stay;
                }
                self.armed = None;
                if !cx.host && !std::path::Path::new(USBMODE).exists() {
                    cx.say("USB modes come with the next image");
                    return Nav::Stay;
                }
                if !cx.host {
                    // Run `/bin/usbmode` off the UI thread so slow gadget/modem
                    // transitions never trigger the launcher's 5 s HANG_MS kill.
                    let (tx, rx) = std::sync::mpsc::channel();
                    let arg = id.to_string();
                    let _ = std::thread::Builder::new().name("usbmode".into()).stack_size(256 * 1024).spawn(move || {
                        let res = match std::process::Command::new(USBMODE).arg(&arg).output() {
                            Ok(o) if o.status.success() => Ok(()),
                            Ok(o) => Err(format!("usbmode: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("failed"))),
                            Err(e) => Err(format!("usbmode: {e}")),
                        };
                        let _ = tx.send(res);
                    });
                    self.pending = Some((id.into(), name.into(), rx));
                    cx.say(format!("Switching to {name}..."));
                    return Nav::Stay;
                }
                cx.set_prefs(|p| p.usb = id.into());
                cx.say(format!("USB: {name}"));
                match id {
                    "keyboard" | "mouse" => Nav::Push(Box::new(super::usbhid::Hid::new(id == "mouse"))),
                    _ => Nav::Stay,
                }
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = cx.t;
        let cur = cx.prefs.usb.clone();
        let armed = self.armed;
        self.list.draw(g, &t, 0, 2, W - 4, 5 * 30, 30, |g, i, y, _| {
            let (id, name, sub) = USB_MODES[i];
            let on = id == cur;
            g.rbox(8, y + 9, 10, 10, if on { t.accent } else { t.dim });
            if on {
                g.fill(11, y + 12, 4, 4, t.accent);
            }
            g.text(26, y + 5, name, if armed == Some(i) { t.warn } else { t.ink });
            g.text_fit(26, y + 17, if armed == Some(i) { "press OK again to switch" } else { sub }, 33, t.dim);
        });
        let y = 5 * 30 + 12;
        ui::panel(g, &t, 4, y, W - 8, 52, "now");
        let online = std::fs::read_to_string("/sys/class/power_supply/charger/online").map(|s| s.trim() == "1").unwrap_or(cx.host);
        ui::state(g, &t, 12, y + 12, Some(online), if online { "cable in" } else { "no cable" });
        g.text(12, y + 28, &format!("mode: {}", usb_name(&cur)), t.dim);
    }
}

// ---------------------------------------------------------------- about

pub struct About {
    ids: Vec<(u32, &'static str)>,
    vals: Vec<(&'static str, String)>,
    top: usize,
}
fn read(p: &str) -> String {
    std::fs::read_to_string(p).unwrap_or_default().trim().to_string()
}
fn storage(path: &str) -> String {
    let c = std::ffi::CString::new(path).unwrap();
    let mut s: libc::statvfs = unsafe { std::mem::zeroed() };
    if unsafe { libc::statvfs(c.as_ptr(), &mut s) } != 0 {
        return "-".into();
    }
    let gb = |b: u64| b as f64 / 1073741824.0;
    let bs = s.f_frsize as u64;
    format!("{:.1} of {:.1} GB free", gb(s.f_bavail as u64 * bs), gb(s.f_blocks as u64 * bs))
}
impl About {
    pub fn new() -> Self {
        About { ids: Vec::new(), vals: Vec::new(), top: 0 }
    }
    fn set(&mut self, k: &'static str, v: String) {
        match self.vals.iter_mut().find(|x| x.0 == k) {
            Some(x) => x.1 = v,
            None => self.vals.push((k, v)),
        }
    }
}
impl Screen for About {
    fn title(&self) -> String {
        "About phone".into()
    }
    fn enter(&mut self, cx: &mut Cx) {
        let mut u: libc::utsname = unsafe { std::mem::zeroed() };
        unsafe { libc::uname(&mut u) };
        let rel = unsafe { std::ffi::CStr::from_ptr(u.release.as_ptr()) }.to_string_lossy().into_owned();
        self.vals.clear();
        self.set("Model", "itel IT9220 (UMS9117)".into());
        self.set("WeaverOS", format!("wtui {} on Linux", env!("CARGO_PKG_VERSION")));
        self.set("Kernel", rel);
        for (k, cmd) in [("IMEI", "AT+CGSN"), ("Modem", "AT+CGMR"), ("Number", "AT+CNUM"), ("IMSI", "AT+CIMI")] {
            self.set(k, "...".into());
            let id = cx.at(cmd, 5000);
            self.ids.push((id, k));
        }
        self.set("Card", storage("/sdcard"));
        let mem = read("/proc/meminfo");
        let kb = |n: &str| mem.lines().find(|l| l.starts_with(n)).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0);
        self.set("RAM", format!("{} of {} MB free", kb("MemAvailable:") / 1024, kb("MemTotal:") / 1024));
        let up = read("/proc/uptime").split('.').next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
        self.set("Up", format!("{}h {:02}m", up / 3600, up / 60 % 60));
        self.set("Network", format!("{} {}", cx.st.oper, cx.st.radio()));
        self.set("Battery", format!("{}%{}", cx.batt.0.unwrap_or(0), if cx.batt.1 { " charging" } else { "" }));
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        if let Event::Done(id, ok, txt) = e {
            if let Some(p) = self.ids.iter().position(|x| x.0 == *id) {
                let k = self.ids.remove(p).1;
                let v = if *ok {
                    let l = txt.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim().to_string();
                    let l = l.split_once(':').map(|x| x.1.trim().to_string()).unwrap_or(l);
                    let l = if k == "Number" { l.split('"').nth(3).unwrap_or(&l).to_string() } else { l };
                    if l.is_empty() { "-".into() } else { l.trim_matches('"').to_string() }
                } else {
                    "-".into()
                };
                self.set(k, v);
            }
        }
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        match (arrow(e), e) {
            (Some(Key::Up), _) => self.top = self.top.saturating_sub(1),
            (Some(Key::Down), _) => self.top = (self.top + 1).min(self.vals.len().saturating_sub(1)),
            (_, Ev::Press(Key::SoftR)) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.text_big(12, 8, "WeaverOS", t.accent);
        g.text(12, 26, "on Linux, for the itel IT9220", t.dim);
        g.hline(8, 40, W - 16, t.line);
        for (i, (k, v)) in self.vals.iter().skip(self.top).take(18).enumerate() {
            let y = 48 + 14 * i as i32;
            g.text(12, y, k, t.dim);
            g.text_fit(76, y, v, 26, t.ink);
        }
    }
}

// ---------------------------------------------------------------- AT

/// Send one AT command and show the answer.
pub struct AtView {
    title: &'static str,
    cmd: String,
    ms: u64,
    id: u32,
    lines: Vec<String>,
    top: usize,
}
impl AtView {
    pub fn new(title: &'static str, cmd: &str, ms: u64) -> Self {
        AtView { title, cmd: cmd.into(), ms, id: 0, lines: vec!["asking the modem...".into()], top: 0 }
    }
}
impl Screen for AtView {
    fn title(&self) -> String {
        self.title.into()
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.id == 0 {
            self.id = cx.at(&self.cmd, self.ms);
        }
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        if let Event::Done(id, ok, txt) = e {
            if *id == self.id {
                let mut l: Vec<String> = Vec::new();
                for s in txt.lines() {
                    // +COPS=? answers one line of (stat,"long","short","num",act) groups
                    for part in s.split("),(") {
                        l.extend(super::msgs::wrap(part.trim_matches(|c| c == '(' || c == ')'), 38));
                    }
                }
                if !*ok {
                    l.insert(0, "error:".into());
                }
                if l.is_empty() {
                    l.push("OK".into());
                }
                self.lines = l;
            }
        }
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        match (arrow(e), e) {
            (Some(Key::Up), _) => self.top = self.top.saturating_sub(1),
            (Some(Key::Down), _) => self.top = (self.top + 1).min(self.lines.len().saturating_sub(1)),
            (_, Ev::Press(Key::SoftR)) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.text(6, 6, &self.cmd, t.accent);
        for (i, l) in self.lines.iter().skip(self.top).take(25).enumerate() {
            g.text(6, 22 + 10 * i as i32, l, t.ink);
        }
    }
}

/// Type an AT command (multi-tap, 123 by default for the digits and +).
pub struct AtPrompt {
    f: Field,
}
impl AtPrompt {
    pub fn new() -> Self {
        let mut f = Field::new(crate::t9::Mode::Upper, 60);
        f.s = "AT+".into();
        AtPrompt { f }
    }
}
impl Screen for AtPrompt {
    fn title(&self) -> String {
        "Modem AT".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (self.f.tap.label().into(), "Send".into(), "Del".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) => Nav::Push(Box::new(AtView::new("Modem AT", &self.f.s, 30000))),
            Ev::Press(Key::SoftL) => {
                self.f.key(Ev::Press(Key::Hash));
                Nav::Stay
            }
            Ev::Press(Key::SoftR) if self.f.s.is_empty() => Nav::Pop,
            _ => {
                self.f.key(e);
                Nav::Stay
            }
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 4, 30, W - 8, 30, "command");
        self.f.draw(g, t, 12, 42, 36, super::blink());
        g.text(12, 76, "* symbols (+ = ? \" ,)  # case", t.dim);
        g.text(12, 90, "e.g. AT+CSQ  AT+CREG?  AT+COPS?", t.dim);
    }
}

// ---------------------------------------------------------------- APN

pub struct Apn {
    f: Field,
}
impl Apn {
    pub fn new() -> Self {
        Apn { f: Field::new(crate::t9::Mode::Lower, 60) }
    }
}
impl Screen for Apn {
    fn title(&self) -> String {
        "APN".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (self.f.tap.label().into(), "Save".into(), if self.f.s.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.f.s.is_empty() {
            self.f.s = cx.modem_conf_get("APN").unwrap_or_else(|| if cx.st.apn.is_empty() { "internet".into() } else { cx.st.apn.clone() });
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) if !self.f.s.trim().is_empty() => {
                let ok = cx.modem_conf("APN", self.f.s.trim());
                cx.say(if ok { "Saved: restart the modem to use it" } else { "Cannot save" });
                Nav::Pop
            }
            Ev::Press(Key::SoftL) => {
                self.f.key(Ev::Press(Key::Hash));
                Nav::Stay
            }
            Ev::Press(Key::SoftR) if self.f.s.is_empty() => Nav::Pop,
            _ => {
                self.f.key(e);
                Nav::Stay
            }
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 4, 30, W - 8, 30, "access point name");
        self.f.draw(g, t, 12, 42, 36, super::blink());
        g.text(12, 76, "1 for . - /    # case", t.dim);
        g.text(12, 90, &format!("network says: {}", if cx.st.apn.is_empty() { "-" } else { &cx.st.apn }), t.dim);
    }
}

// ---------------------------------------------------------------- clock

pub struct SetClock {
    v: [i32; 5], // y m d h min
    f: usize,
}
impl SetClock {
    pub fn new() -> Self {
        let t = unsafe { libc::time(std::ptr::null_mut()) };
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        unsafe { libc::localtime_r(&t, &mut tm) };
        SetClock { v: [tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min], f: 3 }
    }
}
impl Screen for SetClock {
    fn title(&self) -> String {
        "Set time".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Set".into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        const LIM: [(i32, i32); 5] = [(2024, 2099), (1, 12), (1, 31), (0, 23), (0, 59)];
        let (lo, hi) = LIM[self.f];
        match (arrow(e), e) {
            (Some(Key::Left), _) => self.f = (self.f + 4) % 5,
            (Some(Key::Right), _) => self.f = (self.f + 1) % 5,
            (Some(Key::Up), _) => self.v[self.f] = if self.v[self.f] >= hi { lo } else { self.v[self.f] + 1 },
            (Some(Key::Down), _) => self.v[self.f] = if self.v[self.f] <= lo { hi } else { self.v[self.f] - 1 },
            (_, Ev::Press(Key::Digit(d))) => {
                let n = if self.f == 0 { (self.v[0] % 1000) * 10 + d as i32 } else { (self.v[self.f] % 10) * 10 + d as i32 };
                if (lo..=hi).contains(&n) || self.f == 0 {
                    self.v[self.f] = n;
                }
            }
            (_, Ev::Press(Key::Ok)) => {
                let mut tm: libc::tm = unsafe { std::mem::zeroed() };
                tm.tm_year = self.v[0] - 1900;
                tm.tm_mon = self.v[1] - 1;
                tm.tm_mday = self.v[2];
                tm.tm_hour = self.v[3];
                tm.tm_min = self.v[4];
                tm.tm_isdst = -1;
                let t = unsafe { libc::mktime(&mut tm) };
                if cx.host || crate::rtc::set_clock(t as i64, true) {
                    cx.say("Time set");
                    return Nav::Pop;
                }
                cx.say("Cannot set the clock");
            }
            (_, Ev::Press(Key::SoftR)) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let parts = [format!("{:04}", self.v[0]), format!("{:02}", self.v[1]), format!("{:02}", self.v[2]), format!("{:02}", self.v[3]), format!("{:02}", self.v[4])];
        let xs = [20, 68, 96, 140, 168];
        g.text(20, 40, "date", t.dim);
        g.text(140, 40, "time", t.dim);
        for (i, p) in parts.iter().enumerate() {
            let sel = i == self.f;
            g.text_big(xs[i], 56, p, if sel { t.accent } else { t.ink });
            if sel {
                g.fill(xs[i], 74, 8 * p.len() as i32, 2, t.accent);
            }
        }
        g.text_big(52, 56, "-", t.dim);
        g.text_big(84, 56, "-", t.dim);
        g.text_big(158, 56, ":", t.dim);
        g.text(20, 96, "left/right field, up/down or digits", t.dim);
    }
}

// ---------------------------------------------------------------- PIN

pub struct PinSet {
    first: Option<String>,
    s: String,
}
impl PinSet {
    pub fn new() -> Self {
        PinSet { first: None, s: String::new() }
    }
}
impl Screen for PinSet {
    fn title(&self) -> String {
        "Phone lock".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "OK".into(), if self.s.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Digit(d)) if self.s.len() < 8 => self.s.push((b'0' + d) as char),
            Ev::Press(Key::SoftR) => {
                if self.s.pop().is_none() {
                    return Nav::Pop;
                }
            }
            Ev::Press(Key::Ok) if self.s.len() >= 4 => match self.first.take() {
                None => {
                    self.first = Some(std::mem::take(&mut self.s));
                }
                Some(f) if f == self.s => {
                    let pin = std::mem::take(&mut self.s);
                    cx.set_prefs(|p| p.lock_pin = pin);
                    cx.say("Phone lock on");
                    return Nav::Pop;
                }
                Some(_) => {
                    self.s.clear();
                    cx.say("The PINs differ, start again");
                }
            },
            Ev::Press(Key::Ok) => cx.say("4 to 8 digits"),
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.text_center(W / 2, 50, if self.first.is_none() { "new PIN (4-8 digits)" } else { "the same PIN again" }, t.ink);
        let n = self.s.len() as i32;
        let w = 8.max(n) * 16;
        for i in 0..8.max(n) {
            let x = W / 2 - w / 2 + i * 16;
            if i < n {
                g.rfill(x + 3, 78, 10, 10, t.accent);
            } else {
                g.rbox(x + 3, 78, 10, 10, t.faint);
            }
        }
        g.text_center(W / 2, 110, "asked on the lock screen", t.dim);
    }
}

// ---------------------------------------------------------------- tests

pub struct KeyTest {
    seen: Vec<String>,
}
impl KeyTest {
    pub fn new() -> Self {
        KeyTest { seen: Vec::new() }
    }
}
impl Screen for KeyTest {
    fn title(&self) -> String {
        "Keypad test".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), String::new(), "hold: back".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Ev::Long(Key::SoftR) = e {
            return Nav::Pop;
        }
        if let Ev::Press(k) | Ev::Long(k) = e {
            let s = format!("{}{:?}", if matches!(e, Ev::Long(_)) { "hold " } else { "" }, k);
            self.seen.insert(0, s);
            self.seen.truncate(20);
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.text(8, 6, "press any key", t.dim);
        for (i, s) in self.seen.iter().enumerate() {
            g.text(8, 22 + 12 * i as i32, s, if i == 0 { t.accent } else { t.ink });
        }
    }
}

pub struct Colours(usize);
impl Screen for Colours {
    fn title(&self) -> String {
        "Screen".into()
    }
    fn bare(&self) -> bool {
        true
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) | Ev::Press(Key::Right) => self.0 = (self.0 + 1) % 6,
            Ev::Press(Key::SoftR) | Ev::Press(Key::Left) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, _cx: &Cx) {
        let c = [0xff0000, 0x00ff00, 0x0000ff, 0xffffff, 0x000000, 0x808080][self.0];
        g.fill(0, 0, W, crate::gfx::H, c);
        if self.0 == 5 {
            for i in 0..16 {
                g.fill(i * 15, 0, 15, crate::gfx::H, (i as u32 * 17) * 0x010101);
            }
        }
    }
}
