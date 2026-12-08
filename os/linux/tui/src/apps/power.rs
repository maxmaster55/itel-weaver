//! Power: lock, restart, power off. Restart and power off ask for OK twice.
//! Holding the red key opens this page from any screen but a call.
//!
//! A Rune view (src/rune): the rows are a `menu` focus group (Up/Down wrap),
//! OK presses the focused row, moving the focus disarms.

use crate::app::{Cx, Nav};
use crate::gfx::assets::*;
use crate::rune::kit::{self, type_};
use crate::rune::{act, act_arg, col, el, icon, row, spacer, text, Act, El, Tok, View, ViewScreen, Vx, C};

/// PID 1 is the init script (rootfs/init), which ignores the signals plain
/// `reboot`/`poweroff` send it, so both go straight to the kernel (-f) after
/// the modem service has stopped (a radio left mid-session is what makes the
/// GSM DSP assert on the next start) and the card is synced.
const SHUTDOWN: &str = "sync; sh /sdcard/.weaveros/mocord/phoned stop >/dev/null 2>&1; sync; sleep 1";

pub fn restart() {
    crate::cardq::flush();
    super::spawn(&format!("{SHUTDOWN}; reboot -f"));
}

pub fn power_off() {
    crate::cardq::flush();
    super::spawn(&format!("{SHUTDOWN}; poweroff -f"));
}

/// (key, title, what it does)
const ROWS: [(&str, &str, &str); 3] = [("lock", "Lock", "keys off until * then OK"), ("restart", "Restart", "reboot the phone"), ("off", "Power off", "shut down")];
const ROW: u16 = 1;

pub struct Power {
    /// the row asking for OK again
    armed: Option<usize>,
}

pub fn screen() -> ViewScreen {
    ViewScreen::new(Power { armed: None })
}

impl Power {
    fn row(&self, vx: &Vx, i: usize) -> El {
        let k = vx.kit();
        let sel = vx.focused(ROWS[i].0);
        let danger = i > 0 && self.armed == Some(i);
        // the icon on a small square: the accent when focused, a red tint
        // for power off, red when armed
        let (bg, fg) = if danger {
            (C::T(Tok::Danger), C::T(Tok::Ground))
        } else if sel {
            (k.c.accent, k.c.text_on_accent)
        } else if i == 2 {
            (C::Mix(Tok::Danger, Tok::Panel, 40), k.c.danger)
        } else {
            (k.c.layer_raised, k.c.text_base)
        };
        let ic: &'static [u8] = if i == 0 { &ICON_LOCK } else { &ICON_POWER };
        kit::list_row(k)
            .key(ROWS[i].0)
            .on_press(act(ROW, i as u16))
            .child(el().key("icon").size(26, 26).ml(3).radius(k.radius.md).fill(bg).motion(k.motion.control).padding(6).child(icon(ic).color(fg)))
            .child(
                col().ml(10)
                    .child(text(ROWS[i].1).font(if sel { type_::BODY_STRONG } else { type_::BODY }).color(if danger { k.c.danger } else { k.c.text_base }))
                    .child(text(if danger { "press OK again" } else { ROWS[i].2 }).font(type_::CAPTION).color(k.c.text_muted)),
            )
    }
}

impl View for Power {
    fn title(&self) -> String {
        "Power".into()
    }
    fn keys(&self, _vx: &Vx, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.armed.is_some() { "Sure?".into() } else { "OK".into() }, "Back".into())
    }
    fn stamp(&self, cx: &Cx) -> u64 {
        let (p, ch) = cx.batt;
        p.map_or(255, |p| p as u64) << 1 | ch as u64
    }
    fn focus_moved(&mut self, _vx: &Vx, _cx: &mut Cx) {
        self.armed = None;
    }
    fn on(&mut self, a: Act, _vx: &mut Vx, cx: &mut Cx) -> Nav {
        let i = act_arg(a) as usize;
        if i == 0 {
            cx.locked = true;
            return Nav::Pop;
        }
        if self.armed != Some(i) {
            self.armed = Some(i);
            return Nav::Stay;
        }
        if cx.host {
            cx.say("(PC test) would power off");
            return Nav::Stay;
        }
        cx.say(if i == 1 { "Restarting..." } else { "Powering off..." });
        // card apps save (an audiobook's place) and exit while the modem stops
        cx.apps.quit_all();
        if i == 1 {
            restart();
        } else {
            power_off();
        }
        Nav::Stay
    }
    fn view(&self, vx: &Vx, cx: &Cx) -> El {
        let k = vx.kit();
        let (p, ch) = cx.batt;
        let pct = p.map_or("?".into(), |p| format!("{p}%"));
        // the title's baseline 26 px down the body, as the other screens
        let top = 26 - type_::TITLE.ascent;
        col().w_full().h_full().px(k.gutter).pt(top)
            .child(text("Power").font(type_::TITLE).ml(k.pad))
            .child(text("The modem stops safely first.").font(type_::CAPTION).color(k.c.text_muted).truncate().mx(k.pad).mt(1))
            .child(kit::list(k).key("rows").role("menu").mt(8).children((0..ROWS.len()).map(|i| self.row(vx, i))))
            .child(kit::section(k, "Battery").mt(5))
            .child(
                kit::card(k).h(38).mt(3).px(k.pad).pt(5)
                    .child(
                        row().items_start()
                            .child(kit::gauge(k, p.unwrap_or(0) as f32 / 100.0, if ch { k.c.success } else { k.c.accent }).w(150).mt(6))
                            .child(spacer())
                            .child(text(pct).font(type_::BODY)),
                    )
                    .child(text(if ch { "Charging" } else { "On battery" }).font(type_::CAPTION).color(k.c.text_muted).mt(-1)),
            )
    }
}
