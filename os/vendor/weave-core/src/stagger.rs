//! Deterministic cascading stagger helpers for list rows, radial keyboard
//! keys, and carousel neighbor icons.

/// Deterministic stagger timing calculator.
///
/// Computes per-item start delays, local elapsed times, and normalized
/// progress values for cascading entrance or exit animations while capping
/// total stagger delay to `max_total_ms` so long lists never feel sluggish.
///
/// ```
/// use weave_core::Stagger;
///
/// let stagger = Stagger::new(25, 100);
/// assert_eq!(stagger.delay_ms(0, 10), 0);
/// assert!(stagger.delay_ms(9, 10) <= 100);
/// assert_eq!(stagger.progress(0, 10, 100, 200), 0.5);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stagger {
    /// Nominal delay step between consecutive items, in milliseconds.
    pub delay_step_ms: u32,
    /// Maximum total stagger delay across all items, in milliseconds.
    pub max_total_ms: u32,
}

impl Default for Stagger {
    fn default() -> Self {
        Self::new(20, 120)
    }
}

impl Stagger {
    /// Creates a stagger helper with `delay_step_ms` per item, capped at
    /// `max_total_ms`.
    pub const fn new(delay_step_ms: u32, max_total_ms: u32) -> Self {
        Self {
            delay_step_ms,
            max_total_ms,
        }
    }

    /// Computes the start delay (in milliseconds) for item `index` when no
    /// total item count is specified (clamped to `max_total_ms`).
    #[inline]
    pub const fn item_delay_ms(&self, index: usize) -> u32 {
        let raw = (index as u64).saturating_mul(self.delay_step_ms as u64);
        if raw > self.max_total_ms as u64 {
            self.max_total_ms
        } else {
            raw as u32
        }
    }

    /// Computes the start delay (in milliseconds) for item `index` out of
    /// `total_count` items.
    ///
    /// When `(total_count - 1) * delay_step_ms` exceeds `max_total_ms`, delays
    /// are proportionally compressed so the last item starts at `max_total_ms`
    /// and every item remains strictly ordered.
    #[inline]
    pub const fn delay_ms(&self, index: usize, total_count: usize) -> u32 {
        if index == 0 || total_count <= 1 {
            return 0;
        }
        let idx = if index >= total_count {
            total_count - 1
        } else {
            index
        };
        let last = (total_count - 1) as u64;
        let uncapped_total = last.saturating_mul(self.delay_step_ms as u64);
        if uncapped_total <= self.max_total_ms as u64 {
            (idx as u64 * self.delay_step_ms as u64) as u32
        } else {
            ((idx as u64 * self.max_total_ms as u64) / last) as u32
        }
    }

    /// Computes the local elapsed time (in milliseconds) for item `index`
    /// (without total-count compression) given global `elapsed_ms`.
    #[inline]
    pub const fn item_elapsed_ms(&self, index: usize, elapsed_ms: u32) -> u32 {
        elapsed_ms.saturating_sub(self.item_delay_ms(index))
    }

    /// Computes the local elapsed time (in milliseconds) for item `index` out
    /// of `total_count` given global `elapsed_ms`.
    #[inline]
    pub const fn local_elapsed_ms(&self, index: usize, total_count: usize, elapsed_ms: u32) -> u32 {
        elapsed_ms.saturating_sub(self.delay_ms(index, total_count))
    }

    /// Computes the local elapsed time in seconds for item `index` given
    /// global `elapsed_s`.
    #[inline]
    pub fn item_elapsed_s(&self, index: usize, elapsed_s: f32) -> f32 {
        if !elapsed_s.is_finite() || elapsed_s <= 0.0 {
            return 0.0;
        }
        let delay_s = self.item_delay_ms(index) as f32 / 1000.0;
        (elapsed_s - delay_s).max(0.0)
    }

    /// Computes normalized progress in `[0.0, 1.0]` for item `index` (without
    /// total-count compression) over `item_duration_ms`.
    #[inline]
    pub fn item_progress(&self, index: usize, elapsed_ms: u32, item_duration_ms: u32) -> f32 {
        if item_duration_ms == 0 {
            return 1.0;
        }
        let local = self.item_elapsed_ms(index, elapsed_ms);
        ((local as f32) / (item_duration_ms as f32)).clamp(0.0, 1.0)
    }

    /// Computes normalized progress in `[0.0, 1.0]` for item `index` out of
    /// `total_count` given global `elapsed_ms` and per-item `item_duration_ms`.
    #[inline]
    pub fn progress(
        &self,
        index: usize,
        total_count: usize,
        elapsed_ms: u32,
        item_duration_ms: u32,
    ) -> f32 {
        if item_duration_ms == 0 {
            return 1.0;
        }
        let local = self.local_elapsed_ms(index, total_count, elapsed_ms);
        ((local as f32) / (item_duration_ms as f32)).clamp(0.0, 1.0)
    }

    /// Computes normalized progress in `[0.0, 1.0]` using seconds.
    #[inline]
    pub fn progress_s(
        &self,
        index: usize,
        total_count: usize,
        elapsed_s: f32,
        item_duration_s: f32,
    ) -> f32 {
        if !item_duration_s.is_finite() || item_duration_s <= 0.0 {
            return 1.0;
        }
        if !elapsed_s.is_finite() || elapsed_s <= 0.0 {
            return 0.0;
        }
        let delay_s = self.delay_ms(index, total_count) as f32 / 1000.0;
        let local = (elapsed_s - delay_s).max(0.0);
        (local / item_duration_s).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stagger_computes_deterministic_delays_and_caps_at_max() {
        let s = Stagger::new(25, 100);
        // 4 items: 0, 25, 50, 75 (uncapped total = 75 <= 100)
        assert_eq!(s.delay_ms(0, 4), 0);
        assert_eq!(s.delay_ms(1, 4), 25);
        assert_eq!(s.delay_ms(2, 4), 50);
        assert_eq!(s.delay_ms(3, 4), 75);

        // 11 items: uncapped = 250 > 100 -> compressed proportionally into 0..=100
        assert_eq!(s.delay_ms(0, 11), 0);
        assert_eq!(s.delay_ms(5, 11), 50);
        assert_eq!(s.delay_ms(10, 11), 100);

        // Unbounded item_delay_ms clamps at max_total_ms
        assert_eq!(s.item_delay_ms(0), 0);
        assert_eq!(s.item_delay_ms(2), 50);
        assert_eq!(s.item_delay_ms(10), 100);
    }

    #[test]
    fn stagger_progress_cascades_smoothly() {
        let s = Stagger::new(30, 120);
        assert_eq!(s.progress(0, 5, 0, 200), 0.0);
        assert_eq!(s.progress(0, 5, 100, 200), 0.5);
        assert_eq!(s.progress(1, 5, 30, 200), 0.0);
        assert!((s.progress(1, 5, 130, 200) - 0.5).abs() < 1e-6);
        assert_eq!(s.progress(4, 5, 320, 200), 1.0);
    }
}

