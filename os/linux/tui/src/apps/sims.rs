//! The SIMs as the core uses them (docs/modem.md): which SIM a call or a
//! message goes to, their names and the "Call with" / "Send with" choice.
//! Settings > SIM cards (simcards.rs, a card app) edits what this reads.

use crate::app::{Cx, Nav, Prefs, Screen};
use crate::modem::SimUse;
use crate::rune::kit::{self, type_};
use crate::rune::{act, act_arg, col, text, Act, El, View, ViewScreen, Vx};
use std::sync::atomic::{AtomicU8, Ordering};

/// What the modem worker needs from the settings.
pub fn sim_use(p: &Prefs) -> SimUse {
    SimUse { sim2: p.sim2, sms: p.sim_sms }
}

/// SIM 2 is on and its card answers: two SIMs are in use.
pub fn sim2_ready(cx: &Cx) -> bool {
    cx.prefs.sim2 && cx.st2.sim == Some(true)
}

/// The SIM's name: the one given in Settings, else "SIM 1" / "SIM 2".
pub fn name(cx: &Cx, sim: u8) -> String {
    let n = if sim == 0 { &cx.prefs.sim1_name } else { &cx.prefs.sim2_name };
    if n.trim().is_empty() {
        format!("SIM {}", sim + 1)
    } else {
        n.trim().to_string()
    }
}

/// The SIM's name for a call or message screen; empty with one SIM in use.
pub fn tag(cx: &Cx, sim: u8) -> String {
    if sim2_ready(cx) {
        name(cx, sim)
    } else {
        String::new()
    }
}

/// A call or message needs the SIM chosen first: "ask each time" and two SIMs.
pub fn must_ask(cx: &Cx, pref: u8) -> bool {
    pref == 2 && sim2_ready(cx)
}

/// The SIM a call or message goes to without asking.
pub fn default_sim(cx: &Cx, pref: u8) -> u8 {
    sim_use(&cx.prefs).pick(pref, &cx.st2)
}

// ---------------------------------------------------------------- the choice

const NONE: u8 = 255;
/// The SIM picked on the choice page (settings rows are plain fns, so the
/// answer goes through here); NONE while nothing is picked.
static PICK: AtomicU8 = AtomicU8::new(NONE);

/// "Call with" / "Send with": SIM 1 or SIM 2, Back cancels. The screen that
/// pushed it reads the answer with `take_pick` when it is on top again.
pub fn pick_page(title: &'static str) -> Box<dyn Screen> {
    PICK.store(NONE, Ordering::Relaxed);
    Box::new(ViewScreen::new(Pick { title }))
}

/// The choice page (a Rune view, so it stays in the core without the
/// Settings page engine, which is a card app's).
struct Pick {
    title: &'static str,
}

impl View for Pick {
    fn title(&self) -> String {
        self.title.into()
    }
    fn keys(&self, _vx: &Vx, _cx: &Cx) -> (String, String, String) {
        (String::new(), "Choose".into(), "Back".into())
    }
    fn on(&mut self, a: Act, _vx: &mut Vx, _cx: &mut Cx) -> Nav {
        PICK.store(act_arg(a) as u8, Ordering::Relaxed);
        Nav::Pop
    }
    fn view(&self, vx: &Vx, cx: &Cx) -> El {
        let k = vx.kit();
        let top = 26 - type_::TITLE.ascent;
        let rows = (0..2u8).map(|sim| {
            let key = if sim == 0 { "sim1" } else { "sim2" };
            let sel = vx.focused(key);
            kit::list_row(k)
                .key(key)
                .on_press(act(1, sim as u16))
                .child(
                    col().ml(3)
                        .child(text(format!("SIM {}", sim + 1)).font(if sel { type_::BODY_STRONG } else { type_::BODY }))
                        .child(text(line(cx, sim)).font(type_::CAPTION).color(k.c.text_muted).truncate()),
                )
        });
        col().w_full().h_full().px(k.gutter).pt(top)
            .child(text(self.title).font(type_::TITLE).ml(k.pad))
            .child(kit::list(k).key("sims").role("menu").mt(8).children(rows))
    }
}

/// The SIM picked, once (None: the page was left with Back).
pub fn take_pick() -> Option<u8> {
    match PICK.swap(NONE, Ordering::Relaxed) {
        NONE => None,
        s => Some(s),
    }
}

/// The choice row's value: the given name (if any) and the operator
fn line(cx: &Cx, sim: u8) -> String {
    let st = if sim == 0 { &cx.st } else { &cx.st2 };
    let n = name(cx, sim);
    match (n == format!("SIM {}", sim + 1), st.oper.is_empty()) {
        (true, _) => st.oper.clone(),
        (false, true) => n,
        (false, false) => format!("{n} · {}", st.oper),
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pick_is_read_once() {
        let _ = pick_page("Call with");
        assert_eq!(take_pick(), None);
        PICK.store(1, Ordering::Relaxed);
        assert_eq!(take_pick(), Some(1));
        assert_eq!(take_pick(), None);
    }
}
