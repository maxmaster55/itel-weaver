//! Exponential velocity decay solver for natural flick scrolling and
//! carousel momentum projection.
//!
//! Models friction-driven inertial coasting where velocity decays
//! exponentially:
//!
//! ```text
//! v(t) = v0 * exp(-deceleration * t)
//! x(t) = x0 + (v0 / deceleration) * (1 - exp(-deceleration * t))
//! ```
//!
//! Like [`Spring`](crate::Spring), [`Decay`] is solved in closed form so
//! advancing by `dt` produces the exact same position regardless of frame
//! rate or dropped frames.

use crate::math;

/// Default velocity threshold below which inertial coasting settles (units/s).
pub const DEFAULT_DECAY_VELOCITY_EPSILON: f32 = 0.5;

/// Default deceleration rate (per second) for watch list and carousel flicks.
pub const DEFAULT_DECAY_DECELERATION: f32 = 4.0;

/// Projects the final resting displacement `v0 / deceleration` of an
/// exponential decay starting with velocity `v0` and rate `deceleration`.
///
/// To project an absolute resting position from `position`, add `position + project_destination(v0, decel)`.
/// Returns `0.0` if `v0` or `deceleration` is non-finite or `deceleration <= 0.0`.
#[inline]
pub fn project_destination(v0: f32, decel: f32) -> f32 {
    if !v0.is_finite() || !decel.is_finite() || decel <= 0.0 {
        return 0.0;
    }
    ((v0 as f64) / (decel as f64)) as f32
}

/// Projects the final resting position `x0 + v0 / deceleration` from an initial
/// position `x0`, velocity `v0`, and deceleration rate `decel`.
#[inline]
pub fn project_destination_from(x0: f32, v0: f32, decel: f32) -> f32 {
    if !x0.is_finite() {
        return 0.0;
    }
    x0 + project_destination(v0, decel)
}

/// Exponential inertial velocity decay solver.
///
/// ```
/// use weave_core::{Decay, project_destination};
///
/// let mut decay = Decay::new(10.0, 400.0, 4.0);
/// let expected_stop = 10.0 + project_destination(400.0, 4.0);
/// assert!((decay.destination() - expected_stop).abs() < 1e-4);
///
/// while !decay.settled() {
///     decay.step(1.0 / 60.0);
/// }
/// assert!((decay.position - expected_stop).abs() < 1.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Decay {
    /// Current position.
    pub position: f32,
    /// Current velocity (units per second).
    pub velocity: f32,
    /// Exponential deceleration rate (`> 0`, in `1/s`).
    pub deceleration: f32,
    /// Velocity magnitude below which the motion is considered settled.
    pub velocity_epsilon: f32,
}

impl Default for Decay {
    fn default() -> Self {
        Self {
            position: 0.0,
            velocity: 0.0,
            deceleration: DEFAULT_DECAY_DECELERATION,
            velocity_epsilon: DEFAULT_DECAY_VELOCITY_EPSILON,
        }
    }
}

impl Decay {
    /// Creates a new inertial decay solver at `position` with initial
    /// `velocity` and exponential `deceleration` rate (`1/s`).
    pub fn new(position: f32, velocity: f32, deceleration: f32) -> Self {
        let decel = if deceleration.is_finite() && deceleration > 0.0 {
            deceleration
        } else {
            DEFAULT_DECAY_DECELERATION
        };
        Self {
            position: if position.is_finite() { position } else { 0.0 },
            velocity: if velocity.is_finite() { velocity } else { 0.0 },
            deceleration: decel,
            velocity_epsilon: DEFAULT_DECAY_VELOCITY_EPSILON,
        }
    }

    /// Creates a resting decay solver at `position`.
    pub fn resting(position: f32) -> Self {
        Self::new(position, 0.0, DEFAULT_DECAY_DECELERATION)
    }

    /// Overrides the settling velocity threshold.
    pub fn with_velocity_epsilon(mut self, epsilon: f32) -> Self {
        if epsilon.is_finite() && epsilon >= 0.0 {
            self.velocity_epsilon = epsilon;
        }
        self
    }

    /// Current position.
    #[inline]
    pub fn value(&self) -> f32 {
        self.position
    }

    /// Returns `true` when the velocity has decayed to or below `velocity_epsilon`.
    #[inline]
    pub fn settled(&self) -> bool {
        !self.velocity.is_finite() || (math::abs(self.velocity as f64) as f32) <= self.velocity_epsilon
    }

    /// Alias for [`Decay::settled`].
    #[inline]
    pub fn is_settled(&self) -> bool {
        self.settled()
    }

    /// Returns `true` while the decay still has motion left.
    #[inline]
    pub fn is_active(&self) -> bool {
        !self.settled()
    }

    /// Asymptotic resting destination `position + velocity / deceleration`.
    #[inline]
    pub fn destination(&self) -> f32 {
        if self.settled() {
            return self.position;
        }
        self.position + project_destination(self.velocity, self.deceleration)
    }

    /// Injects an instantaneous velocity impulse `dv`.
    #[inline]
    pub fn impulse(&mut self, dv: f32) {
        if dv.is_finite() {
            self.velocity += dv;
        }
    }

    /// Immediately stops at `value`.
    #[inline]
    pub fn snap(&mut self, value: f32) {
        if value.is_finite() {
            self.position = value;
            self.velocity = 0.0;
        }
    }

    /// Advances the decay by `dt` seconds in closed form and returns the
    /// updated `position`.
    pub fn step(&mut self, dt: f32) -> f32 {
        if self.settled() {
            self.velocity = 0.0;
            return self.position;
        }
        if !dt.is_finite() || dt <= 0.0 {
            return self.position;
        }

        let decel = (self.deceleration as f64).max(1e-6);
        let dt64 = dt as f64;
        let v0 = self.velocity as f64;
        let x0 = self.position as f64;

        let factor = math::exp(-decel * dt64);
        let x = x0 + (v0 / decel) * (1.0 - factor);
        let v = v0 * factor;

        self.position = x as f32;
        self.velocity = v as f32;

        if self.settled() {
            self.velocity = 0.0;
        }
        self.position
    }

    /// Advances the decay by `dt` seconds and returns `true` while still active.
    pub fn advance(&mut self, dt: f32) -> bool {
        self.step(dt);
        self.is_active()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decay_matches_projected_destination_and_is_frame_rate_independent() {
        let mut d60 = Decay::new(20.0, 600.0, 4.0);
        let mut d120 = Decay::new(20.0, 600.0, 4.0);

        let expected_dest = 20.0 + project_destination(600.0, 4.0);
        assert!((d60.destination() - expected_dest).abs() < 1e-4);
        assert!((project_destination_from(20.0, 600.0, 4.0) - expected_dest).abs() < 1e-4);

        for _ in 0..30 {
            d60.step(1.0 / 60.0);
        }
        for _ in 0..60 {
            d120.step(1.0 / 120.0);
        }
        assert!(
            (d60.position - d120.position).abs() < 1e-3,
            "{} vs {}",
            d60.position,
            d120.position
        );
        assert!((d60.velocity - d120.velocity).abs() < 1e-3);

        let mut steps = 0;
        while !d60.settled() {
            d60.step(1.0 / 60.0);
            steps += 1;
            assert!(steps < 5000);
        }
        assert_eq!(d60.velocity, 0.0);
        assert!((d60.position - expected_dest).abs() < 0.25);
    }

    #[test]
    fn decay_impulse_and_snap_work() {
        let mut d = Decay::resting(10.0);
        assert!(d.settled());
        assert_eq!(d.destination(), 10.0);

        d.impulse(-200.0);
        assert!(!d.settled());
        assert!((d.destination() - (10.0 - 50.0)).abs() < 1e-4);

        d.step(0.1);
        assert!(d.position < 10.0);

        d.snap(0.0);
        assert!(d.settled());
        assert_eq!(d.position, 0.0);
    }
}

