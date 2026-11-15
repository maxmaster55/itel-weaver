//! The headset jack (perm `audio`, no prompt). Read only: the phone moves
//! sound and the FM radio to the headset when it is plugged in and back to
//! the speaker when it is pulled out (and pauses music then). The FM radio
//! needs the headset: its cable is the antenna.
//!
//! ```ignore
//! let mut last = weaver_phone::headset::presses();
//! // every frame:
//! let n = weaver_phone::headset::presses();
//! if n > last { /* the headset button was pressed */ }
//! last = n;
//! ```

#[link(wasm_import_module = "loom")]
extern "C" {
    fn dev_headset_i32(which: i32) -> i32;
}

/// Raw state: bit 0 plugged, bit 1 button down, bit 2 sound on the
/// headset, bits 8.. button presses since boot. Negative: no headset driver
/// (-6) or no permission (-2).
pub fn state() -> i32 {
    unsafe { dev_headset_i32(0) }
}

/// A headset is plugged in.
pub fn plugged() -> bool {
    unsafe { dev_headset_i32(1) == 1 }
}

/// Button presses since the phone started (0 without a driver); compare
/// with the last value to see new presses.
pub fn presses() -> u32 {
    unsafe { dev_headset_i32(2).max(0) as u32 }
}

/// Sound and the radio go to the headset now.
pub fn on_headset() -> bool {
    unsafe { dev_headset_i32(3) == 1 }
}
