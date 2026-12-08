//! Network: the radio state, signal history, and mobile data on/off
//! (through the modem service: phoned data on|off).

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::modem::reg_name;
use crate::ui::{self, BODY_H};
use std::time::Instant;

pub use super::PHONED;

pub struct Data {
    hist: Vec<Option<u8>>,
    last: Option<Instant>,
    ip: String,
    busy_since: Option<Instant>,
    lte_cfg: bool,
}

impl Data {
    pub fn new() -> Self {
        Data {
            hist: Vec::new(),
            last: None,
            ip: String::new(),
            busy_since: None,
            lte_cfg: false,
        }
    }
}

fn mdm0_ip() -> String {
    // Query IPv4 address of mdm0 directly via getifaddrs (no fork/blocking).
    let mut addrs: *mut libc::ifaddrs = std::ptr::null_mut();
    if unsafe { libc::getifaddrs(&mut addrs) } != 0 || addrs.is_null() {
        return String::new();
    }
    let mut out = String::new();
    let mut p = addrs;
    while !p.is_null() {
        unsafe {
            let ifa = &*p;
            if !ifa.ifa_name.is_null() && !ifa.ifa_addr.is_null() && (*ifa.ifa_addr).sa_family as i32 == libc::AF_INET {
                let name = std::ffi::CStr::from_ptr(ifa.ifa_name);
                if name.to_bytes() == b"mdm0" {
                    let sin = &*(ifa.ifa_addr as *const libc::sockaddr_in);
                    let ip = std::net::Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr));
                    out = ip.to_string();
                    break;
                }
            }
            p = ifa.ifa_next;
        }
    }
    unsafe { libc::freeifaddrs(addrs) };
    out
}

impl Screen for Data {
    fn title(&self) -> String {
        "Network".into()
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.lte_cfg = cx.modem_conf_get("LTE").as_deref() == Some("1");
    }
    fn keys(&self, cx: &Cx) -> (String, String, String) {
        let on = cx.st.cgatt == Some(true);
        let lte_lbl = if self.lte_cfg { "LTE off" } else { "LTE on" };
        (lte_lbl.into(), if on { "Data off".into() } else { "Data on".into() }, "Back".into())
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if self.last.is_none_or(|t| t.elapsed().as_secs() >= 2) {
            self.last = Some(Instant::now());
            self.hist.push(cx.st.csq.filter(|&c| c <= 31));
            if self.hist.len() > 54 {
                self.hist.remove(0);
            }
            self.ip = if cx.host { "10.64.12.7".into() } else { mdm0_ip() };
        }
        if self.busy_since.is_some_and(|t| t.elapsed().as_secs() > 30) {
            self.busy_since = None;
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::SoftL) => {
                if !cx.calls.is_empty() {
                    cx.say("End call first");
                    return Nav::Stay;
                }
                if self.busy_since.is_some() {
                    cx.say("Working on it...");
                    return Nav::Stay;
                }
                let next = !self.lte_cfg;
                if cx.modem_conf("LTE", if next { "1" } else { "0" }) {
                    self.lte_cfg = next;
                    if cx.host {
                        cx.say(format!("(PC test) LTE {}", if next { "on" } else { "off" }));
                    } else {
                        super::spawn(&format!("{PHONED} restart"));
                        cx.say(if next { "LTE beta on (restarting)" } else { "GSM/EDGE only (restarting)" });
                    }
                    self.busy_since = Some(Instant::now());
                } else {
                    cx.say("Could not save modem.conf");
                }
                Nav::Stay
            }
            Ev::Press(Key::Ok) => {
                if self.busy_since.is_some() {
                    cx.say("Working on it...");
                    return Nav::Stay;
                }
                let on = cx.st.cgatt == Some(true);
                if cx.host {
                    cx.say(format!("(PC test) data {}", if on { "off" } else { "on" }));
                } else {
                    super::spawn(&format!("{PHONED} data {}", if on { "off" } else { "on" }));
                    cx.say(if on { "Turning data off" } else { "Turning data on" });
                }
                self.busy_since = Some(Instant::now());
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let s = &cx.st;
        ui::panel(g, t, 2, 6, W - 4, 102, "radio");
        let mut y = 16;
        ui::state(g, t, ui::CX0, y, Some(s.up), if s.up { "modem running" } else { "modem not running" });
        y += 14;
        ui::kv(g, t, ui::CX0, y, "operator", if s.oper.is_empty() { "-" } else { &s.oper }, t.ink);
        y += 12;
        ui::kv(g, t, ui::CX0, y, "radio", if s.radio().is_empty() { "-" } else { s.radio() }, t.ink);
        y += 12;
        ui::kv(g, t, ui::CX0, y, "voice", reg_name(s.creg), if s.registered() { t.ok } else { t.warn });
        y += 12;
        ui::kv(g, t, ui::CX0, y, "sim", match s.sim {
            Some(true) => "ready",
            Some(false) => "locked / missing",
            None => "-",
        }, t.ink);
        y += 12;
        ui::kv(g, t, ui::CX0, y, "signal", &s.dbm().map_or("-".into(), |d| format!("{d} dBm  csq {}", s.csq.unwrap_or(0))), t.ink);
        y += 10;
        ui::gauge(g, t, 70, y, 150, 4, s.csq.map_or(0.0, |c| c.min(31) as f64 / 31.0), t.accent);

        // signal history sparkline
        ui::panel(g, t, 2, 118, W - 4, 52, "signal, last 2 min");
        let base = 162;
        for (i, v) in self.hist.iter().enumerate() {
            let x = 10 + i as i32 * 4;
            match v {
                Some(c) => {
                    let h = (*c as i32 * 34 / 31).max(1);
                    g.fill(x, base - h, 3, h, if *c >= 14 { t.accent } else { t.warn });
                }
                None => g.fill(x, base - 1, 3, 1, t.danger),
            }
        }

        ui::panel(g, t, 2, 180, W - 4, 70, "mobile data");
        let on = s.cgatt == Some(true);
        ui::state(g, t, ui::CX0, 192, Some(on), if on { "attached" } else { "off" });
        if self.busy_since.is_some() {
            g.text_right(ui::CX1, 192, "working...", t.warn);
        }
        let pkt_lbl = if s.act == Some(7) { "lte" } else { "gprs" };
        ui::kv(g, t, ui::CX0, 206, pkt_lbl, reg_name(s.cgreg), t.ink);
        ui::kv(g, t, ui::CX0, 218, "apn", if s.apn.is_empty() { "-" } else { &s.apn }, t.ink);
        ui::kv(g, t, ui::CX0, 230, "address", if self.ip.is_empty() { "-" } else { &self.ip }, t.ink);
        if BODY_H > 262 {
            if s.act == Some(7) {
                g.text(8, 256, "LTE: active (E-UTRAN)", t.ok);
            } else if self.lte_cfg {
                g.text(8, 256, "LTE: enabled (searching / GSM fallback)", t.accent);
            } else {
                g.text(8, 256, "mode: GSM/EDGE (left key: LTE beta)", t.dim);
            }
        }
    }
}
