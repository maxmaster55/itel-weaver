//! Guest SDK for Loom apps.
//!
//! An app is a wasm32 module. It draws by calling host functions and
//! never touches the framebuffer, the filesystem or a syscall directly
//! — the import list *is* the capability list, and the host refuses to
//! link an import the manifest did not declare. That makes the
//! capability boundary structural rather than advisory: an undeclared
//! capability is a link error at load time, not a check you can forget.
//!
//! ```ignore
//! loom_app_sdk::app! {
//!     manifest: r#"{"id":"hello","name":"Hello","short":"HELLO",
//!                   "group":"tools","capabilities":["screen"]}"#,
//!     render: |t| {
//!         let mut c = Column::new();
//!         c.title("Hello");
//!         c.text("drawn from wasm", ink::MID);
//!     },
//!     on_key: |k| { let _ = k; false },
//! }
//! ```

#![no_std]

pub const W: i32 = 40;
pub const H: i32 = 26;
pub const CONTENT_TOP: i32 = 1;
pub const CONTENT_BOTTOM: i32 = 24;

/// Ink channels. One hue; hierarchy is brightness. `COLD` is reserved
/// for data that came from off-device, `ALERT` for anything destructive
/// or billable. The host renders nothing differently if you abuse them,
/// but review will reject it.
///
/// Channels 9 upwards provide the structural roles in the authoritative
/// design system (`docs/design/better_design/Loom-OS-UI-System-v1.0/Loom-OS-UI-System-v1.0/docs/03-foundations-and-tokens.md`):
/// card fills, focus boundaries, and accents alongside text brightness.
pub mod ink {
    pub const INK: i32 = 0;
    pub const MID: i32 = 1;
    pub const DIM: i32 = 2;
    pub const GHOST: i32 = 3;
    pub const COLD: i32 = 4;
    pub const ALERT: i32 = 5;
    pub const OK: i32 = 6;
    pub const INV: i32 = 7;
    pub const INV_ALERT: i32 = 8;
    /// Card fill.
    pub const SURFACE: i32 = 9;
    /// Selected tile or raised panel.
    pub const RAISED: i32 = 10;
    /// Pressed or high-priority boundary.
    pub const STROKE_STRONG: i32 = 11;
    /// Brand signature, notices, interactive accent.
    pub const PINK: i32 = 12;
    /// System relation or alternate energy.
    pub const PURPLE: i32 = 13;
    /// Non-critical warning, in-progress operation.
    pub const AMBER: i32 = 14;
    /// The canvas itself, for a cell that must read as background.
    pub const CANVAS: i32 = 15;
}

/// Keys, matching the physical keypad. There is nothing else.
pub mod key {
    pub const UP: i32 = 1;
    pub const DOWN: i32 = 2;
    pub const LEFT: i32 = 3;
    pub const RIGHT: i32 = 4;
    pub const OK: i32 = 5;
    pub const BACK: i32 = 6;
    pub const CALL: i32 = 7;
    pub const SOFT_L: i32 = 8;
    pub const SOFT_R: i32 = 9;
    pub const STAR: i32 = 10;
    pub const HASH: i32 = 11;
    pub const HOME: i32 = 12;
    /// Digits arrive as 16 + n, so `DIGIT + 7` is the 7 key.
    pub const DIGIT: i32 = 16;

    // Advanced hardware button actions & smart gestures (codes >= 26)
    pub const DOUBLE_HOME: i32 = 26;
    pub const HOLD_HOME: i32 = 27;
    pub const DOUBLE_BACK: i32 = 28;
    pub const HOLD_BACK: i32 = 29;
    pub const PALM_COVER: i32 = 30;
    pub const WRIST_RAISE: i32 = 31;
    pub const TWO_FINGER_TAP: i32 = 32;
    pub const TWO_FINGER_SWIPE: i32 = 33;
    pub const POWER_MENU: i32 = 34;
}

/// Service selectors for `svc_i32` / `svc_str`.
pub mod svc {
    pub const BATTERY_PCT: i32 = 1;
    pub const BATTERY_DRAIN_MA: i32 = 2;
    pub const SIGNAL_PCT: i32 = 3;
    pub const USB_COUNT: i32 = 4;
    pub const HID_COUNT: i32 = 5;
    pub const UPTIME_S: i32 = 6;
    /// Device facts for the watch face.
    pub const NODE_COUNT: i32 = 7;
    pub const NODE_UP: i32 = 8;
    pub const CONFIRM_COUNT: i32 = 9;
    pub const DROP_COUNT: i32 = 10;
    pub const RAM_TOTAL_MB: i32 = 11;
    pub const RAM_USED_MB: i32 = 12;
    pub const SWAP_TOTAL_MB: i32 = 13;
    pub const SWAP_USED_MB: i32 = 14;
    pub const WATCHDOG_ACTIVE: i32 = 15;
    pub const WIFI_SIGNAL: i32 = 16;
    pub const BT_ACTIVE: i32 = 17;
    pub const VOICE_STATE: i32 = 18;
    pub const GESTURE_LAST: i32 = 19;
    pub const WRIST_STATE: i32 = 20;
    pub const COVER_STATE: i32 = 21;
    pub const POWER_SAVE: i32 = 22;
    pub const RESTING_MODE: i32 = 23;
    pub const AMBIENT_MODE: i32 = 24;
    pub const CPU_FREQ_MHZ: i32 = 25;
    pub const IS_CHARGING: i32 = 26;
    pub const SKIN_MODE: i32 = 27;

    pub const OPERATOR: i32 = 1;
    pub const MODEM_STATE: i32 = 2;
    pub const USB_ROLE: i32 = 3;
    pub const KERNEL: i32 = 4;
    pub const WIFI_SSID: i32 = 5;
    pub const WIFI_IP: i32 = 6;
    pub const WATCHDOG_STATUS: i32 = 7;
    pub const VOICE_TEXT: i32 = 8;
    pub const GESTURE_NAME: i32 = 9;
    pub const POWER_GOVERNOR: i32 = 10;
    pub const BATTERY_STATUS: i32 = 11;
    pub const CONFIRMATION_DESC: i32 = 12;
    pub const USB_NAME_0: i32 = 16; // + index
}

// ---- host imports ---------------------------------------------------
// Every one of these is gated. `screen` grants the draw calls; the rest
// map onto named capabilities in the manifest.
#[link(wasm_import_module = "loom")]
extern "C" {
    fn put(x: i32, y: i32, ch: i32, ink: i32);
    fn text(x: i32, y: i32, ptr: *const u8, len: i32, ink: i32);
    fn bar(x: i32, y: i32, w: i32, permille: i32, ink: i32);
    fn softkeys(lp: *const u8, ll: i32, cp: *const u8, cl: i32, rp: *const u8, rl: i32);
    fn log(ptr: *const u8, len: i32);
    fn svc_i32(which: i32) -> i32;
    fn svc_str(which: i32, out: *mut u8, cap: i32) -> i32;

    // The pixel canvas. See `crate::px` in the SDK; these are the raw ABI
    // names and are granted by the `screen.px` capability.
    fn px_rect(x: i32, y: i32, w: i32, h: i32, ink: i32);
    fn px_frame(x: i32, y: i32, w: i32, h: i32, t: i32, ink: i32);
    fn px_chamfer(x: i32, y: i32, w: i32, h: i32, cut: i32, ink: i32);
    fn px_chamfer_frame(x: i32, y: i32, w: i32, h: i32, cut: i32, t: i32, ink: i32);
    fn px_line(x0: i32, y0: i32, x1: i32, y1: i32, ink: i32);
    fn px_circle(cx: i32, cy: i32, r: i32, ink: i32);
    fn px_ring(cx: i32, cy: i32, r: i32, ink: i32);
    fn px_text(x: i32, y: i32, ptr: *const u8, len: i32, size: i32, ink: i32);
    fn px_text_w(ptr: *const u8, len: i32, size: i32) -> i32;
    fn px_text_h(size: i32) -> i32;
    fn px_clear(ink: i32);
    fn px_component_begin(id_low: i32, id_high: i32, x: i32, y: i32, w: i32, h: i32);
    fn px_component_end();
}

// ---- safe wrappers --------------------------------------------------

pub fn draw_char(x: i32, y: i32, ch: char, i: i32) {
    unsafe { put(x, y, ch as i32, i) }
}

pub fn draw_text(x: i32, y: i32, s: &str, i: i32) {
    unsafe { text(x, y, s.as_ptr(), s.len() as i32, i) }
}

pub fn draw_bar(x: i32, y: i32, w: i32, frac: f32, i: i32) {
    let p = (frac.clamp(0.0, 1.0) * 1000.0) as i32;
    unsafe { bar(x, y, w, p, i) }
}

/// The pixel canvas: the layer a real 480px interface is drawn on.
///
/// The cell grid above is a 40x26 console where a border is a whole
/// 12x24 glyph and 13px type cannot exist. The Loom Pixel design is a
/// 480px interface -- 1px rules, 49px rows, an 83px clock -- so a surface
/// that wants it draws here, in panel pixels, with real antialiased type.
///
/// Coordinates are pixels, `(0, 0)` is the top-left of the panel, and
/// everything is clipped to the physical disc by the host, so a guest can
/// draw a full-width rule without knowing the bezel's curve.
pub mod px {
    /// The panel, in pixels.
    pub const W: i32 = 480;
    pub const H: i32 = 480;

    // Guest rendering is single-threaded. Translate at the SDK boundary so
    // Weave page transitions share the same primitives and host disc mask.
    static mut OFFSET_X: i32 = 0;
    pub fn set_offset_x(x: i32) {
        unsafe {
            OFFSET_X = x;
        }
    }
    fn offset_x() -> i32 {
        unsafe { OFFSET_X }
    }

    /// Scope native drawing under a stable identity. Weaver owns its construction
    /// and layout retargeting; input remains immediately available to the app.
    /// Prefer a persistent application ID for repeated or moving components.
    pub fn begin_component(id: u64, x: i32, y: i32, w: i32, h: i32) {
        unsafe { super::px_component_begin(id as i32, (id >> 32) as i32, x + offset_x(), y, w, h) }
    }

    pub fn end_component() {
        unsafe { super::px_component_end() }
    }

    /// Balanced drawing scope, including early returns. Scopes may be nested.
    pub struct ComponentScope;
    impl Drop for ComponentScope {
        fn drop(&mut self) {
            end_component();
        }
    }
    pub fn component(id: u64, x: i32, y: i32, w: i32, h: i32) -> ComponentScope {
        begin_component(id, x, y, w, h);
        ComponentScope
    }

    // The type sizes the daemon bakes. They are a small ladder on purpose:
    // a watch interface needs a label, a body, a row and a hero, not a
    // point-size continuum.
    pub const T_11: i32 = 0;
    pub const T_13: i32 = 1;
    pub const T_15: i32 = 2;
    pub const T_17: i32 = 3;
    pub const T_23: i32 = 4;
    /// Enlarged pixel clock: 102px, from a 34px master at integer 3x.
    pub const T_CLOCK: i32 = 5;

    pub fn rect(x: i32, y: i32, w: i32, h: i32, ink: i32) {
        unsafe { super::px_rect(x + offset_x(), y, w, h, ink) }
    }

    /// A hollow rectangle with a `t` pixel border, drawn inside the box.
    pub fn frame(x: i32, y: i32, w: i32, h: i32, t: i32, ink: i32) {
        unsafe { super::px_frame(x + offset_x(), y, w, h, t, ink) }
    }

    /// A filled rectangle with `cut` pixels taken off every corner at 45
    /// degrees: the design's chamfer, which reads as pixels without
    /// looking like a rounded web card.
    pub fn chamfer(x: i32, y: i32, w: i32, h: i32, cut: i32, ink: i32) {
        unsafe { super::px_chamfer(x + offset_x(), y, w, h, cut, ink) }
    }

    pub fn chamfer_frame(x: i32, y: i32, w: i32, h: i32, cut: i32, t: i32, ink: i32) {
        unsafe { super::px_chamfer_frame(x + offset_x(), y, w, h, cut, t, ink) }
    }

    pub fn line(x0: i32, y0: i32, x1: i32, y1: i32, ink: i32) {
        unsafe { super::px_line(x0 + offset_x(), y0, x1 + offset_x(), y1, ink) }
    }

    pub fn circle(cx: i32, cy: i32, r: i32, ink: i32) {
        unsafe { super::px_circle(cx + offset_x(), cy, r, ink) }
    }

    pub fn ring(cx: i32, cy: i32, r: i32, ink: i32) {
        unsafe { super::px_ring(cx + offset_x(), cy, r, ink) }
    }

    /// Draw `text` with its cell box at `x, y`.
    pub fn text(x: i32, y: i32, text: &str, size: i32, ink: i32) {
        unsafe {
            super::px_text(
                x + offset_x(),
                y,
                text.as_ptr(),
                text.len() as i32,
                size,
                ink,
            )
        }
    }

    /// How wide `text` will be at `size`, so a caller can centre it.
    pub fn text_width(text: &str, size: i32) -> i32 {
        unsafe { super::px_text_w(text.as_ptr(), text.len() as i32, size) }
    }

    /// The cell height of `size`; the the baseline sits `ascent` below it.
    pub fn text_height(size: i32) -> i32 {
        unsafe { super::px_text_h(size) }
    }

    /// Centre `text` on `cx`.
    pub fn text_centred(cx: i32, y: i32, s: &str, size: i32, ink: i32) {
        text(cx - text_width(s, size) / 2, y, s, size, ink);
    }

    /// Right-align `text` so it ends at `right`.
    pub fn text_right(right: i32, y: i32, s: &str, size: i32, ink: i32) {
        text(right - text_width(s, size), y, s, size, ink);
    }

    /// Fill the panel with one ink; a pixel app starts its frame here.
    pub fn clear(ink: i32) {
        unsafe { super::px_clear(ink) }
    }
}

pub fn set_softkeys(l: &str, c: &str, r: &str) {
    unsafe {
        softkeys(
            l.as_ptr(),
            l.len() as i32,
            c.as_ptr(),
            c.len() as i32,
            r.as_ptr(),
            r.len() as i32,
        )
    }
}

pub fn host_log(s: &str) {
    unsafe { log(s.as_ptr(), s.len() as i32) }
}

pub fn service_i32(which: i32) -> i32 {
    unsafe { svc_i32(which) }
}

/// Reads a string service into a caller-owned buffer. An empty result
/// means the host does not have that reading -- it never substitutes a
/// plausible-looking fake, so "" and "0%" are distinguishable.
///
/// No allocator: guests are `no_std` and a module stays a few KB.
pub fn service_str(which: i32, buf: &mut [u8]) -> &str {
    let n = unsafe { svc_str(which, buf.as_mut_ptr(), buf.len() as i32) };
    if n <= 0 {
        return "";
    }
    crate::host_str(buf, n)
}

/// A fixed-size `core::fmt::Write` sink, so guests can use `write!`
/// without an allocator.
///
/// ```ignore
/// let mut b = Buf::<32>::new();
/// let _ = write!(b, "{} mA", drain);
/// c.kv("drain", b.as_str(), ink::DIM);
/// ```
pub struct Buf<const N: usize> {
    bytes: [u8; N],
    len: usize,
}

impl<const N: usize> Default for Buf<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> Buf<N> {
    pub fn new() -> Self {
        Buf {
            bytes: [0; N],
            len: 0,
        }
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }

    pub fn clear(&mut self) {
        self.len = 0;
    }
}

impl<const N: usize> core::fmt::Write for Buf<N> {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        // Copy whole characters only: a multi-byte character cut at the
        // end would make `as_str` reject the entire buffer and render "".
        for ch in s.chars() {
            let w = ch.len_utf8();
            if self.len + w > N {
                return Err(core::fmt::Error); // truncation is a bug, not a shrug
            }
            ch.encode_utf8(&mut self.bytes[self.len..self.len + w]);
            self.len += w;
        }
        Ok(())
    }
}

// ---- Column: the same layout cursor as the Python reference ---------

/// Sequential layout cursor over rows 1..24. Each call draws at the
/// current row and advances, so inserting a row never means renumbering
/// the ones below it.
pub struct Column {
    pub x: i32,
    pub y: i32,
    pub width: i32,
}

impl Default for Column {
    fn default() -> Self {
        Self::new()
    }
}

impl Column {
    pub fn new() -> Self {
        Column {
            x: 1,
            y: 4,
            width: W - 2,
        }
    }

    pub fn remaining(&self) -> i32 {
        (21 - self.y + 1).max(0)
    }

    fn room(&self, n: i32) -> bool {
        self.y + n - 1 <= 21
    }

    /// Safe horizontal chord `(x_min, width)` for row `y` on the 40x20
    /// circular smartwatch viewport (centered at rows 3..23 of the 40x26 grid).
    pub fn row_bounds(y: i32) -> (i32, i32) {
        let r = crate::round::Round::new(W, 20);
        let ry = (y - 3).clamp(0, 19);
        if let Some((lo, hi)) = r.row_span(ry) {
            let x0 = (lo + 1).min(hi);
            let x1 = (hi - 1).max(x0);
            (x0, (x1 - x0 + 1).max(1))
        } else {
            (14, 12)
        }
    }

    fn clip_str(s: &str, max_chars: usize) -> &str {
        if s.len() <= max_chars {
            return s;
        }
        let mut end = 0;
        for (count, (idx, ch)) in s.char_indices().enumerate() {
            if count >= max_chars {
                break;
            }
            end = idx + ch.len_utf8();
        }
        &s[..end]
    }

    pub fn gap(&mut self, n: i32) -> &mut Self {
        self.y += n;
        self
    }

    pub fn title(&mut self, t: &str) -> &mut Self {
        if !self.room(2) {
            return self;
        }
        let (x0, w) = Self::row_bounds(self.y);
        let clipped = Self::clip_str(t, w as usize);
        let tx = x0 + ((w - clipped.chars().count() as i32) / 2).max(0);
        draw_text(tx, self.y, clipped, ink::MID);
        self.y += 1;
        self.rule_at(self.y);
        self.y += 1;
        self
    }

    pub fn section(&mut self, t: &str) -> &mut Self {
        if !self.room(1) {
            return self;
        }
        let (x0, w) = Self::row_bounds(self.y);
        draw_text(x0, self.y, Self::clip_str(t, w as usize), ink::MID);
        self.y += 1;
        self
    }

    pub fn text(&mut self, t: &str, i: i32) -> &mut Self {
        if !self.room(1) {
            return self;
        }
        let (x0, w) = Self::row_bounds(self.y);
        draw_text(x0, self.y, Self::clip_str(t, w as usize), i);
        self.y += 1;
        self
    }

    pub fn kv(&mut self, k: &str, v: &str, i: i32) -> &mut Self {
        if !self.room(1) {
            return self;
        }
        let (x0, w) = Self::row_bounds(self.y);
        let k_clip = Self::clip_str(k, 10.min(w.max(0) as usize));
        draw_text(x0, self.y, k_clip, ink::DIM);
        if w > 11 {
            let v_clip = Self::clip_str(v, (w - 11) as usize);
            draw_text(x0 + 11, self.y, v_clip, i);
        }
        self.y += 1;
        self
    }

    pub fn gauge(&mut self, label: &str, frac: f32, i: i32) -> &mut Self {
        if !self.room(1) {
            return self;
        }
        let (x0, w) = Self::row_bounds(self.y);
        draw_text(
            x0,
            self.y,
            Self::clip_str(label, 8.min(w.max(0) as usize)),
            ink::DIM,
        );
        if w > 9 {
            draw_bar(x0 + 9, self.y, w - 9, frac, i);
        }
        self.y += 1;
        self
    }

    pub fn rule(&mut self) -> &mut Self {
        if !self.room(1) {
            return self;
        }
        self.rule_at(self.y);
        self.y += 1;
        self
    }

    fn rule_at(&self, y: i32) {
        let (x0, w) = Self::row_bounds(y);
        for i in 0..w {
            draw_char(x0 + i, y, '─', ink::GHOST);
        }
    }
}

/// Declares the exported ABI the host expects. One per app.
#[macro_export]
macro_rules! app {
    // With an init hook: run once after the module is instantiated and
    // before the first frame. Anything that must happen exactly once
    // belongs here -- doing it lazily in `render` means the first
    // keypress arrives before it has happened.
    (manifest: $man:expr, init: $init:expr, render: $render:expr,
     on_key: $onkey:expr $(,)?) => {
        #[no_mangle]
        pub extern "C" fn loom_init() {
            let f: fn() = $init;
            f();
        }
        $crate::app!(manifest: $man, render: $render, on_key: $onkey);
    };
    (manifest: $man:expr, render: $render:expr, on_key: $onkey:expr $(,)?) => {
        #[no_mangle]
        pub extern "C" fn loom_manifest_ptr() -> i32 {
            $man.as_ptr() as i32
        }
        #[no_mangle]
        pub extern "C" fn loom_manifest_len() -> i32 {
            $man.len() as i32
        }
        #[no_mangle]
        pub extern "C" fn loom_render(t_ms: i32) {
            $crate::visual::refresh();
            let f: fn(i32) = $render;
            f(t_ms);
        }
        #[no_mangle]
        pub extern "C" fn loom_motion_active() -> i32 {
            i32::from($crate::visual::needs_frame())
        }
        #[no_mangle]
        pub extern "C" fn loom_on_key(k: i32) -> i32 {
            let f: fn(i32) -> bool = $onkey;
            if f(k) { 1 } else { 0 }
        }
        #[cfg(target_arch = "wasm32")]
        #[panic_handler]
        fn panic(info: &core::panic::PanicInfo) -> ! {
            // A panicking guest traps. The host catches the trap, shows
            // it, and keeps running -- which is the entire reason apps
            // are wasm and not dlopened native code.
            let _ = info;
            core::arch::wasm32::unreachable()
        }
    };
}

// ======================================================================
// System APIs
//
// Everything below is work the daemon does. An app describes what it
// wants and reads back state; it never opens a device, holds a decoder,
// manages persistence, or has to stay resident for its effects to
// continue. Posting a notification or starting playback outlives the
// app being swapped out — which is what makes hot-reloading an app
// during normal use safe.
// ======================================================================

#[link(wasm_import_module = "loom")]
extern "C" {
    fn notify_post(tp: *const u8, tl: i32, bp: *const u8, bl: i32, urg: i32) -> i32;
    fn notify_cancel(id: i32) -> i32;
    fn notify_i32(which: i32) -> i32;
    fn notify_item_i32(index: i32, which: i32) -> i32;
    fn notify_action(index: i32, action: i32) -> i32;
    fn notify_str(index: i32, field: i32, out: *mut u8, cap: i32) -> i32;

    fn audio_enqueue(ptr: *const u8, len: i32) -> i32;
    fn audio_cmd(cmd: i32, arg: i32) -> i32;
    fn audio_i32(which: i32) -> i32;
    fn audio_str(which: i32, out: *mut u8, cap: i32) -> i32;
    // The bundled test-sound library. The daemon owns the files and
    // the catalogue; a guest only asks what is there.
    fn audio_asset_i32(index: i32, field: i32) -> i32;
    fn audio_asset_str(index: i32, out: i32, cap: i32) -> i32;
    fn audio_test_asset(index: i32) -> i32;
    fn audio_test_i32() -> i32;
    fn audio_test_str(out: *mut u8, cap: i32) -> i32;
}

pub mod icons;
/// Notifications. Needs `notify.post` to send, `notify.read` to list.
pub mod ui;

pub mod notify {
    pub const LOW: i32 = 0;
    pub const NORMAL: i32 = 1;
    /// Reserved for destructive or billable outcomes, as everywhere else.
    pub const ALERT: i32 = 2;

    const F_TITLE: i32 = 1;
    const F_BODY: i32 = 2;
    const F_APP: i32 = 3;
    const F_DETAIL: i32 = 4;

    /// Returns the notification id. It survives this app being
    /// unloaded, so keep the id if you intend to cancel it.
    pub fn post(title: &str, body: &str, urgency: i32) -> i32 {
        unsafe {
            super::notify_post(
                title.as_ptr(),
                title.len() as i32,
                body.as_ptr(),
                body.len() as i32,
                urgency,
            )
        }
    }

    /// Only works on notifications this app posted.
    pub fn cancel(id: i32) -> bool {
        unsafe { super::notify_cancel(id) == 1 }
    }

    pub fn count() -> i32 {
        unsafe { super::notify_i32(1) }
    }

    pub fn unread() -> i32 {
        unsafe { super::notify_i32(2) }
    }

    pub fn has_alert() -> bool {
        unsafe { super::notify_i32(3) == 1 }
    }

    /// Stable id of the notification at `index` (newest first), or -1.
    pub fn id(index: i32) -> i32 {
        unsafe { super::notify_item_i32(index, 1) }
    }

    /// Byte length of the long detail text (0 for an ordinary notice).
    pub fn detail_len(index: i32) -> i32 {
        unsafe { super::notify_item_i32(index, 4) }
    }

    /// Bumped by the daemon each time the detail text is rewritten.
    pub fn detail_rev(index: i32) -> i32 {
        unsafe { super::notify_item_i32(index, 5) }
    }

    /// The full text for a detail view: the long detail when the daemon
    /// attached one, else the short body. Truncated to `buf` at a character
    /// boundary.
    pub fn detail(index: i32, buf: &mut [u8]) -> &str {
        read(index, F_DETAIL, buf)
    }

    pub fn is_unread(index: i32) -> bool {
        unsafe { super::notify_item_i32(index, 2) == 1 }
    }

    pub fn mark_read(index: i32) -> bool {
        unsafe { super::notify_action(index, 1) == 1 }
    }

    pub fn dismiss(index: i32) -> bool {
        unsafe { super::notify_action(index, 2) == 1 }
    }

    /// Newest first. Empty means there is no notification at that index.
    pub fn title(index: i32, buf: &mut [u8]) -> &str {
        read(index, F_TITLE, buf)
    }

    pub fn body(index: i32, buf: &mut [u8]) -> &str {
        read(index, F_BODY, buf)
    }

    pub fn source(index: i32, buf: &mut [u8]) -> &str {
        read(index, F_APP, buf)
    }

    fn read(index: i32, field: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::notify_str(index, field, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }
}

/// Audio playback. Needs `audio.play` to control, `audio.read` to observe.
///
/// The queue and the transport belong to the daemon. Enqueue, press
/// play, and the music keeps going when your app is swapped out.
///
/// The daemon also owns the bundled test-sound library: `asset_count`,
/// `asset_path` and `asset_duration_s` describe it, and a guest never
/// has to know where the files live. `enqueue` is idempotent -- the same
/// path is never queued twice -- so opening an app again cannot append
/// duplicates to the queue, and the queue stays stable across app swaps.
pub mod audio {
    pub const TEST_IDLE: i32 = 0;
    pub const TEST_RUNNING: i32 = 1;
    pub const TEST_COMPLETED: i32 = 2;
    pub const TEST_FAILED: i32 = 3;

    pub fn enqueue(path: &str) -> i32 {
        unsafe { super::audio_enqueue(path.as_ptr(), path.len() as i32) }
    }

    pub fn play() -> bool {
        cmd(1, 0) >= 0
    }
    pub fn pause() -> bool {
        cmd(2, 0) >= 0
    }
    pub fn toggle() -> bool {
        cmd(3, 0) >= 0
    }
    pub fn next() -> i32 {
        cmd(4, 0)
    }
    pub fn prev() -> i32 {
        cmd(5, 0)
    }
    /// Seek to an absolute position. The current backends cannot seek,
    /// so the host refuses the command and records the refusal. A UI
    /// must not offer a seek it cannot honour.
    pub fn seek(secs: i32) -> i32 {
        cmd(6, secs)
    }
    pub fn stop() -> bool {
        cmd(7, 0) >= 0
    }
    pub fn set_volume(pct: i32) -> i32 {
        cmd(8, pct)
    }
    pub fn clear() -> bool {
        cmd(9, 0) >= 0
    }

    fn cmd(c: i32, arg: i32) -> i32 {
        unsafe { super::audio_cmd(c, arg) }
    }

    pub fn playing() -> bool {
        unsafe { super::audio_i32(1) == 1 }
    }
    pub fn position_s() -> i32 {
        unsafe { super::audio_i32(2) }
    }
    /// `-1` when the duration is not known. It usually is not, until
    /// there is a tag reader.
    pub fn duration_s() -> i32 {
        unsafe { super::audio_i32(3) }
    }
    pub fn index() -> i32 {
        unsafe { super::audio_i32(4) }
    }
    pub fn queue_len() -> i32 {
        unsafe { super::audio_i32(5) }
    }
    pub fn volume() -> i32 {
        unsafe { super::audio_i32(6) }
    }
    /// Whether the sink can report spectrum levels. It cannot yet, so
    /// draw the position bar and omit the meter -- a VU animated from a
    /// timer would be a lie about the audio.
    pub fn has_levels() -> bool {
        unsafe { super::audio_i32(7) == 1 }
    }

    /// Whether the backend can really seek. Until it can, seeking stays
    /// hidden instead of moving a number in the UI.
    pub fn can_seek() -> bool {
        unsafe { super::audio_i32(8) == 1 }
    }
    /// Whether the last volume change actually reached the output. A
    /// sink that cannot attenuate says so instead of pretending.
    pub fn gain_applied() -> bool {
        unsafe { super::audio_i32(9) == 1 }
    }
    /// Number of assets in the daemon's bundled test-sound library.
    pub fn asset_count() -> i32 {
        unsafe { super::audio_i32(10) }
    }
    /// Empty unless the daemon could not prepare the test-sound library.
    pub fn library_error(buf: &mut [u8]) -> &str {
        read(6, buf)
    }
    /// Sandbox-relative path of catalogue asset `i` ("" when out of range).
    pub fn asset_path(i: i32, buf: &mut [u8]) -> &str {
        read_asset(i, buf)
    }
    /// Duration of catalogue asset `i` in seconds (-1 when unknown).
    pub fn asset_duration_s(i: i32) -> i32 {
        unsafe { super::audio_asset_i32(i, 0) }
    }

    /// Start a bundled sound test on an independent sink. Returns true when
    /// the backend accepted the request; poll `test_status` for completion.
    /// Completion means the backend exited successfully, not that a human
    /// heard the sound. Refuses while ordinary playback owns the output.
    pub fn test_asset(i: i32) -> bool {
        unsafe { super::audio_test_asset(i) >= 0 }
    }

    /// State of the independent sound test (`TEST_IDLE`, `TEST_RUNNING`,
    /// `TEST_COMPLETED`, or `TEST_FAILED`).
    pub fn test_status() -> i32 {
        unsafe { super::audio_test_i32() }
    }

    /// Last sound-test request or backend error, if any.
    pub fn test_error(buf: &mut [u8]) -> &str {
        let n = unsafe { super::audio_test_str(buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }

    pub fn title(buf: &mut [u8]) -> &str {
        read(1, buf)
    }
    pub fn artist(buf: &mut [u8]) -> &str {
        read(2, buf)
    }
    pub fn path(buf: &mut [u8]) -> &str {
        read(3, buf)
    }
    pub fn sink(buf: &mut [u8]) -> &str {
        read(4, buf)
    }
    /// Empty unless the last transport command failed.
    pub fn last_error(buf: &mut [u8]) -> &str {
        read(5, buf)
    }
    pub fn queued_title(i: i32, buf: &mut [u8]) -> &str {
        read(16 + i, buf)
    }

    fn read(which: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::audio_str(which, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }

    /// One catalogue entry. The host addresses guest memory by an i32
    /// offset, the same convention every other string out-parameter uses.
    fn read_asset(i: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::audio_asset_str(i, buf.as_mut_ptr() as i32, buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }
}

/// Voice recording and speech-to-text telemetry.
pub mod voice {
    pub const STATE_IDLE: i32 = 0;
    pub const STATE_RECORDING: i32 = 1;
    pub const STATE_TRANSCRIBING: i32 = 2;
    pub const STATE_READY: i32 = 3;
    pub const STATE_ERROR: i32 = 4;

    /// Read the current voice state from the host.
    pub fn state() -> i32 {
        super::service_i32(super::svc::VOICE_STATE)
    }

    /// Read the latest transcribed speech text from the host.
    pub fn last_text(buf: &mut [u8]) -> &str {
        super::service_str(super::svc::VOICE_TEXT, buf)
    }
}

// ---- prefs, alarms, gadget ------------------------------------------

#[link(wasm_import_module = "loom")]
extern "C" {
    fn prefs_set_str(kp: *const u8, kl: i32, vp: *const u8, vl: i32) -> i32;
    fn prefs_set_i64(kp: *const u8, kl: i32, v: i64) -> i32;
    fn prefs_get(kp: *const u8, kl: i32, out: *mut u8, cap: i32) -> i32;
    fn prefs_remove(kp: *const u8, kl: i32) -> i32;

    fn alarm_add(lp: *const u8, ll: i32, kind: i32, a: i64, b: i64) -> i32;
    fn alarm_remove(id: i32) -> i32;
    fn alarm_i32(which: i32) -> i32;

    fn background_task_add(lp: *const u8, ll: i32, delay_s: i64) -> i32;
    fn background_service_start(lp: *const u8, ll: i32, interval_s: i64) -> i32;
    fn background_cancel(id: i32) -> i32;
    fn background_i32(which: i32) -> i32;

    fn gadget_set_role(role: i32) -> i32;
    fn gadget_type(ptr: *const u8, len: i32) -> i32;
    fn gadget_i32(which: i32) -> i32;
}

/// Persisted settings, namespaced to this app by the daemon. Needs the
/// `prefs` capability. An app never does file IO for its own settings.
pub mod prefs {
    /// True when the value is stored. The host returns 1 when it changed
    /// and 0 when it was already equal (both stored); negative is a failure.
    pub fn set(key: &str, val: &str) -> bool {
        unsafe {
            super::prefs_set_str(
                key.as_ptr(),
                key.len() as i32,
                val.as_ptr(),
                val.len() as i32,
            ) >= 0
        }
    }

    pub fn set_int(key: &str, val: i64) -> bool {
        unsafe { super::prefs_set_i64(key.as_ptr(), key.len() as i32, val) >= 0 }
    }

    /// Empty string means unset — never a fabricated default.
    pub fn get<'a>(key: &str, buf: &'a mut [u8]) -> &'a str {
        let n = unsafe {
            super::prefs_get(
                key.as_ptr(),
                key.len() as i32,
                buf.as_mut_ptr(),
                buf.len() as i32,
            )
        };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }

    pub fn get_int(key: &str) -> Option<i64> {
        let mut b = [0u8; 24];
        let s = get(key, &mut b);
        if s.is_empty() {
            None
        } else {
            s.parse().ok()
        }
    }

    pub fn remove(key: &str) -> bool {
        unsafe { super::prefs_remove(key.as_ptr(), key.len() as i32) == 1 }
    }
}

/// Alarms and timers. Needs the `alarm` capability. These fire via the
/// daemon even when this app is unloaded.
pub mod alarm {
    /// Fire once at an absolute unix timestamp. Returns the alarm id.
    pub fn once_at(label: &str, unix_secs: i64) -> i32 {
        unsafe { super::alarm_add(label.as_ptr(), label.len() as i32, 0, unix_secs, 0) }
    }
    /// Fire every `period_s` seconds, first at `first` (unix secs).
    pub fn repeating(label: &str, first: i64, period_s: i64) -> i32 {
        unsafe { super::alarm_add(label.as_ptr(), label.len() as i32, 1, first, period_s) }
    }
    /// Fire once `secs` from now — a countdown timer.
    pub fn countdown(label: &str, secs: i64) -> i32 {
        unsafe { super::alarm_add(label.as_ptr(), label.len() as i32, 2, secs, 0) }
    }
    pub fn remove(id: i32) -> bool {
        unsafe { super::alarm_remove(id) == 1 }
    }
    pub fn count() -> i32 {
        unsafe { super::alarm_i32(1) }
    }
    /// Seconds until the next alarm fires, or -1 if none.
    pub fn next_fire_in() -> i32 {
        unsafe { super::alarm_i32(2) }
    }
}

/// Bounded daemon-managed work scheduling. Due callbacks run in a fresh guest
/// instance on the daemon's cooperative event loop. Needs `background.tasks`
/// for one-shot tasks and `background.service` for repeating services.
pub mod background {
    /// `kind` argument passed to `loom_background` for one-shot work.
    pub const TASK: i32 = 1;
    /// `kind` argument passed to `loom_background` for repeating work.
    pub const SERVICE: i32 = 2;
    pub const MAX_TASKS: i32 = 16;
    pub const MAX_SERVICES: i32 = 2;
    pub const MIN_SERVICE_INTERVAL_SECS: i64 = 60;
    pub const MAX_DELAY_SECS: i64 = 30 * 24 * 60 * 60;
    pub const MAX_LABEL_BYTES: usize = 64;

    fn valid_label(label: &str) -> bool {
        !label.trim().is_empty() && label.len() <= MAX_LABEL_BYTES
    }

    /// Schedule a one-shot callback `delay_secs` from now. Returns a
    /// cancellable task id, or 0 when the request is invalid/full.
    pub fn schedule(label: &str, delay_secs: i64) -> i32 {
        if !valid_label(label) || !(1..=MAX_DELAY_SECS).contains(&delay_secs) {
            return 0;
        }
        unsafe { super::background_task_add(label.as_ptr(), label.len() as i32, delay_secs) }
    }

    /// Start a host-managed repeating callback. Intervals are at least one
    /// minute to bound wakeups and battery use.
    pub fn start_service(label: &str, interval_secs: i64) -> i32 {
        if !valid_label(label)
            || !(MIN_SERVICE_INTERVAL_SECS..=MAX_DELAY_SECS).contains(&interval_secs)
        {
            return 0;
        }
        unsafe {
            super::background_service_start(label.as_ptr(), label.len() as i32, interval_secs)
        }
    }

    /// Cancel a task or service owned by this app.
    pub fn cancel(id: i32) -> bool {
        id > 0 && unsafe { super::background_cancel(id) == 1 }
    }

    /// Number of active background tasks and services owned by this app.
    pub fn active_count() -> i32 {
        unsafe { super::background_i32(1) }
    }
}

/// USB gadget: make the phone present itself to a connected PC. Needs
/// the `usb.gadget` capability, which is gated — the user confirms, and
/// keyboard emulation is the same mechanism as a BadUSB attack.
pub mod gadget {
    pub const NONE: i32 = 0;
    pub const HID: i32 = 1;
    pub const MASS_STORAGE: i32 = 2;
    pub const ETHERNET: i32 = 3;
    pub const SERIAL: i32 = 4;

    pub fn set_role(role: i32) -> bool {
        unsafe { super::gadget_set_role(role) == 0 }
    }
    pub fn role() -> i32 {
        unsafe { super::gadget_i32(1) }
    }
    /// Type `text` as USB keystrokes into the connected PC. Requires the
    /// HID role first. Returns chars sent, or -1 (wrong role or an
    /// unmappable character).
    pub fn type_text(text: &str) -> i32 {
        unsafe { super::gadget_type(text.as_ptr(), text.len() as i32) }
    }
}

// ---- asynchronous HTTP ----------------------------------------------

#[link(wasm_import_module = "loom")]
extern "C" {
    fn http_start(url: *const u8, url_len: i32, method: i32, body: *const u8, body_len: i32)
        -> i32;
    fn http_poll() -> i32;
    fn http_status() -> i32;
    fn http_read(out: *mut u8, cap: i32) -> i32;
    fn http_error(out: *mut u8, cap: i32) -> i32;
}

/// Daemon-owned HTTP. Requires `net.http` (relay only) or `net.http.any`.
/// Start a request, then poll on later frames; never wait in a guest loop.
pub mod http {
    pub const GET: i32 = 0;
    pub const POST: i32 = 1;
    pub const PENDING: i32 = 0;
    pub const READY: i32 = 1;
    pub const FAILED: i32 = -1;
    pub const BUSY: i32 = -2;

    /// 0 means accepted; -2 means a request or the bounded worker is busy.
    pub fn start(url: &str, method: i32, body: &[u8]) -> i32 {
        unsafe {
            super::http_start(
                url.as_ptr(),
                url.len() as i32,
                method,
                body.as_ptr(),
                body.len() as i32,
            )
        }
    }
    /// PENDING, READY, or FAILED. HTTP error statuses still count as READY.
    pub fn poll() -> i32 {
        unsafe { super::http_poll() }
    }
    /// Real HTTP status once ready, zero while pending, -1 before a request.
    pub fn status() -> i32 {
        unsafe { super::http_status() }
    }
    /// Response bytes copied, -2 while pending, -1 before a request.
    pub fn read(out: &mut [u8]) -> i32 {
        unsafe { super::http_read(out.as_mut_ptr(), out.len() as i32) }
    }
    pub fn error(out: &mut [u8]) -> &str {
        let n = unsafe { super::http_error(out.as_mut_ptr(), out.len() as i32) };
        if n <= 0 {
            ""
        } else {
            core::str::from_utf8(&out[..n as usize]).unwrap_or("")
        }
    }
}

// ---- vpn ------------------------------------------------------------

#[link(wasm_import_module = "loom")]
extern "C" {
    fn vpn_set(up: i32) -> i32;
    fn vpn_i32(which: i32) -> i32;
    fn vpn_str(which: i32, out: *mut u8, cap: i32) -> i32;
}

/// VPN view. `vpn.status` to read, `vpn.control` (gated) to toggle. The
/// tunnel is a daemon-owned sibling service; the app never touches
/// /dev/net/tun or holds credentials.
pub mod vpn {
    pub const ABSENT: i32 = 0;
    pub const DOWN: i32 = 1;
    pub const NEEDS_AUTH: i32 = 2;
    pub const UP: i32 = 3;

    pub fn state() -> i32 {
        unsafe { super::vpn_i32(1) }
    }
    pub fn peer_count() -> i32 {
        unsafe { super::vpn_i32(2) }
    }
    pub fn set(up: bool) -> bool {
        unsafe { super::vpn_set(i32::from(up)) == 0 }
    }
    /// Tunnel IP, or "" when down.
    pub fn ip(buf: &mut [u8]) -> &str {
        read(1, buf)
    }
    /// Auth URL, set only when state() == NEEDS_AUTH.
    pub fn auth_url(buf: &mut [u8]) -> &str {
        read(3, buf)
    }

    fn read(which: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::vpn_str(which, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }
}

// ---- text entry -----------------------------------------------------

#[link(wasm_import_module = "loom")]
extern "C" {
    fn text_begin(max: i32) -> i32;
    fn text_key(ch: i32) -> i32;
    fn text_edit(op: i32) -> i32;
    fn text_get(out: *mut u8, cap: i32) -> i32;
    fn text_i32(which: i32) -> i32;
    fn text_insert(ch: i32) -> i32;
}

/// T9 multi-tap text entry. Needs `text.input`. The IME lives in the
/// daemon, so every field behaves the same and the app only forwards
/// keypresses and reads the string back.
pub mod text {
    /// Start (or reset) the field with a max length.
    pub fn begin(max: usize) {
        unsafe { super::text_begin(max as i32) };
    }
    /// Forward a keypad digit ('0'..='9', '*', '#').
    pub fn key(c: char) -> bool {
        unsafe { super::text_key(c as i32) == 1 }
    }
    /// Insert one printable character directly (hardware-keyboard class),
    /// bypassing multi-tap. Used to restore drafts into the shared field.
    pub fn insert(c: char) -> bool {
        unsafe { super::text_insert(c as i32) == 1 }
    }
    /// Fill the field with `s`, character by character. Stop early if the
    /// field is full; the returned slice never claims text that was not
    /// restored.
    pub fn restore(s: &str) {
        for c in s.chars() {
            if !insert(c) {
                return;
            }
        }
    }
    pub fn backspace() -> bool {
        unsafe { super::text_edit(1) == 1 }
    }
    /// Mask the system keyboard's field while retaining the real app value.
    pub fn set_secret(secret: bool) {
        unsafe {
            super::text_edit(if secret { 5 } else { 6 });
        }
    }

    /// Commit a pending multi-tap immediately (e.g. on OK).
    pub fn commit() -> bool {
        unsafe { super::text_edit(2) == 1 }
    }
    /// Cycle Lower -> Upper -> Numeric -> Symbol. Bind to '#'.
    pub fn cycle_mode() {
        unsafe { super::text_edit(3) };
    }
    pub fn clear() {
        unsafe { super::text_edit(4) };
    }
    /// The string to display, including any in-progress multi-tap char.
    pub fn get(buf: &mut [u8]) -> &str {
        let n = unsafe { super::text_get(buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }
    pub fn caret() -> usize {
        unsafe { super::text_i32(1).max(0) as usize }
    }
    pub fn len() -> usize {
        unsafe { super::text_i32(2).max(0) as usize }
    }
}

// ---- files + media --------------------------------------------------

#[link(wasm_import_module = "loom")]
extern "C" {
    fn fs_read(p: *const u8, pl: i32, out: *mut u8, cap: i32) -> i32;
    fn fs_write(p: *const u8, pl: i32, b: *const u8, bl: i32) -> i32;
    fn fs_exists(p: *const u8, pl: i32) -> i32;
    fn media_i32(which: i32) -> i32;
    fn media_str(index: i32, field: i32, out: *mut u8, cap: i32) -> i32;
}

/// Sandboxed files. Needs `fs.read`; writing needs `fs.write` (gated).
/// Paths are vfs paths like "appdata/notes.txt" or "media/music/x.mp3";
/// the daemon refuses any escape, so an app cannot walk the real FS.
pub mod fs {
    pub fn exists(path: &str) -> bool {
        unsafe { super::fs_exists(path.as_ptr(), path.len() as i32) == 1 }
    }
    /// Reads into `buf`; returns the bytes read, or -1 on error/escape/
    /// over-cap (never a silent truncation).
    pub fn read(path: &str, buf: &mut [u8]) -> i32 {
        unsafe {
            super::fs_read(
                path.as_ptr(),
                path.len() as i32,
                buf.as_mut_ptr(),
                buf.len() as i32,
            )
        }
    }
    pub fn write(path: &str, bytes: &[u8]) -> bool {
        unsafe {
            super::fs_write(
                path.as_ptr(),
                path.len() as i32,
                bytes.as_ptr(),
                bytes.len() as i32,
            ) == 0
        }
    }
}

/// Media library index. Needs `media.read`. The daemon walks the card;
/// the app queries. Title/artist are derived from filenames, never
/// fabricated.
pub mod media {
    pub fn count() -> i32 {
        unsafe { super::media_i32(1) }
    }
    pub fn path(i: i32, buf: &mut [u8]) -> &str {
        read(i, 1, buf)
    }
    pub fn title(i: i32, buf: &mut [u8]) -> &str {
        read(i, 2, buf)
    }
    pub fn artist(i: i32, buf: &mut [u8]) -> &str {
        read(i, 3, buf)
    }
    pub fn kind(i: i32, buf: &mut [u8]) -> &str {
        read(i, 4, buf)
    }
    fn read(i: i32, field: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::media_str(i, field, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }
}

// ---- clock + launcher -----------------------------------------------

#[link(wasm_import_module = "loom")]
extern "C" {
    fn clock_i32(which: i32) -> i32;
    fn apps_i32(which: i32) -> i32;
    fn apps_str(index: i32, field: i32, out: *mut u8, cap: i32) -> i32;
    fn app_open(p: *const u8, pl: i32) -> i32;
    fn agent_ask(p: *const u8, pl: i32) -> i32;
    fn agent_poll() -> i32;
    fn agent_i32(which: i32) -> i32;
    fn agent_str(which: i32, out: *mut u8, cap: i32) -> i32;
}

#[link(wasm_import_module = "loom")]
extern "C" {
    fn views_i32(which: i32) -> i32;
    fn views_str(index: i32, field: i32, out: *mut u8, cap: i32) -> i32;
    fn view_open(index: i32) -> i32;
}

/// Generated views (GenUI): built-in live views and the user's pinned ones.
/// Needs the `genui.open` capability. The system validates and draws a view;
/// an app only lists titles and asks for one to be opened.
pub mod views {
    pub fn count() -> i32 {
        unsafe { super::views_i32(0) }.max(0)
    }

    pub fn title(index: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::views_str(index, 0, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            ""
        } else {
            crate::host_str(buf, n)
        }
    }

    /// "LIVE" for a built-in view, "PINNED" for a saved artifact.
    pub fn kind(index: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::views_str(index, 1, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            ""
        } else {
            crate::host_str(buf, n)
        }
    }

    /// Ask the system to open view `index`; it appears on the next frame.
    pub fn open(index: i32) -> bool {
        unsafe { super::view_open(index) == 0 }
    }
}

/// Dynamic AI Agent interface. Needs the `agent.ask` capability.
pub mod agent {
    use crate::mascot::Emotion;

    /// Ask the agent a question. Returns true if queued or asked.
    pub fn ask(q: &str) -> bool {
        unsafe { super::agent_ask(q.as_ptr(), q.len() as i32) == 0 }
    }

    /// Status of question: 0=Idle, 1=Thinking/Streaming, 2=Answered, 3=Error.
    pub fn poll() -> i32 {
        unsafe { super::agent_poll() }
    }

    /// Dynamic emotional state inferred for the Mascot.
    pub fn emotion() -> Option<Emotion> {
        let code = unsafe { super::agent_i32(2) };
        if code >= 0 {
            Some(Emotion::from_index(code))
        } else {
            None
        }
    }

    /// Read answer text into buffer.
    pub fn answer(buf: &mut [u8]) -> &str {
        let n = unsafe { super::agent_str(1, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }

    /// Read original question text into buffer.
    pub fn question(buf: &mut [u8]) -> &str {
        let n = unsafe { super::agent_str(3, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }
}

/// Wall clock. Needs the `clock` capability.
pub mod clock {
    pub fn hour() -> i32 {
        unsafe { super::clock_i32(1) }
    }
    pub fn minute() -> i32 {
        unsafe { super::clock_i32(2) }
    }
    pub fn second() -> i32 {
        unsafe { super::clock_i32(3) }
    }
    pub fn day() -> i32 {
        unsafe { super::clock_i32(4) }
    }
    pub fn month() -> i32 {
        unsafe { super::clock_i32(5) }
    }
    pub fn year() -> i32 {
        unsafe { super::clock_i32(6) }
    }
    /// 0 = Monday.
    pub fn weekday() -> i32 {
        unsafe { super::clock_i32(7) }
    }
    pub fn unix() -> i32 {
        unsafe { super::clock_i32(8) }
    }

    pub const DAYS: [&str; 7] = [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ];
    pub const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
}

/// The installed-app catalogue. `shell.apps` to list, `shell.launch` to
/// open. Opening is a *request*: the daemon swaps the module between
/// frames, because a guest cannot replace the module it is running in.
pub mod apps {
    pub fn count() -> i32 {
        unsafe { super::apps_i32(1) }
    }
    pub fn id(i: i32, buf: &mut [u8]) -> &str {
        read(i, 1, buf)
    }
    pub fn name(i: i32, buf: &mut [u8]) -> &str {
        read(i, 2, buf)
    }
    pub fn short(i: i32, buf: &mut [u8]) -> &str {
        read(i, 3, buf)
    }
    pub fn group(i: i32, buf: &mut [u8]) -> &str {
        read(i, 4, buf)
    }

    /// Ask the daemon to open an app by id. False if it is not installed.
    pub fn open(id: &str) -> bool {
        unsafe { super::app_open(id.as_ptr(), id.len() as i32) == 0 }
    }

    fn read(i: i32, field: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::apps_str(i, field, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }
}

/// Typed host system control. New system UI should use `action`; `exec` and
/// `reboot` remain for compatibility with older third-party apps.
pub mod system {
    #[link(wasm_import_module = "loom")]
    extern "C" {
        fn proc_exec(cp: *const u8, cl: i32, out: *mut u8, cap: i32) -> i32;
        fn proc_reboot() -> i32;
        fn system_action(action: i32) -> i32;
        fn system_setting(key: i32, value: i32) -> i32;
    }

    /// Execute a shell command on the Linux host and get output back (requires `proc.exec`).
    pub fn exec<'a>(cmd: &str, buf: &'a mut [u8]) -> &'a str {
        let n = unsafe {
            proc_exec(
                cmd.as_ptr(),
                cmd.len() as i32,
                buf.as_mut_ptr(),
                buf.len() as i32,
            )
        };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }

    /// Like [`exec`], but keeps the host's error: `Err(code)` for a
    /// negative return (denied capability, spawn failure), so callers can
    /// say the command failed instead of reporting "no output".
    pub fn exec_checked<'a>(cmd: &str, buf: &'a mut [u8]) -> Result<&'a str, i32> {
        let n = unsafe {
            proc_exec(
                cmd.as_ptr(),
                cmd.len() as i32,
                buf.as_mut_ptr(),
                buf.len() as i32,
            )
        };
        if n < 0 {
            return Err(n);
        }
        Ok(crate::host_str(buf, n))
    }

    /// Reboot hardware (requires `power.reboot` or `proc.exec`).
    pub fn reboot() {
        unsafe {
            proc_reboot();
        }
    }

    /// Finite shared controls. Available to the shell and Settings only.
    pub const SET_BATTERY_SAVER: i32 = 1;
    pub const SET_BRIGHTNESS: i32 = 2;
    pub const SET_AOD: i32 = 3;
    pub const SET_THEME: i32 = 4;
    pub fn setting(key: i32, value: i32) -> i32 {
        unsafe { system_setting(key, value) }
    }

    pub const POWER_OFF: i32 = 1;
    pub const REBOOT: i32 = 2;
    pub const RECOVERY: i32 = 3;
    pub const DOWNLOAD: i32 = 4;
    pub const SYNC_TIME: i32 = 5;

    pub const OK: i32 = 0;
    pub const UNSUPPORTED: i32 = -1;
    pub const DENIED: i32 = -2;
    pub const FAILED: i32 = -3;

    /// Request one of the finite host-defined actions (requires
    /// `system.control`). No guest-provided shell command is involved.
    pub fn action(action: i32) -> i32 {
        unsafe { system_action(action) }
    }
}

/// Platform feature truth states (requires `platform.read`).
pub mod platform {
    #[link(wasm_import_module = "loom")]
    extern "C" {
        fn platform_i32(capability: i32) -> i32;
        fn platform_str(which: i32, out: *mut u8, cap: i32) -> i32;
    }

    pub const UNSUPPORTED: i32 = 0;
    pub const UNVERIFIED: i32 = 1;
    pub const READY: i32 = 2;
    pub const ERROR: i32 = 3;

    pub const DISPLAY: i32 = 1;
    pub const INPUT: i32 = 2;
    pub const WIFI: i32 = 3;
    pub const BLUETOOTH: i32 = 4;
    pub const AUDIO: i32 = 5;
    pub const STORAGE: i32 = 6;
    pub const WATCHDOG: i32 = 7;
    pub const REMOTE_ADB: i32 = 8;
    pub const REMOTE_SSH: i32 = 9;
    pub const PACKAGES: i32 = 10;
    pub const USB_HOST: i32 = 11;
    pub const USB_GADGET: i32 = 12;
    pub const BT_HID_HOST: i32 = 13;
    pub const BLE_HID_PERIPHERAL: i32 = 14;

    pub fn state(capability: i32) -> i32 {
        unsafe { platform_i32(capability) }
    }

    pub fn target(buf: &mut [u8]) -> &str {
        let n = unsafe { platform_str(1, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            return "";
        }
        crate::host_str(buf, n)
    }

    pub fn label(state: i32) -> &'static str {
        match state {
            READY => "ready",
            UNVERIFIED => "unverified",
            ERROR => "error",
            _ => "unsupported",
        }
    }
}

/// Wi-Fi networking client and scanning interface (requires `wifi.scan` or `wifi.join`).
/// Clips a string to at most `max_chars` *characters*, never splitting a
/// multi-byte UTF-8 sequence.
///
/// Byte slicing is the wrong tool here: `&s[..7]` on a name whose seventh
/// byte falls inside a multi-byte character panics, and even when it does
/// not, it can cut a character in half and produce a broken label. Guests
/// run with `panic = abort` in the host, so that panic traps the app.
pub fn clip_chars(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match s.char_indices().nth(max_chars) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

/// Clips a string to at most `max_bytes` bytes without splitting a
/// multi-byte UTF-8 sequence.
///
/// Used where the destination is a fixed byte buffer rather than a fixed
/// column count.
/// Decodes a string the host wrote into `buf`, given the host's return
/// value `n`. A negative/zero `n` is an error or empty value. A host that
/// reports the full length of a longer value (larger than `buf`) is
/// clamped instead of panicking on an out-of-range slice, and a value cut
/// mid-character keeps its valid prefix instead of collapsing to "".
pub fn host_str(buf: &[u8], n: i32) -> &str {
    if n <= 0 {
        return "";
    }
    let bytes = &buf[..(n as usize).min(buf.len())];
    match core::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(e) => core::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or(""),
    }
}

pub fn clip_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

pub mod wifi {
    #[link(wasm_import_module = "loom")]
    extern "C" {
        fn wifi_scan() -> i32;
        fn wifi_count() -> i32;
        fn wifi_ssid(index: i32, out: *mut u8, cap: i32) -> i32;
        fn wifi_rssi(index: i32) -> i32;
        fn wifi_status() -> i32;
        fn wifi_connect(sp: *const u8, sl: i32, pp: *const u8, pl: i32) -> i32;
        fn wifi_disconnect() -> i32;
        fn wifi_set_enabled(enabled: i32) -> i32;
    }

    /// Trigger a background Wi-Fi scan.
    pub fn scan() -> bool {
        unsafe { wifi_scan() == 0 }
    }

    /// Number of available Wi-Fi networks found.
    pub fn count() -> i32 {
        unsafe { wifi_count() }
    }

    /// SSID name of network at index.
    pub fn ssid(index: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { wifi_ssid(index, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            ""
        } else {
            crate::host_str(buf, n)
        }
    }

    /// Signal strength percentage (0-100%).
    pub fn rssi(index: i32) -> i32 {
        unsafe { wifi_rssi(index) }
    }

    /// Connection status: 0=Disconnected, 1=Scanning, 2=Associating, 3=Connected.
    pub fn status() -> i32 {
        unsafe { wifi_status() }
    }

    /// Connect to network with SSID and password (requires `wifi.join`).
    pub fn connect(ssid: &str, psk: &str) -> bool {
        unsafe {
            wifi_connect(
                ssid.as_ptr(),
                ssid.len() as i32,
                psk.as_ptr(),
                psk.len() as i32,
            ) == 0
        }
    }

    /// Reconnect/disconnect the configured network without changing credentials.
    pub fn set_enabled(enabled: bool) -> bool {
        unsafe { wifi_set_enabled(i32::from(enabled)) == 0 }
    }

    /// Disconnect from current network (requires `wifi.join`).
    pub fn disconnect() -> bool {
        unsafe { wifi_disconnect() == 0 }
    }
}

/// Bluetooth LE and Classic stack management (requires `bt.scan` or `bt.connect`).
pub mod bt {
    #[link(wasm_import_module = "loom")]
    extern "C" {
        fn bt_is_powered() -> i32;
        fn bt_set_power(enable: i32) -> i32;
        fn bt_scan(enable: i32) -> i32;
        fn bt_count() -> i32;
        fn bt_name(index: i32, out: *mut u8, cap: i32) -> i32;
        fn bt_addr(index: i32, out: *mut u8, cap: i32) -> i32;
        fn bt_rssi(index: i32) -> i32;
        fn bt_pair(ap: *const u8, al: i32) -> i32;
        fn bt_status(out: *mut u8, cap: i32) -> i32;
    }

    /// Live Bluetooth state: `on`, `off`, `starting`, `stopping`, or
    /// `error: <reason>` (e.g. `error: no hci0 after 20s: open ...`).
    pub fn status(buf: &mut [u8]) -> &str {
        let n = unsafe { bt_status(buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            ""
        } else {
            crate::host_str(buf, n)
        }
    }

    /// Check if Bluetooth radio is enabled.
    pub fn is_powered() -> bool {
        unsafe { bt_is_powered() == 1 }
    }

    /// Request Bluetooth power on or off. Returns once the request is
    /// accepted; poll [`status`] / [`is_powered`] for the outcome.
    pub fn set_power(enable: bool) -> bool {
        unsafe { bt_set_power(if enable { 1 } else { 0 }) == 0 }
    }

    /// Start or stop BLE discovery.
    pub fn scan(enable: bool) -> bool {
        unsafe { bt_scan(if enable { 1 } else { 0 }) == 0 }
    }

    /// Number of discovered Bluetooth devices.
    pub fn count() -> i32 {
        unsafe { bt_count() }
    }

    /// Name of discovered device at index.
    pub fn name(index: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { bt_name(index, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            ""
        } else {
            crate::host_str(buf, n)
        }
    }

    /// MAC address of device at index.
    pub fn addr(index: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { bt_addr(index, buf.as_mut_ptr(), buf.len() as i32) };
        if n <= 0 {
            ""
        } else {
            crate::host_str(buf, n)
        }
    }

    /// RSSI signal in dBm.
    pub fn rssi(index: i32) -> i32 {
        unsafe { bt_rssi(index) }
    }

    /// Pair with target Bluetooth MAC address (requires `bt.connect`).
    pub fn pair(addr: &str) -> bool {
        unsafe { bt_pair(addr.as_ptr(), addr.len() as i32) == 0 }
    }
}

/// Five-row block digits for a clock face. A 3x5 cell glyph is 18x60 px
/// at the 6x12 cell size, which is the largest thing worth drawing on a
/// 240x320 panel and reads clearly across a room.
pub mod bigdigit {
    /// Rows of each glyph, '#' = lit. Index 10 is ':'.
    pub const GLYPHS: [[&str; 5]; 11] = [
        ["###", "# #", "# #", "# #", "###"], // 0
        ["  #", "  #", "  #", "  #", "  #"], // 1
        ["###", "  #", "###", "#  ", "###"], // 2
        ["###", "  #", "###", "  #", "###"], // 3
        ["# #", "# #", "###", "  #", "  #"], // 4
        ["###", "#  ", "###", "  #", "###"], // 5
        ["###", "#  ", "###", "# #", "###"], // 6
        ["###", "  #", "  #", "  #", "  #"], // 7
        ["###", "# #", "###", "# #", "###"], // 8
        ["###", "# #", "###", "  #", "  #"], // 9
        [" ", "#", " ", "#", " "],           // :
    ];

    /// Draw one glyph at (x,y). Returns the width consumed.
    pub fn draw(x: i32, y: i32, glyph: usize, i: i32) -> i32 {
        let g = &GLYPHS[glyph.min(10)];
        let mut w = 0;
        for (row, line) in g.iter().enumerate() {
            w = line.len() as i32;
            for (col, ch) in line.chars().enumerate() {
                if ch == '#' {
                    crate::draw_char(x + col as i32, y + row as i32, '█', i);
                }
            }
        }
        w
    }

    /// Draw "HH:MM" and return the total width, so a caller can centre
    /// it without hardcoding the arithmetic.
    pub fn draw_time(x: i32, y: i32, hour: i32, min: i32, i: i32) -> i32 {
        let seq = [
            (hour / 10) as usize,
            (hour % 10) as usize,
            10,
            (min / 10) as usize,
            (min % 10) as usize,
        ];
        let mut cx = x;
        for g in seq {
            cx += draw(cx, y, g, i) + 1;
        }
        cx - x - 1
    }

    /// Width "HH:MM" occupies: four 3-wide digits, a 1-wide colon, and
    /// four 1-cell gaps.
    pub const TIME_WIDTH: i32 = 3 * 4 + 1 + 4;
}
pub mod mascot;
pub mod round;
pub mod visual;
pub mod weaver;

#[cfg(feature = "motion")]
pub mod motion;

#[cfg(feature = "scroll")]
pub mod scroll;

// Weave's optional scheduler uses alloc. Scalar shell motion itself does
// not allocate; opt-in Wasm guests still need an allocator at link time.
#[cfg(all(feature = "scroll", target_arch = "wasm32"))]
#[global_allocator]
static MOTION_ALLOCATOR: dlmalloc::GlobalDlmalloc = dlmalloc::GlobalDlmalloc;

#[cfg(test)]
mod host_str_tests {
    use super::{host_str, Buf};
    use core::fmt::Write;

    #[test]
    fn host_str_rejects_errors_and_clamps_oversized_lengths() {
        let buf = *b"hello";
        assert_eq!(host_str(&buf, -3), "");
        assert_eq!(host_str(&buf, 0), "");
        assert_eq!(host_str(&buf, 3), "hel");
        assert_eq!(host_str(&buf, 400), "hello");
    }

    #[test]
    fn host_str_keeps_valid_prefix_of_cut_character() {
        let buf = "ab\u{00b7}".as_bytes(); // 'a','b', 0xC2 0xB7
        assert_eq!(host_str(buf, 3), "ab");
    }

    #[test]
    fn buf_overflow_never_splits_a_character() {
        let mut b = Buf::<4>::new();
        assert!(write!(b, "abc\u{00b7}").is_err());
        assert_eq!(b.as_str(), "abc");
    }
}
