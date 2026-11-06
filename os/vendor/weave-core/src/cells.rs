//! Living cells: per-cell arrival and departure on Weave springs.
//!
//! The "Living Cells" visual language draws an interface out of square
//! cells. Every cell arrives from beyond the rim of a round display and
//! springs into its place; when content changes, the old cells fly back out
//! the way they came. This module is the motion half of that language:
//!
//! * [`StepResponse`] samples a [`SpringConfig`]'s closed-form step response
//!   once into a small table, so a field of a thousand cells costs one table
//!   lookup per cell per frame instead of one `exp`/`sin`/`cos` per axis.
//!   The curve *is* the Weave spring (it is built with [`solve`]); it is only
//!   cached.
//! * [`arrival_origin`] and [`sweep`] place a cell's starting point outside
//!   the disc along its own bearing and order the cascade around the rim.
//! * [`CellField`] is a fixed-capacity set of cells with stable groups. It is
//!   a pure function of the caller's timestamp: it never owns a frame loop,
//!   and it reports when everything has settled so a renderer can stop
//!   asking for frames.
//!
//! Every motion respects [`MotionPolicy`]: under `Reduced` and `Off` cells
//! snap to their places and departing cells vanish at once.

use alloc::vec::Vec;

use crate::math;
use crate::policy::MotionPolicy;
use crate::spring::{solve, SpringConfig};

/// Samples in a [`StepResponse`] table.
pub const RESPONSE_SAMPLES: usize = 96;

/// Spring used for cells arriving in their place: a little overshoot so the
/// cell visibly lands, then settles in roughly half a second.
pub const SPRING_CELL_ARRIVE: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 230.0,
    damping_ratio: 0.9,
    position_epsilon: 0.002,
    velocity_epsilon: 0.01,
};

/// Spring used for cells leaving: stiff, so departure is quick.
pub const SPRING_CELL_LEAVE: SpringConfig = SpringConfig {
    mass: 1.0,
    stiffness: 140.0,
    damping_ratio: 1.0,
    position_epsilon: 0.002,
    velocity_epsilon: 0.01,
};

/// A cached unit step response of a Weave spring.
///
/// `progress(t)` is the fraction of the way from the start to the target a
/// spring released at rest (or with an initial `kick`) has covered after `t`
/// seconds. It may exceed `1.0` briefly for an underdamped spring.
#[derive(Clone, Copy, Debug)]
pub struct StepResponse {
    table: [f32; RESPONSE_SAMPLES],
    step_s: f32,
    settle_s: f32,
}

impl StepResponse {
    /// Samples `config`'s response. `kick` is the initial speed towards the
    /// target, in distances per second (0 for a release at rest).
    pub fn new(config: SpringConfig, kick: f64) -> Self {
        // Find the settle time: the last instant the spring is visibly away
        // from the target, scanned at 4 ms.
        let eps = config.position_epsilon.max(1e-4);
        let veps = config.velocity_epsilon.max(1e-3);
        let mut settle = 0.0f64;
        let mut t = 0.0f64;
        while t <= 6.0 {
            let (y, v) = solve(&config, 1.0, -kick, 0.0, t);
            if math::abs(y) > eps || math::abs(v) > veps {
                settle = t;
            }
            t += 0.004;
        }
        let settle = settle + 0.004;
        let step = settle / (RESPONSE_SAMPLES - 1) as f64;
        let mut table = [1.0f32; RESPONSE_SAMPLES];
        for (i, slot) in table.iter_mut().enumerate() {
            let (y, _) = solve(&config, 1.0, -kick, 0.0, step * i as f64);
            *slot = (1.0 - y) as f32;
        }
        table[0] = 0.0;
        table[RESPONSE_SAMPLES - 1] = 1.0;
        StepResponse {
            table,
            step_s: step as f32,
            settle_s: settle as f32,
        }
    }

    /// The response a policy allows: `Full` keeps the spring, anything else
    /// is a snap (every progress is `1.0`).
    pub fn for_policy(config: SpringConfig, kick: f64, policy: MotionPolicy) -> Self {
        match policy {
            MotionPolicy::Full => Self::new(config, kick),
            _ => StepResponse {
                table: [1.0; RESPONSE_SAMPLES],
                step_s: 0.0,
                settle_s: 0.0,
            },
        }
    }

    /// Covered fraction after `t_s` seconds.
    #[inline]
    pub fn progress(&self, t_s: f32) -> f32 {
        if t_s >= self.settle_s {
            return 1.0;
        }
        if t_s <= 0.0 {
            return self.table[0];
        }
        let x = t_s / self.step_s;
        let i = x as usize;
        if i + 1 >= RESPONSE_SAMPLES {
            return 1.0;
        }
        let f = x - i as f32;
        self.table[i] + (self.table[i + 1] - self.table[i]) * f
    }

    /// Seconds until the spring rests.
    pub fn settle_s(&self) -> f32 {
        self.settle_s
    }

    /// Milliseconds until the spring rests, rounded up.
    pub fn settle_ms(&self) -> i32 {
        (self.settle_s * 1000.0) as i32 + 1
    }
}

/// A round display in cell units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Disc {
    /// Centre, in cells.
    pub cx: f32,
    /// Centre, in cells.
    pub cy: f32,
    /// Radius of the visible disc, in cells.
    pub radius: f32,
}

impl Disc {
    /// The 480 px Galaxy Watch panel drawn in 6 px cells: an 80x80 grid.
    pub const WATCH_6PX: Disc = Disc {
        cx: 40.0,
        cy: 40.0,
        radius: 40.0,
    };

    /// Whether a cell (its centre) is on the disc.
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let dx = x + 0.5 - self.cx;
        let dy = y + 0.5 - self.cy;
        dx * dx + dy * dy <= self.radius * self.radius
    }
}

/// SplitMix-style hash to a value in `[0, 1)`.
#[inline]
pub fn unit(seed: u32) -> f32 {
    let mut z = seed.wrapping_add(0x9E37_79B9);
    z = (z ^ (z >> 16)).wrapping_mul(0x85EB_CA6B);
    z = (z ^ (z >> 13)).wrapping_mul(0xC2B2_AE35);
    z ^= z >> 16;
    (z >> 8) as f32 / (1u32 << 24) as f32
}

/// A monotonic pseudo-angle of `(dx, dy)` in `[0, 1)`, clockwise from
/// east. Cheap (no trigonometry) and good enough to order a cascade.
#[inline]
pub fn pseudo_angle(dx: f32, dy: f32) -> f32 {
    let ax = if dx < 0.0 { -dx } else { dx };
    let ay = if dy < 0.0 { -dy } else { dy };
    let s = ax + ay;
    if s <= 0.0 {
        return 0.0;
    }
    let p = dy / s; // -1..1
    let a = if dx >= 0.0 { p } else { 2.0 - p }; // -1..3
    let a = if a < 0.0 { a + 4.0 } else { a };
    a / 4.0
}

/// Where a cell's arrival cascade reaches it: the fraction of a turn
/// clockwise from `base` (also a pseudo-angle fraction) to the cell's
/// bearing. Cells with a smaller sweep arrive first, so the cells stream in
/// around the rim.
#[inline]
pub fn sweep(disc: &Disc, x: f32, y: f32, base: f32) -> f32 {
    let a = pseudo_angle(x + 0.5 - disc.cx, y + 0.5 - disc.cy) - base;
    if a < 0.0 {
        a + 1.0
    } else {
        a
    }
}

/// A point beyond the rim along a cell's bearing (with a small seeded
/// angular jitter): where the cell starts its arrival, or ends its
/// departure. Never inside the disc.
pub fn arrival_origin(disc: &Disc, x: f32, y: f32, seed: u32) -> (f32, f32) {
    let mut dx = x + 0.5 - disc.cx;
    let mut dy = y + 0.5 - disc.cy;
    let mut len = math::sqrt((dx * dx + dy * dy) as f64) as f32;
    if len < 1e-3 {
        // The exact centre has no bearing: take one from the seed.
        dx = unit(seed ^ 0x51ED) - 0.5;
        dy = unit(seed ^ 0xA5A5) - 0.5;
        len = math::sqrt((dx * dx + dy * dy) as f64) as f32 + 1e-6;
    }
    let (ux, uy) = (dx / len, dy / len);
    // Rotate by a small jitter (tangent offset, then renormalise).
    let j = (unit(seed) - 0.5) * 0.9;
    let (rx, ry) = (ux - uy * j, uy + ux * j);
    let rl = math::sqrt((rx * rx + ry * ry) as f64) as f32;
    let r = disc.radius + 5.0 + unit(seed ^ 0x0BAD_F00D) * 8.0;
    (disc.cx + rx / rl * r, disc.cy + ry / rl * r)
}

/// How a batch of cells arrives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Arrival {
    /// Delay before the first cell starts, in ms.
    pub wait_ms: i32,
    /// The rim cascade: the cell a full turn from the start leaves this much
    /// later than the first, in ms.
    pub spread_ms: i32,
    /// Random extra delay per cell, in ms.
    pub jitter_ms: i32,
}

impl Arrival {
    /// The face's default cascade.
    pub const DEFAULT: Arrival = Arrival {
        wait_ms: 0,
        spread_ms: 420,
        jitter_ms: 160,
    };
}

/// One cell of a [`CellField`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    from: [f32; 2],
    to: [f32; 2],
    start_ms: i32,
    /// The caller's group: a digit, an orb ring, a GenUI node.
    pub group: u16,
    /// The caller's tone (material or colour role).
    pub tone: u8,
    /// A stable per-cell seed.
    pub seed: u32,
    leaving: bool,
    rest: bool,
}

impl Cell {
    /// The cell's home (for a leaving cell: the point it flies to).
    pub fn target(&self) -> (f32, f32) {
        (self.to[0], self.to[1])
    }
    /// Whether the cell is flying out.
    pub fn is_leaving(&self) -> bool {
        self.leaving
    }
    /// Whether the cell rests on its target.
    pub fn is_resting(&self) -> bool {
        self.rest
    }
}

/// A fixed-capacity field of living cells.
///
/// The cell buffer is allocated once; arrivals beyond the capacity are
/// dropped, never grown. Positions are sampled from the Weave step
/// responses at the timestamp passed to [`CellField::advance`].
#[derive(Clone, Debug)]
pub struct CellField {
    cells: Vec<Cell>,
    cap: usize,
    disc: Disc,
    arrive: StepResponse,
    leave: StepResponse,
    arrive_config: SpringConfig,
    leave_config: SpringConfig,
    policy: MotionPolicy,
    now_ms: i32,
    seed: u32,
}

/// Signed milliseconds from `then` to `now` on the host's wrapping clock.
#[inline]
fn since(now: i32, then: i32) -> i32 {
    now.wrapping_sub(then)
}

impl CellField {
    /// A field for `disc` holding at most `cap` cells.
    pub fn new(disc: Disc, cap: usize) -> Self {
        Self::with_springs(disc, cap, SPRING_CELL_ARRIVE, SPRING_CELL_LEAVE)
    }

    /// A field with explicit arrival and departure springs.
    pub fn with_springs(disc: Disc, cap: usize, arrive: SpringConfig, leave: SpringConfig) -> Self {
        CellField {
            cells: Vec::with_capacity(cap),
            cap,
            disc,
            arrive: StepResponse::new(arrive, 0.0),
            // Departing cells are thrown outward: an initial kick.
            leave: StepResponse::new(leave, 1.5),
            arrive_config: arrive,
            leave_config: leave,
            policy: MotionPolicy::Full,
            now_ms: 0,
            seed: 0x1234_5678,
        }
    }

    /// The disc the field lives on.
    pub fn disc(&self) -> Disc {
        self.disc
    }

    /// The number of cells, arriving, resting or leaving.
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    /// Whether the field holds no cells.
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    /// The hard cap.
    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// The field's current timestamp.
    pub fn now_ms(&self) -> i32 {
        self.now_ms
    }

    /// The cells, in arrival order.
    pub fn cells(&self) -> &[Cell] {
        &self.cells
    }

    /// Reseed the field's cascade randomness (for replayable tests).
    pub fn reseed(&mut self, seed: u32) {
        self.seed = seed;
    }

    fn next_seed(&mut self) -> u32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        self.seed
    }

    /// Advance to `t_ms`. Under `Reduced` or `Off` every arrival snaps and
    /// every departure is dropped. Settled cells are marked at rest, and
    /// departed cells are removed without reallocating.
    pub fn advance(&mut self, t_ms: i32, policy: MotionPolicy) {
        if policy != self.policy {
            self.policy = policy;
            self.arrive = StepResponse::for_policy(self.arrive_config, 0.0, policy);
            self.leave = StepResponse::for_policy(self.leave_config, 1.5, policy);
        }
        self.now_ms = t_ms;
        let full = policy == MotionPolicy::Full;
        let arrive_ms = self.arrive.settle_ms();
        let leave_ms = self.leave.settle_ms();
        self.cells.retain_mut(|c| {
            if c.leaving {
                return full && since(t_ms, c.start_ms) < leave_ms;
            }
            if !c.rest && (!full || since(t_ms, c.start_ms) >= arrive_ms) {
                c.rest = true;
                c.from = c.to;
            }
            true
        });
    }

    /// Whether any cell is still moving (or waiting to move).
    pub fn is_active(&self) -> bool {
        self.cells.iter().any(|c| !c.rest)
    }

    /// Where a cell is now, in (fractional) cells.
    #[inline]
    pub fn position(&self, c: &Cell) -> (f32, f32) {
        if c.rest {
            return (c.to[0], c.to[1]);
        }
        let e = since(self.now_ms, c.start_ms);
        if e <= 0 {
            return (c.from[0], c.from[1]);
        }
        let resp = if c.leaving { &self.leave } else { &self.arrive };
        let p = resp.progress(e as f32 / 1000.0);
        (
            c.from[0] + (c.to[0] - c.from[0]) * p,
            c.from[1] + (c.to[1] - c.from[1]) * p,
        )
    }

    /// The speed of a moving cell in cells/second, approximated from the
    /// step response over one 16 ms frame; 0 at rest. Renderers use it to
    /// draw a streak behind fast cells.
    pub fn velocity(&self, c: &Cell) -> (f32, f32) {
        if c.rest {
            return (0.0, 0.0);
        }
        let e = since(self.now_ms, c.start_ms);
        if e <= 0 {
            return (0.0, 0.0);
        }
        let resp = if c.leaving { &self.leave } else { &self.arrive };
        let t = e as f32 / 1000.0;
        let dp = (resp.progress(t) - resp.progress((t - 0.016).max(0.0))) / 0.016;
        ((c.to[0] - c.from[0]) * dp, (c.to[1] - c.from[1]) * dp)
    }

    /// Bring `targets` in from beyond the rim as one `group`, cascading
    /// around the rim from a seeded starting bearing. Returns how many cells
    /// were added (the rest did not fit under the cap).
    pub fn arrive<I>(&mut self, targets: I, group: u16, tone: u8, how: Arrival) -> usize
    where
        I: IntoIterator<Item = (i16, i16)>,
    {
        let full = self.policy == MotionPolicy::Full;
        let base = unit(self.next_seed());
        let mut added = 0;
        for (x, y) in targets {
            if self.cells.len() >= self.cap {
                break;
            }
            let seed = self.next_seed();
            let (tx, ty) = (x as f32, y as f32);
            let delay = how.wait_ms
                + (sweep(&self.disc, tx, ty, base) * how.spread_ms as f32) as i32
                + (unit(seed ^ 0x7777) * how.jitter_ms as f32) as i32;
            let from = if full {
                let (ox, oy) = arrival_origin(&self.disc, tx, ty, seed);
                [ox, oy]
            } else {
                [tx, ty]
            };
            self.cells.push(Cell {
                from,
                to: [tx, ty],
                start_ms: self.now_ms.wrapping_add(if full { delay.max(0) } else { 0 }),
                group,
                tone,
                seed,
                leaving: false,
                rest: !full,
            });
            added += 1;
        }
        added
    }

    /// Send every resting or arriving cell `pick` selects back out past the
    /// rim, from wherever it is now. Returns how many cells left.
    pub fn depart(&mut self, mut pick: impl FnMut(&Cell) -> bool) -> usize {
        let full = self.policy == MotionPolicy::Full;
        let mut n = 0;
        let now = self.now_ms;
        let disc = self.disc;
        let mut i = 0;
        while i < self.cells.len() {
            let c = self.cells[i];
            if c.leaving || !pick(&c) {
                i += 1;
                continue;
            }
            n += 1;
            if !full {
                self.cells.swap_remove(i);
                continue;
            }
            let (px, py) = self.position(&c);
            let (ox, oy) = arrival_origin(&disc, px, py, c.seed.rotate_left(7));
            let jitter = (unit(c.seed ^ 0x3C3C) * 60.0) as i32;
            let cell = &mut self.cells[i];
            cell.from = [px, py];
            cell.to = [ox, oy];
            cell.start_ms = now.wrapping_add(jitter);
            cell.leaving = true;
            cell.rest = false;
            i += 1;
        }
        n
    }

    /// Send every cell out.
    pub fn depart_all(&mut self) -> usize {
        self.depart(|_| true)
    }

    /// Drop every cell at once, without motion.
    pub fn clear(&mut self) {
        self.cells.clear();
    }

    /// Whether a group currently has cells that are not leaving.
    pub fn has_group(&self, group: u16) -> bool {
        self.cells.iter().any(|c| c.group == group && !c.leaving)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digit() -> impl Iterator<Item = (i16, i16)> {
        (0..10).flat_map(|y| (0..4).map(move |x| (30 + x, 30 + y)))
    }

    #[test]
    fn the_step_response_is_the_weave_spring() {
        let r = StepResponse::new(SPRING_CELL_ARRIVE, 0.0);
        assert_eq!(r.progress(0.0), 0.0);
        assert_eq!(r.progress(r.settle_s() + 0.01), 1.0);
        for t in [0.02f64, 0.05, 0.1, 0.2] {
            let (y, _) = solve(&SPRING_CELL_ARRIVE, 1.0, 0.0, 0.0, t);
            assert!((r.progress(t as f32) - (1.0 - y) as f32).abs() < 0.02, "t={t}");
        }
        assert!(r.settle_s() > 0.2 && r.settle_s() < 2.0, "{}", r.settle_s());
        let snap = StepResponse::for_policy(SPRING_CELL_ARRIVE, 0.0, MotionPolicy::Reduced);
        assert_eq!(snap.progress(0.0), 1.0);
    }

    #[test]
    fn every_arrival_starts_outside_the_disc_and_ends_on_target() {
        let disc = Disc::WATCH_6PX;
        for seed in 0..500u32 {
            for &(x, y) in &[(40.0, 40.0), (0.0, 40.0), (79.0, 79.0), (12.0, 70.0), (39.5, 39.5)] {
                let (ox, oy) = arrival_origin(&disc, x, y, seed);
                assert!(!disc.contains(ox, oy), "seed {seed}: ({ox},{oy}) inside");
            }
        }
        let mut f = CellField::new(disc, 64);
        f.advance(0, MotionPolicy::Full);
        assert_eq!(f.arrive(digit(), 1, 0, Arrival::DEFAULT), 40);
        for c in f.cells() {
            let (x, y) = f.position(c);
            assert!(!disc.contains(x, y));
        }
        f.advance(5_000, MotionPolicy::Full);
        assert!(!f.is_active());
        for c in f.cells() {
            assert_eq!(f.position(c), c.target());
        }
    }

    #[test]
    fn the_cascade_sweeps_around_the_rim_in_order() {
        let disc = Disc::WATCH_6PX;
        // Clockwise from east: east, south, west, north.
        let base = 0.0;
        let e = sweep(&disc, 70.0, 39.5, base);
        let s = sweep(&disc, 39.5, 70.0, base);
        let w = sweep(&disc, 10.0, 39.5, base);
        let n = sweep(&disc, 39.5, 10.0, base);
        assert!(e < s && s < w && w < n, "{e} {s} {w} {n}");
        // A rotated base keeps the order cyclic.
        let b = sweep(&disc, 39.5, 70.0, 0.25);
        assert!(b < 0.01 || b > 0.99);
        // With no jitter, the field delays cells in sweep order.
        let mut f = CellField::new(disc, 8);
        f.reseed(3);
        f.advance(0, MotionPolicy::Full);
        let how = Arrival {
            wait_ms: 10,
            spread_ms: 400,
            jitter_ms: 0,
        };
        f.arrive([(70, 39), (39, 70), (10, 39), (39, 10)], 0, 0, how);
        let mut starts: Vec<(f32, i32)> = f
            .cells()
            .iter()
            .map(|c| (sweep(&disc, c.target().0, c.target().1, 0.0), c.start_ms))
            .collect();
        starts.sort_by(|a, b| a.1.cmp(&b.1));
        assert!(starts.iter().all(|s| s.1 >= 10 && s.1 <= 410));
        // Ordered by start time, the bearings go round the rim once: the
        // sequence of sweeps is cyclically increasing (at most one wrap).
        let descents = starts
            .windows(2)
            .filter(|w| w[1].0 < w[0].0)
            .count();
        assert!(descents <= 1, "{starts:?}");
    }

    #[test]
    fn departure_flies_out_and_frees_the_slots() {
        let disc = Disc::WATCH_6PX;
        let mut f = CellField::new(disc, 64);
        f.advance(0, MotionPolicy::Full);
        f.arrive(digit(), 1, 0, Arrival::DEFAULT);
        f.arrive([(10, 40)], 2, 0, Arrival::DEFAULT);
        f.advance(3_000, MotionPolicy::Full);
        assert_eq!(f.depart(|c| c.group == 1), 40);
        assert!(f.has_group(2) && !f.has_group(1));
        f.advance(3_100, MotionPolicy::Full);
        assert!(f.is_active());
        let moved = f
            .cells()
            .iter()
            .filter(|c| c.is_leaving())
            .any(|c| f.position(c) != (30.0, 30.0));
        assert!(moved);
        f.advance(8_000, MotionPolicy::Full);
        assert_eq!(f.len(), 1);
        assert!(!f.is_active());
    }

    #[test]
    fn reduced_and_off_snap_and_never_animate() {
        for policy in [MotionPolicy::Reduced, MotionPolicy::Off] {
            let mut f = CellField::new(Disc::WATCH_6PX, 64);
            f.advance(0, policy);
            f.arrive(digit(), 1, 0, Arrival::DEFAULT);
            assert!(!f.is_active());
            for c in f.cells() {
                assert_eq!(f.position(c), c.target());
            }
            f.depart(|_| true);
            assert!(f.is_empty());
        }
        // Switching to Reduced mid-flight snaps what is in the air.
        let mut f = CellField::new(Disc::WATCH_6PX, 64);
        f.advance(0, MotionPolicy::Full);
        f.arrive(digit(), 1, 0, Arrival::DEFAULT);
        f.advance(50, MotionPolicy::Reduced);
        assert!(!f.is_active());
    }

    #[test]
    fn the_cap_is_never_exceeded_and_nothing_reallocates() {
        let mut f = CellField::new(Disc::WATCH_6PX, 16);
        let before = f.cells.capacity();
        f.advance(0, MotionPolicy::Full);
        assert_eq!(f.arrive(digit(), 1, 0, Arrival::DEFAULT), 16);
        assert_eq!(f.arrive(digit(), 1, 0, Arrival::DEFAULT), 0);
        for t in (0..2000).step_by(16) {
            f.advance(t, MotionPolicy::Full);
        }
        assert_eq!(f.len(), 16);
        assert_eq!(f.cells.capacity(), before);
    }

    #[test]
    fn the_clock_wrap_does_not_freeze_a_cascade() {
        let mut f = CellField::new(Disc::WATCH_6PX, 64);
        f.advance(i32::MAX - 100, MotionPolicy::Full);
        f.arrive(digit(), 1, 0, Arrival::DEFAULT);
        f.advance((i32::MAX - 100).wrapping_add(4000), MotionPolicy::Full);
        assert!(!f.is_active());
    }
}
