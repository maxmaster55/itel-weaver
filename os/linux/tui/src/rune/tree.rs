//! The retained tree: the last laid-out view, reconciled with each new one
//! by key, and animated by rune-motion's `Scene`.
//!
//! Keyed elements that ask for motion (`.transition`, `.animate_layout`,
//! `.matched`, `.motion`, gliding components) are Scene nodes, parented to
//! their nearest such ancestor so a child rides its parent:
//!
//! - a new key enters (`Scene::insert`, `Mount::Animated` after the first
//!   build, which just appears);
//! - a missing key with a transition leaves: the scene plays its exit while
//!   its old subtree stays drawn (a ghost) until the scene reports it gone;
//!   without one it unmounts at once;
//! - a kept key retargets: `set_frame` glides from where it is, keeping its
//!   speed (or lands at once without `.animate_layout`);
//! - a key that goes while another with the same `.matched` id comes hands
//!   it its geometry (`Scene::match_geometry`);
//! - the focus highlight is one more node that glides between targets.
//!
//! `advance(dt)` runs the scene only while something moves, so a still
//! screen costs nothing per frame.

use super::el::{El, Id, Kind};
use super::focus::{self, Dir};
use super::layout::{flatten, viewport, Layout, Node, NONE, R};
use crate::motion::Anim;
use crate::theme::Theme;
use rune_motion::{motion as tok, prop, Color, LayoutAnim, Mount, NodeId, NodeSpec, Prop, PropClass, Rect, Scene, Transition};
use std::collections::HashMap;

/// The gliding value of a component (switch thumb, segment index).
pub const P_COMP: Prop<f32> = Prop::custom(64, PropClass::Scale);
/// The scene node of the focus highlight.
pub const HL: u64 = Id::of("rune:focus-highlight").0;

/// What the last commit put in the scene for one node.
#[derive(Clone, Copy)]
struct Entry {
    parent: u64,
    idx: u32,
    exits: bool,
    matched: Option<Id>,
    fill: Option<u32>,
    comp: Option<f32>,
}

/// A subtree that left and is drawn until its exit settles.
#[derive(Clone)]
pub struct Ghost {
    pub root: u64,
    /// the path id of the parent it is drawn under (if that is still there)
    pub parent: u64,
    /// the old nodes, re-based so the root is at 0
    pub nodes: Vec<Node>,
}

pub struct Tree {
    pub nodes: Vec<Node>,
    layout: Layout,
    pub scene: Scene,
    index: HashMap<u64, u32>,
    entries: HashMap<u64, Entry>,
    pub ghosts: Vec<Ghost>,
    /// scroll boxes by path id: the offset, gliding
    scrolls: Vec<(u64, Anim)>,
    /// the focused node
    pub focus: Option<usize>,
    /// its group and place there, to fall back on when it goes
    spot: Option<(u64, usize)>,
    /// a focus the view asked for, applied at the next commit
    pub want: Option<Id>,
    now: f64,
    active: bool,
    calm: bool,
    built: bool,
    pub w: i32,
    pub h: i32,
}

fn rect(r: R) -> Rect {
    Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
}

impl Tree {
    pub fn new(w: i32, h: i32) -> Tree {
        let mut scene = Scene::new();
        scene.set_pixel_scale(1.0);
        Tree {
            nodes: Vec::new(),
            layout: Layout::default(),
            scene,
            index: HashMap::new(),
            entries: HashMap::new(),
            ghosts: Vec::new(),
            scrolls: Vec::new(),
            focus: None,
            spot: None,
            want: None,
            now: 0.0,
            active: false,
            calm: false,
            built: false,
            w,
            h,
        }
    }

    pub fn built(&self) -> bool {
        self.built
    }

    /// The node with this path id.
    pub fn find(&self, id: u64) -> Option<usize> {
        self.index.get(&id).map(|&i| i as usize)
    }

    /// The focused element's key.
    pub fn focus_key(&self) -> Option<Id> {
        self.focus.map(|f| self.nodes[f].focus_key())
    }

    /// Reconcile a new view: lay it out, update the scene, keep the focus.
    pub fn commit(&mut self, view: El, t: &Theme) {
        let calm = crate::ui::calm();
        if calm != self.calm {
            self.scene.set_reduced_motion(calm);
            self.calm = calm;
        }
        let mut nodes = Vec::with_capacity(self.nodes.len().max(16));
        flatten(super::el::col().size(self.w, self.h).child(view), &mut nodes);
        self.layout.run(&mut nodes, self.w, self.h);
        let old_focus = self.focus_key();
        let old = std::mem::replace(&mut self.nodes, nodes);
        self.index.clear();
        for (i, n) in self.nodes.iter().enumerate() {
            self.index.insert(n.id, i as u32);
        }
        self.reconcile(&old, t);
        self.fix_focus(old_focus);
        self.scroll_to_focus(!self.built);
        self.place_highlight(!self.built);
        self.built = true;
        self.active = true;
    }

    fn scene_parent(&self, i: usize) -> u64 {
        let mut p = self.nodes[i].parent;
        while p != NONE {
            if self.nodes[p as usize].in_scene {
                return self.nodes[p as usize].id;
            }
            p = self.nodes[p as usize].parent;
        }
        0
    }

    fn reconcile(&mut self, old: &[Node], t: &Theme) {
        let first = !self.built;
        let mut entries = HashMap::with_capacity(self.entries.len());
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            if n.in_scene {
                let e = Entry {
                    parent: self.scene_parent(i),
                    idx: i as u32,
                    exits: n.d.transition.is_some(),
                    matched: n.d.matched,
                    fill: n.d.motion.and(n.d.fill).map(|c| c.of(t)),
                    comp: n.d.comp.as_ref().and_then(|c| c.anim()),
                };
                entries.insert(n.id, e);
            }
        }
        // gone: leave (drawn as a ghost), hand over (matched), or unmount
        let mut handover = Vec::new();
        for (&id, e) in &self.entries {
            if entries.contains_key(&id) || (e.parent != 0 && !entries.contains_key(&e.parent) && self.entries.contains_key(&e.parent)) {
                // kept, or it goes with its parent
                continue;
            }
            if let Some(m) = e.matched {
                if let Some((&to, _)) = entries.iter().find(|(k, n)| n.matched == Some(m) && !self.entries.contains_key(*k)) {
                    handover.push((id, to));
                    continue;
                }
            }
            if e.exits && !self.calm {
                self.scene.remove(NodeId(id));
                let (a, b) = (e.idx as usize, old[e.idx as usize].end as usize);
                let mut sub = old[a..b].to_vec();
                for n in sub.iter_mut() {
                    n.end -= a as u32;
                    n.parent = if n.parent == NONE || (n.parent as usize) < a { NONE } else { n.parent - a as u32 };
                }
                let parent = old[a].parent;
                let parent = if parent == NONE { 0 } else { old[parent as usize].id };
                self.ghosts.retain(|g| g.root != id);
                self.ghosts.push(Ghost { root: id, parent, nodes: sub });
            } else {
                self.scene.unmount(NodeId(id));
            }
        }
        // new and kept, parents first
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            if !n.in_scene {
                continue;
            }
            let e = entries[&n.id];
            let laid = n.rect;
            let local = match self.find(e.parent) {
                Some(p) if e.parent != 0 => laid.moved(-self.nodes[p].rect.x, -self.nodes[p].rect.y),
                _ => laid,
            };
            let id = NodeId(n.id);
            let prev = self.entries.get(&n.id).copied();
            if prev.is_some_and(|p| p.parent != e.parent) {
                // moved to another parent: the scene cannot re-parent
                self.scene.unmount(id);
            }
            let trans = n.d.transition.unwrap_or_else(Transition::identity);
            if self.scene.contains(id) && prev.is_some_and(|p| p.parent == e.parent) {
                let anim = n.d.layout_anim.map_or(LayoutAnim::INSTANT, LayoutAnim::new);
                self.scene.set_frame(id, rect(local), anim);
                self.scene.set_transition(id, trans);
                if let (Some(s), Some(c)) = (n.d.motion, e.fill) {
                    if prev.and_then(|p| p.fill) != Some(c) {
                        self.scene.animate(id, prop::FILL, Color::hex(c), s);
                    }
                }
                if let Some(v) = e.comp {
                    if prev.and_then(|p| p.comp) != Some(v) {
                        self.scene.animate(id, P_COMP, v, tok::SNAP);
                    }
                }
            } else {
                // new, or back while it was leaving (the scene revives it)
                self.ghosts.retain(|g| g.root != n.id);
                let mut spec = NodeSpec::new(rect(local)).transition(trans);
                if e.parent != 0 {
                    spec = spec.parent(NodeId(e.parent));
                }
                if let Some(c) = e.fill {
                    spec = spec.fill(Color::hex(c));
                }
                self.scene.insert(id, spec, if first { Mount::Initial } else { Mount::Animated });
                if let Some(v) = e.comp {
                    self.scene.set(id, P_COMP, v);
                }
            }
        }
        for (from, to) in handover {
            let s = self.nodes[entries[&to].idx as usize].d.layout_anim.unwrap_or(tok::MORPH);
            self.scene.match_geometry(NodeId(from), NodeId(to), LayoutAnim::new(s));
        }
        self.entries = entries;
    }

    /// Keep the focus on the same key; else the same place in the same
    /// group; else the autofocus, else the first focusable.
    fn fix_focus(&mut self, old: Option<Id>) {
        let all: Vec<usize> = focus::focusables(&self.nodes).collect();
        let by_key = |k: Id| all.iter().copied().find(|&i| self.nodes[i].focus_key() == k);
        let pick = self
            .want
            .take()
            .and_then(by_key)
            .or_else(|| old.and_then(by_key))
            .or_else(|| {
                let (g, at) = self.spot?;
                let gi = self.find(g)?;
                let m = focus::members(&self.nodes, Some(gi));
                m.get(at.min(m.len().checked_sub(1)?)).copied()
            })
            .or_else(|| all.iter().copied().find(|&i| self.nodes[i].d.autofocus))
            .or_else(|| all.first().copied());
        self.set_focus(pick);
    }

    fn set_focus(&mut self, f: Option<usize>) {
        self.focus = f;
        self.spot = f.map(|f| {
            let g = focus::group_of(&self.nodes, f);
            let m = focus::members(&self.nodes, g);
            (g.map_or(0, |g| self.nodes[g].id), m.iter().position(|&j| j == f).unwrap_or(0))
        });
    }

    /// An arrow: move the focus by the group rules. True if it moved.
    pub fn move_focus(&mut self, d: Dir) -> bool {
        let Some(cur) = self.focus else { return false };
        let Some(next) = focus::step(&self.nodes, cur, d) else { return false };
        self.set_focus(Some(next));
        self.scroll_to_focus(false);
        self.place_highlight(false);
        self.active = true;
        true
    }

    /// Clamp every scroll box to its content and reveal the focus (with a
    /// focused row's height of context above and below), gliding.
    fn scroll_to_focus(&mut self, snap: bool) {
        let mut kept = Vec::with_capacity(self.scrolls.len());
        for i in 0..self.nodes.len() {
            let n = &self.nodes[i];
            if !n.d.lay.scroll {
                continue;
            }
            let (top, view) = viewport(n);
            let (mut a, fresh) = match self.scrolls.iter().position(|s| s.0 == n.id) {
                Some(k) => (self.scrolls[k].1, false),
                None => (Anim::px(0.0, tok::GLIDE), true),
            };
            let max = (n.content_h - view).max(0) as f64;
            let mut s = a.target().clamp(0.0, max);
            if let Some(back) = n.d.scroll_back {
                // held from the end: the view scrolls it, not the focus
                s = (max - back as f64).clamp(0.0, max);
            } else if let Some(f) = self.focus.filter(|&f| f > i && f < n.end as usize) {
                let r = self.nodes[f].rect;
                let (ft, fb, m) = ((r.y - top) as f64, (r.bottom() - top) as f64, r.h as f64);
                if ft - m < s {
                    s = ft - m;
                }
                if fb + m > s + view as f64 {
                    s = fb + m - view as f64;
                }
                s = s.clamp(0.0, max);
            }
            if snap || fresh {
                a.snap(s);
            } else if s != a.target() {
                a.set_target(s);
            }
            kept.push((n.id, a));
        }
        self.scrolls = kept;
    }

    /// How far each keyed scroll box can scroll (content past its height).
    pub fn scroll_rooms(&self) -> Vec<(Id, i32)> {
        self.nodes.iter().filter(|n| n.d.lay.scroll).filter_map(|n| Some((n.d.key?, (n.content_h - viewport(n).1).max(0)))).collect()
    }

    /// The scroll box `id`'s offset now.
    pub fn scroll(&self, id: u64) -> i32 {
        self.scrolls.iter().find(|s| s.0 == id).map_or(0, |s| s.1.value().round() as i32)
    }

    fn place_highlight(&mut self, snap: bool) {
        let id = NodeId(HL);
        match self.focus {
            Some(f) => {
                let r = rect(self.nodes[f].rect);
                if !self.scene.contains(id) {
                    self.scene.insert(id, NodeSpec::new(r).transition(Transition::identity()), Mount::Initial);
                } else if snap {
                    self.scene.land_frame(id, r);
                } else {
                    self.scene.set_frame(id, r, LayoutAnim::new(super::kit::K.motion.control));
                }
            }
            None => self.scene.unmount(id),
        }
    }

    /// Move the motion on by `dt` seconds; true while anything moves.
    pub fn advance(&mut self, dt: f64) -> bool {
        let mut moving = false;
        for s in self.scrolls.iter_mut() {
            moving |= s.1.advance(dt);
        }
        if self.active {
            self.now += dt;
            self.scene.set_time(self.now);
            let out = self.scene.frame();
            if !out.exited.is_empty() {
                let gone = out.exited;
                self.ghosts.retain(|g| !gone.contains(&NodeId(g.root)));
            }
            self.active = out.animating;
            moving |= out.animating;
        }
        moving
    }

    /// The highlight's rect now (view coordinates, before scrolling).
    pub fn highlight(&self) -> Option<R> {
        self.focus?;
        let p = self.scene.presented(NodeId(HL))?;
        Some(snap(p.rect))
    }

    /// Text of every node, in order (tests and debugging).
    #[allow(dead_code)]
    pub fn texts(&self) -> Vec<&str> {
        self.nodes.iter().filter_map(|n| if let Kind::Text(t) = &n.d.kind { Some(&*t.s) } else { None }).collect()
    }
}

/// A presented rect in whole pixels (each edge rounded).
pub fn snap(r: Rect) -> R {
    let (x0, y0) = (r.x.round() as i32, r.y.round() as i32);
    R::new(x0, y0, (r.x + r.w).round() as i32 - x0, (r.y + r.h).round() as i32 - y0)
}

#[cfg(test)]
mod tests {
    use super::super::el::*;
    use super::super::kit::K;
    use super::*;

    const DT: f64 = 1.0 / 30.0;

    fn rows(keys: &[&'static str]) -> El {
        col().key("list").role("listbox").focus_group().animate_layout(tok::SETTLE).children(
            keys.iter().map(|&k| el().key(k).h(20).focusable().transition(K.motion.presence()).animate_layout(tok::SETTLE)),
        )
    }
    fn settle(t: &mut Tree) -> usize {
        let mut n = 0;
        while t.advance(DT) {
            n += 1;
            assert!(n < 200, "never settles");
        }
        n
    }
    fn at(t: &Tree, k: &str) -> R {
        let i = t.nodes.iter().position(|n| n.d.key == Some(Id::of(k))).unwrap();
        snap(t.scene.presented(NodeId(t.nodes[i].id)).unwrap().rect)
    }
    fn th() -> Theme {
        Theme::default_theme()
    }

    #[test]
    fn first_build_appears_and_then_nothing_moves() {
        let mut t = Tree::new(240, 300);
        t.commit(rows(&["a", "b"]), &th());
        settle(&mut t);
        assert_eq!(at(&t, "b").y, 20);
        assert!(!t.advance(DT), "idle: advance must say nothing moves");
        assert_eq!(t.focus_key(), Some(Id::of("a")));
    }

    #[test]
    fn a_new_key_enters_and_a_kept_key_glides() {
        let mut t = Tree::new(240, 300);
        t.commit(rows(&["a", "b"]), &th());
        settle(&mut t);
        t.commit(rows(&["new", "a", "b"]), &th());
        t.advance(DT);
        let i = t.nodes.iter().position(|n| n.d.key == Some(Id::of("new"))).unwrap();
        let p = t.scene.presented(NodeId(t.nodes[i].id)).unwrap();
        assert!(p.opacity < 0.9, "entering fades in: {}", p.opacity);
        // b glides from 20 toward 40, not jumping there
        let y = at(&t, "b").y;
        assert!(y > 20 && y < 40, "{y}");
        settle(&mut t);
        assert_eq!(at(&t, "b").y, 40);
    }

    #[test]
    fn a_missing_key_stays_drawn_until_its_exit_settles() {
        let mut t = Tree::new(240, 300);
        t.commit(rows(&["a", "b", "c"]), &th());
        settle(&mut t);
        t.commit(rows(&["a", "c"]), &th());
        assert_eq!(t.ghosts.len(), 1);
        let gid = t.ghosts[0].root;
        t.advance(DT);
        let p = t.scene.presented(NodeId(gid)).unwrap();
        assert!(p.opacity > 0.0 && p.opacity < 1.0);
        assert_eq!(t.ghosts.len(), 1, "still drawn while it leaves");
        settle(&mut t);
        assert!(t.ghosts.is_empty(), "gone once settled");
        assert!(!t.scene.contains(NodeId(gid)));
        assert_eq!(at(&t, "c").y, 20);
    }

    #[test]
    fn retarget_mid_glide_keeps_position() {
        let mut t = Tree::new(240, 300);
        t.commit(rows(&["a", "b"]), &th());
        settle(&mut t);
        t.commit(rows(&["x", "y", "a", "b"]), &th());
        for _ in 0..3 {
            t.advance(DT);
        }
        let mid = at(&t, "b").y;
        t.commit(rows(&["a", "b"]), &th());
        t.advance(0.0);
        assert!((at(&t, "b").y - mid).abs() <= 1, "no jump on retarget");
        settle(&mut t);
        assert_eq!(at(&t, "b").y, 20);
    }

    #[test]
    fn focus_falls_back_to_the_same_place_when_its_row_goes() {
        let mut t = Tree::new(240, 300);
        t.commit(rows(&["a", "b", "c"]), &th());
        assert!(t.move_focus(Dir::Down));
        assert_eq!(t.focus_key(), Some(Id::of("b")));
        t.commit(rows(&["a", "c"]), &th());
        assert_eq!(t.focus_key(), Some(Id::of("c")));
        t.commit(rows(&["a"]), &th());
        assert_eq!(t.focus_key(), Some(Id::of("a")));
        t.commit(rows(&[]), &th());
        assert_eq!(t.focus_key(), None);
    }

    #[test]
    fn highlight_glides_between_rows() {
        let mut t = Tree::new(240, 300);
        t.commit(rows(&["a", "b", "c"]), &th());
        settle(&mut t);
        assert_eq!(t.highlight().unwrap().y, 0);
        t.move_focus(Dir::Down);
        t.advance(DT);
        let y = t.highlight().unwrap().y;
        assert!(y > 0 && y < 20, "{y}");
        settle(&mut t);
        assert_eq!(t.highlight().unwrap().y, 20);
    }

    #[test]
    fn reveal_scrolls_the_focus_into_view_with_context() {
        let keys: Vec<&'static str> = vec!["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"];
        let list = |k: &[&'static str]| col().key("l").max_h(100).scroll_y().role("list").focus_group().children(k.iter().map(|&k| el().key(k).h(20).focusable()));
        let mut t = Tree::new(240, 300);
        t.commit(list(&keys), &th());
        let lid = t.nodes[1].id;
        assert_eq!(t.scroll(lid), 0);
        for _ in 0..4 {
            t.move_focus(Dir::Down);
        }
        // focus on row 4 (80..100): it and the row after it show
        settle(&mut t);
        assert_eq!(t.scroll(lid), 20);
        for _ in 0..9 {
            t.move_focus(Dir::Down);
        }
        settle(&mut t);
        assert_eq!(t.focus_key(), Some(Id::of("9")));
        assert_eq!(t.scroll(lid), 100, "clamped to the end");
    }

    #[test]
    fn matched_geometry_starts_where_the_old_one_was() {
        let mut t = Tree::new(240, 300);
        let v = |big: bool| {
            if big {
                col().child(el().key("panel").matched("m").size(200, 100).mt(150))
            } else {
                col().child(el().key("chip").matched("m").size(40, 20))
            }
        };
        t.commit(v(false), &th());
        settle(&mut t);
        t.commit(v(true), &th());
        t.advance(DT);
        let r = at(&t, "panel");
        assert!(r.y < 100 && r.w < 200, "starts near the chip: {r:?}");
        assert!(t.ghosts.is_empty(), "the chip hands over, it does not fade");
        settle(&mut t);
        assert_eq!(at(&t, "panel"), R::new(0, 150, 200, 100));
    }

    #[test]
    fn switch_thumb_glides() {
        let mut t = Tree::new(240, 300);
        let v = |on| col().child(super::super::kit::switch(&K, on).key("sw"));
        t.commit(v(false), &th());
        settle(&mut t);
        t.commit(v(true), &th());
        t.advance(DT);
        let id = t.nodes[2].id;
        let p = t.scene.get(NodeId(id), P_COMP).unwrap();
        assert!(p > 0.0 && p < 1.0, "{p}");
        settle(&mut t);
        assert_eq!(t.scene.get(NodeId(id), P_COMP), Some(1.0));
    }
}
