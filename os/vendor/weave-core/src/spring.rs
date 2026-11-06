//! Exact-time damped spring solver.
//!
//! Weave models every physical value as a damped harmonic oscillator
//!
//! ```text
//! m x'' + c x' + k (x - target) = 0
//! ```
//!
//! with `c = 2 * zeta * sqrt(k * m)`. The solver evaluates the **closed-form**
//! solution of that equation for the elapsed interval, so the result depends
//! only on the timestamps handed to it — never on how many frames were
//! dropped in between. This is what makes Weave animations reproducible on a
//! 30 Hz laptop, a 120 Hz display and after a one-second application
//! suspension alike.
//!
//! Retargeting is a first-class operation: [`Spring::set_target`] changes the
//! destination while keeping the current position **and** the current
//! velocity, so an interrupted animation continues smoothly instead of
//! restarting from zero.

use crate::error::SpringError;
use crate::math;

/// Tolerance used to decide whether the damping ratio is "critical".
///
/// Below `1 - CRITICAL_TOLERANCE` the solution is underdamped, above
/// `1 + CRITICAL_TOLERANCE` it is overdamped. In between, the critically
/// damped closed form is used: it stays numerically stable where the
/// underdamped form would divide by a vanishing `omega_d`.
const CRITICAL_TOLERANCE: f64 = 1e-4;

/// Default settling tolerance for position (in the unit of the animated
/// property).
pub const DEFAULT_POSITION_EPSILON: f64 = 0.01;

/// Default settling tolerance for velocity (in units per second).
pub const DEFAULT_VELOCITY_EPSILON: f64 = 0.01;

/// Physical parameters of a damped harmonic oscillator.
///
/// ```
/// use weave_core::SpringConfig;
///
/// let config = SpringConfig::new(1.0, 300.0, 0.8).unwrap();
/// assert!(config.omega() > 0.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringConfig {
    /// Mass of the animated property.
    pub mass: f64,
    /// Stiffness of the restoring force.
    pub stiffness: f64,
    /// Damping ratio: `< 1` overshoots, `1` settles fastest without
    /// overshoot, `> 1` settles more slowly without overshoot.
    pub damping_ratio: f64,
    /// Maximum distance to the target that still counts as "arrived".
    pub position_epsilon: f64,
    /// Maximum speed that still counts as "arrived".
    pub velocity_epsilon: f64,
}

impl SpringConfig {
    /// Creates a configuration, validating the physical parameters.
    ///
    /// # Errors
    ///
    /// Returns [`SpringError`] when the mass or stiffness is not positive,
    /// the damping ratio is negative, or any value is not finite.
    pub fn new(mass: f64, stiffness: f64, damping_ratio: f64) -> Result<Self, SpringError> {
        if !mass.is_finite() {
            return Err(SpringError::NonFiniteMass);
        }
        if mass <= 0.0 {
            return Err(SpringError::NonPositiveMass);
        }
        if !stiffness.is_finite() {
            return Err(SpringError::NonFiniteStiffness);
        }
        if stiffness <= 0.0 {
            return Err(SpringError::NonPositiveStiffness);
        }
        if !damping_ratio.is_finite() {
            return Err(SpringError::NonFiniteDamping);
        }
        if damping_ratio < 0.0 {
            return Err(SpringError::NegativeDamping);
        }

        Ok(Self {
            mass,
            stiffness,
            damping_ratio,
            position_epsilon: DEFAULT_POSITION_EPSILON,
            velocity_epsilon: DEFAULT_VELOCITY_EPSILON,
        })
    }

    /// Creates a configuration with `mass = 1`, the usual case for UI motion.
    ///
    /// # Errors
    ///
    /// See [`SpringConfig::new`].
    pub fn unit_mass(stiffness: f64, damping_ratio: f64) -> Result<Self, SpringError> {
        Self::new(1.0, stiffness, damping_ratio)
    }

    /// Creates a configuration from a damping coefficient `c` instead of a
    /// damping ratio.
    ///
    /// # Errors
    ///
    /// See [`SpringConfig::new`].
    pub fn from_damping_coefficient(
        mass: f64,
        stiffness: f64,
        damping_coefficient: f64,
    ) -> Result<Self, SpringError> {
        if !damping_coefficient.is_finite() || damping_coefficient < 0.0 {
            return Err(SpringError::NegativeDamping);
        }
        let zeta = damping_coefficient / (2.0 * math::sqrt(stiffness * mass));
        Self::new(mass, stiffness, zeta)
    }

    /// Overrides the settling tolerance for position.
    ///
    /// # Errors
    ///
    /// Returns [`SpringError`] for non-finite or negative values.
    pub fn with_position_epsilon(mut self, epsilon: f64) -> Result<Self, SpringError> {
        if !epsilon.is_finite() {
            return Err(SpringError::NonFinitePositionEpsilon);
        }
        if epsilon < 0.0 {
            return Err(SpringError::NegativePositionEpsilon);
        }
        self.position_epsilon = epsilon;
        Ok(self)
    }

    /// Overrides the settling tolerance for velocity.
    ///
    /// # Errors
    ///
    /// Returns [`SpringError`] for non-finite or negative values.
    pub fn with_velocity_epsilon(mut self, epsilon: f64) -> Result<Self, SpringError> {
        if !epsilon.is_finite() {
            return Err(SpringError::NonFiniteVelocityEpsilon);
        }
        if epsilon < 0.0 {
            return Err(SpringError::NegativeVelocityEpsilon);
        }
        self.velocity_epsilon = epsilon;
        Ok(self)
    }

    /// Natural angular frequency `omega = sqrt(k / m)`.
    pub fn omega(&self) -> f64 {
        math::sqrt(self.stiffness / self.mass)
    }

    /// Damping coefficient `c = 2 * zeta * sqrt(k * m)`.
    pub fn damping_coefficient(&self) -> f64 {
        2.0 * self.damping_ratio * math::sqrt(self.stiffness * self.mass)
    }

    /// Period of an undamped oscillation, in seconds.
    pub fn natural_period(&self) -> f64 {
        2.0 * core::f64::consts::PI / self.omega()
    }

    /// Creates a spring configuration from a perceptual duration (in seconds)
    /// and a bounce parameter in `[-1.0, 1.0]`.
    ///
    /// * `bounce == 0.0` produces a critically damped spring (`damping_ratio = 1.0`).
    /// * `bounce > 0.0` produces an underdamped bouncy spring (`damping_ratio = 1.0 - bounce`).
    /// * `bounce < 0.0` produces an overdamped spring (`damping_ratio = 1.0 / (1.0 + bounce)`).
    ///
    /// Invalid or non-positive durations clamp to a minimum of `0.01` seconds,
    /// and `bounce` is clamped to `[-0.99, 0.99]` so that this constructor is
    /// infallible for UI authoring.
    pub fn from_duration_bounce(duration_s: f32, bounce: f32) -> Self {
        let d = if duration_s.is_finite() {
            (duration_s as f64).max(0.01)
        } else {
            0.35
        };
        let b = if bounce.is_finite() {
            (bounce as f64).clamp(-0.99, 0.99)
        } else {
            0.0
        };
        let omega = 2.0 * core::f64::consts::PI / d;
        let stiffness = omega * omega;
        let damping_ratio = if b >= 0.0 {
            1.0 - b
        } else {
            1.0 / (1.0 + b)
        };
        Self {
            mass: 1.0,
            stiffness,
            damping_ratio,
            position_epsilon: DEFAULT_POSITION_EPSILON,
            velocity_epsilon: DEFAULT_VELOCITY_EPSILON,
        }
    }
}

/// Evaluates the closed-form solution of the damped oscillator.
///
/// The returned pair is `(value, velocity)` after `dt` seconds of motion
/// towards `target`, starting from `value` with `velocity`.
///
/// * `dt <= 0` or non-finite `dt` leaves the state untouched.
/// * The result does **not** depend on the number of steps used to reach it:
///   `solve(... 1.0)` equals a hundred `solve(... 0.01)` calls.
///
/// # Examples
///
/// ```
/// use weave_core::{solve, SpringConfig};
///
/// let config = SpringConfig::unit_mass(300.0, 0.8).unwrap();
/// let (value, velocity) = solve(&config, 0.0, 0.0, 1.0, 0.01);
/// assert!(value > 0.0 && value < 1.0);
/// assert!(velocity > 0.0);
/// ```
pub fn solve(config: &SpringConfig, value: f64, velocity: f64, target: f64, dt: f64) -> (f64, f64) {
    if !dt.is_finite() || dt <= 0.0 {
        return (value, velocity);
    }
    if !value.is_finite() || !velocity.is_finite() || !target.is_finite() {
        return (value, velocity);
    }

    let omega = config.omega();
    let zeta = config.damping_ratio;
    let y0 = value - target;
    let v0 = velocity;

    let (y, v) = if zeta < 1.0 - CRITICAL_TOLERANCE {
        // Underdamped: oscillates around the target.
        let alpha = zeta * omega;
        // omega_d = omega * sqrt(1 - zeta^2), written to avoid cancellation.
        let omega_d = omega * math::sqrt((1.0 - zeta) * (1.0 + zeta));
        let a = y0;
        let b = (v0 + alpha * y0) / omega_d;
        let decay = math::exp(-alpha * dt);
        let (sin, cos) = (math::sin(omega_d * dt), math::cos(omega_d * dt));
        let y = decay * (a * cos + b * sin);
        let v = decay * ((b * omega_d - alpha * a) * cos + (-a * omega_d - alpha * b) * sin);
        (y, v)
    } else if zeta <= 1.0 + CRITICAL_TOLERANCE {
        // Critically damped: fastest approach without overshoot.
        let b = v0 + omega * y0;
        let decay = math::exp(-omega * dt);
        let y = (y0 + b * dt) * decay;
        let v = (b - omega * (y0 + b * dt)) * decay;
        (y, v)
    } else {
        // Overdamped: two real exponentials, no overshoot.
        let root = math::sqrt((zeta - 1.0) * (zeta + 1.0));
        let r1 = -omega * (zeta - root);
        let r2 = -omega * (zeta + root);
        let c1 = (v0 - r2 * y0) / (r1 - r2);
        let c2 = y0 - c1;
        let e1 = math::exp(r1 * dt);
        let e2 = math::exp(r2 * dt);
        let y = c1 * e1 + c2 * e2;
        let v = r1 * c1 * e1 + r2 * c2 * e2;
        (y, v)
    };

    (target + y, v)
}

/// A scalar value driven by a damped spring.
///
/// The spring owns its position, velocity and destination. Changing the
/// destination never discards the velocity, which is what makes interrupted
/// animations look continuous.
///
/// ```
/// use weave_core::{Spring, SpringConfig};
///
/// let config = SpringConfig::unit_mass(300.0, 0.8).unwrap();
/// let mut spring = Spring::new(0.0, 1.0, config);
///
/// spring.advance(1.0 / 60.0);
/// let velocity_before = spring.velocity();
///
/// // Interrupt: the destination changes, the motion continues.
/// spring.set_target(0.0);
/// assert_eq!(spring.velocity(), velocity_before);
/// assert!(spring.value() > 0.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spring {
    value: f64,
    velocity: f64,
    target: f64,
    config: SpringConfig,
}

impl Spring {
    /// Creates a spring at `value`, moving towards `target`.
    pub fn new(value: f64, target: f64, config: SpringConfig) -> Self {
        Self {
            value,
            velocity: 0.0,
            target,
            config,
        }
    }

    /// Creates a spring at rest at `value`.
    pub fn resting(value: f64, config: SpringConfig) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            config,
        }
    }

    /// Creates a spring with an explicit initial velocity.
    pub fn with_velocity(value: f64, velocity: f64, target: f64, config: SpringConfig) -> Self {
        Self {
            value,
            velocity,
            target,
            config,
        }
    }

    /// Creates a spring at rest at `0.0` from a perceptual duration (in seconds)
    /// and a bounce parameter in `[-1.0, 1.0]`.
    ///
    /// * `bounce == 0.0` produces a critically damped spring (`damping_ratio = 1.0`).
    /// * `bounce > 0.0` produces an underdamped bouncy spring (`damping_ratio = 1.0 - bounce`).
    /// * `bounce < 0.0` produces an overdamped spring (`damping_ratio = 1.0 / (1.0 + bounce)`).
    pub fn from_duration_bounce(duration_s: f32, bounce: f32) -> Self {
        Self::resting(0.0, SpringConfig::from_duration_bounce(duration_s, bounce))
    }

    /// Current position.
    pub fn value(&self) -> f64 {
        self.value
    }

    /// Current position as `f32`.
    pub fn value_f32(&self) -> f32 {
        self.value as f32
    }

    /// Current velocity, in units per second.
    pub fn velocity(&self) -> f64 {
        self.velocity
    }

    /// Current velocity as `f32`, in units per second.
    pub fn velocity_f32(&self) -> f32 {
        self.velocity as f32
    }

    /// Current destination.
    pub fn target(&self) -> f64 {
        self.target
    }

    /// Current destination as `f32`.
    pub fn target_f32(&self) -> f32 {
        self.target as f32
    }

    /// The configuration in use.
    pub fn config(&self) -> SpringConfig {
        self.config
    }

    /// Replaces the configuration, keeping the current state.
    pub fn set_config(&mut self, config: SpringConfig) {
        self.config = config;
    }

    /// Changes the destination while preserving position **and** velocity.
    ///
    /// Non-finite targets are ignored: a broken value must not poison the
    /// animation state.
    pub fn set_target(&mut self, target: f64) {
        if target.is_finite() {
            self.target = target;
        }
    }

    /// Changes the destination (in `f32`) while preserving position **and**
    /// velocity.
    pub fn retarget(&mut self, target: f32) {
        let t = target as f64;
        if t.is_finite() {
            self.target = t;
        }
    }

    /// Injects an instantaneous velocity impulse `dv` (in units per second)
    /// without resetting position or destination.
    ///
    /// Useful for button taps, rotary crown steps, and flick gestures.
    pub fn impulse(&mut self, dv: f32) {
        let dv64 = dv as f64;
        if dv64.is_finite() {
            self.velocity += dv64;
        }
    }

    /// Injects an instantaneous `f64` velocity impulse `dv` without resetting
    /// position or destination.
    pub fn impulse_f64(&mut self, dv: f64) {
        if dv.is_finite() {
            self.velocity += dv;
        }
    }

    /// Sets the destination to the nearest equivalent angle (in degrees) from
    /// the current position, following the shortest arc across the `0° / 360°`
    /// seam so circular rings, radial keyboards, and arc carousels never spin
    /// backwards.
    pub fn set_angular_target(&mut self, target_deg: f32) {
        let t = target_deg as f64;
        if t.is_finite() {
            let delta = crate::shortest_angle_delta_f64(self.value, t);
            self.target = self.value + delta;
        }
    }

    /// Jumps to `value`, cancelling any motion.
    pub fn snap(&mut self, value: f64) {
        if value.is_finite() {
            self.value = value;
            self.target = value;
            self.velocity = 0.0;
        }
    }

    /// Jumps to an `f32` `value`, cancelling any motion.
    pub fn snap_f32(&mut self, value: f32) {
        self.snap(value as f64);
    }

    /// Completes the animation immediately.
    pub fn settle(&mut self) {
        self.value = self.target;
        self.velocity = 0.0;
    }

    /// Returns `true` when the spring reached its destination and stopped.
    pub fn is_settled(&self) -> bool {
        math::abs(self.value - self.target) <= self.config.position_epsilon
            && math::abs(self.velocity) <= self.config.velocity_epsilon
    }

    /// Returns `true` while the spring still has motion left.
    pub fn is_active(&self) -> bool {
        !self.is_settled()
    }

    /// Advances the simulation by `dt` seconds.
    ///
    /// Returns `true` when the spring is still moving afterwards. A settled
    /// spring snaps exactly onto its destination and reports `false`, so
    /// schedulers know they can stop requesting frames.
    pub fn advance(&mut self, dt: f64) -> bool {
        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        if !dt.is_finite() || dt <= 0.0 {
            return true;
        }

        let (value, velocity) = solve(&self.config, self.value, self.velocity, self.target, dt);
        if !value.is_finite() || !velocity.is_finite() {
            // Numerical blow-up: fall back to the destination instead of
            // propagating NaNs into the presentation state.
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }

        self.value = value;
        self.velocity = velocity;

        if self.is_settled() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Independent reference implementation: classic RK4 integration of
    /// `x'' = -(k/m) x - (c/m) x'`. Used to validate the closed form.
    fn reference_integrate(
        config: &SpringConfig,
        value: f64,
        velocity: f64,
        target: f64,
        duration: f64,
        steps: usize,
    ) -> (f64, f64) {
        let h = duration / steps as f64;
        let k = config.stiffness / config.mass;
        let c = config.damping_coefficient() / config.mass;
        let (mut x, mut v) = (value - target, velocity);

        let acc = |x: f64, v: f64| -k * x - c * v;

        for _ in 0..steps {
            let (k1x, k1v) = (v, acc(x, v));
            let (k2x, k2v) = (v + 0.5 * h * k1v, acc(x + 0.5 * h * k1x, v + 0.5 * h * k1v));
            let (k3x, k3v) = (v + 0.5 * h * k2v, acc(x + 0.5 * h * k2x, v + 0.5 * h * k2v));
            let (k4x, k4v) = (v + h * k3v, acc(x + h * k3x, v + h * k3v));

            x += h / 6.0 * (k1x + 2.0 * k2x + 2.0 * k3x + k4x);
            v += h / 6.0 * (k1v + 2.0 * k2v + 2.0 * k3v + k4v);
        }

        (x + target, v)
    }

    #[test]
    fn underdamped_matches_numerical_integration() {
        let config = SpringConfig::new(1.0, 100.0, 0.5).unwrap();
        let (value, velocity) = solve(&config, 0.0, 0.0, 1.0, 0.35);
        let (ref_value, ref_velocity) = reference_integrate(&config, 0.0, 0.0, 1.0, 0.35, 20_000);

        assert!((value - ref_value).abs() < 1e-6, "{value} vs {ref_value}");
        assert!(
            (velocity - ref_velocity).abs() < 1e-6,
            "{velocity} vs {ref_velocity}"
        );
    }

    #[test]
    fn critically_damped_matches_numerical_integration() {
        let config = SpringConfig::new(1.0, 100.0, 1.0).unwrap();
        let (value, velocity) = solve(&config, 0.0, 0.0, 1.0, 0.35);
        let (ref_value, ref_velocity) = reference_integrate(&config, 0.0, 0.0, 1.0, 0.35, 20_000);

        assert!((value - ref_value).abs() < 1e-6, "{value} vs {ref_value}");
        assert!(
            (velocity - ref_velocity).abs() < 1e-6,
            "{velocity} vs {ref_velocity}"
        );
    }

    #[test]
    fn overdamped_matches_numerical_integration() {
        let config = SpringConfig::new(1.0, 100.0, 2.0).unwrap();
        let (value, velocity) = solve(&config, 0.0, 0.0, 1.0, 0.35);
        let (ref_value, ref_velocity) = reference_integrate(&config, 0.0, 0.0, 1.0, 0.35, 20_000);

        assert!((value - ref_value).abs() < 1e-6, "{value} vs {ref_value}");
        assert!(
            (velocity - ref_velocity).abs() < 1e-6,
            "{velocity} vs {ref_velocity}"
        );
    }

    #[test]
    fn critically_damped_has_known_closed_form() {
        // omega = 10, y0 = 1, v0 = 0  =>  y(t) = (1 + 10 t) e^(-10 t)
        let config = SpringConfig::unit_mass(100.0, 1.0).unwrap();
        let (value, velocity) = solve(&config, 1.0, 0.0, 0.0, 0.1);

        let expected = 2.0 * (-1.0f64).exp();
        assert!((value - expected).abs() < 1e-12, "{value} vs {expected}");

        // v(t) = (B - omega (y0 + B t)) e^(-omega t), B = v0 + omega y0 = 10
        let expected_v = (10.0 - 10.0 * (1.0 + 10.0 * 0.1)) * (-1.0f64).exp();
        assert!((velocity - expected_v).abs() < 1e-12);
    }

    #[test]
    fn analytic_velocity_matches_finite_difference() {
        let config = SpringConfig::new(1.2, 240.0, 0.65).unwrap();
        let h = 1e-6;
        let (value, velocity) = solve(&config, 0.25, -0.5, 1.0, 0.2);
        let (value_plus, _) = solve(&config, 0.25, -0.5, 1.0, 0.2 + h);
        let (value_minus, _) = solve(&config, 0.25, -0.5, 1.0, 0.2 - h);

        let numeric = (value_plus - value_minus) / (2.0 * h);
        assert!(
            (velocity - numeric).abs() < 1e-4,
            "{velocity} vs {numeric} (value {value})"
        );
    }

    #[test]
    fn result_is_independent_of_step_size() {
        let config = SpringConfig::new(1.0, 300.0, 0.8).unwrap();

        let mut coarse = Spring::new(0.0, 1.0, config);
        coarse.advance(0.5);

        let mut fine = Spring::new(0.0, 1.0, config);
        for _ in 0..500 {
            fine.advance(0.001);
        }

        assert!((coarse.value() - fine.value()).abs() < 1e-9);
        assert!((coarse.velocity() - fine.velocity()).abs() < 1e-9);
    }

    #[test]
    fn retarget_preserves_position_and_velocity() {
        let config = SpringConfig::unit_mass(300.0, 0.8).unwrap();
        let mut spring = Spring::new(0.0, 1.0, config);

        spring.advance(0.1);
        let value = spring.value();
        let velocity = spring.velocity();

        spring.set_target(0.25);

        assert_eq!(spring.value(), value);
        assert_eq!(spring.velocity(), velocity);
        assert_eq!(spring.target(), 0.25);
    }

    #[test]
    fn retarget_does_not_create_a_discontinuity_in_the_trajectory() {
        let config = SpringConfig::unit_mass(300.0, 0.8).unwrap();
        let mut spring = Spring::new(0.0, 1.0, config);

        spring.advance(0.1);
        let before = spring.value();
        spring.set_target(-1.0);
        spring.advance(1e-9);

        assert!(
            (spring.value() - before).abs() < 1e-6,
            "{} -> {}",
            before,
            spring.value()
        );
    }

    #[test]
    fn settles_and_stops_moving() {
        let config = SpringConfig::unit_mass(300.0, 0.8).unwrap();
        let mut spring = Spring::new(0.0, 1.0, config);

        let mut frames = 0;
        while spring.advance(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 10_000, "spring never settled");
        }

        assert!(!spring.is_active());
        assert_eq!(spring.value(), 1.0);
        assert_eq!(spring.velocity(), 0.0);
    }

    #[test]
    fn underdamped_overshoots_and_overdamped_does_not() {
        let under = SpringConfig::unit_mass(300.0, 0.5).unwrap();
        let mut spring = Spring::new(0.0, 1.0, under);
        let mut overshoot = false;
        for _ in 0..600 {
            spring.advance(1.0 / 120.0);
            if spring.value() > 1.0 {
                overshoot = true;
            }
        }
        assert!(overshoot, "underdamped spring should overshoot");

        let over = SpringConfig::unit_mass(300.0, 1.6).unwrap();
        let mut spring = Spring::new(0.0, 1.0, over);
        let mut overshoot = false;
        for _ in 0..600 {
            spring.advance(1.0 / 120.0);
            if spring.value() > 1.0 {
                overshoot = true;
            }
        }
        assert!(!overshoot, "overdamped spring should not overshoot");
    }

    #[test]
    fn invalid_configurations_are_rejected() {
        assert_eq!(
            SpringConfig::new(0.0, 100.0, 1.0).unwrap_err(),
            SpringError::NonPositiveMass
        );
        assert_eq!(
            SpringConfig::new(-1.0, 100.0, 1.0).unwrap_err(),
            SpringError::NonPositiveMass
        );
        assert_eq!(
            SpringConfig::new(f64::NAN, 100.0, 1.0).unwrap_err(),
            SpringError::NonFiniteMass
        );
        assert_eq!(
            SpringConfig::new(1.0, 0.0, 1.0).unwrap_err(),
            SpringError::NonPositiveStiffness
        );
        assert_eq!(
            SpringConfig::new(1.0, 100.0, -0.1).unwrap_err(),
            SpringError::NegativeDamping
        );
        assert_eq!(
            SpringConfig::new(1.0, 100.0, f64::INFINITY).unwrap_err(),
            SpringError::NonFiniteDamping
        );
    }

    #[test]
    fn non_finite_targets_are_ignored() {
        let config = SpringConfig::unit_mass(300.0, 0.8).unwrap();
        let mut spring = Spring::new(0.0, 1.0, config);
        spring.set_target(f64::NAN);
        assert_eq!(spring.target(), 1.0);
        spring.set_target(f64::INFINITY);
        assert_eq!(spring.target(), 1.0);
    }

    #[test]
    fn invalid_time_does_not_change_the_state() {
        let config = SpringConfig::unit_mass(300.0, 0.8).unwrap();
        let mut spring = Spring::new(0.0, 1.0, config);
        spring.advance(0.1);
        let (value, velocity) = (spring.value(), spring.velocity());

        spring.advance(0.0);
        spring.advance(-1.0);
        spring.advance(f64::NAN);

        assert_eq!(spring.value(), value);
        assert_eq!(spring.velocity(), velocity);
    }

    #[test]
    fn one_second_suspension_is_caught_up_analytically() {
        let config = SpringConfig::unit_mass(300.0, 0.8).unwrap();
        let mut suspended = Spring::new(0.0, 1.0, config);
        suspended.advance(1.0);

        let mut stepped = Spring::new(0.0, 1.0, config);
        for _ in 0..60 {
            stepped.advance(1.0 / 60.0);
        }

        assert!((suspended.value() - stepped.value()).abs() < 1e-9);
    }

    #[test]
    fn from_duration_bounce_maps_perceptual_parameters_accurately() {
        let crit = SpringConfig::from_duration_bounce(0.35, 0.0);
        assert_eq!(crit.mass, 1.0);
        assert!((crit.damping_ratio - 1.0).abs() < 1e-6);
        assert!((crit.natural_period() - 0.35).abs() < 1e-5);

        let bouncy = SpringConfig::from_duration_bounce(0.4, 0.3);
        assert!((bouncy.damping_ratio - 0.7).abs() < 1e-6);

        let overdamped = SpringConfig::from_duration_bounce(0.4, -0.5);
        assert!((overdamped.damping_ratio - 2.0).abs() < 1e-6);

        let mut s = Spring::from_duration_bounce(0.3, 0.25);
        assert_eq!(s.value(), 0.0);
        s.retarget(100.0);
        assert_eq!(s.target_f32(), 100.0);
        let mut max_val = 0.0;
        for _ in 0..240 {
            s.advance(1.0 / 120.0);
            if s.value() > max_val {
                max_val = s.value();
            }
        }
        assert!(max_val > 100.0, "positive bounce should overshoot");
        assert!(s.is_settled());
    }

    #[test]
    fn impulse_injects_velocity_without_resetting_position() {
        let mut s = Spring::from_duration_bounce(0.35, 0.0);
        s.snap(50.0);
        assert!(s.is_settled());

        s.impulse(120.0);
        assert_eq!(s.value(), 50.0);
        assert_eq!(s.target(), 50.0);
        assert!((s.velocity() - 120.0).abs() < 1e-5);
        assert!(s.is_active());

        s.advance(1.0 / 60.0);
        assert!(s.value() > 50.0);

        while s.advance(1.0 / 60.0) {}
        assert_eq!(s.value(), 50.0);
    }

    #[test]
    fn angular_target_takes_shortest_arc() {
        let mut s = Spring::from_duration_bounce(0.25, 0.0);
        s.snap(350.0);
        s.set_angular_target(10.0);
        assert!((s.target() - 370.0).abs() < 1e-5);

        s.advance(1.0 / 60.0);
        assert!(s.value() > 350.0, "moved forward across 360 seam");
    }
}
