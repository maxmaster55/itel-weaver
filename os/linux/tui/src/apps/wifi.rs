//! Settings > Wi-Fi: on/off, the networks around (scan), connect with a
//! typed password, forget, and what the link is doing now. The work is
//! done by `wcnd` (docs/connectivity.md); this screen only talks to it (crate::wifi),
//! on a thread so a slow answer never stalls the interface.

use super::{arrow, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H};
use crate::wifi::{self, Net, Status};
use std::sync::{Arc, Mutex};

type Cell<T> = Arc<Mutex<Option<T>>>;

fn take<T>(c: &mut Option<Cell<T>>) -> Option<T> {
    let v = c.as_ref()?.lock().ok()?.take();
    if v.is_some() {
        *c = None;
    }
    v
}

pub struct Wifi {
    list: List,
    st: Status,
    nets: Vec<Net>,
    scanning: bool,
    poll: f64,
    st_job: Option<Cell<Status>>,
    res_job: Option<Cell<Result<(bool, Vec<Net>), String>>>,
    act_job: Option<Cell<Result<(), String>>>,
    starting: f64,
}

impl Wifi {
    pub fn new() -> Self {
        Wifi { list: List::new(), st: Status::default(), nets: Vec::new(), scanning: false, poll: 0.0, st_job: None, res_job: None, act_job: None, starting: 0.0 }
    }
    fn rows(&self) -> usize {
        1 + self.nets.len()
    }
    fn do_scan(&mut self) {
        self.scanning = true;
        self.act_job = Some(wifi::bg(wifi::scan));
    }
}

/// Text for a state word.
pub fn state_text(s: &Status) -> String {
    match s.state.as_str() {
        "connected" => format!("Connected to {}", s.ssid),
        "connecting" => format!("Joining {}", s.ssid),
        "handshake" => "Checking the password".into(),
        "dhcp" => "Getting an address".into(),
        "scanning" => "Looking for networks".into(),
        "idle" => "Not connected".into(),
        _ => "Off".into(),
    }
}

impl Screen for Wifi {
    fn title(&self) -> String {
        "Wi-Fi".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        let ok = if self.list.sel == 0 {
            if self.st.running { "Turn off" } else { "Turn on" }
        } else {
            match self.nets.get(self.list.sel - 1) {
                Some(n) if self.st.connected() && n.ssid == self.st.ssid => "Options",
                Some(n) if n.saved => "Connect",
                Some(_) => "Join",
                None => "",
            }
        };
        (if self.st.running { "Scan".into() } else { String::new() }, ok.into(), "Back".into())
    }
    fn enter(&mut self, _cx: &mut Cx) {
        self.st_job = Some(wifi::bg(wifi::status));
        self.res_job = Some(wifi::bg(wifi::results));
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::SoftL) if self.st.running => {
                self.do_scan();
                cx.say("Scanning");
                Nav::Stay
            }
            Ev::Press(Key::Ok) if self.list.sel == 0 => {
                if cx.host {
                    cx.say("Wi-Fi works on the phone only");
                    return Nav::Stay;
                }
                let on = !self.st.running;
                if on && !std::path::Path::new(wifi::WCND).exists() {
                    cx.say("wcnd is missing on the card");
                    return Nav::Stay;
                }
                std::thread::spawn(move || wifi::set_on(on));
                if on {
                    self.starting = 20.0;
                    cx.say("Starting Wi-Fi (about 15 s)");
                } else {
                    self.nets.clear();
                    self.list.n = 1;
                    self.st = Status::default();
                    cx.say("Wi-Fi off");
                }
                Nav::Stay
            }
            Ev::Press(Key::Ok) => {
                let Some(n) = self.nets.get(self.list.sel - 1).cloned() else { return Nav::Stay };
                if !n.supported() {
                    cx.say(format!("{} networks are not supported", n.sec.to_uppercase()));
                    return Nav::Stay;
                }
                if self.st.connected() && n.ssid == self.st.ssid {
                    return Nav::Push(Box::new(Options { ssid: n.ssid, list: { let mut l = List::new(); l.n = 2; l } }));
                }
                if n.sec == "wpa2" && !n.saved {
                    return Nav::Push(Box::new(Password::new(n.ssid)));
                }
                let s = n.ssid.clone();
                self.act_job = Some(wifi::bg(move || wifi::connect(&s, None)));
                cx.say(format!("Joining {}", n.ssid));
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if let Some(s) = take(&mut self.st_job) {
            if s.running {
                self.starting = 0.0;
            }
            self.st = s;
        }
        if let Some(r) = take(&mut self.res_job) {
            if let Ok((done, v)) = r {
                if done || !v.is_empty() {
                    self.nets = v;
                }
                if done {
                    self.scanning = false;
                }
            }
            self.list.n = self.rows();
            self.list.set(self.list.sel);
        }
        if let Some(r) = take(&mut self.act_job) {
            if let Err(e) = r {
                self.scanning = false;
                cx.say(e);
            }
        }
        self.poll -= 0.25;
        self.starting = (self.starting - 0.25).max(0.0);
        if self.poll <= 0.0 && self.st_job.is_none() {
            self.poll = if self.scanning || self.starting > 0.0 || !matches!(self.st.state.as_str(), "connected" | "idle" | "off" | "") { 0.75 } else { 3.0 };
            self.st_job = Some(wifi::bg(wifi::status));
            if self.st.running && self.res_job.is_none() {
                self.res_job = Some(wifi::bg(wifi::results));
            }
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = cx.t;
        let st = self.st.clone();
        let nets = self.nets.clone();
        let starting = self.starting > 0.0 && !st.running;
        let scanning = self.scanning;
        let rh = 30;
        self.list.n = self.rows();
        self.list.draw(g, &t, 0, 2, W - 4, BODY_H - 4, rh, |g, i, y, _| {
            if i == 0 {
                let on = st.running;
                g.rr(W - 40, y + 8, 26, 14, 7, if on { t.accent } else { t.dim }, 255);
                g.disc(if on { W - 21 } else { W - 33 }, y + 15, 5, t.ground);
                g.text(10, y + 5, "Wi-Fi", t.ink);
                let sub = if starting { "starting...".to_string() } else if scanning { "scanning...".into() } else if !st.error.is_empty() && !st.connected() { st.error.clone() } else { state_text(&st) };
                let sub = if st.connected() && !st.ip.is_empty() { format!("{} ({})", sub, st.ip) } else { sub };
                g.text_fit(10, y + 17, &sub, 34, if !st.error.is_empty() && !st.connected() { t.warn } else { t.dim });
                return;
            }
            let n = &nets[i - 1];
            let cur = st.connected() && n.ssid == st.ssid;
            ui::sigbars(g, 8, y + 9, wifi::bars(n.rssi), if n.supported() { t.ink } else { t.dim }, crate::gfx::mix(t.dim, t.ground, 60));
            g.text_fit(30, y + 5, &n.ssid, 26, if cur { t.accent } else if n.supported() { t.ink } else { t.dim });
            let sub = format!("{}{}{} ch {}", if cur { "connected, " } else if n.saved { "saved, " } else { "" }, match n.sec.as_str() {
                "open" => "open",
                "wpa2" => "WPA2",
                "wpa" => "WPA (not supported)",
                "wep" => "WEP (not supported)",
                _ => "WPA3/other (not supported)",
            }, if n.sec == "open" || n.sec == "wpa2" { "," } else { "" }, n.channel);
            g.text_fit(30, y + 17, &sub, 33, t.dim);
        });
        if st.running && nets.is_empty() && !scanning {
            g.text_center(W / 2, 2 + rh + 20, "Scan (left key) to find networks", t.dim);
        }
    }
}

// ---------------------------------------------------------------- password

pub struct Password {
    ssid: String,
    f: Field,
    job: Option<Cell<Result<(), String>>>,
}
impl Password {
    pub fn new(ssid: String) -> Self {
        Password { ssid, f: Field::new(crate::t9::Mode::Lower, 63), job: None }
    }
}
impl Screen for Password {
    fn title(&self) -> String {
        "Password".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (self.f.tap.label().into(), if self.job.is_some() { "...".into() } else { "Join".into() }, if self.f.s.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) if self.job.is_none() => {
                let n = self.f.s.chars().count();
                if !(8..=63).contains(&n) {
                    cx.say("A WPA2 password has 8 to 63 characters");
                    return Nav::Stay;
                }
                let (s, p) = (self.ssid.clone(), self.f.s.clone());
                self.job = Some(wifi::bg(move || wifi::connect(&s, Some(&p))));
                Nav::Stay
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
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        match take(&mut self.job) {
            Some(Ok(())) => {
                cx.say(format!("Joining {}", self.ssid));
                Nav::Pop
            }
            Some(Err(e)) => {
                cx.say(e);
                Nav::Stay
            }
            None => Nav::Stay,
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.text_fit(12, 12, &self.ssid, 36, t.ink);
        ui::panel(g, t, 4, 30, W - 8, 30, "password");
        self.f.draw(g, t, 12, 42, 36, super::blink());
        g.text(12, 76, "# or left key: abc / ABC / 123", t.dim);
        g.text(12, 90, "1: . , - _ @ and other signs", t.dim);
        g.text(12, 110, "Saved as a key, not as text.", t.dim);
    }
}

// ---------------------------------------------------------------- options for the joined network

struct Options {
    ssid: String,
    list: List,
}
impl Screen for Options {
    fn title(&self) -> String {
        self.ssid.clone()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Select".into(), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::Ok) => {
                let s = self.ssid.clone();
                if self.list.sel == 0 {
                    std::thread::spawn(wifi::disconnect);
                    cx.say("Disconnected");
                } else {
                    std::thread::spawn(move || wifi::forget(&s));
                    cx.say("Forgotten");
                }
                Nav::Pop
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = cx.t;
        let st = wifi::bar_status();
        self.list.draw(g, &t, 0, 2, W - 4, 60, 30, |g, i, y, _| {
            g.text(10, y + 5, ["Disconnect", "Forget this network"][i], t.ink);
            g.text(10, y + 17, ["stay off until you join again", "remove the saved key"][i], t.dim);
        });
        ui::panel(g, &t, 4, 72, W - 8, 74, "link");
        ui::kv(g, &t, 12, 86, "address", if st.ip.is_empty() { "-" } else { &st.ip }, t.ink);
        ui::kv(g, &t, 12, 100, "gateway", if st.gateway.is_empty() { "-" } else { &st.gateway }, t.ink);
        ui::kv(g, &t, 12, 114, "signal", &format!("{} dBm, ch {}", st.rssi, st.channel), t.ink);
        ui::kv(g, &t, 12, 128, "phone MAC", &st.mac, t.dim);
    }
}
