//! rune-kit at the phone's size: the token names views use (`k.c.layer`,
//! `k.radius.lg`, `k.motion.control`, ...) and the components by name, as
//! functions returning `El`. The pixels behind every component are the
//! routines in `ui.rs` (`surface_c`, `switch`, `segmented`, `gauge`, `badge`,
//! `pill`, `button`, `key_button`, `keycap`, `tile`, `msg_bubble`, `bubble`,
//! `avatar`, `focus_row`): legacy screens and views draw with the same code.
//!
//! Sizes are the halved mock-up values already in `ui.rs`.

pub mod composer;
pub mod overlay;

pub use composer::Composer;
pub use overlay::{dialog, dialog_button, menu, menu_item, radio};

use super::el::{col, el, row, text, El, C, Tok};
use super::layout::R;
use crate::gfx::{assets, tw, Canvas, Face};
use crate::theme::Theme;
use crate::ui;
use rune_motion::{motion as tok, Spring, SpringPair, Transition};
use std::borrow::Cow;

/// rune-kit's colour token names, as theme colours.
pub struct Colors {
    pub bg_base: C,
    /// cards and grouped lists
    pub layer: C,
    /// raised surfaces: chips, fields, sheets
    pub layer_raised: C,
    pub border_base: C,
    pub border_muted: C,
    pub border_strong: C,
    pub border_focus: C,
    /// the focused row
    pub selected: C,
    /// tracks, empty gauges
    pub track: C,
    pub text_base: C,
    pub text_muted: C,
    pub text_on_accent: C,
    pub accent: C,
    pub accent_soft: C,
    pub success: C,
    pub warning: C,
    pub danger: C,
}

pub struct Radius {
    pub xs: i32,
    pub sm: i32,
    /// rows, buttons
    pub md: i32,
    /// cards
    pub lg: i32,
    pub xl: i32,
}

/// Rune's motion table (docs/design-rune-drawer-claude.md 2.3).
pub struct Motion {
    /// focus highlight, switches, segmented thumbs
    pub control: Spring,
    /// sheets and toasts
    pub overlay: SpringPair,
    /// scroll and page push
    pub disclosure: SpringPair,
    /// layout reflow
    pub reflow: Spring,
    /// elements entering (POP) and leaving (SNAP_EXIT)
    pub presence: SpringPair,
    /// one shape becoming another (matched geometry)
    pub morph: Spring,
}

pub struct Kit {
    pub c: Colors,
    pub radius: Radius,
    pub motion: Motion,
    /// content inside a card
    pub pad: i32,
    /// a card from the screen's sides
    pub gutter: i32,
    /// a list row
    pub row_h: i32,
    /// a grouped list's padding above its first row and below its last
    pub list_pad: i32,
}

pub static K: Kit = Kit {
    c: Colors {
        bg_base: C::T(Tok::Ground),
        layer: C::T(Tok::Panel),
        layer_raised: C::T(Tok::Card),
        border_base: C::T(Tok::Edge),
        border_muted: C::T(Tok::Sep),
        border_strong: C::T(Tok::Line),
        border_focus: C::T(Tok::Accent),
        selected: C::T(Tok::Sel),
        track: C::T(Tok::Faint),
        text_base: C::T(Tok::Ink),
        text_muted: C::T(Tok::Dim),
        text_on_accent: C::T(Tok::OnAccent),
        accent: C::T(Tok::Accent),
        accent_soft: C::T(Tok::AccentSoft),
        success: C::T(Tok::Ok),
        warning: C::T(Tok::Warn),
        danger: C::T(Tok::Danger),
    },
    radius: Radius { xs: 3, sm: 5, md: ui::R_ROW, lg: ui::R_CARD, xl: 16 },
    motion: Motion { control: tok::SNAP, overlay: tok::pair::POP, disclosure: tok::pair::GLIDE, reflow: tok::SETTLE, presence: SpringPair::new(tok::POP, tok::SNAP_EXIT), morph: tok::MORPH },
    pad: ui::PAD,
    gutter: ui::GUTTER,
    row_h: 40,
    list_pad: 3,
};

/// The type scale (Inter, baked by build.rs).
pub mod type_ {
    use crate::gfx::{assets, Face};
    pub static TITLE: &Face = &assets::SB20;
    pub static HEADING: &Face = &assets::SB16;
    pub static BODY: &Face = &assets::M13;
    pub static BODY_STRONG: &Face = &assets::SB13;
    pub static LABEL: &Face = &assets::M11;
    pub static CAPTION: &Face = &assets::R11;
}

impl Motion {
    /// Enter with POP, leave with SNAP_EXIT, fading.
    pub fn presence(&self) -> Transition {
        Transition::opacity().springs(self.presence)
    }
}

/// A component painted in its box by a `ui.rs` routine.
#[derive(Clone, Debug, PartialEq)]
pub enum Comp {
    /// the pill switch; its thumb glides (keyed)
    Switch { on: bool, enabled: bool },
    /// labels in a track; the thumb glides to `sel` (keyed)
    Segmented { labels: &'static [&'static str], sel: u8 },
    Gauge { frac: f32, color: C },
    /// a count in the accent (99 at most)
    Badge(u8),
    Pill { label: Cow<'static, str>, bg: C, fg: C },
    Button { label: Cow<'static, str>, bg: C, fg: C },
    /// Answer / Decline: the action over the key for it
    KeyButton { label: Cow<'static, str>, key: Cow<'static, str>, bg: C, fg: C, kc: C },
    Keycap(Cow<'static, str>),
    /// an app squircle; the icon in the accent when focused, faint when
    /// the app cannot open now (`dim`: no memory card, a call)
    Tile { icon: AppIcon, focus: bool, dim: bool },
    /// a chat bubble's shape (its text is a child)
    MsgBubble { mine: bool },
    /// the mascot's speech bubble, its tail to the left at mid-height
    Speech,
    Avatar(Cow<'static, str>),
    Dot(C),
    /// a small muted label in sentence case (`section`)
    Label(Cow<'static, str>),
    /// the dim layer under a sheet or dialog (`ui::scrim`)
    Scrim,
    /// a radio mark, filled when chosen
    Radio(bool),
    /// the compose strip (`composer::paint`)
    Composer(Box<composer::Look>),
}

impl Comp {
    /// Its own size when the view gives none.
    pub fn size(&self) -> (i32, i32) {
        let m11 = &assets::M11;
        match self {
            Comp::Switch { .. } => (ui::SWITCH_W, 16),
            Comp::Segmented { .. } => (0, 22),
            Comp::Gauge { .. } => (0, 6),
            Comp::Badge(n) => ((tw(m11, &count(*n)) + 8).max(15), 15),
            Comp::Pill { label, .. } => (tw(m11, label) + 16, 18),
            Comp::Button { label, .. } => (tw(m11, label) + 24, 24),
            Comp::KeyButton { .. } => (0, 44),
            Comp::Keycap(l) => (tw(&assets::SB13, l).max(6) + 12, 16),
            Comp::Tile { .. } => (44, 44),
            Comp::Avatar(_) => (28, 28),
            Comp::Dot(_) => (6, 6),
            Comp::Label(l) => (tw(m11, l), crate::rune::layout::line_h(m11)),
            Comp::Radio(_) => (16, 16),
            Comp::Composer(l) => (0, l.height()),
            Comp::MsgBubble { .. } | Comp::Speech | Comp::Scrim => (0, 0),
        }
    }
    /// The value that glides (switch position, segment index).
    pub fn anim(&self) -> Option<f32> {
        match self {
            Comp::Switch { on, .. } => Some(*on as u8 as f32),
            Comp::Segmented { sel, .. } => Some(*sel as f32),
            _ => None,
        }
    }
    pub fn measure_hash(&self) -> u64 {
        // only what `size` reads; the rest have a fixed size
        let id = super::el::Id(0);
        match self {
            Comp::Badge(n) => id.mix(*n as u64),
            Comp::Pill { label, .. } | Comp::Button { label, .. } | Comp::Keycap(label) | Comp::Label(label) => id.bytes(label.as_bytes()),
            Comp::Switch { .. } => id.mix(1),
            Comp::Segmented { .. } => id.mix(2),
            Comp::Gauge { .. } => id.mix(3),
            Comp::KeyButton { .. } => id.mix(4),
            Comp::Tile { .. } => id.mix(5),
            Comp::MsgBubble { .. } | Comp::Speech => id.mix(6),
            Comp::Avatar(_) => id.mix(7),
            Comp::Dot(_) => id.mix(8),
            Comp::Scrim => id.mix(9),
            Comp::Radio(_) => id.mix(10),
            Comp::Composer(l) => id.mix(11).mix(l.height() as u64),
        }
        .0
    }
    /// Paint in `r`; `v` is `anim`'s value as it glides, `alpha` the
    /// element's opacity (colours in `t` are already faded by it).
    pub fn paint(&self, g: &mut Canvas, t: &Theme, r: R, v: f32, alpha: f32) {
        let R { x, y, w, h } = r;
        match self {
            Comp::Switch { enabled, .. } => ui::switch(g, t, x, y, v as f64, *enabled),
            Comp::Segmented { labels, sel } => ui::segmented(g, t, x, y, w, h, labels, v as f64, *sel as usize),
            Comp::Gauge { frac, color } => ui::gauge(g, t, x, y, w, h, *frac as f64, color.of(t)),
            Comp::Badge(n) => ui::badge(g, t, x + w / 2, y + 7, *n as usize),
            Comp::Pill { label, bg, fg } => ui::pill(g, x, y, w, h, bg.of(t), label, fg.of(t)),
            Comp::Button { label, bg, fg } => ui::button(g, x, y, w, h, ui::R_ROW, bg.of(t), label, fg.of(t)),
            Comp::KeyButton { label, key, bg, fg, kc } => ui::key_button(g, x, y, w, h, bg.of(t), label, fg.of(t), key, kc.of(t)),
            Comp::Keycap(l) => {
                ui::keycap(g, t, x, y + 3, l);
            }
            Comp::Tile { icon, focus, dim } => {
                let fg = if *dim { t.line } else if *focus { t.accent } else { t.ink };
                match *icon {
                    AppIcon::Mask(m) => ui::tile_c(g, t, x, y, w.min(h), m, fg),
                    AppIcon::Letter(ch, hue) => {
                        // the hue tints the tile; the letter is the hue taken
                        // halfway to the text colour, so it reads on light too
                        let tint = t.tiles[hue as usize % 5];
                        let fg = if *dim || *focus { fg } else { crate::gfx::mix(tint, t.ink, 128) };
                        ui::tile_letter(g, t, x, y, w.min(h), ch, tint, fg)
                    }
                }
            }
            Comp::MsgBubble { mine } => ui::msg_bubble(g, t, x, y, w, h, *mine),
            Comp::Speech => ui::bubble(g, t, x, y, w, h, y + h / 2),
            Comp::Avatar(name) => ui::avatar(g, t, x, y, w.min(h), name),
            Comp::Dot(c) => g.disc(x + w / 2, y + h / 2, w.min(h) / 2, c.of(t)),
            Comp::Label(l) => ui::label(g, x, y + assets::M11.ascent, l, w, t.dim),
            Comp::Scrim => ui::scrim_at(g, t, x, y, w, h, alpha),
            Comp::Radio(on) => {
                let (cx, cy) = (x + w / 2, y + h / 2);
                let rad = w.min(h) / 2;
                g.disc(cx, cy, rad, if *on { t.accent } else { t.line });
                g.disc(cx, cy, rad - if *on { 2 } else { 1 }, t.panel);
                if *on {
                    g.disc(cx, cy, rad - 5, t.accent);
                }
            }
            Comp::Composer(l) => composer::paint(g, t, r, l),
        }
    }
}

fn count(n: u8) -> String {
    n.min(99).to_string()
}

fn face_text(s: impl Into<Cow<'static, str>>, f: &'static Face, c: C) -> El {
    text(s).font(f).color(c)
}

/// A card: the layer with a hairline edge (Rune's grouped card).
pub fn card(k: &Kit) -> El {
    col().fill(k.c.layer).edge(k.c.border_base).radius(k.radius.lg)
}
/// A raised card for sheets and dialogs: a soft shadow under a card.
pub fn sheet(k: &Kit) -> El {
    card(k).shadow()
}
/// A grouped list: a card of rows with hairlines between them, a focus
/// group (Up/Down; the focused row is a step lighter with an accent ring,
/// gliding on `motion.control`) that scrolls to the focus. The role is
/// Rune's `list` (stops at its ends); `.role("menu")` wraps.
pub fn list(k: &Kit) -> El {
    card(k).role("list").focus_group().padding(k.list_pad).separators().scroll_y()
}
/// A row of a list: focusable, its content centred vertically.
pub fn list_row(k: &Kit) -> El {
    row().h(k.row_h).items_center().focusable()
}
/// A small label above a card, in sentence case ("mobile data" reads
/// "Mobile data").
pub fn section(k: &Kit, s: impl Into<Cow<'static, str>>) -> El {
    el().comp(Comp::Label(s.into())).shrink().ml(k.pad + 2)
}
pub fn switch(_k: &Kit, on: bool) -> El {
    el().comp(Comp::Switch { on, enabled: true }).role("switch").checked(on)
}
pub fn segmented(_k: &Kit, labels: &'static [&'static str], sel: usize) -> El {
    el().comp(Comp::Segmented { labels, sel: sel as u8 }).role("tablist")
}
/// A progress bar, `frac` 0..1, in `color`; give it a width.
pub fn gauge(_k: &Kit, frac: f32, color: C) -> El {
    el().comp(Comp::Gauge { frac, color }).role("progressbar")
}
pub fn badge(_k: &Kit, n: usize) -> El {
    el().comp(Comp::Badge(n.min(99) as u8))
}
pub fn pill(_k: &Kit, label: impl Into<Cow<'static, str>>, bg: C, fg: C) -> El {
    el().comp(Comp::Pill { label: label.into(), bg, fg })
}
/// The accent button.
pub fn button(k: &Kit, label: impl Into<Cow<'static, str>>) -> El {
    button_with(label, k.c.accent, k.c.text_on_accent)
}
/// A button in other colours (a quiet one on `layer_raised`, a danger one).
pub fn button_with(label: impl Into<Cow<'static, str>>, bg: C, fg: C) -> El {
    el().comp(Comp::Button { label: label.into(), bg, fg }).role("button").focusable()
}
pub fn key_button(label: impl Into<Cow<'static, str>>, key: impl Into<Cow<'static, str>>, bg: C, fg: C, kc: C) -> El {
    el().comp(Comp::KeyButton { label: label.into(), key: key.into(), bg, fg, kc }).role("button")
}
pub fn keycap(label: impl Into<Cow<'static, str>>) -> El {
    el().comp(Comp::Keycap(label.into()))
}
/// An app's picture: an icon mask, or a letter on one of the theme's tile
/// hues (`Theme::tiles`, by index) for an app that brings no icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppIcon {
    Mask(&'static [u8]),
    Letter(char, u8),
}

/// An app tile (`size` square), focusable; the parent of a tile takes
/// `Hl::Tile` so the focus is the gliding ring. `dim`: greyed (it cannot
/// open now).
pub fn app_tile(icon: AppIcon, focus: bool, dim: bool, size: i32) -> El {
    el().comp(Comp::Tile { icon, focus, dim }).size(size, size).focusable()
}
/// A chat bubble holding its text: mine on the accent, theirs on a card.
pub fn msg_bubble(k: &Kit, mine: bool) -> El {
    col().comp(Comp::MsgBubble { mine }).padding(k.pad)
}
/// The mascot's speech bubble (toasts).
pub fn speech(k: &Kit) -> El {
    col().comp(Comp::Speech).px(11).py(k.list_pad)
}
pub fn avatar(name: impl Into<Cow<'static, str>>, size: i32) -> El {
    el().comp(Comp::Avatar(name.into())).size(size, size)
}
pub fn dot(c: C) -> El {
    el().comp(Comp::Dot(c))
}

/// The canvas id the host paints the mascot into (any size).
pub const MASCOT: u32 = u32::MAX;

/// An empty state: the mascot with what is (not) here, and a hint (the
/// places `ui::empty` uses).
pub fn empty(k: &Kit, msg: impl Into<Cow<'static, str>>, hint: impl Into<Cow<'static, str>>) -> El {
    let hint = hint.into();
    let has_hint = !hint.is_empty();
    col().w_full().h_full().items_center()
        .child(super::el::canvas(MASCOT).size(64, 64).mt(40))
        .child(face_text(msg, type_::BODY_STRONG, k.c.text_base).mt(13))
        .maybe(has_hint.then(|| face_text(hint, type_::CAPTION, k.c.text_muted).mt(4)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comps_paint_with_the_ui_routines() {
        let t = Theme::default_theme();
        let (mut a, mut b) = (Canvas::new(), Canvas::new());
        Comp::Switch { on: true, enabled: true }.paint(&mut a, &t, R::new(10, 10, 28, 16), 1.0, 1.0);
        ui::switch(&mut b, &t, 10, 10, 1.0, true);
        assert!(a.px == b.px);
        Comp::Badge(7).paint(&mut a, &t, R::new(50, 50, 15, 15), 0.0, 1.0);
        ui::badge(&mut b, &t, 57, 57, 7);
        assert!(a.px == b.px);
    }

    #[test]
    fn sizes_follow_the_labels() {
        assert_eq!(Comp::Badge(5).size(), (15, 15));
        assert!(Comp::Badge(99).size().0 >= 15);
        let (w, _) = Comp::Button { label: "Answer".into(), bg: K.c.accent, fg: K.c.text_on_accent }.size();
        assert_eq!(w, tw(&assets::M11, "Answer") + 24);
    }
}
