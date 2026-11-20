//! Painting: walks the laid-out tree into `gfx::Canvas` calls, at the
//! scene's presented places. No allocation per frame: text cut to its box
//! and wrapped lines are kept at layout time.
//!
//! A scene node is drawn at its presented rect and opacity, and its
//! children ride it; an element fading out is drawn with its colours mixed
//! toward what is under it (the canvas has no layers). Scroll boxes clip
//! their children and draw Rune's thin scroll mark; a focus group draws its
//! hairlines, then the focus highlight, under its children.

use super::el::{Hl, Kind};
use super::layout::{viewport, Node, R};
use super::tree::{snap, Ghost, Tree, P_COMP};
use crate::gfx::{mix, Canvas, Rgb};
use crate::theme::Theme;
use crate::ui;
use rune_motion::{prop, NodeId};

/// Where a subtree is drawn: the offset its ancestors' motion and scrolling
/// give it, the scroll alone (scene rects already carry the motion), its
/// opacity, and the colour under it.
#[derive(Clone, Copy)]
struct At {
    dx: i32,
    dy: i32,
    sy: i32,
    alpha: f32,
    under: Rgb,
}

struct Painter<'a> {
    tree: &'a Tree,
    t: &'a Theme,
    canvas: &'a mut dyn FnMut(u32, &mut Canvas, R),
    /// the node whose children hold the focus: it draws the highlight
    hl_host: Option<u32>,
}

/// Paint `tree` with theme `t`; `canvas(id, g, rect)` paints `canvas(id)`
/// elements.
pub fn paint(tree: &Tree, g: &mut Canvas, t: &Theme, canvas: &mut dyn FnMut(u32, &mut Canvas, R)) {
    if tree.nodes.is_empty() {
        return;
    }
    let hl_host = tree.focus.map(|f| tree.nodes[f].parent);
    let mut p = Painter { tree, t, canvas, hl_host };
    let root = At { dx: 0, dy: 0, sy: 0, alpha: 1.0, under: t.ground };
    p.node(g, &tree.nodes, 0, root, true);
    for gh in &tree.ghosts {
        if tree.find(gh.parent).is_none() {
            p.ghost(g, gh, root);
        }
    }
}

impl Painter<'_> {
    /// Where node `n` is drawn and its own opacity.
    fn placed(&self, n: &Node, at: At) -> (R, f32) {
        if n.in_scene {
            if let Some(p) = self.tree.scene.presented(NodeId(n.id)) {
                return (snap(p.rect).moved(0, at.sy), p.opacity);
            }
        }
        (n.rect.moved(at.dx, at.dy), 1.0)
    }

    fn ghost(&mut self, g: &mut Canvas, gh: &Ghost, at: At) {
        self.node(g, &gh.nodes, 0, at, false);
    }

    fn node(&mut self, g: &mut Canvas, nodes: &[Node], i: usize, at: At, live: bool) {
        let n = &nodes[i];
        let (r, own) = self.placed(n, at);
        let alpha = at.alpha * own;
        if alpha < 0.004 {
            return;
        }
        let faded;
        let t = if alpha < 0.999 {
            faded = self.t.faded(at.under, alpha);
            &faded
        } else {
            self.t
        };
        let rad = n.d.radius as i32;
        // the fill: a gliding one from the scene while it moves
        let mut fill = n.d.fill.map(|c| c.of(t));
        if n.in_scene && n.d.motion.is_some() && self.tree.scene.store().is_animating(NodeId(n.id), prop::FILL) {
            if let Some(c) = self.tree.scene.get(NodeId(n.id), prop::FILL) {
                let ch = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
                fill = Some(mix(ch(c.r) << 16 | ch(c.g) << 8 | ch(c.b), at.under, (alpha * 255.0) as u32));
            }
        }
        if n.d.shadow {
            g.shadow(r.x, r.y, r.w, r.h, rad, 0x000000, (110.0 * alpha) as u32);
        }
        match (n.d.edge.map(|c| c.of(t)), fill) {
            (Some(e), Some(f)) => ui::surface_c(g, r.x, r.y, r.w, r.h, rad, e, f),
            (Some(e), None) => g.rr_ring(r.x, r.y, r.w, r.h, rad, 1.0, e),
            (None, Some(f)) => g.rr(r.x, r.y, r.w, r.h, rad, f, 255),
            (None, None) => {}
        }
        if let Some(c) = &n.d.comp {
            let v = if n.in_scene { self.tree.scene.get(NodeId(n.id), P_COMP) } else { None };
            c.paint(g, t, r, v.or(c.anim()).unwrap_or(0.0), alpha);
        }
        match &n.d.kind {
            Kind::Box => {}
            Kind::Text(x) => {
                let c = x.color.of(t);
                let base = r.y + x.face.ascent;
                if x.wrap {
                    // a right-to-left paragraph (Arabic) sits on the right
                    let lh = super::layout::line_h(x.face);
                    let rtl = crate::gfx::rtl(&x.s);
                    for (k, l) in n.lines.iter().enumerate() {
                        g.tx_para(x.face, r.x, r.w, base + k as i32 * lh, l, rtl, c);
                    }
                } else {
                    g.tx(x.face, r.x, base, n.lines.first().map_or(&*x.s, |l| l), c);
                }
            }
            Kind::Icon(m, c) => g.icon(r.x, r.y, m, c.of(t)),
            Kind::Canvas(id) => (self.canvas)(*id, g, r),
        }
        if n.end as usize == i + 1 && !(live && self.tree.ghosts.iter().any(|gh| gh.parent == n.id)) {
            return;
        }
        // the children: offset by this node's motion and scroll
        let scroll = if live && n.d.lay.scroll { self.tree.scroll(n.id) } else { 0 };
        let kid = At { dx: r.x - n.rect.x, dy: r.y - n.rect.y - scroll, sy: at.sy - scroll, alpha, under: fill.unwrap_or(at.under) };
        let clip = n.d.lay.scroll.then(|| g.clip_local(r.x, r.y, r.w, r.h));
        if n.d.separators {
            self.separators(g, nodes, i, r, kid, live);
        }
        if live && self.hl_host == Some(i as u32) && n.d.hl != Hl::None {
            if let Some(h) = self.tree.highlight() {
                let h = h.moved(0, kid.sy);
                match n.d.hl {
                    Hl::Row => ui::focus_row(g, t, h.x, h.y, h.w, h.h),
                    Hl::Tile => ui::tile_ring(g, t, h.x, h.y, h.w.min(h.h)),
                    Hl::None => {}
                }
            }
        }
        for j in Node::kids(nodes, i) {
            self.node(g, nodes, j, kid, live);
        }
        if live {
            for gh in &self.tree.ghosts {
                if gh.parent == n.id {
                    self.ghost(g, gh, kid);
                }
            }
        }
        if let Some(old) = clip {
            g.restore_clip(old);
        }
        if live && n.d.lay.scroll {
            let (top, h) = viewport(n);
            let (top, total) = (top + r.y - n.rect.y, n.content_h);
            if total > h && h > 0 {
                let bh = (h * h / total).max(6);
                let by = top + scroll * (h - bh) / (total - h).max(1);
                g.rr(r.x + r.w - 4, by, 2, bh, 1, t.line, 255);
            }
        }
    }

    /// Hairlines between a group's children, inside its content box and
    /// not next to the focus highlight.
    fn separators(&self, g: &mut Canvas, nodes: &[Node], i: usize, r: R, kid: At, live: bool) {
        let (top, h) = viewport(&nodes[i]);
        let top = top + r.y - nodes[i].rect.y;
        let hl = if live && self.hl_host == Some(i as u32) { self.tree.highlight().map(|h| h.moved(0, kid.sy)) } else { None };
        for j in Node::kids(nodes, i).skip(1) {
            let (cr, a) = self.placed(&nodes[j], kid);
            if a < 0.5 {
                continue;
            }
            let sy = cr.y;
            if sy > top + h {
                break;
            }
            if sy >= top && hl.is_none_or(|h| sy < h.y - 1 || sy > h.y + h.h + 1) {
                g.hline(r.x + ui::PAD, sy, r.w - 2 * ui::PAD, self.t.sep);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::el::*;
    use super::super::kit::{self, K};
    use super::*;
    use crate::gfx::{assets, c565};

    fn draw(t: &Tree, th: &Theme) -> Canvas {
        let mut g = Canvas::new();
        g.clear(th.ground);
        paint(t, &mut g, th, &mut |_, _, _| {});
        g
    }
    fn px(g: &Canvas, x: i32, y: i32) -> u16 {
        g.px[(y * crate::gfx::W + x) as usize]
    }

    #[test]
    fn a_card_paints_as_ui_surface() {
        let th = Theme::default_theme();
        let mut t = Tree::new(240, 300);
        t.commit(col().padding(6).child(kit::card(&K).h(40)), &th);
        t.advance(0.0);
        let g = draw(&t, &th);
        let mut want = Canvas::new();
        want.clear(th.ground);
        ui::surface(&mut want, &th, 6, 6, 228, 40, ui::R_CARD);
        assert!(g.px == want.px);
    }

    #[test]
    fn text_sits_on_its_baseline_in_its_colour() {
        let th = Theme::default_theme();
        let mut t = Tree::new(240, 300);
        t.commit(col().padding(10).child(text("Hi").font(&assets::SB20).color(Tok::Accent)), &th);
        t.advance(0.0);
        let g = draw(&t, &th);
        let mut want = Canvas::new();
        want.clear(th.ground);
        want.tx(&assets::SB20, 10, 10 + assets::SB20.ascent, "Hi", th.accent);
        assert!(g.px == want.px);
    }

    #[test]
    fn list_draws_focus_row_under_the_focused_row_and_hairlines_elsewhere() {
        let th = Theme::default_theme();
        let mut t = Tree::new(240, 300);
        let rows = (0..3).map(|i| kit::list_row(&K).key(i as usize));
        t.commit(col().px(6).child(kit::list(&K).children(rows)), &th);
        t.advance(0.0);
        let g = draw(&t, &th);
        // the focused row (the first) is the selection colour inside its ring
        assert_eq!(px(&g, 120, 3 + 20), c565(th.sel));
        // the hairline between rows 2 and 3, not next to the focus
        assert_eq!(px(&g, 120, 3 + 80), c565(th.sep));
        // and none between rows 1 and 2 (next to the focus)
        assert_ne!(px(&g, 120, 3 + 40), c565(th.sep));
    }

    #[test]
    fn a_fading_element_mixes_toward_what_is_under_it() {
        let th = Theme::default_theme();
        let mut t = Tree::new(240, 300);
        let v = |on: bool| col().maybe(on.then(|| el().key("x").size(50, 50).fill(Tok::Accent).transition(K.motion.presence())));
        t.commit(v(true), &th);
        t.advance(0.0);
        t.commit(v(false), &th);
        t.advance(0.05);
        let g = draw(&t, &th);
        let p = px(&g, 25, 25);
        assert!(p != c565(th.accent) && p != c565(th.ground), "half-way colour");
    }
}
