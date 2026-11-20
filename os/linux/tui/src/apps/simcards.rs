//! Settings > SIM cards, and the SIM choice before a call or a message
//! (docs/modem.md). Logic only: the pages are the Settings page engine
//! (settings::Page) and the name editor is the APN editor's layout, so the
//! restyle of those styles these too.
//!
//! The modem side: modem.rs sends each command to its SIM (mocord's !sim:N);
//! phoned starts SIM 2 (modem.conf SIM2=1) and moves mobile data (DATASIM).

use super::settings::{it, Kind, Page};
use super::{spawn, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ui;
pub use super::sims::*;

// ---------------------------------------------------------------- settings

/// The SIM cards row's value: what is in use.
pub fn summary(cx: &Cx) -> String {
    if sim2_ready(cx) {
        "2 SIMs".into()
    } else {
        "1 SIM".into()
    }
}

fn state(cx: &Cx, sim: u8) -> String {
    let st = if sim == 0 { &cx.st } else { &cx.st2 };
    if sim == 1 && !cx.prefs.sim2 {
        return "off".into();
    }
    match st.sim {
        Some(true) if st.registered() => format!("{} ({}/4)", st.oper, st.bars()),
        Some(true) => crate::modem::reg_name(st.creg).into(),
        Some(false) => "no card".into(),
        None if sim == 1 && !st.up => "checking".into(),
        None => "unknown".into(),
    }
}

const WHICH: &[&str] = &["SIM 1", "SIM 2", "Ask each time"];

pub fn page() -> Page {
    Page::new(
        "SIM cards",
        vec![
            it("SIM 1", "always on", "", Kind::Info(|cx| state(cx, 0))),
            it("SIM 1 name", "", "sim1_name", Kind::Open(|| Box::new(SimName::new(0)))).value(|cx| name(cx, 0)),
            it("SIM 2", "dual standby", "sim2", Kind::Toggle(|p| p.sim2, |p, v| p.sim2 = v)).then(fx_sim2),
            it("SIM 2 state", "", "", Kind::Info(|cx| state(cx, 1))),
            it("SIM 2 name", "", "sim2_name", Kind::Open(|| Box::new(SimName::new(1)))).value(|cx| name(cx, 1)),
            it("Calls from", "", "sim_call", Kind::Choice(|p| p.sim_call.min(2) as usize, |p, i| p.sim_call = i as u8, WHICH)),
            it("Messages from", "", "sim_sms", Kind::Choice(|p| p.sim_sms.min(2) as usize, |p, i| p.sim_sms = i as u8, WHICH)),
            it("Mobile data on", "", "sim_data", Kind::Choice(|p| p.sim_data.min(1) as usize, |p, i| p.sim_data = i as u8, &WHICH[..2])).then(fx_data_sim),
        ],
    )
}

fn fx_sim2(cx: &mut Cx) {
    let on = cx.prefs.sim2;
    cx.modem_conf("SIM2", if on { "1" } else { "0" });
    if on {
        if !cx.host {
            spawn(&format!("{} sim2 on", super::data::PHONED));
        }
        cx.say("SIM 2 on: looking for its card");
    } else {
        // phoned has no SIM 2 power-off yet: its network stays until the modem restarts
        cx.say("SIM 2 off (fully at the next modem restart)");
    }
}

fn fx_data_sim(cx: &mut Cx) {
    let sim = cx.prefs.sim_data.min(1);
    cx.modem_conf("DATASIM", if sim == 1 { "2" } else { "1" });
    if cx.prefs.data && !cx.host {
        spawn(&format!("{} data on", super::data::PHONED));
    }
    if sim == 1 && !sim2_ready(cx) {
        cx.say("Data stays on SIM 1 until SIM 2 is ready");
    } else {
        cx.say(format!("Mobile data on {}", name(cx, sim)));
    }
}

/// A SIM's name (the APN editor's layout).
pub struct SimName {
    sim: u8,
    f: Field,
}
impl SimName {
    pub fn new(sim: u8) -> Self {
        SimName { sim, f: Field::new(crate::t9::Mode::Upper, 16) }
    }
}
impl Screen for SimName {
    fn title(&self) -> String {
        format!("SIM {} name", self.sim + 1)
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (self.f.tap.label().into(), "Save".into(), if self.f.s.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.f.s.is_empty() {
            self.f.s = if self.sim == 0 { cx.prefs.sim1_name.clone() } else { cx.prefs.sim2_name.clone() };
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::Ok) => {
                let n = self.f.s.trim().to_string();
                let sim = self.sim;
                cx.set_prefs(|p| if sim == 0 { p.sim1_name = n } else { p.sim2_name = n });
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
        ui::panel(g, t, 4, 30, W - 8, 30, "name");
        self.f.draw(g, t, 12, 42, 36, super::blink());
        g.text(12, 76, "shown on calls and messages", t.dim);
        g.text(12, 90, "empty: SIM 1 / SIM 2", t.dim);
    }
}

#[cfg(test)]
mod tests {
    use crate::modem::{SimUse, Status};

    #[test]
    fn plain_requests_go_to_sim2_only_when_it_is_ready() {
        let mut u = SimUse { sim2: true, sms: 2 };
        let mut s2 = Status { sim: Some(true), ..Default::default() };
        assert_eq!(u.pick(1, &s2), 1);
        assert_eq!(u.pick(u.sms, &s2), 0); // "ask" without asking: SIM 1
        s2.sim = Some(false);
        assert_eq!(u.pick(1, &s2), 0);
        s2.sim = Some(true);
        u.sim2 = false;
        assert_eq!(u.pick(1, &s2), 0);
    }
}
