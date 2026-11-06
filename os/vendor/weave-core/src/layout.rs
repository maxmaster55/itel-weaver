//! Smooth asymptotic rubber-band and shortest-arc angular interpolation
//! primitives for 480x480 circular watch layouts, radial keyboards, and
//! carousels.

use crate::math;

/// Default rubber-band resistance coefficient (`0.55`, matching classic touch
/// scroll physics).
pub const DEFAULT_RUBBER_BAND_RESISTANCE: f32 = 0.55;

/// Default rubber-band asymptotic dimension (in pixels) when none is supplied.
pub const DEFAULT_RUBBER_BAND_DIMENSION: f32 = 56.0;

/// Computes the smooth asymptotic rubber-band displacement for an overscroll
/// `offset` against a limiting `dimension` with `resistance` (`c > 0`):
///
/// ```text
/// f(x) = (d * |x| * c) / (d + c * |x|) * sign(x)
/// ```
///
/// * At `offset == 0.0`, the displacement is `0.0` with initial slope `c`.
/// * As `|offset| -> infinity`, the displacement smoothly approaches `+-dimension`
///   without ever hitting a hard linear discontinuity.
///
/// ```
/// use weave_core::rubber_band;
///
/// let displaced = rubber_band(50.0, 100.0, 0.55);
/// assert!(displaced > 0.0 && displaced < 100.0);
/// assert_eq!(rubber_band(-50.0, 100.0, 0.55), -displaced);
/// ```
#[inline]
pub fn rubber_band(offset: f32, dimension: f32, resistance: f32) -> f32 {
    if !offset.is_finite() || offset == 0.0 {
        return 0.0;
    }
    if !dimension.is_finite() || dimension <= 0.0 || !resistance.is_finite() || resistance <= 0.0 {
        return 0.0;
    }
    let d = dimension as f64;
    let c = resistance as f64;
    let x = math::abs(offset as f64);
    let sign = if offset < 0.0 { -1.0 } else { 1.0 };
    let banded = (d * x * c) / (d + c * x);
    (sign * banded) as f32
}

/// Clamps `val` to `[min, max]` inside the valid range and applies a smooth
/// asymptotic [`rubber_band`] curve with `DEFAULT_RUBBER_BAND_RESISTANCE`
/// (`0.55`) and asymptotic limit `dimension` when `val` exceeds `[min, max]`.
///
/// ```
/// use weave_core::rubber_band_clamp;
///
/// assert_eq!(rubber_band_clamp(50.0, 0.0, 100.0, 60.0), 50.0);
/// let over = rubber_band_clamp(140.0, 0.0, 100.0, 60.0);
/// assert!(over > 100.0 && over < 160.0);
/// ```
#[inline]
pub fn rubber_band_clamp(val: f32, min: f32, max: f32, dimension: f32) -> f32 {
    rubber_band_clamp_with_resistance(val, min, max, dimension, DEFAULT_RUBBER_BAND_RESISTANCE)
}

/// Like [`rubber_band_clamp`], with an explicit `resistance` coefficient.
#[inline]
pub fn rubber_band_clamp_with_resistance(
    val: f32,
    min: f32,
    max: f32,
    dimension: f32,
    resistance: f32,
) -> f32 {
    if !val.is_finite() {
        return min;
    }
    let (lo, hi) = if min <= max { (min, max) } else { (max, min) };
    if val < lo {
        lo + rubber_band(val - lo, dimension, resistance)
    } else if val > hi {
        hi + rubber_band(val - hi, dimension, resistance)
    } else {
        val
    }
}

/// Applies smooth overscroll resistance when `val` lies outside `[min, max]`.
///
/// Uses the asymptotic [`rubber_band`] hyperbola with `DEFAULT_RUBBER_BAND_DIMENSION`
/// and the given `resistance` coefficient so overscrolling at list or carousel
/// bounds feels natural and continuous.
#[inline]
pub fn overscroll(val: f32, min: f32, max: f32, resistance: f32) -> f32 {
    rubber_band_clamp_with_resistance(val, min, max, DEFAULT_RUBBER_BAND_DIMENSION, resistance)
}

/// Wraps an angle in degrees into `[0.0, 360.0)`.
#[inline]
pub fn wrap_angle_deg(deg: f32) -> f32 {
    if !deg.is_finite() {
        return 0.0;
    }
    math::rem_euclid(deg as f64, 360.0) as f32
}

/// Computes the signed shortest-arc delta in degrees (`(-180.0, 180.0]`) from
/// `from_deg` to `to_deg` (`f64` precision).
#[inline]
pub(crate) fn shortest_angle_delta_f64(from_deg: f64, to_deg: f64) -> f64 {
    if !from_deg.is_finite() || !to_deg.is_finite() {
        return 0.0;
    }
    let mut delta = math::rem_euclid(to_deg - from_deg + 180.0, 360.0) - 180.0;
    if delta == -180.0 && (to_deg - from_deg) > 0.0 {
        delta = 180.0;
    }
    delta
}

/// Computes the signed shortest-arc delta in degrees (`[-180.0, 180.0]`) from
/// `from_deg` to `to_deg`.
///
/// Crossing the `0° / 360°` seam always takes the short path (for example,
/// `shortest_angle_delta(350.0, 10.0) == 20.0` and
/// `shortest_angle_delta(10.0, 350.0) == -20.0`).
///
/// ```
/// use weave_core::shortest_angle_delta;
///
/// assert!((shortest_angle_delta(350.0, 10.0) - 20.0).abs() < 1e-5);
/// assert!((shortest_angle_delta(10.0, 350.0) - (-20.0)).abs() < 1e-5);
/// ```
#[inline]
pub fn shortest_angle_delta(from_deg: f32, to_deg: f32) -> f32 {
    shortest_angle_delta_f64(from_deg as f64, to_deg as f64) as f32
}

/// Linearly interpolates between angles `a` and `b` (in degrees) along the
/// shortest arc across the `0° / 360°` seam, returning an angle wrapped to
/// `[0.0, 360.0)`.
///
/// ```
/// use weave_core::lerp_angle_deg;
///
/// let mid = lerp_angle_deg(350.0, 10.0, 0.5);
/// assert!((mid - 0.0).abs() < 1e-4 || (mid - 360.0).abs() < 1e-4);
/// ```
#[inline]
pub fn lerp_angle_deg(a: f32, b: f32, t: f32) -> f32 {
    if !a.is_finite() || !b.is_finite() || !t.is_finite() {
        return 0.0;
    }
    let delta = shortest_angle_delta_f64(a as f64, b as f64);
    let raw = (a as f64) + delta * (t as f64);
    math::rem_euclid(raw, 360.0) as f32
}

/// Circular angle helper for 480x480 watch rings, radial keyboards, and arc
/// carousels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Angle(pub f32);

impl Angle {
    /// Creates an angle in degrees.
    #[inline]
    pub const fn from_deg(deg: f32) -> Self {
        Self(deg)
    }

    /// Returns the raw angle in degrees.
    #[inline]
    pub const fn degrees(self) -> f32 {
        self.0
    }

    /// Returns the angle wrapped into `[0.0, 360.0)`.
    #[inline]
    pub fn normalized(self) -> Self {
        Self(wrap_angle_deg(self.0))
    }

    /// Signed shortest-arc delta (in degrees) from `self` to `target`.
    #[inline]
    pub fn delta_to(self, target: Self) -> f32 {
        shortest_angle_delta(self.0, target.0)
    }

    /// Continuous target angle `self.0 + self.delta_to(target)` suitable for
    /// passing directly to [`Spring::set_target`](crate::Spring::set_target).
    #[inline]
    pub fn continuous_target(self, target: Self) -> f32 {
        self.0 + self.delta_to(target)
    }

    /// Interpolates along the shortest arc towards `target` at factor `t`,
    /// normalized into `[0.0, 360.0)`.
    #[inline]
    pub fn lerp(self, target: Self, t: f32) -> Self {
        Self(lerp_angle_deg(self.0, target.0, t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rubber_band_is_smooth_odd_and_asymptotic() {
        assert_eq!(rubber_band(0.0, 100.0, 0.55), 0.0);
        let pos = rubber_band(40.0, 100.0, 0.55);
        let neg = rubber_band(-40.0, 100.0, 0.55);
        assert!((pos + neg).abs() < 1e-6);
        assert!(pos > 0.0 && pos < 40.0);

        // Strictly increasing and bounded below `dimension`.
        let mut prev = 0.0;
        for step in 1..=200 {
            let x = step as f32 * 10.0;
            let y = rubber_band(x, 80.0, 0.55);
            assert!(y > prev, "{y} <= {prev} at {x}");
            assert!(y < 80.0, "{y} >= 80.0 at {x}");
            prev = y;
        }
    }

    #[test]
    fn rubber_band_clamp_and_overscroll_preserve_in_bounds_and_resist_out_of_bounds() {
        assert_eq!(rubber_band_clamp(50.0, 0.0, 100.0, 60.0), 50.0);
        let low = rubber_band_clamp(-30.0, 0.0, 100.0, 60.0);
        assert!(low < 0.0 && low > -30.0);
        let high = rubber_band_clamp(130.0, 0.0, 100.0, 60.0);
        assert!(high > 100.0 && high < 130.0);

        assert_eq!(overscroll(25.0, 0.0, 100.0, 0.55), 25.0);
        let over = overscroll(150.0, 0.0, 100.0, 0.55);
        assert!(over > 100.0 && over < 100.0 + DEFAULT_RUBBER_BAND_DIMENSION);
    }

    #[test]
    fn shortest_angle_delta_and_lerp_cross_zero_seam_cleanly() {
        assert!((shortest_angle_delta(350.0, 10.0) - 20.0).abs() < 1e-5);
        assert!((shortest_angle_delta(10.0, 350.0) - (-20.0)).abs() < 1e-5);
        assert!((shortest_angle_delta(0.0, 180.0) - 180.0).abs() < 1e-5);
        assert!((shortest_angle_delta(90.0, 90.0)).abs() < 1e-5);

        let q1 = lerp_angle_deg(350.0, 10.0, 0.25);
        assert!((q1 - 355.0).abs() < 1e-4);
        let q3 = lerp_angle_deg(350.0, 10.0, 0.75);
        assert!((q3 - 5.0).abs() < 1e-4);

        let rev = lerp_angle_deg(10.0, 350.0, 0.75);
        assert!((rev - 355.0).abs() < 1e-4);

        let a = Angle::from_deg(355.0);
        let b = Angle::from_deg(15.0);
        assert!((a.delta_to(b) - 20.0).abs() < 1e-5);
        assert!((a.continuous_target(b) - 375.0).abs() < 1e-5);
        assert!((a.lerp(b, 0.5).degrees() - 5.0).abs() < 1e-4);
    }
}

