//! Alerts: the notification list (crate::notif). OK opens what it is about
//! (the chat for a message, a call back for a missed call), left soft key
//! removes one, long left clears all. Opening the screen marks all read.
//!
//! A Rune view (src/rune): a `listbox` (Up/Down wrap) whose rows are keyed
//! by the notification, so a removed one fades out and the rows under it
//! glide up.

use crate::app::{Cx, Nav};
use crate::input::{Ev, Key};
use crate::notif::{NKind, Notif};
use crate::rune::kit::{self, type_};
use crate::rune::{act, act_arg, col, el, icon, row, text, Act, El, Id, Tok, View, ViewScreen, Vx, C};
use crate::ui::BODY_H;

const OPEN: u16 = 1;

pub struct Alerts;

/// What a Claude notification carries in `Notif::num`: this, then the
/// conversation id (the Claude app posts it; OK opens that chat).
pub const CLAUDE_PREFIX: &str = "claude:";

/// What a System update notification carries in `Notif::num`: OK opens OTA.
pub const OTA_TAG: &str = "ota";

pub fn screen() -> ViewScreen {
    ViewScreen::new(Alerts)
}

/// The colour token of a kind (`NKind::color`, by name).
fn tok(k: NKind) -> Tok {
    match k {
        NKind::Missed | NKind::Battery => Tok::Danger,
        NKind::Sms => Tok::Accent,
        NKind::Info => Tok::Ok,
    }
}

/// A notification's key: what it is, so a row keeps its identity when the
/// ones above it go.
fn key(n: &Notif) -> Id {
    Id::of(&n.title).bytes(n.body.as_bytes()).bytes(n.num.as_bytes()).mix(n.when as u64).mix(n.kind as u64)
}

fn row_of(vx: &Vx, i: usize, n: &Notif) -> El {
    let k = vx.kit();
    let c = tok(n.kind);
    let when = super::calllog::when_str(n.when);
    kit::list_row(k)
        .key(key(n))
        .on_press(act(OPEN, i as u16))
        .transition(k.motion.presence())
        .animate_layout(k.motion.reflow)
        .child(el().size(26, 26).ml(5).radius(9).fill(C::Mix(c, Tok::Ground, 60)).padding(5).child(icon(n.kind.icon()).color(c)))
        .child(
            col().grow().shrink().ml(8).mr(5)
                .child(
                    row()
                        .child(text(n.title.clone()).font(type_::BODY).truncate().grow())
                        .child(
                            row().ml(14)
                                .maybe((!n.read).then(|| kit::dot(k.c.accent).absolute(-9, 5)))
                                .child(text(when).font(type_::CAPTION).color(k.c.text_muted).mt(1)),
                        ),
                )
                .child(text(n.body.clone()).font(type_::CAPTION).color(k.c.text_muted).truncate().mr(4)),
        )
}

impl View for Alerts {
    fn title(&self) -> String {
        "Alerts".into()
    }
    fn keys(&self, _vx: &Vx, cx: &Cx) -> (String, String, String) {
        if cx.notifs.list.is_empty() {
            (String::new(), String::new(), "Back".into())
        } else {
            ("Remove".into(), "Open".into(), "Back".into())
        }
    }
    fn stamp(&self, cx: &Cx) -> u64 {
        // the list, and the hour ("14:05" turns into "19/11" after 20 h)
        let now = unsafe { libc::time(std::ptr::null_mut()) } as u64;
        cx.notifs.list.iter().fold(Id(0).mix(now / 3600), |h, n| h.mix(key(n).0).mix(n.read as u64)).0
    }
    fn key(&mut self, e: Ev, vx: &mut Vx, cx: &mut Cx) -> Option<Nav> {
        let cur = vx.focus_act().map(|a| act_arg(a) as usize).and_then(|i| Some((i, cx.notifs.list.get(i)?.clone())));
        match (e, cur) {
            (Ev::Press(Key::SoftR), _) => {
                cx.notifs.mark_all_read();
                Some(Nav::Pop)
            }
            (Ev::Long(Key::SoftL), Some(_)) => {
                cx.notifs.clear();
                cx.say("Alerts cleared");
                Some(Nav::Stay)
            }
            (Ev::Press(Key::SoftL), Some((i, _))) => {
                cx.notifs.remove(i);
                Some(Nav::Stay)
            }
            (Ev::Press(Key::Call), Some((_, n))) if !n.num.is_empty() && n.num != "?" && n.num != OTA_TAG && !n.num.starts_with(CLAUDE_PREFIX) => {
                cx.notifs.mark_all_read();
                Some(Nav::Push(Box::new(super::call::CallScreen::new(Some(n.num)))))
            }
            _ => None,
        }
    }
    fn on(&mut self, a: Act, _vx: &mut Vx, cx: &mut Cx) -> Nav {
        let Some(n) = cx.notifs.list.get(act_arg(a) as usize).cloned() else { return Nav::Stay };
        cx.notifs.mark_all_read();
        if n.num == OTA_TAG {
            return Nav::Push(Box::new(super::ota::OtaScreen::settings(cx)));
        }
        if let Some(conv) = n.num.strip_prefix(CLAUDE_PREFIX) {
            return crate::launcher::open_with(cx, &super::card::CLAUDE, conv);
        }
        match n.kind {
            NKind::Sms if !n.num.is_empty() => Nav::Push(Box::new(super::msgs::Chat::new(n.num))),
            NKind::Missed if !n.num.is_empty() && n.num != "?" => Nav::Push(Box::new(super::calllog::CallLog::new())),
            _ => Nav::Stay,
        }
    }
    fn view(&self, vx: &Vx, cx: &Cx) -> El {
        let k = vx.kit();
        let items = &cx.notifs.list;
        if items.is_empty() {
            return kit::empty(k, "All caught up", "nothing new");
        }
        col().w_full().h_full().px(k.gutter).pt(2).child(
            kit::list(k).key("list").role("listbox").max_h(BODY_H - 4).animate_layout(k.motion.reflow)
                .children(items.iter().enumerate().map(|(i, n)| row_of(vx, i, n))),
        )
    }
}
