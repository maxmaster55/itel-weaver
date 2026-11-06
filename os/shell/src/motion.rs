//! Springs for the shell, in f32 and milliseconds, over weave-core.
//!
//! Every animated value is a `Spring` sampled at the frame's timestamp, so
//! motion is frame-rate independent: battery saver can drop to 15 fps and
//! things still arrive on time, just with fewer in-between frames.

use weave_core::spring::Spring;

/// How much motion the user wants.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Policy {
    /// Everything springs, ambient particles run.
    Full,
    /// Battery saver: short critically damped moves, no ambient motion.
    Saver,
}

#[derive(Clone, Copy)]
pub struct Anim {
    s: Spring,
    last_ms: u32,
    started: bool,
}

impl Anim {
    /// `duration_s` and `bounce` as in weave-core (`bounce` 0 = no overshoot).
    pub fn new(v: f32, duration_s: f32, bounce: f32) -> Self {
        let mut s = Spring::from_duration_bounce(duration_s, bounce);
        s.snap_f32(v);
        Anim { s, last_ms: 0, started: false }
    }

    pub fn snappy(v: f32) -> Self {
        Self::new(v, 0.32, 0.18)
    }

    pub fn soft(v: f32) -> Self {
        Self::new(v, 0.55, 0.0)
    }

    pub fn to(&mut self, target: f32) {
        self.s.retarget(target);
    }

    pub fn kick(&mut self, dv: f32) {
        self.s.impulse(dv);
    }

    pub fn snap(&mut self, v: f32) {
        self.s.snap_f32(v);
    }

    pub fn target(&self) -> f32 {
        self.s.target_f32()
    }

    /// Advance to `now_ms` and return the value.
    pub fn at(&mut self, now_ms: u32, policy: Policy) -> f32 {
        if !self.started {
            self.started = true;
            self.last_ms = now_ms;
        }
        let dt = now_ms.wrapping_sub(self.last_ms).min(100) as f64 / 1000.0;
        self.last_ms = now_ms;
        if policy == Policy::Saver {
            // No overshoot, about twice as fast: motion still explains
            // where things went, but costs fewer frames.
            self.s.advance(dt * 2.0);
            if (self.s.value_f32() - self.s.target_f32()).abs() < 0.02 {
                self.s.settle();
            }
        } else {
            self.s.advance(dt);
        }
        self.s.value_f32()
    }

    pub fn value(&self) -> f32 {
        self.s.value_f32()
    }

    pub fn active(&self) -> bool {
        self.s.is_active()
    }
}
