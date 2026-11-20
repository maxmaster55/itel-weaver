//! Views on the screen stack: `ViewScreen` wraps a `View` (state + a view
//! function) as a `Screen`, so views and the older hand-drawn screens share
//! one stack, its transitions and its bars, and screens move over one at a
//! time.
//!
//! The view function runs when something changed (a key it used, a focus
//! move, an event, `enter`, or a tick whose `stamp` differs), never per
//! frame. Arrows move the focus (src/rune/focus.rs), OK presses the focused
//! element (`on_press` -> `View::on`); everything else goes to `View::key`
//! first.

use super::el::{Act, El, Id};
use super::focus::Dir;
use super::kit::{Kit, K, MASCOT};
use super::layout::R;
use super::tree::Tree;
use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::modem::Event;
use crate::ui;
use std::time::Instant;

/// What a view knows about the runtime: the focus, and the kit.
#[derive(Default)]
pub struct Vx {
    focus: Option<Id>,
    focus_act: Option<Act>,
    want: Option<Id>,
    rooms: Vec<(Id, i32)>,
}

impl Vx {
    pub fn kit(&self) -> &'static Kit {
        &K
    }
    /// Is the element with key `k` focused?
    pub fn focused(&self, k: impl Into<Id>) -> bool {
        self.focus == Some(k.into())
    }
    pub fn focus_key(&self) -> Option<Id> {
        self.focus
    }
    /// The focused element's `on_press` action (which row a soft key is
    /// about, say).
    pub fn focus_act(&self) -> Option<Act> {
        self.focus_act
    }
    /// Move the focus to the element with key `k` at the next view.
    pub fn set_focus(&mut self, k: impl Into<Id>) {
        self.want = Some(k.into());
    }
    /// How far the scroll box with key `k` can scroll, in pixels (0 when its
    /// content fits), as last laid out.
    pub fn scroll_room(&self, k: impl Into<Id>) -> i32 {
        let k = k.into();
        self.rooms.iter().find(|r| r.0 == k).map_or(0, |r| r.1)
    }
}

/// A screen written as a Rune view: state, a view of it, and what presses
/// do to it. Only `title` and `view` are required.
pub trait View {
    fn title(&self) -> String;
    /// The elements for the current state. Pure: no drawing, no animation
    /// fields, no focus arithmetic.
    fn view(&self, vx: &Vx, cx: &Cx) -> El;
    /// The focused element's `on_press` action, on OK.
    fn on(&mut self, _a: Act, _vx: &mut Vx, _cx: &mut Cx) -> Nav {
        Nav::Stay
    }
    /// Keys before the layer uses them (soft keys, call, digits). Some(nav)
    /// takes the key; None lets arrows move the focus and OK press. The
    /// default makes the right soft key Back.
    fn key(&mut self, e: Ev, _vx: &mut Vx, _cx: &mut Cx) -> Option<Nav> {
        matches!(e, Ev::Press(Key::SoftR)).then_some(Nav::Pop)
    }
    /// Soft key labels: left, centre (OK), right.
    fn keys(&self, _vx: &Vx, _cx: &Cx) -> (String, String, String) {
        (String::new(), String::new(), "Back".into())
    }
    /// The focus moved (an arrow).
    fn focus_moved(&mut self, _vx: &Vx, _cx: &mut Cx) {}
    /// A fingerprint of what the view reads from `cx`; the view is rebuilt on
    /// a tick when it changes.
    fn stamp(&self, _cx: &Cx) -> u64 {
        0
    }
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        Nav::Stay
    }
    /// A modem event; true if it changed what the view shows.
    fn event(&mut self, _e: &Event, _cx: &mut Cx) -> bool {
        false
    }
    fn enter(&mut self, _cx: &mut Cx) {}
    /// Paint a `canvas(id)` element in `r`.
    fn canvas(&self, _id: u32, _g: &mut Canvas, _r: R, _cx: &Cx) {}
    fn kind(&self) -> Kind {
        Kind::Normal
    }
    fn bare(&self) -> bool {
        false
    }
    /// Rises over the screen under it instead of sliding in (`Screen::rises`).
    fn rises(&self) -> bool {
        false
    }
}

/// A `View` as a `Screen`.
pub struct ViewScreen {
    v: Box<dyn View>,
    vx: Vx,
    tree: Tree,
    stamp: u64,
}

fn debug() -> bool {
    static D: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *D.get_or_init(|| std::env::var_os("WTUI_DEBUG").is_some())
}

impl ViewScreen {
    pub fn new(v: impl View + 'static) -> ViewScreen {
        let h = if v.bare() { crate::gfx::H - ui::BODY_Y } else { ui::BODY_H };
        ViewScreen { v: Box::new(v), vx: Vx::default(), tree: Tree::new(W, h), stamp: 0 }
    }

    fn sync_vx(&mut self) {
        self.vx.focus = self.tree.focus_key();
        self.vx.focus_act = self.tree.focus.and_then(|f| self.tree.nodes[f].d.on_press);
        self.vx.rooms = self.tree.scroll_rooms();
    }

    /// Run the view and reconcile it.
    fn refresh(&mut self, cx: &Cx) {
        let t0 = Instant::now();
        self.stamp = self.v.stamp(cx);
        self.tree.want = self.vx.want.take();
        let before = self.vx.focus;
        let el = self.v.view(&self.vx, cx);
        let t1 = Instant::now();
        self.tree.commit(el, &cx.t);
        self.sync_vx();
        if self.vx.focus != before {
            // the view was built for another focus (it fell back, or the
            // view asked): build it again for this one
            let el = self.v.view(&self.vx, cx);
            self.tree.commit(el, &cx.t);
            self.sync_vx();
        }
        if debug() {
            eprintln!(
                "view {}: build {} us, layout+reconcile {} us, {} nodes",
                self.v.title(),
                (t1 - t0).as_micros(),
                t1.elapsed().as_micros(),
                self.tree.nodes.len()
            );
        }
    }

    fn ensure(&mut self, cx: &Cx) {
        if !self.tree.built() {
            self.refresh(cx);
        }
    }
}

impl Screen for ViewScreen {
    fn title(&self) -> String {
        self.v.title()
    }
    fn keys(&self, cx: &Cx) -> (String, String, String) {
        self.v.keys(&self.vx, cx)
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        self.ensure(cx);
        if let Some(nav) = self.v.key(e, &mut self.vx, cx) {
            self.refresh(cx);
            return nav;
        }
        if let Some(d) = crate::apps::arrow(e).and_then(Dir::of) {
            if self.tree.move_focus(d) {
                self.sync_vx();
                self.v.focus_moved(&self.vx, cx);
                self.refresh(cx);
            }
            return Nav::Stay;
        }
        if let (Ev::Press(Key::Ok), Some(a)) = (e, self.vx.focus_act) {
            let nav = self.v.on(a, &mut self.vx, cx);
            self.refresh(cx);
            return nav;
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        self.ensure(cx);
        let v = &self.v;
        super::paint::paint(&self.tree, g, &cx.t, &mut |id, g, r| {
            if id == MASCOT {
                cx.mascot.draw(g, &cx.t, r.x, r.y, r.w.min(r.h) as u32, true, ui::calm());
            } else {
                v.canvas(id, g, r, cx);
            }
        });
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.tree.advance(dt)
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        let nav = self.v.tick(cx);
        if !matches!(nav, Nav::Stay) || self.v.stamp(cx) != self.stamp {
            self.refresh(cx);
        }
        nav
    }
    fn event(&mut self, e: &Event, cx: &mut Cx) {
        if self.v.event(e, cx) {
            self.refresh(cx);
        }
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.v.enter(cx);
        self.refresh(cx);
    }
    fn kind(&self) -> Kind {
        self.v.kind()
    }
    fn bare(&self) -> bool {
        self.v.bare()
    }
    fn rises(&self) -> bool {
        self.v.rises()
    }
}
