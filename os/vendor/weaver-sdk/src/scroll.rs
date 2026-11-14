//! Shared vertical list scrolling: finger-tracking drag, release-velocity
//! inertia, bounds and hit-testing, all driven by the Weave spring.
//!
//! Every list in the OS uses this one helper instead of stepping a row
//! index on a swipe key. Rule 8 applies: this module owns no frame loop,
//! easing curve or timer. Position while the finger is down is direct
//! manipulation (no animation); everything after release is a
//! [`weave_core::Spring`] sampled from the caller's frame timestamp, so a
//! pause or a dropped frame fast-forwards analytically and `Reduced`/`Off`
//! motion policies are honoured through `MotionPolicy::spring_config`.
//!
//! Inertia uses the closed form of a critically damped spring. Starting
//! at `x0` with velocity `v` towards `x0 + v / omega`, the spring's
//! velocity decays as `v * e^(-omega t)`, which is exactly a constant
//! friction fling, and the spring itself decides when it has stopped.
//!
//! Wiring: the host delivers the live finger stream to an optional guest
//! export, `loom_on_drag(phase, a, b) -> i32`, where a return of 1 from a
//! move means "this list owns the vertical gesture" and the host drops
//! the swipe key it would otherwise synthesise on release.

use core::ops::Range;

pub use weave_core::{MotionPolicy, Spring, SpringConfig};

/// `loom_on_drag` phases (shared with the horizontal pager ABI).
pub const DRAG_BEGIN: i32 = 0;
pub const DRAG_MOVE: i32 = 1;
pub const DRAG_RELEASE: i32 = 2;
pub const DRAG_CANCEL: i32 = 3;

/// Travel before a touch becomes a scroll (same slop the host axis lock
/// uses, so a horizontal page swipe is never stolen by a list).
pub const SLOP_PX: i32 = 14;

/// Friction of a fling. `omega = sqrt(stiffness)`, about 3.5 per second.
const GLIDE: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 12.0,
    damping_ratio: 1.0,
    position_epsilon: 0.4,
    velocity_epsilon: 8.0,
};

/// Return from overscroll and animated scroll-to.
const SETTLE: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 300.0,
    damping_ratio: 1.0,
    position_epsilon: 0.3,
    velocity_epsilon: 2.0,
};

/// Slower than this on release is a plain lift, not a fling (px/s).
const MIN_FLING: f64 = 40.0;
/// Most the content may be pulled past an end while the finger is down.
const BAND_LIMIT: f64 = 56.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Idle,
    /// Finger down: the position is set directly.
    Drag,
    /// Inertial glide, hard-clamped to the content.
    Glide,
    /// Spring to a target; may start outside the content (overscroll).
    Settle,
}

#[derive(Clone, Copy)]
pub struct Scroller {
    spring: Option<Spring>,
    mode: Mode,
    view_top: i32,
    view_h: i32,
    pitch: i32,
    row_h: i32,
    count: i32,
    base: f64,
    down: bool,
    locked: Option<bool>,
    interrupted: bool,
    policy: MotionPolicy,
    last_ms: Option<i32>,
}

/// Resist pulling past an end: the finger moves, the content moves less.
fn band(over: f64) -> f64 {
    BAND_LIMIT * over / (over + BAND_LIMIT)
}

impl Scroller {
    /// A list whose viewport starts at `view_top` and is `view_h` tall,
    /// with rows `pitch` apart and `row_h` tall (`row_h <= pitch`).
    pub const fn list(view_top: i32, view_h: i32, pitch: i32, row_h: i32) -> Self {
        Self {
            spring: None,
            mode: Mode::Idle,
            view_top,
            view_h,
            pitch,
            row_h,
            count: 0,
            base: 0.0,
            down: false,
            locked: None,
            interrupted: false,
            policy: MotionPolicy::Full,
            last_ms: None,
        }
    }

    /// Set the number of rows. Content that shrank is pulled back in.
    pub fn set_count(&mut self, count: i32) {
        self.count = count.max(0);
        if self.mode == Mode::Idle || self.mode == Mode::Glide {
            let v = self.sv().value();
            let c = v.clamp(0.0, self.max_offset());
            if c != v {
                self.s().snap(c);
                self.mode = Mode::Idle;
            }
        }
    }

    fn sv(&self) -> Spring {
        self.spring.unwrap_or_else(|| Spring::resting(0.0, SETTLE))
    }

    fn s(&mut self) -> &mut Spring {
        self.spring
            .get_or_insert_with(|| Spring::resting(0.0, SETTLE))
    }

    pub fn count(&self) -> i32 {
        self.count
    }

    pub fn content_px(&self) -> i32 {
        if self.count == 0 {
            0
        } else {
            self.count * self.pitch - (self.pitch - self.row_h)
        }
    }

    /// Furthest offset: content bottom flush with the viewport bottom.
    pub fn max_offset(&self) -> f64 {
        (self.content_px() - self.view_h).max(0) as f64
    }

    pub fn scrollable(&self) -> bool {
        self.max_offset() > 0.0
    }

    /// Current offset in pixels (content moved up by this much).
    pub fn offset(&self) -> f64 {
        self.sv().value()
    }

    pub fn offset_px(&self) -> i32 {
        let v = self.sv().value();
        (if v < 0.0 { v - 0.5 } else { v + 0.5 }) as i32
    }

    pub fn is_active(&self) -> bool {
        self.mode == Mode::Drag || self.sv().is_active()
    }

    pub fn is_dragging(&self) -> bool {
        self.mode == Mode::Drag
    }

    /// Jump with no animation (new directory, new data).
    pub fn reset(&mut self) {
        self.s().snap(0.0);
        self.mode = Mode::Idle;
        self.down = false;
        self.locked = None;
        self.interrupted = false;
    }

    /// Screen y of row `index`'s top edge.
    pub fn row_y(&self, index: i32) -> i32 {
        self.view_top + index * self.pitch - self.offset_px()
    }

    /// Rows that lie fully inside the viewport, so nothing is drawn over
    /// the title or footer chrome while the list moves.
    pub fn visible(&self) -> Range<i32> {
        let mut first = self.offset_px().div_euclid(self.pitch).max(0);
        while first < self.count && self.row_y(first) < self.view_top {
            first += 1;
        }
        let mut end = first;
        while end < self.count && self.row_y(end) + self.row_h <= self.view_top + self.view_h {
            end += 1;
        }
        first..end
    }

    /// The row under screen point `y`, honouring the scroll offset and the
    /// gap between rows. `None` for gaps, blank space and outside the view.
    pub fn hit(&self, y: i32) -> Option<i32> {
        if y < self.view_top || y >= self.view_top + self.view_h {
            return None;
        }
        let rel = y - self.view_top + self.offset_px();
        if rel < 0 || rel % self.pitch >= self.row_h {
            return None;
        }
        let index = rel / self.pitch;
        (index < self.count).then_some(index)
    }

    /// Animate (Weave spring) so row `index` is fully visible.
    pub fn ensure_visible(&mut self, index: i32) {
        let top = (index * self.pitch) as f64;
        let bottom = top + self.row_h as f64;
        let now = if self.mode == Mode::Settle {
            self.sv().target()
        } else {
            self.sv().value()
        };
        let mut target = now;
        if top < target {
            target = top;
        }
        if bottom > target + self.view_h as f64 {
            target = bottom - self.view_h as f64;
        }
        self.scroll_to(target);
    }

    /// Step the target by whole rows (keys, bezel); repeated steps accumulate.
    pub fn scroll_by_rows(&mut self, rows: i32) {
        let base = if self.mode == Mode::Settle {
            self.sv().target()
        } else {
            self.sv().value()
        };
        self.scroll_to(base + (rows * self.pitch) as f64);
    }

    /// Animate to the end of the content.
    pub fn scroll_to_end(&mut self) {
        self.scroll_to(self.max_offset());
    }

    /// Put row `index` in view immediately, with no animation (first draw
    /// of a screen, so it opens already showing the selection).
    pub fn reveal_now(&mut self, index: i32) {
        let top = (index * self.pitch) as f64;
        let bottom = top + self.row_h as f64;
        let mut target = self.sv().value();
        if top < target {
            target = top;
        }
        if bottom > target + self.view_h as f64 {
            target = bottom - self.view_h as f64;
        }
        let t = target.clamp(0.0, self.max_offset());
        self.s().snap(t);
        self.mode = Mode::Idle;
    }

    /// Animate to `offset`, clamped to the content.
    pub fn scroll_to(&mut self, offset: f64) {
        let target = offset.clamp(0.0, self.max_offset());
        if self.policy == MotionPolicy::Off || self.last_ms.is_none() {
            self.s().snap(target);
            self.mode = Mode::Idle;
            return;
        }
        let mut s = Spring::with_velocity(
            self.sv().value(),
            self.sv().velocity(),
            target,
            self.policy.spring_config(SETTLE),
        );
        s.set_target(target);
        self.spring = Some(s);
        self.mode = Mode::Settle;
    }

    // ---- finger input --------------------------------------------------

    /// Finger down. A glide in flight stops under the finger and the tap
    /// that stopped it must not also press a row (see [`Self::tap_allowed`]).
    pub fn touch_down(&mut self) {
        self.interrupted = self.sv().is_active() && self.mode != Mode::Drag;
        let v = self.sv().value();
        self.s().snap(v);
        self.base = v;
        self.down = true;
        self.locked = None;
        self.mode = Mode::Drag;
    }

    /// Finger moved to `(dx, dy)` from where it touched down. Returns true
    /// once the gesture is a vertical scroll owned by this list.
    pub fn drag(&mut self, dx: i32, dy: i32) -> bool {
        if !self.down {
            self.touch_down();
        }
        if self.locked.is_none() && dx.abs().max(dy.abs()) >= SLOP_PX {
            self.locked = Some(dy.abs() > dx.abs() && self.scrollable());
        }
        if self.locked != Some(true) {
            return false;
        }
        self.interrupted = false;
        let raw = self.base - dy as f64;
        let max = self.max_offset();
        let shown = if raw < 0.0 {
            -band(-raw)
        } else if raw > max {
            max + band(raw - max)
        } else {
            raw
        };
        self.s().snap(shown);
        self.mode = Mode::Drag;
        true
    }

    /// Finger lifted with vertical velocity `vy` px/s (finger direction).
    /// Returns true when the gesture was a scroll this list consumed.
    pub fn release(&mut self, vy: f64) -> bool {
        let was_scroll = self.locked == Some(true);
        self.down = false;
        self.locked = None;
        if !was_scroll {
            // A tap or a stop: leave the list where it is.
            self.mode = Mode::Idle;
            return false;
        }
        let value = self.sv().value();
        let max = self.max_offset();
        let v = -vy;
        if value < 0.0 || value > max {
            // Overscrolled: Weave returns it to the edge.
            self.spring = Some(Spring::with_velocity(
                value,
                0.0,
                value.clamp(0.0, max),
                self.policy.spring_config(SETTLE),
            ));
            self.mode = Mode::Settle;
        } else if v.abs() < MIN_FLING {
            self.mode = Mode::Idle;
        } else {
            let cfg = self.policy.spring_config(GLIDE);
            let omega = cfg.omega();
            let target = (value + v / omega).clamp(0.0, max);
            if self.policy == MotionPolicy::Off {
                self.s().snap(target);
                self.mode = Mode::Idle;
            } else {
                self.spring = Some(Spring::with_velocity(value, v, target, cfg));
                self.mode = Mode::Glide;
            }
        }
        true
    }

    pub fn cancel(&mut self) {
        let v = self.sv().value();
        let max = self.max_offset();
        self.down = false;
        self.locked = None;
        self.interrupted = false;
        self.s().snap(v.clamp(0.0, max));
        self.mode = Mode::Idle;
    }

    /// Raw `loom_on_drag(phase, a, b)` ABI entry. Phases: 0 begin (x, y),
    /// 1 move (dx, dy from touch-down), 2 release (vx, vy in px/s),
    /// 3 cancel. Returns true while this list owns the vertical gesture.
    pub fn on_drag(&mut self, phase: i32, a: i32, b: i32) -> bool {
        match phase {
            DRAG_BEGIN => {
                self.touch_down();
                false
            }
            DRAG_MOVE => self.drag(a, b),
            DRAG_RELEASE => self.release(b as f64),
            _ => {
                self.cancel();
                false
            }
        }
    }

    /// False exactly once after a touch stopped a glide: that tap only
    /// stopped the list and must not activate the row under it.
    pub fn tap_allowed(&mut self) -> bool {
        !core::mem::take(&mut self.interrupted)
    }

    /// Advance with the system motion preference (full, reduced, off).
    pub fn frame(&mut self, t_ms: i32) -> i32 {
        let policy = match crate::visual::mode() {
            1 => MotionPolicy::Reduced,
            2 => MotionPolicy::Off,
            _ => MotionPolicy::Full,
        };
        self.advance(t_ms, policy)
    }

    // ---- frame -----------------------------------------------------------

    /// Advance to this frame's timestamp and return the pixel offset.
    /// Call once per render, before drawing. The host's nonnegative i32
    /// clock wraps; backward timestamps are ignored.
    pub fn advance(&mut self, t_ms: i32, policy: MotionPolicy) -> i32 {
        self.policy = policy;
        let dt = match self.last_ms {
            Some(last) => {
                let e = (t_ms.wrapping_sub(last) as u32) & 0x7fff_ffff;
                if e < 0x4000_0000 {
                    self.last_ms = Some(t_ms);
                    e as f64 / 1000.0
                } else {
                    0.0
                }
            }
            None => {
                self.last_ms = Some(t_ms);
                0.0
            }
        };
        if matches!(self.mode, Mode::Glide | Mode::Settle) {
            self.s().advance(dt);
            if self.mode == Mode::Glide {
                let max = self.max_offset();
                let v = self.sv().value();
                if v < 0.0 || v > max {
                    self.s().snap(v.clamp(0.0, max));
                }
            }
            if !self.sv().is_active() {
                self.mode = Mode::Idle;
            }
        }
        if self.is_active() {
            crate::visual::request_frame();
        }
        self.offset_px()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FULL: MotionPolicy = MotionPolicy::Full;

    /// Files geometry: 20 rows, 58px pitch, 52px rows, 284px viewport.
    fn list() -> Scroller {
        let mut s = Scroller::list(104, 284, 58, 52);
        s.set_count(20);
        s.advance(0, FULL);
        s
    }

    fn run(s: &mut Scroller, from_ms: i32, to_ms: i32) {
        for t in (from_ms..=to_ms).step_by(16) {
            s.advance(t, FULL);
        }
    }

    #[test]
    fn content_extent_and_bounds() {
        let s = list();
        assert_eq!(s.content_px(), 20 * 58 - 6);
        assert_eq!(s.max_offset(), (20 * 58 - 6 - 284) as f64);
        let mut short = Scroller::list(104, 284, 58, 52);
        short.set_count(3);
        assert!(!short.scrollable());
        // A list that fits never claims the gesture, so keys still work.
        short.touch_down();
        assert!(!short.drag(0, -80));
        assert!(!short.release(-900.0));
    }

    #[test]
    fn drag_tracks_the_finger_one_to_one() {
        let mut s = list();
        s.touch_down();
        assert!(!s.drag(0, -6), "inside the slop nothing is claimed");
        for dy in [-20, -50, -117, -200] {
            assert!(s.drag(1, dy));
            assert_eq!(s.offset_px(), -dy);
        }
        // Reverse direction follows too, with no lag or jump.
        assert!(s.drag(0, -90));
        assert_eq!(s.offset_px(), 90);
        // Time passing while the finger is down never moves the list.
        s.advance(500, FULL);
        assert_eq!(s.offset_px(), 90);
    }

    #[test]
    fn horizontal_gesture_is_not_claimed() {
        let mut s = list();
        s.touch_down();
        assert!(!s.drag(-60, 10));
        assert!(!s.drag(-90, 30));
        assert!(!s.release(0.0));
        assert_eq!(s.offset_px(), 0);
    }

    #[test]
    fn slow_release_stops_where_the_finger_left_it() {
        let mut s = list();
        s.touch_down();
        s.drag(0, -100);
        assert!(s.release(-10.0));
        run(&mut s, 16, 2000);
        assert_eq!(s.offset_px(), 100);
        assert!(!s.is_active());
    }

    #[test]
    fn fling_glides_then_decays_to_rest() {
        let mut s = list();
        s.touch_down();
        s.drag(0, -60);
        assert!(s.release(-1500.0)); // finger moving up fast
        let at_release = s.offset_px();
        assert_eq!(at_release, 60);
        s.advance(16, FULL);
        let a = s.offset_px();
        assert!(a > at_release, "keeps moving after the finger is gone");
        let mut last = s.offset();
        let mut prev_step = f64::MAX;
        for t in (32..=1200).step_by(16) {
            s.advance(t, FULL);
            let step = s.offset() - last;
            // Monotonic deceleration: no step larger than the one before.
            assert!(step <= prev_step + 1e-9, "t={t} {step} > {prev_step}");
            prev_step = step;
            last = s.offset();
        }
        run(&mut s, 1216, 6000);
        assert!(!s.is_active(), "a settled glide stops requesting frames");
        // Travel is about v / omega beyond the release point.
        let omega = GLIDE.omega();
        let expect = 60.0 + 1500.0 / omega;
        assert!(
            (s.offset() - expect).abs() < 2.0,
            "{} vs {}",
            s.offset(),
            expect
        );
        assert!(s.offset() < s.max_offset());
    }

    #[test]
    fn fling_down_goes_up_the_list() {
        let mut s = list();
        s.touch_down();
        s.drag(0, -400);
        s.release(0.0);
        s.touch_down();
        s.drag(0, 30);
        assert!(s.release(1200.0));
        run(&mut s, 16, 4000);
        assert!(s.offset() < 400.0 - 30.0);
    }

    #[test]
    fn glide_is_clamped_to_the_content_ends() {
        let mut s = list();
        s.touch_down();
        s.drag(0, -50);
        s.release(-9000.0);
        for t in (16..=3000).step_by(16) {
            s.advance(t, FULL);
            assert!(s.offset() <= s.max_offset() + 1e-9, "t={t}");
            assert!(s.offset() >= 0.0);
        }
        assert_eq!(s.offset(), s.max_offset());
        // And the other end.
        s.touch_down();
        s.drag(0, 40);
        s.release(9000.0);
        for t in (3016..=6000).step_by(16) {
            s.advance(t, FULL);
            assert!(s.offset() >= 0.0, "t={t}");
        }
        assert_eq!(s.offset(), 0.0);
    }

    #[test]
    fn overscroll_resists_then_springs_back() {
        let mut s = list();
        s.touch_down();
        s.drag(0, 300); // pull down past the top
        let over = -s.offset();
        assert!(
            over > 0.0 && over < BAND_LIMIT,
            "bounded rubber band: {over}"
        );
        assert!(s.release(0.0));
        s.advance(16, FULL);
        assert!(s.offset() > -over, "returning");
        run(&mut s, 32, 3000);
        assert_eq!(s.offset(), 0.0);
        assert!(!s.is_active());
        // Bottom end.
        let max = s.max_offset();
        s.touch_down();
        s.drag(0, -(max as i32));
        s.drag(0, -(max as i32) - 400);
        assert!(s.offset() > max && s.offset() < max + BAND_LIMIT);
        s.release(0.0);
        run(&mut s, 3016, 6000);
        assert_eq!(s.offset(), max);
    }

    #[test]
    fn new_touch_interrupts_a_glide_and_suppresses_that_tap() {
        let mut s = list();
        s.touch_down();
        s.drag(0, -60);
        s.release(-2000.0);
        run(&mut s, 16, 160);
        let mid = s.offset();
        assert!(s.is_active());
        s.touch_down();
        assert_eq!(s.offset(), mid, "stops exactly where it is");
        s.advance(400, FULL);
        s.advance(800, FULL);
        assert_eq!(s.offset(), mid, "no glide continues under the finger");
        assert!(!s.release(0.0), "a plain stop is not a scroll");
        assert!(!s.tap_allowed(), "the stopping tap does not press a row");
        assert!(s.tap_allowed(), "later taps work");
        // A touch on a resting list is a normal tap.
        s.touch_down();
        assert!(s.tap_allowed());
    }

    #[test]
    fn grabbing_a_glide_then_dragging_continues_from_it() {
        let mut s = list();
        s.touch_down();
        s.drag(0, -60);
        s.release(-2000.0);
        run(&mut s, 16, 160);
        let mid = s.offset();
        s.touch_down();
        assert!(s.drag(0, -30));
        assert!((s.offset() - (mid + 30.0)).abs() <= 1.0);
        assert!(s.tap_allowed(), "it became a drag, not a stopping tap");
    }

    #[test]
    fn tap_hits_the_row_under_the_finger_after_scrolling() {
        let mut s = list();
        assert_eq!(s.hit(104), Some(0));
        assert_eq!(s.hit(104 + 51), Some(0));
        assert_eq!(s.hit(104 + 52), None, "gap between rows");
        assert_eq!(s.hit(104 + 58), Some(1));
        assert_eq!(s.hit(90), None, "above the viewport");
        assert_eq!(s.hit(388), None, "below the viewport");
        s.touch_down();
        s.drag(0, -145); // 2.5 rows
        s.release(0.0);
        run(&mut s, 16, 1000);
        assert_eq!(s.offset_px(), 145);
        // Row 2 spans 116..168 in content, i.e. -29..23 on screen: 104+(-29)
        // is above the viewport, so row 3 (174..226 -> 29..81 on screen) is
        // the first full row. Screen y 140 is content 140-104+145 = 181.
        assert_eq!(s.hit(140), Some(3));
        // Whatever row is drawn at a y is the row a tap at that y selects.
        for index in s.visible() {
            let y = s.row_y(index);
            assert_eq!(s.hit(y + 10), Some(index), "row {index} at y={y}");
            assert_eq!(s.hit(y + 51), Some(index));
        }
        // Past the last row there is nothing to hit.
        let mut end = list();
        end.touch_down();
        end.drag(0, -5000);
        end.release(0.0);
        run(&mut end, 16, 3000);
        assert_eq!(end.hit(388 - 1), Some(19));
    }

    #[test]
    fn visible_rows_never_overdraw_the_viewport() {
        let mut s = list();
        for off in [0, 1, 29, 57, 58, 145, 600, 880] {
            s.touch_down();
            s.drag(0, -off);
            s.release(0.0);
            run(&mut s, 16, 2500);
            for index in s.visible() {
                let y = s.row_y(index);
                assert!(
                    y >= 104 && y + 52 <= 104 + 284,
                    "off {off} row {index} y {y}"
                );
            }
            s.reset();
            s.advance(0, FULL);
        }
    }

    #[test]
    fn keys_scroll_to_the_selection_with_a_weave_spring() {
        let mut s = list();
        s.ensure_visible(3);
        assert_eq!(s.offset_px(), 0, "already visible");
        s.ensure_visible(8);
        assert_eq!(s.offset_px(), 0, "animation starts from where it was");
        run(&mut s, 16, 2000);
        assert_eq!(s.offset_px(), 8 * 58 + 52 - 284);
        s.ensure_visible(0);
        run(&mut s, 2016, 4000);
        assert_eq!(s.offset_px(), 0);
    }

    #[test]
    fn row_steps_accumulate_and_stay_in_bounds() {
        let mut s = list();
        s.scroll_by_rows(1);
        s.scroll_by_rows(1);
        run(&mut s, 16, 2000);
        assert_eq!(s.offset_px(), 116);
        s.scroll_by_rows(-5);
        run(&mut s, 2016, 4000);
        assert_eq!(s.offset_px(), 0);
        s.scroll_to_end();
        run(&mut s, 4016, 6000);
        assert_eq!(s.offset(), s.max_offset());
        s.scroll_by_rows(3);
        run(&mut s, 6016, 8000);
        assert_eq!(s.offset(), s.max_offset());
    }

    #[test]
    fn off_policy_snaps_and_reduced_still_settles() {
        let mut s = list();
        s.touch_down();
        s.drag(0, -60);
        s.advance(16, MotionPolicy::Off);
        s.release(-1500.0);
        assert!(!s.is_active(), "no glide under Off");
        assert!(s.offset() > 60.0, "lands on the projected stop");
        let mut r = list();
        r.touch_down();
        r.drag(0, -60);
        r.advance(16, MotionPolicy::Reduced);
        r.release(-1500.0);
        for t in (32..=3000).step_by(16) {
            r.advance(t, MotionPolicy::Reduced);
            assert!(r.offset() <= r.max_offset());
        }
        assert!(!r.is_active());
    }

    #[test]
    fn frame_rate_does_not_change_the_glide() {
        let mut a = list();
        let mut b = list();
        for s in [&mut a, &mut b] {
            s.touch_down();
            s.drag(0, -60);
            s.release(-1500.0);
        }
        for t in (10..=600).step_by(10) {
            a.advance(t, FULL);
        }
        b.advance(600, FULL);
        assert!((a.offset() - b.offset()).abs() < 1e-6);
    }

    #[test]
    fn raw_abi_entry_matches_the_methods() {
        let mut s = list();
        assert!(!s.on_drag(DRAG_BEGIN, 200, 300)); // touch-down
        assert!(!s.on_drag(DRAG_MOVE, 0, -4), "inside the slop");
        assert!(s.on_drag(DRAG_MOVE, 0, -80));
        assert_eq!(s.offset_px(), 80);
        assert!(s.on_drag(DRAG_RELEASE, 0, -1000));
        s.advance(16, FULL);
        assert!(s.offset_px() > 80);
        assert!(!s.on_drag(DRAG_CANCEL, 0, 0));
    }
}
