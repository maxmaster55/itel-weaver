//! The two user style choices every draw call reads: text size and colour
//! theme, packed into one `usize` (bits 0-3 size, bits 4-7 theme).
//!
//! This is the only mutable state in `wp-living`/`wp-shell`. The MOCOR
//! UserImg blob is demand-paged read-only memory (docs/history.md), so it may hold
//! no writable section at all. With the `ext-state` feature the value lives
//! in the host's state block instead: the host defines
//! `wp_text_size_slot`, returning a pointer to one `usize` inside that
//! block. The block is zeroed when it is allocated, so the default is 0
//! (Small text, Ember theme), exactly like the static. The simulator and
//! the RAM build keep the static (feature off).

#[cfg(not(feature = "ext-state"))]
use core::sync::atomic::{AtomicUsize, Ordering};

#[cfg(not(feature = "ext-state"))]
static SLOT: AtomicUsize = AtomicUsize::new(0);

#[cfg(feature = "ext-state")]
extern "C" {
    fn wp_text_size_slot() -> *mut usize;
}

fn get() -> usize {
    #[cfg(not(feature = "ext-state"))]
    let v = SLOT.load(Ordering::Relaxed);
    #[cfg(feature = "ext-state")]
    // SAFETY: the host returns a valid, aligned slot for the whole run;
    // only the P_APP thread draws, so there is no concurrent access.
    let v = unsafe { *wp_text_size_slot() };
    v
}

fn put(v: usize) {
    #[cfg(not(feature = "ext-state"))]
    SLOT.store(v, Ordering::Relaxed);
    #[cfg(feature = "ext-state")]
    // SAFETY: see `get`.
    unsafe {
        *wp_text_size_slot() = v
    };
}

/// Text size index (0..=2). Clamped: font tables are indexed with it, so a
/// bad slot can never index out of bounds.
pub fn size() -> usize {
    (get() & 0xF).min(2)
}

pub fn set_size(i: usize) {
    put(get() & !0xF | i.min(2));
}

/// Theme index (0..=2), see `palette::THEMES`.
pub fn theme() -> usize {
    (get() >> 4 & 0xF).min(2)
}

pub fn set_theme(i: usize) {
    put(get() & !0xF0 | i.min(2) << 4);
}
