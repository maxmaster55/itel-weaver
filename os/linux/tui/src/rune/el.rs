//! The element: what a view returns. A plain struct, not generic: handlers
//! are `Act` numbers delivered to `View::on`, so the runtime is compiled once
//! for every screen (closures over each screen's state would compile it once
//! per screen; see `ui::List::rows` for what that cost).
//!
//! The builder names are Rune's (`el`, `row`, `col`, `text`, `.key`, `.role`,
//! `.focusable`, `.fill`, `.radius`, `.padding`, `.gap`, `.size`, `.motion`,
//! ...), so a Rune view ports almost line for line. Lengths are whole pixels.

use crate::gfx::{assets, Face, Rgb};
use crate::theme::Theme;
use rune_motion::{Spring, Transition};
use std::borrow::Cow;

/// A key: Rune keys are strings; here a 64-bit FNV-1a hash of one (or of a
/// number), so keys cost no allocation and compare in one instruction.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct Id(pub u64);

const FNV: u64 = 0xcbf2_9ce4_8422_2325;
const PRIME: u64 = 0x0100_0000_01b3;

impl Id {
    /// The key of a string, usable in consts.
    pub const fn of(s: &str) -> Id {
        Id(0).bytes(s.as_bytes())
    }
    /// This key with more bytes hashed in (a row's fields, say).
    pub const fn bytes(self, b: &[u8]) -> Id {
        let mut h = if self.0 == 0 { FNV } else { self.0 };
        let mut i = 0;
        while i < b.len() {
            h = (h ^ b[i] as u64).wrapping_mul(PRIME);
            i += 1;
        }
        Id(h)
    }
    /// This key with a number hashed in.
    pub const fn mix(self, v: u64) -> Id {
        self.bytes(&v.to_le_bytes())
    }
}
impl From<&str> for Id {
    fn from(s: &str) -> Id {
        Id::of(s)
    }
}
impl From<u64> for Id {
    fn from(v: u64) -> Id {
        Id(0).mix(v)
    }
}
impl From<usize> for Id {
    fn from(v: usize) -> Id {
        Id(0).mix(v as u64)
    }
}

/// What a press means, delivered to `View::on`: a tag and an argument (the
/// row index, say) in one number.
pub type Act = u32;
pub const fn act(tag: u16, arg: u16) -> Act {
    (tag as u32) << 16 | arg as u32
}
pub const fn act_tag(a: Act) -> u16 {
    (a >> 16) as u16
}
pub const fn act_arg(a: Act) -> u16 {
    a as u16
}

/// A theme colour by name. Elements keep names, not values, so a theme or
/// accent change (which glides, `theme::Fade`) repaints without a new view.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tok {
    Ground,
    Panel,
    Card,
    Edge,
    Sep,
    Sel,
    Line,
    Faint,
    Ink,
    Dim,
    Accent,
    AccentSoft,
    OnAccent,
    Ok,
    Warn,
    Danger,
}
impl Tok {
    pub fn of(self, t: &Theme) -> Rgb {
        match self {
            Tok::Ground => t.ground,
            Tok::Panel => t.panel,
            Tok::Card => t.card,
            Tok::Edge => t.edge,
            Tok::Sep => t.sep,
            Tok::Sel => t.sel,
            Tok::Line => t.line,
            Tok::Faint => t.faint,
            Tok::Ink => t.ink,
            Tok::Dim => t.dim,
            Tok::Accent => t.accent,
            Tok::AccentSoft => t.accent_soft,
            Tok::OnAccent => t.on_accent,
            Tok::Ok => t.ok,
            Tok::Warn => t.warn,
            Tok::Danger => t.danger,
        }
    }
}

/// A colour: a theme token, a fixed value, or a token mixed into another
/// (`Mix(a, b, t)` is `gfx::mix(a, b, t)`: `t`/255 of `a` over `b`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum C {
    T(Tok),
    Rgb(Rgb),
    Mix(Tok, Tok, u8),
}
impl C {
    pub fn of(self, t: &Theme) -> Rgb {
        match self {
            C::T(k) => k.of(t),
            C::Rgb(v) => v,
            C::Mix(a, b, m) => crate::gfx::mix(a.of(t), b.of(t), m as u32),
        }
    }
}
impl From<Tok> for C {
    fn from(t: Tok) -> C {
        C::T(t)
    }
}

/// A length along one axis.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Len {
    #[default]
    Auto,
    Px(i16),
    /// the parent's whole content box
    Full,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Align {
    Start,
    Center,
    End,
    Stretch,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Justify {
    Start,
    Center,
    End,
    Between,
}

/// Layout, in whole pixels: a flex box (Rune's model, solved by taffy
/// through rune-taffy, src/rune/layout.rs).
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Lay {
    pub row: bool,
    pub w: Len,
    pub h: Len,
    pub min_w: Option<i16>,
    pub max_w: Option<i16>,
    pub min_h: Option<i16>,
    pub max_h: Option<i16>,
    /// left, top, right, bottom
    pub pad: [i16; 4],
    pub margin: [i16; 4],
    pub gap: i16,
    pub grow: u8,
    /// may get smaller than its content (truncated text)
    pub shrink: bool,
    pub items: Option<Align>,
    pub justify: Option<Justify>,
    pub align_self: Option<Align>,
    /// out of the flow at (left, top) of the parent's padding box
    pub abs: Option<(i16, i16)>,
    /// a grid of this many equal columns (Rune's `equal_columns`)
    pub cols: u8,
    /// one scrolling axis (vertical): children keep their size, the box
    /// clips them and scrolls to the focus
    pub scroll: bool,
}

/// A text leaf.
#[derive(Clone)]
pub struct Text {
    pub s: Cow<'static, str>,
    pub face: &'static Face,
    pub color: C,
    /// cut with "…" to the box (and the box may shrink below the text)
    pub truncate: bool,
    /// wrapped to the box's width (`ui::wrap_px`), lines kept at layout
    pub wrap: bool,
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Text({:?}, ascent {})", self.s, self.face.ascent)
    }
}

#[derive(Clone, Debug)]
pub enum Kind {
    Box,
    Text(Text),
    /// an icon mask (14 px, or 20 px for `assets::icon20` masks)
    Icon(&'static [u8], C),
    /// a box the view paints itself (`View::canvas`): clock digits, the
    /// mascot, a wasm app
    Canvas(u32),
}

/// How the focus highlight of a focus group looks.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Hl {
    /// a row a step lighter with an accent ring (`ui::focus_row`)
    #[default]
    Row,
    /// an accent ring round an app tile (`ui::tile_ring`)
    Tile,
    /// the group draws its own focus (views read `Vx::focused`)
    None,
}

/// One element's own data (all of an `El` but its children).
#[derive(Clone, Debug)]
pub struct Data {
    pub kind: Kind,
    pub key: Option<Id>,
    pub lay: Lay,
    pub fill: Option<C>,
    /// a hairline edge in this colour (Rune's grouped card, `ui::surface_c`)
    pub edge: Option<C>,
    pub radius: u8,
    /// a soft shadow under it (raised sheets, `ui::raised`)
    pub shadow: bool,
    /// a rune-kit component painted in this box (src/rune/kit.rs)
    pub comp: Option<crate::rune::kit::Comp>,
    pub role: &'static str,
    pub label: Option<Cow<'static, str>>,
    pub checked: Option<bool>,
    pub focusable: bool,
    pub focus_group: bool,
    pub autofocus: bool,
    pub hl: Hl,
    /// hairlines between the children (grouped lists), not next to the focus
    pub separators: bool,
    pub on_press: Option<Act>,
    /// fill changes glide on this spring (Rune's `.motion`)
    pub motion: Option<Spring>,
    /// enters and leaves with this transition (presence)
    pub transition: Option<Transition>,
    /// moves and resizes glide on this spring (Rune's `.animate_layout`)
    pub layout_anim: Option<Spring>,
    /// hands its geometry to the element with the same id that appears as
    /// it goes (matched geometry)
    pub matched: Option<Id>,
    /// a scroll box held this many pixels up from its end (a chat log that
    /// follows what arrives), instead of revealing the focus
    pub scroll_back: Option<i32>,
}

/// An element and its children.
#[derive(Clone, Debug)]
pub struct El {
    pub d: Data,
    pub children: Vec<El>,
}

// The constructors, `child`/`maybe` and the text setters are not inlined:
// a view calls them a hundred times, and inlined each call was a copy of
// the whole default element (the drawer's view alone was 29 KB; the resident
// core has a size gate, docs/design-rune-drawer-claude.md section 0).
#[inline(never)]
fn new(kind: Kind) -> El {
    El {
        d: Data {
            kind,
            key: None,
            lay: Lay::default(),
            fill: None,
            edge: None,
            radius: 0,
            shadow: false,
            comp: None,
            role: "",
            label: None,
            checked: None,
            focusable: false,
            focus_group: false,
            autofocus: false,
            hl: Hl::Row,
            separators: false,
            on_press: None,
            motion: None,
            transition: None,
            layout_anim: None,
            matched: None,
            scroll_back: None,
        },
        children: Vec::new(),
    }
}

/// A box (a column, as in Rune).
#[inline(never)]
pub fn el() -> El {
    new(Kind::Box)
}
/// Children side by side.
#[inline(never)]
pub fn row() -> El {
    let mut e = new(Kind::Box);
    e.d.lay.row = true;
    e
}
/// Children one under another.
#[inline(never)]
pub fn col() -> El {
    new(Kind::Box)
}
/// `n` equal columns.
#[inline(never)]
pub fn grid(n: u8) -> El {
    let mut e = new(Kind::Box);
    e.d.lay.cols = n.max(1);
    e
}
/// A growing gap.
pub fn spacer() -> El {
    el().grow()
}
/// Text in the body face (Medium 13), in the text colour.
#[inline(never)]
pub fn text(s: impl Into<Cow<'static, str>>) -> El {
    new(Kind::Text(Text { s: s.into(), face: &assets::M13, color: C::T(Tok::Ink), truncate: false, wrap: false }))
}
/// An icon mask in the text colour.
#[inline(never)]
pub fn icon(mask: &'static [u8]) -> El {
    new(Kind::Icon(mask, C::T(Tok::Ink)))
}
/// A box the view paints itself (`View::canvas(id, ..)`); give it a size.
#[inline(never)]
pub fn canvas(id: u32) -> El {
    new(Kind::Canvas(id))
}

macro_rules! lay {
    ($($(#[$m:meta])* $name:ident($($a:ident: $t:ty),*) => |$l:ident| $body:expr;)*) => {
        $( $(#[$m])* pub fn $name(mut self, $($a: $t),*) -> El { let $l = &mut self.d.lay; $body; self } )*
    };
}

impl El {
    lay! {
        w(v: i32) => |l| l.w = Len::Px(v as i16);
        h(v: i32) => |l| l.h = Len::Px(v as i16);
        w_full() => |l| l.w = Len::Full;
        h_full() => |l| l.h = Len::Full;
        min_w(v: i32) => |l| l.min_w = Some(v as i16);
        max_w(v: i32) => |l| l.max_w = Some(v as i16);
        min_h(v: i32) => |l| l.min_h = Some(v as i16);
        max_h(v: i32) => |l| l.max_h = Some(v as i16);
        padding(v: i32) => |l| l.pad = [v as i16; 4];
        px(v: i32) => |l| { l.pad[0] = v as i16; l.pad[2] = v as i16 };
        py(v: i32) => |l| { l.pad[1] = v as i16; l.pad[3] = v as i16 };
        pl(v: i32) => |l| l.pad[0] = v as i16;
        pt(v: i32) => |l| l.pad[1] = v as i16;
        pr(v: i32) => |l| l.pad[2] = v as i16;
        pb(v: i32) => |l| l.pad[3] = v as i16;
        ml(v: i32) => |l| l.margin[0] = v as i16;
        mt(v: i32) => |l| l.margin[1] = v as i16;
        mr(v: i32) => |l| l.margin[2] = v as i16;
        mb(v: i32) => |l| l.margin[3] = v as i16;
        mx(v: i32) => |l| { l.margin[0] = v as i16; l.margin[2] = v as i16 };
        gap(v: i32) => |l| l.gap = v as i16;
        grow() => |l| l.grow = 1;
        shrink() => |l| l.shrink = true;
        items_start() => |l| l.items = Some(Align::Start);
        items_center() => |l| l.items = Some(Align::Center);
        items_end() => |l| l.items = Some(Align::End);
        justify_center() => |l| l.justify = Some(Justify::Center);
        justify_end() => |l| l.justify = Some(Justify::End);
        justify_between() => |l| l.justify = Some(Justify::Between);
        self_center() => |l| l.align_self = Some(Align::Center);
        self_start() => |l| l.align_self = Some(Align::Start);
        self_end() => |l| l.align_self = Some(Align::End);
        /// Out of the flow, at (x, y) in the parent's padding box.
        absolute(x: i32, y: i32) => |l| l.abs = Some((x as i16, y as i16));
        /// Scroll vertically: the box clips its children and keeps the focus in view.
        scroll_y() => |l| l.scroll = true;
    }
    /// Scroll vertically, held `back` pixels up from the end: 0 follows the
    /// end as the content grows (a chat log); the view moves `back` with the
    /// arrows (`Vx::scroll_room` says how far it can go).
    pub fn scroll_from_end(mut self, back: i32) -> El {
        self.d.lay.scroll = true;
        self.d.scroll_back = Some(back.max(0));
        self
    }
    pub fn size(self, w: i32, h: i32) -> El {
        self.w(w).h(h)
    }
    /// Children centred both ways.
    pub fn center(self) -> El {
        self.items_center().justify_center()
    }

    pub fn key(mut self, k: impl Into<Id>) -> El {
        self.d.key = Some(k.into());
        self
    }
    pub fn role(mut self, r: &'static str) -> El {
        self.d.role = r;
        self
    }
    pub fn label(mut self, s: impl Into<Cow<'static, str>>) -> El {
        self.d.label = Some(s.into());
        self
    }
    pub fn checked(mut self, on: bool) -> El {
        self.d.checked = Some(on);
        self
    }
    pub fn focusable(mut self) -> El {
        self.d.focusable = true;
        self
    }
    /// Drawn the same, but neither it nor anything in it takes the focus
    /// (what is under an open sheet or dialog).
    pub fn inert(mut self) -> El {
        self.d.focusable = false;
        self.d.focus_group = false;
        self.children = self.children.into_iter().map(El::inert).collect();
        self
    }
    /// The arrows move inside this group by its role's rule (src/rune/focus.rs).
    pub fn focus_group(mut self) -> El {
        self.d.focus_group = true;
        self
    }
    /// Focused when the view first shows (or when the focus is lost).
    pub fn autofocus(mut self) -> El {
        self.d.autofocus = true;
        self
    }
    pub fn focus_highlight(mut self, h: Hl) -> El {
        self.d.hl = h;
        self
    }
    pub fn separators(mut self) -> El {
        self.d.separators = true;
        self
    }
    pub fn on_press(mut self, a: Act) -> El {
        self.d.on_press = Some(a);
        self
    }
    pub fn fill(mut self, c: impl Into<C>) -> El {
        self.d.fill = Some(c.into());
        self
    }
    pub fn edge(mut self, c: impl Into<C>) -> El {
        self.d.edge = Some(c.into());
        self
    }
    pub fn radius(mut self, r: i32) -> El {
        self.d.radius = r.clamp(0, 255) as u8;
        self
    }
    pub fn shadow(mut self) -> El {
        self.d.shadow = true;
        self
    }
    pub fn comp(mut self, c: crate::rune::kit::Comp) -> El {
        self.d.comp = Some(c);
        self
    }
    /// Fill changes glide on `s`.
    pub fn motion(mut self, s: Spring) -> El {
        self.d.motion = Some(s);
        self
    }
    /// Enters and leaves with `t` (needs a key).
    pub fn transition(mut self, t: Transition) -> El {
        self.d.transition = Some(t);
        self
    }
    /// Position and size changes glide on `s` (needs a key).
    pub fn animate_layout(mut self, s: Spring) -> El {
        self.d.layout_anim = Some(s);
        self
    }
    /// Matched geometry: when an element with this id goes and another with
    /// the same id comes in one change, the new one starts where the old one
    /// was and morphs to its own place (needs a key).
    pub fn matched(mut self, m: impl Into<Id>) -> El {
        self.d.matched = Some(m.into());
        self
    }

    // ---- text and icons
    #[inline(never)]
    pub fn font(mut self, f: &'static Face) -> El {
        if let Kind::Text(t) = &mut self.d.kind {
            t.face = f;
        }
        self
    }
    /// The text or icon colour.
    #[inline(never)]
    pub fn color(mut self, c: impl Into<C>) -> El {
        match &mut self.d.kind {
            Kind::Text(t) => t.color = c.into(),
            Kind::Icon(_, k) => *k = c.into(),
            _ => {}
        }
        self
    }
    /// Cut the text with "…" to its box, which may shrink below the text.
    #[inline(never)]
    pub fn truncate(mut self) -> El {
        if let Kind::Text(t) = &mut self.d.kind {
            t.truncate = true;
        }
        self.d.lay.shrink = true;
        self
    }
    /// Wrap the text to its box's width.
    #[inline(never)]
    pub fn wrap(mut self) -> El {
        if let Kind::Text(t) = &mut self.d.kind {
            t.wrap = true;
        }
        self.d.lay.shrink = true;
        self
    }

    #[inline(never)]
    pub fn child(mut self, c: El) -> El {
        self.children.push(c);
        self
    }
    pub fn children(mut self, it: impl IntoIterator<Item = El>) -> El {
        self.children.extend(it);
        self
    }
    /// The child if there is one (`.maybe(cond.then(|| ...))`).
    #[inline(never)]
    pub fn maybe(mut self, c: Option<El>) -> El {
        if let Some(c) = c {
            self.children.push(c);
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_hash_without_allocating_and_differ() {
        const A: Id = Id::of("off");
        assert_eq!(A, Id::from("off"));
        assert_ne!(Id::of("off"), Id::of("restart"));
        assert_ne!(Id::from(1usize), Id::from(2usize));
        assert_eq!(act_tag(act(3, 7)), 3);
        assert_eq!(act_arg(act(3, 7)), 7);
    }

    #[test]
    fn inert_keeps_the_look_and_drops_the_focus() {
        let l = col().focus_group().fill(Tok::Panel).child(el().focusable()).child(row().child(el().focusable())).inert();
        assert!(!l.d.focus_group && !l.children[0].d.focusable && !l.children[1].children[0].d.focusable);
        assert!(l.d.fill.is_some());
    }
}
