//! Motion on Rune's rune-motion: analytic springs given as duration and
//! bounce (`Spring::new(d, b)`, SwiftUI's model), Rune's motion tokens, and
//! retargeting that keeps position and velocity.
//!
//! rune-motion samples a value at a time; the frame loop moves time on with
//! `advance(dt)`. Each `Anim` keeps its own clock, so a value that is not
//! drawn (a screen under another) does not need a shared one. A value stops
//! as soon as it is within what a frame can show (`eps`), not when the spring
//! is within 1/256 px: the loop goes back to sleep frames earlier.
//!
//! Reduce motion (`ui::calm`) makes every change jump.

use rune_motion::Animated;
pub use rune_motion::{motion as tok, Spring};

/// A number that glides to its target on a spring.
#[derive(Clone, Copy)]
pub struct Anim {
    a: Animated<f32>,
    now: f64,
    spring: Spring,
    /// close enough to stop: half a pixel for positions, less for fractions
    eps: f32,
}

impl Anim {
    /// A position in pixels, at rest at `v`.
    pub fn px(v: f64, spring: Spring) -> Anim {
        Anim { a: Animated::new(v as f32), now: 0.0, spring, eps: 0.25 }
    }
    /// A fraction (progress 0..1, an index between segments), at rest at `v`.
    pub fn frac(v: f64, spring: Spring) -> Anim {
        Anim { eps: 0.002, ..Anim::px(v, spring) }
    }
    pub fn value(&self) -> f64 {
        self.a.sample(self.now) as f64
    }
    pub fn target(&self) -> f64 {
        self.a.target() as f64
    }
    /// Glide to `t` from where it is now, keeping its speed.
    pub fn set_target(&mut self, t: f64) {
        if crate::ui::calm() {
            self.a.set(t as f32);
        } else {
            self.a.animate_to(t as f32, self.spring, self.now);
        }
    }
    /// `set_target` on another spring (an exit, say).
    pub fn glide(&mut self, t: f64, spring: Spring) {
        self.spring = spring;
        self.set_target(t);
    }
    /// Jump to `v` and rest there.
    pub fn snap(&mut self, v: f64) {
        self.a.set(v as f32);
    }
    /// Move on by `dt` seconds; true while it still moves on screen.
    pub fn advance(&mut self, dt: f64) -> bool {
        if self.a.is_settled(self.now) {
            return false;
        }
        self.now += dt;
        let t = self.a.target();
        if (self.a.sample(self.now) - t).abs() <= self.eps && self.a.velocity(self.now).abs() <= self.eps * 8.0 {
            self.a.set(t);
            return false;
        }
        true
    }
    pub fn is_active(&self) -> bool {
        !self.a.is_settled(self.now)
    }
}

/// How far a spring from 0 to 1 is `t` seconds after it starts: for motion
/// that is a pure function of time (a banner's drop), with no state to keep.
pub fn progress(spring: Spring, t: f64) -> f64 {
    let mut a = Animated::new(0.0f32);
    a.animate_to(1.0, spring, 0.0);
    a.sample(t.max(0.0)) as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glides_and_stops() {
        let mut a = Anim::px(0.0, tok::SNAP);
        a.set_target(100.0);
        let mut frames = 0;
        let mut last = 0.0;
        while a.advance(1.0 / 30.0) {
            let v = a.value();
            assert!(v >= last - 0.01 && v <= 100.5, "frame {frames}: {v}");
            last = v;
            frames += 1;
            assert!(frames < 60);
        }
        assert_eq!(a.value(), 100.0);
        // SNAP is 0.25 s: done in well under half a second at 30 fps
        assert!(frames <= 14, "{frames} frames");
        assert!(!a.is_active());
    }

    #[test]
    fn retarget_keeps_speed() {
        let mut a = Anim::px(0.0, tok::SETTLE);
        a.set_target(100.0);
        a.advance(0.05);
        let x = a.value();
        a.set_target(200.0);
        // no jump where the target changed
        assert!((a.value() - x).abs() < 1e-3);
        a.advance(0.01);
        assert!(a.value() > x);
    }
}
