//! A stream of samples for the sound thread (audio.rs `Player::stream`):
//! the source trait and the state shared with it. The decoders that make
//! one from a file (WAV, MP3) are pcmdec.rs, a card app's (`apps` feature).

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8};
use std::sync::Arc;

#[cfg(feature = "apps")]
pub use crate::pcmdec::*;

pub const OUT_RATE: u32 = 22_050;

/// A stream of 22050 Hz mono samples, played by the sound thread.
pub trait PcmSource: Send {
    /// Fill `out`; the count written, 0 at the end of the sound.
    fn read(&mut self, out: &mut [i16]) -> usize;
    /// Jump to `secs` from the start (false: this source cannot).
    fn seek(&mut self, _secs: u32) -> bool {
        false
    }
}

/// Shared between the screen and the sound thread.
pub struct StreamState {
    pub paused: AtomicBool,
    pub done: AtomicBool,
    pub stop: AtomicBool,
    /// output frames played (22050 per second of sound)
    pub frames: AtomicU64,
    /// 0..=8, 8 = full scale
    pub vol: AtomicU8,
    /// 0 = none, else seconds + 1 to jump to
    pub seek_to: AtomicU32,
}

impl StreamState {
    pub fn new() -> Arc<Self> {
        Arc::new(StreamState {
            paused: AtomicBool::new(false),
            done: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            frames: AtomicU64::new(0),
            vol: AtomicU8::new(6),
            seek_to: AtomicU32::new(0),
        })
    }
}

