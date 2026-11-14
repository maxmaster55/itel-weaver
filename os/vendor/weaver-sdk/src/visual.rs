//! System motion preference, refreshed by the app ABI at each frame.
//! Decorative art can freeze its clock without freezing real app timers.
static mut MODE: i32 = 0;
static mut NEEDS_FRAME: bool = false;

pub fn refresh() {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        #[link(wasm_import_module = "loom")]
        extern "C" {
            fn screen_motion_policy() -> i32;
        }
        MODE = screen_motion_policy();
        NEEDS_FRAME = false;
    }
}

/// 0 full, 1 reduced, 2 off. The host also accounts for power and AOD.
pub fn mode() -> i32 {
    unsafe { MODE }
}

/// A visual-only clock: Reduced/Off freeze breathing, shimmer and blinking.
/// Always retain the real host timestamp for deadlines and elapsed time.
pub fn time(t_ms: i32) -> i32 {
    if mode() == 0 {
        t_ms
    } else {
        0
    }
}

/// Called by motion components while any track is active in this frame.
pub fn request_frame() {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        NEEDS_FRAME = true;
    }
}

pub fn needs_frame() -> bool {
    unsafe { NEEDS_FRAME }
}
