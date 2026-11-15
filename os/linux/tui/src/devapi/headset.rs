//! The headset jack for apps (crate::headset): plugged, button, where the
//! sound goes. Needs the "audio" permission (no prompt). Read only: the
//! system moves the sound to the headset and back by itself.
//!
//! `dev_headset_i32(which)`:
//!   0 state: bit 0 plugged, bit 1 button down, bit 2 sound on the headset,
//!     bits 8.. button presses since boot (compare with the last value)
//!   1 plugged (0 / 1)
//!   2 button presses since boot
//!   3 sound on the headset (0 / 1)
//! NONE (-6) when the phone has no headset driver.

use super::{ERR, NONE};
use crate::wasm::HostState;
use wasmi::{Caller, Linker};

pub fn link(l: &mut Linker<HostState>) -> Result<(), String> {
    l.func_wrap("loom", "dev_headset_i32", |mut c: Caller<HostState>, which: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("audio") {
            return e;
        }
        if d.host {
            return NONE;
        }
        let s = crate::headset::state();
        if s < 0 {
            return NONE;
        }
        match which {
            0 => s,
            1 => s & 1,
            2 => s >> 8,
            3 => s >> 2 & 1,
            _ => ERR,
        }
    })
    .map_err(|e| format!("link dev_headset_i32: {e}"))?;
    Ok(())
}
