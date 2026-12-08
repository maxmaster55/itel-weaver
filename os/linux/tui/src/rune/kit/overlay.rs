//! Overlays over a view: the scrim, the options sheet (rune-kit `menu`) and
//! the confirm dialog. Each is one element the view adds last, so it is
//! drawn over everything; it fades in on `motion.overlay` and, keyed, stays
//! drawn while it fades out. A view with an overlay open keeps the elements
//! under it unfocusable, so the arrows stay inside it.

use super::{button_with, sheet, type_, Comp, Kit};
use crate::rune::el::{col, el, icon, row, text, El, Hl, Tok, C};
use rune_motion::Transition;
use std::borrow::Cow;

/// A menu row's height.
pub const MENU_ROW: i32 = 30;

/// The dim layer under a sheet or dialog, over the whole view.
pub fn scrim() -> El {
    el().absolute(0, 0).w_full().h_full().comp(Comp::Scrim)
}

/// The scrim that holds an overlay, fading in and out.
fn overlay(k: &Kit) -> El {
    col().key("rune:overlay").absolute(0, 0).w_full().h_full().comp(Comp::Scrim).transition(Transition::opacity().springs(k.motion.overlay))
}

/// An options sheet: a raised card at the bottom with a small title and
/// its rows (`menu_item`), which rises into place. Up/Down wrap (`menu`),
/// OK presses the focused row.
pub fn menu(k: &Kit, title: impl Into<Cow<'static, str>>, items: impl IntoIterator<Item = El>) -> El {
    let rise = Transition::offset(0.0, 24.0).combined(Transition::opacity()).springs(k.motion.overlay);
    overlay(k).justify_end().px(k.gutter).pb(k.gutter).child(
        sheet(k)
            .key("rune:sheet")
            .transition(rise)
            .padding(k.list_pad)
            .child(text(title).font(type_::LABEL).color(k.c.text_muted).truncate().mx(k.pad).mt(5).mb(3))
            .child(col().key("rune:menu").role("menu").focus_group().children(items)),
    )
}

/// A row of a menu: an optional icon and a label; the caller gives it a key
/// and an action, and may add a trailing child (the current value, a radio).
pub fn menu_item(k: &Kit, label: impl Into<Cow<'static, str>>, ic: Option<&'static [u8]>, danger: bool) -> El {
    let (fg, ic_c) = if danger { (k.c.danger, k.c.danger) } else { (k.c.text_base, k.c.text_muted) };
    row()
        .h(MENU_ROW)
        .items_center()
        .px(k.pad)
        .focusable()
        .maybe(ic.map(|m| icon(m).color(ic_c).mr(10)))
        .child(text(label).font(type_::BODY).color(fg).truncate().grow())
}

/// A confirm dialog: a raised card in the middle with a title, what will
/// happen, and its buttons (`dialog_button`) in a row (Left/Right).
pub fn dialog(k: &Kit, title: impl Into<Cow<'static, str>>, body: impl Into<Cow<'static, str>>, buttons: impl IntoIterator<Item = El>) -> El {
    let body = body.into();
    let pop = Transition::scale(0.94).combined(Transition::opacity()).springs(k.motion.overlay);
    overlay(k).justify_center().px(k.gutter + 8).child(
        sheet(k)
            .key("rune:dialog")
            .transition(pop)
            .w_full()
            .padding(12)
            .child(text(title).font(type_::BODY_STRONG).wrap())
            .maybe((!body.is_empty()).then(|| text(body).font(type_::CAPTION).color(k.c.text_muted).wrap().mt(4)))
            .child(row().key("rune:actions").role("toolbar").focus_group().focus_highlight(Hl::None).justify_end().gap(6).mt(12).children(buttons)),
    )
}

/// A dialog's button: filled when focused (the accent, or red for a loss),
/// quiet otherwise. Give it a key and an action.
pub fn dialog_button(k: &Kit, label: impl Into<Cow<'static, str>>, focused: bool, danger: bool) -> El {
    let (bg, fg) = match (focused, danger) {
        (true, false) => (k.c.accent, k.c.text_on_accent),
        (true, true) => (k.c.danger, C::T(Tok::Ground)),
        (false, true) => (k.c.layer_raised, k.c.danger),
        (false, false) => (k.c.layer_raised, k.c.text_base),
    };
    button_with(label, bg, fg).h(26).min_w(64)
}

/// A radio mark (16 px): a ring, filled with the accent when chosen.
pub fn radio(on: bool) -> El {
    el().comp(Comp::Radio(on)).role("radio").checked(on)
}

#[cfg(test)]
mod tests {
    use super::super::K;
    use super::*;
    use crate::rune::el::{act, Id};
    use crate::rune::focus::Dir;
    use crate::rune::tree::Tree;
    use crate::theme::Theme;

    fn items() -> Vec<El> {
        ["a", "b", "c"].map(|s| menu_item(&K, s, None, false).key(s).on_press(act(1, 0))).into()
    }
    fn rect_of(t: &Tree, k: &str) -> crate::rune::R {
        t.nodes.iter().find(|n| n.d.key == Some(Id::of(k))).unwrap().rect
    }

    #[test]
    fn a_menu_sits_at_the_bottom_and_wraps() {
        let th = Theme::default_theme();
        let mut t = Tree::new(240, 274);
        t.commit(col().w_full().h_full().child(menu(&K, "Options", items())), &th);
        while t.advance(1.0 / 30.0) {}
        assert_eq!(rect_of(&t, "rune:sheet").bottom(), 274 - K.gutter);
        assert_eq!(t.focus_key(), Some(Id::of("a")));
        assert!(t.move_focus(Dir::Up));
        assert_eq!(t.focus_key(), Some(Id::of("c")), "a menu wraps");
        assert!(!t.move_focus(Dir::Right), "nothing outside the sheet");
    }

    #[test]
    fn a_dialog_moves_left_right_between_its_buttons() {
        let th = Theme::default_theme();
        let mut t = Tree::new(240, 274);
        let b = |f: bool| [dialog_button(&K, "Cancel", !f, false).key("no"), dialog_button(&K, "Delete", f, true).key("yes")];
        t.commit(col().w_full().h_full().child(dialog(&K, "Delete this chat?", "It is removed from the card.", b(false))), &th);
        assert_eq!(t.focus_key(), Some(Id::of("no")));
        assert!(t.move_focus(Dir::Right));
        assert_eq!(t.focus_key(), Some(Id::of("yes")));
        assert!(!t.move_focus(Dir::Right), "a toolbar stops at its end");
        let d = rect_of(&t, "rune:dialog");
        assert!((d.cy() - 137).abs() <= 1, "centred: {d:?}");
    }

    #[test]
    fn an_overlay_fades_out_before_it_goes() {
        let th = Theme::default_theme();
        let mut t = Tree::new(240, 274);
        t.commit(col().w_full().h_full().child(menu(&K, "Options", items())), &th);
        while t.advance(1.0 / 30.0) {}
        t.commit(col().w_full().h_full(), &th);
        assert_eq!(t.ghosts.len(), 1, "drawn while it leaves");
        while t.advance(1.0 / 30.0) {}
        assert!(t.ghosts.is_empty());
    }
}
