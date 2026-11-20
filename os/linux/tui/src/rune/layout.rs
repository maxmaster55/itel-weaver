//! Layout through rune-taffy: the element tree is flattened into `Node`s
//! (preorder), committed to Rune's retained `LayoutStore` (post-order, keyed
//! by each node's path id, so an unchanged subtree keeps its cached layout),
//! solved by taffy's flexbox/grid at the screen's size, and snapped to whole
//! pixels: each edge is rounded on its own, as Rune's pixel snap does, so
//! neighbours never overlap or leave a gap.
//!
//! Text is measured with the baked faces (`gfx::tw`), wrapped with
//! `ui::wrap_px`; a text box is the face's ascent + descent high, with the
//! baseline at its top + ascent.

use super::el::{Align, Data, El, Id, Justify, Kind, Len};
use crate::gfx::{assets, tw, Face};
use rune_taffy::prelude::{AlignContent, AlignItems, AvailableSpace, CompactStyle, Dimension, FlexDirection, LengthPercentageAuto, Rect, Size};
use rune_taffy::{LayoutStore, SlotId};
use taffy::style::Overflow;
use taffy::tree::{LayoutInput, LayoutOutput};

pub(crate) const NONE: u32 = u32::MAX;

/// A box in whole pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct R {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}
impl R {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> R {
        R { x, y, w, h }
    }
    pub fn moved(self, dx: i32, dy: i32) -> R {
        R { x: self.x + dx, y: self.y + dy, ..self }
    }
    pub fn bottom(self) -> i32 {
        self.y + self.h
    }
    pub fn cx(self) -> i32 {
        self.x + self.w / 2
    }
    pub fn cy(self) -> i32 {
        self.y + self.h / 2
    }
}

/// One element after flattening and layout.
#[derive(Clone, Debug)]
pub struct Node {
    pub d: Data,
    /// the path id: the parent's id with this element's key (or its place
    /// among unkeyed siblings) hashed in
    pub id: u64,
    pub parent: u32,
    /// one past the last node of this subtree
    pub end: u32,
    /// kept by the layout store, or animated by the scene (`in_scene`)
    pub in_scene: bool,
    pub slot: SlotId,
    /// where layout put it, in the view's coordinates (before motion and scroll)
    pub rect: R,
    /// scroll boxes: how tall the children are, from the content top
    pub content_h: i32,
    /// text: the wrapped lines, or the cut line of a truncated text
    pub lines: Vec<String>,
}

impl Node {
    /// The key focus is known by: the element's key, else its path id.
    pub fn focus_key(&self) -> Id {
        self.d.key.unwrap_or(Id(self.id))
    }
    /// The children's indices.
    pub fn kids(nodes: &[Node], i: usize) -> Kids<'_> {
        Kids { nodes, j: i + 1, end: nodes[i].end as usize }
    }
}

pub struct Kids<'a> {
    nodes: &'a [Node],
    j: usize,
    end: usize,
}
impl Iterator for Kids<'_> {
    type Item = usize;
    fn next(&mut self) -> Option<usize> {
        if self.j >= self.end {
            return None;
        }
        let j = self.j;
        self.j = self.nodes[j].end as usize;
        Some(j)
    }
}

/// Flatten `root` into `out` in preorder, with path ids.
pub fn flatten(root: El, out: &mut Vec<Node>) {
    out.clear();
    go(root, NONE, Id::of("rune:root").0, out);
}

fn go(e: El, parent: u32, id: u64, out: &mut Vec<Node>) {
    let me = out.len();
    let El { d, children } = e;
    let in_scene = d.key.is_some()
        && (d.transition.is_some() || d.layout_anim.is_some() || d.matched.is_some() || d.motion.is_some() || d.comp.as_ref().is_some_and(|c| c.anim().is_some()));
    out.push(Node { d, id, parent, end: 0, in_scene, slot: SlotId::default(), rect: R::default(), content_h: 0, lines: Vec::new() });
    let first_kid = out.len();
    for (k, c) in children.into_iter().enumerate() {
        let mut cid = match c.d.key {
            Some(key) => Id(id).mix(1).mix(key.0).0,
            None => Id(id).mix(0).mix(k as u64).0,
        };
        // a key used twice among siblings: the second copy is told apart by
        // its place (it then animates as a new element)
        let mut j = first_kid;
        while j < out.len() {
            if out[j].id == cid {
                cid = Id(cid).mix(k as u64).0;
            }
            j = out[j].end as usize;
        }
        go(c, me as u32, cid, out);
    }
    out[me].end = out.len() as u32;
}

/// The face's line height.
pub fn line_h(f: &Face) -> i32 {
    f.ascent + f.descent
}

/// A leaf's own size: `(width, height)` for an available width (None = as
/// wide as it likes, Some(0) = as narrow as it can be).
fn intrinsic(d: &Data, avail: Option<i32>) -> (i32, i32) {
    match &d.kind {
        Kind::Text(t) => {
            let lh = line_h(t.face);
            if t.wrap {
                // as wide as its longest paragraph
                let full = t.s.split('\n').map(|p| tw(t.face, p)).max().unwrap_or(0);
                return match avail {
                    Some(0) => (0, lh),
                    Some(w) => (full.min(w), lh * crate::ui::wrap_px(t.face, &t.s, w).len().max(1) as i32),
                    None => (full, lh * t.s.split('\n').count() as i32),
                };
            }
            let full = tw(t.face, &t.s);
            if t.truncate {
                return (avail.map_or(full, |w| full.min(w)), lh);
            }
            (full, lh)
        }
        Kind::Icon(m, _) => {
            let s = if m.len() == 400 { 20 } else { assets::ICON_SIZE as i32 };
            (s, s)
        }
        _ => d.comp.as_ref().map_or((0, 0), |c| c.size()),
    }
}

/// What a leaf's measure depends on (the store re-measures when it changes).
fn measure_hash(d: &Data) -> Option<u64> {
    match &d.kind {
        Kind::Text(t) => Some(Id::of(&t.s).mix(t.face as *const Face as u64).mix(t.wrap as u64 * 2 + t.truncate as u64).0),
        Kind::Icon(m, _) => Some(m.len() as u64),
        _ => d.comp.as_ref().map(|c| c.measure_hash()),
    }
}

fn style(d: &Data, leaf: bool) -> CompactStyle {
    let l = &d.lay;
    let mut s = CompactStyle::rune_base(if l.row { FlexDirection::Row } else { FlexDirection::Column });
    let dim = |v: Len| match v {
        Len::Auto => Dimension::auto(),
        Len::Px(p) => Dimension::length(p as f32),
        Len::Full => Dimension::percent(1.0),
    };
    let px = |v: i16| LengthPercentageAuto::length(v as f32);
    if l.w != Len::Auto {
        s.set_width(dim(l.w));
    }
    if l.h != Len::Auto {
        s.set_height(dim(l.h));
    }
    match l.min_w {
        Some(v) => s.set_min_width(px(v)),
        // a box that may shrink below its content
        None if l.shrink => s.set_min_width(px(0)),
        None => {}
    }
    if let Some(v) = l.max_w {
        s.set_max_width(px(v));
    }
    if let Some(v) = l.min_h {
        s.set_min_height(px(v));
    }
    if let Some(v) = l.max_h {
        s.set_max_height(px(v));
    }
    let [pl, pt, pr, pb] = l.pad;
    if pl != 0 {
        s.set_pad_left(pl as f32);
    }
    if pt != 0 {
        s.set_pad_top(pt as f32);
    }
    if pr != 0 {
        s.set_pad_right(pr as f32);
    }
    if pb != 0 {
        s.set_pad_bottom(pb as f32);
    }
    let [ml, mt, mr, mb] = l.margin;
    s.set_margin_left(ml as f32);
    s.set_margin_top(mt as f32);
    s.set_margin_right(mr as f32);
    s.set_margin_bottom(mb as f32);
    if l.gap != 0 {
        s.set_gap(l.gap as f32, l.gap as f32);
    }
    if l.grow > 0 {
        s.set_flex_grow(l.grow as f32);
    }
    if l.shrink {
        s.set_flex_shrink(1.0);
    }
    let al = |a: Align| match a {
        Align::Start => AlignItems::START,
        Align::Center => AlignItems::CENTER,
        Align::End => AlignItems::END,
        Align::Stretch => AlignItems::STRETCH,
    };
    if let Some(a) = l.items {
        s.set_align_items(al(a));
    }
    if let Some(a) = l.align_self {
        s.set_align_self(Some(al(a)));
    }
    if let Some(j) = l.justify {
        s.set_justify_content(match j {
            Justify::Start => AlignContent::START,
            Justify::Center => AlignContent::CENTER,
            Justify::End => AlignContent::END,
            Justify::Between => AlignContent::SPACE_BETWEEN,
        });
    }
    if let Some((x, y)) = l.abs {
        s.set_absolute_inset(Rect { left: px(x), top: px(y), right: LengthPercentageAuto::auto(), bottom: LengthPercentageAuto::auto() });
    }
    if l.cols > 0 && !leaf {
        s.set_equal_columns(l.cols as usize);
    }
    if l.scroll {
        s.set_overflow(Overflow::Visible, Overflow::Scroll);
    }
    s
}

/// Rune's retained layout store, committed once per view change.
#[derive(Default)]
pub struct Layout {
    store: LayoutStore,
}

impl Layout {
    /// Lay `nodes` (from `flatten`) out in a `w` x `h` screen.
    pub fn run(&mut self, nodes: &mut [Node], w: i32, h: i32) {
        if nodes.is_empty() {
            return;
        }
        self.store.begin_commit();
        let (mut root, _) = sync(&mut self.store, nodes, 0);
        self.store.end_commit(&mut root, |me, slot| nodes[me as usize].slot = slot);
        {
            let nodes = &*nodes;
            let room = Size { width: AvailableSpace::Definite(w as f32), height: AvailableSpace::Definite(h as f32) };
            self.store.compute_layout(root, room, |inputs: LayoutInput, ctx: Option<usize>, st: &CompactStyle| -> LayoutOutput {
                taffy::compute_leaf_layout(inputs, st, |_, _| 0.0, |known, avail| {
                    let Some(i) = ctx else { return Size::ZERO };
                    let limit = known.width.map(|w| w.round() as i32).or(match avail.width {
                        AvailableSpace::Definite(w) => Some(w.round() as i32),
                        AvailableSpace::MinContent => Some(0),
                        AvailableSpace::MaxContent => None,
                    });
                    let (iw, ih) = intrinsic(&nodes[i].d, limit);
                    Size { width: known.width.unwrap_or(iw as f32), height: known.height.unwrap_or(ih as f32) }
                })
            });
        }
        place(&self.store, nodes);
    }
}

/// Commit node `i`'s subtree to the store (children first, as the store
/// wants); returns its slot and whether anything in it changed.
fn sync(store: &mut LayoutStore, nodes: &mut [Node], i: usize) -> (SlotId, bool) {
    let mark = store.begin_children();
    let mut dirty = false;
    let end = nodes[i].end as usize;
    let mut j = i + 1;
    while j < end {
        let (s, d) = sync(store, nodes, j);
        store.push_child(s);
        dirty |= d;
        j = nodes[j].end as usize;
    }
    let leaf = end == i + 1;
    let measure = if leaf { measure_hash(&nodes[i].d) } else { None };
    let st = style(&nodes[i].d, leaf);
    let (slot, d) = store.sync_node(nodes[i].id, i as u32, st, measure, false, mark, dirty);
    nodes[i].slot = slot;
    (slot, d)
}

/// Absolute positions, snapped edge by edge; scroll extents; text lines.
fn place(store: &LayoutStore, nodes: &mut [Node]) {
    let mut abs: Vec<(f32, f32)> = Vec::with_capacity(nodes.len());
    for i in 0..nodes.len() {
        let b = store.box_layout(nodes[i].slot);
        let p = nodes[i].parent;
        let (px, py) = if p == NONE { (0.0, 0.0) } else { abs[p as usize] };
        let (ax, ay) = (px + b.x, py + b.y);
        abs.push((ax, ay));
        let (x0, y0) = (ax.round() as i32, ay.round() as i32);
        let (x1, y1) = ((ax + b.w).round() as i32, (ay + b.h).round() as i32);
        nodes[i].rect = R::new(x0, y0, x1 - x0, y1 - y0);
        nodes[i].lines.clear();
        if let Kind::Text(t) = &nodes[i].d.kind {
            let w = nodes[i].rect.w;
            if t.wrap {
                nodes[i].lines = crate::ui::wrap_px(t.face, &t.s, w.max(1));
            } else if t.truncate && tw(t.face, &t.s) > w {
                nodes[i].lines.push(crate::gfx::fit(t.face, &t.s, w));
            }
        }
    }
    for i in 0..nodes.len() {
        if !nodes[i].d.lay.scroll {
            continue;
        }
        let top = nodes[i].rect.y + nodes[i].d.lay.pad[1] as i32;
        let mut bottom = top;
        for j in Node::kids(nodes, i) {
            bottom = bottom.max(nodes[j].rect.bottom() + nodes[j].d.lay.margin[3] as i32);
        }
        nodes[i].content_h = bottom - top;
    }
}

/// The content box of a scroll node: (top, height).
pub fn viewport(n: &Node) -> (i32, i32) {
    let [_, pt, _, pb] = n.d.lay.pad;
    (n.rect.y + pt as i32, n.rect.h - pt as i32 - pb as i32)
}

#[cfg(test)]
mod tests {
    use super::super::el::*;
    use super::*;
    use crate::gfx::assets::{M13, R11};

    fn lay(e: El, w: i32, h: i32) -> Vec<Node> {
        let mut nodes = Vec::new();
        flatten(col().size(w, h).child(e), &mut nodes);
        Layout::default().run(&mut nodes, w, h);
        nodes
    }
    fn rects(n: &[Node]) -> Vec<(i32, i32, i32, i32)> {
        n.iter().skip(1).map(|n| (n.rect.x, n.rect.y, n.rect.w, n.rect.h)).collect()
    }

    #[test]
    fn column_padding_gap_and_fixed_sizes() {
        let n = lay(col().w_full().padding(6).gap(4).child(el().h(10)).child(el().size(50, 20)), 240, 100);
        assert_eq!(rects(&n), vec![(0, 0, 240, 46), (6, 6, 228, 10), (6, 20, 50, 20)]);
    }

    #[test]
    fn row_grow_fills_between_fixed_children() {
        let n = lay(row().w(200).child(el().size(20, 10)).child(el().grow().h(10)).child(el().size(30, 10)), 240, 50);
        assert_eq!(rects(&n), vec![(0, 0, 200, 10), (0, 0, 20, 10), (20, 0, 150, 10), (170, 0, 30, 10)]);
    }

    #[test]
    fn grid_columns_are_equal_and_snap_to_pixels() {
        // 100 / 3 is not whole: the edges round, so the cells tile exactly
        let n = lay(grid(3).w(100).children((0..4).map(|_| el().h(10))), 240, 50);
        let r = rects(&n);
        assert_eq!(r[1], (0, 0, 33, 10));
        assert_eq!(r[2], (33, 0, 34, 10));
        assert_eq!(r[3], (67, 0, 33, 10));
        assert_eq!(r[4], (0, 10, 33, 10));
    }

    #[test]
    fn absolute_child_leaves_the_flow() {
        let n = lay(col().size(100, 40).padding(4).child(el().size(10, 10).absolute(-9, 5)).child(el().h(8)), 240, 50);
        assert_eq!(rects(&n), vec![(0, 0, 100, 40), (-9, 5, 10, 10), (4, 4, 92, 8)]);
    }

    #[test]
    fn text_measures_with_the_face_and_truncates_in_a_row() {
        let s = "From your computer, a long title";
        let full = tw(&M13, s);
        let n = lay(row().w(120).child(text(s).truncate().grow()).child(text("20/11").font(&R11).ml(14)), 240, 50);
        let when = tw(&R11, "20/11");
        // the title gets what is left, the date keeps its width
        assert_eq!(n[2].rect.w, 120 - 14 - when);
        assert_eq!(n[2].rect.h, line_h(&M13));
        assert!(full > n[2].rect.w);
        assert!(n[2].lines[0].ends_with('\u{2026}'));
        assert_eq!(n[3].rect.x, 120 - when);
    }

    #[test]
    fn wrapped_text_is_as_tall_as_its_lines() {
        let s = "one two three four five six seven eight nine ten";
        let n = lay(col().w(80).child(text(s).font(&R11).wrap()), 240, 200);
        let lines = crate::ui::wrap_px(&R11, s, 80).len() as i32;
        assert!(lines > 1);
        assert_eq!(n[2].rect.h, lines * line_h(&R11));
        assert_eq!(n[2].lines.len() as i32, lines);
    }

    #[test]
    fn scroll_box_keeps_children_and_reports_their_extent() {
        let n = lay(col().max_h(50).padding(3).scroll_y().children((0..5).map(|_| el().h(20))), 240, 300);
        assert_eq!(n[1].rect.h, 50);
        assert_eq!(n[1].content_h, 100);
        assert_eq!(n[6].rect, R::new(3, 83, 234, 20));
    }

    #[test]
    fn relayout_reuses_the_store() {
        let mut l = Layout::default();
        let mut nodes = Vec::new();
        for w in [100, 140] {
            flatten(col().size(240, 50).child(row().w(w).child(el().grow().h(5))), &mut nodes);
            l.run(&mut nodes, 240, 50);
            assert_eq!(nodes[2].rect.w, w);
        }
    }
}
