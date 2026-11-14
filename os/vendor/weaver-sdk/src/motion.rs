//! Whole-cell presentation adapter for the Weave motion engine.
//!
//! One caller-supplied monotonic timestamp drives each frame. Retargeting
//! preserves position and velocity; a settled spring performs no more work.
//! Renderers must clip translated cells against their physical viewport.

pub use weave_core::{MotionPolicy, Spring, SpringConfig};

const CELL_SPRING: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 500.0,
    damping_ratio: 1.0,
    position_epsilon: 0.02,
    velocity_epsilon: 0.1,
};

/// A reusable scalar track measured in character cells, without heap use.
#[derive(Clone, Copy)]
pub struct CellMotion {
    spring: Option<Spring>,
    last_ms: Option<i32>,
}

impl Default for CellMotion {
    fn default() -> Self {
        Self::new()
    }
}

impl CellMotion {
    pub const fn new() -> Self {
        Self {
            spring: None,
            last_ms: None,
        }
    }

    /// Advance the previous target to this frame, then apply the new target.
    /// The host's nonnegative i32 clock wraps every 2^31 milliseconds.
    /// Backward timestamps are ignored; long pauses fast-forward analytically.
    pub fn sample(&mut self, target: i32, t_ms: i32, policy: MotionPolicy) -> f64 {
        let spring = self
            .spring
            .get_or_insert_with(|| Spring::resting(target as f64, CELL_SPRING));
        spring.set_config(policy.spring_config(CELL_SPRING));
        if let Some(last) = self.last_ms {
            let elapsed = (t_ms.wrapping_sub(last) as u32) & 0x7fff_ffff;
            if elapsed < 0x4000_0000 {
                if spring.is_active() {
                    spring.advance(elapsed as f64 / 1000.0);
                }
                self.last_ms = Some(t_ms);
            }
        } else {
            self.last_ms = Some(t_ms);
        }
        spring.set_target(target as f64);
        if policy == MotionPolicy::Off {
            spring.snap(target as f64);
        }
        if spring.is_active() {
            crate::visual::request_frame();
        }
        spring.value()
    }

    pub fn is_active(&self) -> bool {
        self.spring.as_ref().is_some_and(Spring::is_active)
    }
}

impl CellMotion {
    /// Pin the track to `value` while a finger owns it. The clock keeps
    /// following `t_ms` so releasing never fast-forwards the spring.
    pub fn hold(&mut self, value: f64, t_ms: i32) {
        let spring = self
            .spring
            .get_or_insert_with(|| Spring::resting(value, CELL_SPRING));
        spring.snap(value);
        self.last_ms = Some(t_ms);
    }

    /// Hand the track from the finger back to Weaver: continue from the
    /// current position with the finger's release `velocity` toward `target`.
    pub fn release_to(&mut self, velocity: f64, target: i32) {
        let config = self
            .spring
            .as_ref()
            .map_or(CELL_SPRING, |spring| spring.config());
        let value = self.spring.as_ref().map_or(target as f64, Spring::value);
        self.spring = Some(Spring::with_velocity(
            value,
            velocity,
            target as f64,
            config,
        ));
    }

    pub fn value(&self) -> Option<f64> {
        self.spring.as_ref().map(Spring::value)
    }
}

/// A page must travel this fraction of its width to commit on distance alone.
pub const PAGER_COMMIT_DIVISOR: i32 = 4;
/// A flick this fast (px/s, along the travel) commits a shorter drag.
pub const PAGER_FLICK_PX_S: f64 = 350.0;
/// ...but only once the finger has really moved this far (px).
pub const PAGER_FLICK_MIN_TRAVEL: f64 = 24.0;

/// Shared horizontal pager: the page strip follows the finger 1:1, then a
/// Weaver spring settles it on release (commit by distance or velocity, or
/// cancel back). All displacement after release is sampled from
/// `weave_core::Spring`; nothing here eases or oscillates by itself.
/// Positions are forward-positive pixels; one page is `width` px.
#[derive(Clone, Copy)]
pub struct Pager {
    track: CellMotion,
    target: i32,
    held: Option<f64>,
    base: f64,
}

impl Default for Pager {
    fn default() -> Self {
        Self::new()
    }
}

impl Pager {
    pub const fn new() -> Self {
        Self {
            track: CellMotion::new(),
            target: 0,
            held: None,
            base: 0.0,
        }
    }

    /// Settled (or settling) destination in pixels.
    pub fn target(&self) -> i32 {
        self.target
    }

    pub fn is_dragging(&self) -> bool {
        self.held.is_some()
    }

    pub fn is_active(&self) -> bool {
        self.held.is_some() || self.track.is_active()
    }

    /// Pixels still to travel before the pager rests on its target.
    pub fn remaining(&self) -> f64 {
        let value = self.track.value().unwrap_or(self.target as f64);
        (self.target as f64 - value).abs()
    }

    /// Key/route navigation: retarget by `delta` px, keeping any motion.
    pub fn advance_target(&mut self, delta: i32) {
        self.target += delta;
    }

    /// Finger down on the pager (grabs a settling flight, no jump).
    pub fn begin_drag(&mut self) {
        self.base = self.track.value().unwrap_or(self.target as f64);
        self.held = Some(self.base);
    }

    /// Finger displacement since touch-down; fingers moving left (negative
    /// `dx`) advance the strip. Returns the strip position.
    pub fn drag(&mut self, dx: i32) -> f64 {
        if self.held.is_none() {
            self.begin_drag();
        }
        let value = self.base - dx as f64;
        self.held = Some(value);
        value
    }

    /// Finger lifted at `vx` px/s (screen axis). Returns pages to advance:
    /// `1` forward, `-1` back, `0` cancel (settles back to the old page).
    pub fn release(&mut self, vx: f64, width: i32) -> i32 {
        let Some(value) = self.held.take() else {
            return 0;
        };
        let travel = value - self.target as f64;
        let forward_speed = -vx;
        let far = travel.abs() >= (width / PAGER_COMMIT_DIVISOR) as f64;
        let flick = forward_speed.abs() >= PAGER_FLICK_PX_S
            && travel.abs() >= PAGER_FLICK_MIN_TRAVEL
            && forward_speed.signum() == travel.signum();
        let direction = if (far || flick) && travel != 0.0 {
            // A fast fling back against the drag cancels instead.
            let against = forward_speed.abs() >= PAGER_FLICK_PX_S
                && forward_speed.signum() != travel.signum();
            if against {
                0
            } else {
                travel.signum() as i32
            }
        } else {
            0
        };
        self.target += direction * width;
        self.track.release_to(forward_speed, self.target);
        direction
    }

    /// Abort a drag (second finger, axis lost): settle back on the target.
    pub fn cancel(&mut self) {
        if self.held.take().is_some() {
            self.track.release_to(0.0, self.target);
        }
    }

    /// Per-frame sample. While the finger holds the strip it is returned
    /// verbatim; afterwards the Weaver spring advances toward the target.
    pub fn sample(&mut self, t_ms: i32, policy: MotionPolicy) -> f64 {
        if let Some(value) = self.held {
            self.track.hold(value, t_ms);
            crate::visual::request_frame();
            return value;
        }
        self.track.sample(self.target, t_ms, policy)
    }
}

/// The two adjacent items intersecting a viewport, with whole-cell offsets.
/// `position` is in cells; callers map item indices to stable app/page IDs.
pub fn carousel(position: f64, width: i32) -> [(i32, i32); 2] {
    assert!(width > 0, "carousel width must be positive");
    let cell = floor_cell(position);
    let first = cell.div_euclid(width);
    let offset = first * width - cell;
    [(first, offset), (first + 1, offset + width)]
}

fn floor_cell(value: f64) -> i32 {
    let integer = value as i32;
    if value < integer as f64 {
        integer.saturating_sub(1)
    } else {
        integer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversing_keeps_position_and_velocity() {
        let mut track = CellMotion::new();
        track.sample(0, 0, MotionPolicy::Full);
        track.sample(40, 0, MotionPolicy::Full);
        let before = track.sample(40, 80, MotionPolicy::Full);
        let velocity = track.spring.as_ref().unwrap().velocity();
        assert_eq!(track.sample(0, 80, MotionPolicy::Full), before);
        assert_eq!(track.spring.as_ref().unwrap().velocity(), velocity);
        for t in (100..2000).step_by(20) {
            track.sample(0, t, MotionPolicy::Full);
        }
        assert!(!track.is_active());
        assert_eq!(track.spring.as_ref().unwrap().value(), 0.0);
    }

    #[test]
    fn off_motion_snaps_and_a_pause_settles() {
        let mut track = CellMotion::new();
        track.sample(0, 0, MotionPolicy::Full);
        assert_eq!(track.sample(40, 0, MotionPolicy::Off), 40.0);
        assert!(!track.is_active());
        track.sample(80, 0, MotionPolicy::Full);
        assert_eq!(track.sample(80, 3000, MotionPolicy::Full), 80.0);
        assert!(!track.is_active());
    }

    #[test]
    fn clock_wrap_advances_but_backwards_time_does_not() {
        let mut track = CellMotion::new();
        track.sample(0, i32::MAX - 40, MotionPolicy::Full);
        track.sample(40, i32::MAX - 40, MotionPolicy::Full);
        let position = track.sample(40, 40, MotionPolicy::Full);
        assert!(position > 0.0);
        assert_eq!(track.sample(40, 30, MotionPolicy::Full), position);
    }

    #[test]
    fn carousel_covers_negative_positions_and_wraps() {
        assert_eq!(carousel(-1.0, 40), [(-1, -39), (0, 1)]);
        assert_eq!(carousel(0.0, 40), [(0, 0), (1, 40)]);
        for cell in -300..300 {
            let [(_, a), (_, b)] = carousel(cell as f64, 40);
            assert!((-39..=0).contains(&a));
            assert_eq!(b - a, 40);
        }
    }

    #[test]
    fn cadence_does_not_change_the_position() {
        let mut a = CellMotion::new();
        let mut b = CellMotion::new();
        for track in [&mut a, &mut b] {
            track.sample(0, 0, MotionPolicy::Full);
            track.sample(40, 0, MotionPolicy::Reduced);
        }
        for t in (10..=100).step_by(10) {
            a.sample(40, t, MotionPolicy::Reduced);
        }
        let p = b.sample(40, 100, MotionPolicy::Reduced);
        assert!((a.spring.as_ref().unwrap().value() - p).abs() < 1e-10);
    }

    #[test]
    fn pager_tracks_the_finger_then_weaver_settles_by_distance() {
        let mut p = Pager::new();
        p.sample(0, MotionPolicy::Full);
        p.begin_drag();
        assert_eq!(p.drag(-100), 100.0);
        assert_eq!(p.sample(16, MotionPolicy::Full), 100.0, "1:1 while held");
        assert_eq!(p.drag(-130), 130.0);
        // 130 px of 480 is past the quarter-page commit distance.
        assert_eq!(p.release(0.0, 480), 1);
        assert_eq!(p.target(), 480);
        let mid = p.sample(48, MotionPolicy::Full);
        assert!(
            mid > 130.0 && mid < 480.0,
            "continues from the finger: {mid}"
        );
        for t in (64..3000).step_by(16) {
            p.sample(t, MotionPolicy::Full);
        }
        assert_eq!(p.sample(3000, MotionPolicy::Full), 480.0);
        assert!(!p.is_active());
    }

    #[test]
    fn pager_commits_on_velocity_and_cancels_when_short_slow_or_reversed() {
        let make = |dx: i32| {
            let mut p = Pager::new();
            p.sample(0, MotionPolicy::Full);
            p.begin_drag();
            p.drag(dx);
            p
        };
        assert_eq!(make(-40).release(-800.0, 480), 1, "flick commits");
        assert_eq!(make(40).release(800.0, 480), -1);
        assert_eq!(make(-40).release(-50.0, 480), 0, "short and slow cancels");
        assert_eq!(make(-10).release(-800.0, 480), 0, "a twitch is not a flick");
        assert_eq!(make(-200).release(800.0, 480), 0, "flung back cancels");
        let mut p = make(-40);
        p.release(-50.0, 480);
        assert_eq!(p.target(), 0, "cancel settles back on the old page");
    }

    #[test]
    fn pager_off_motion_snaps_and_grabbing_a_flight_does_not_jump() {
        let mut p = Pager::new();
        p.sample(0, MotionPolicy::Full);
        p.advance_target(480);
        assert_eq!(p.sample(0, MotionPolicy::Off), 480.0);
        let mut p = Pager::new();
        p.sample(0, MotionPolicy::Full);
        p.advance_target(480);
        let mid = p.sample(60, MotionPolicy::Full);
        p.begin_drag();
        assert_eq!(p.sample(76, MotionPolicy::Full), mid);
        p.drag(0);
        assert_eq!(p.sample(92, MotionPolicy::Full), mid);
    }
}
