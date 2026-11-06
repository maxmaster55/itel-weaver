//! WeaverOS on the phone in RAM mode.
//!
//! The C side (`glue.c`) owns the hardware through fpdoom's system layer
//! and calls in here: `wos_init` once, then `wos_key` for every key and
//! `wos_frame` every tick. This build has no modem, no fuel gauge and no
//! storage: those report `None`/`false` and the UI says so. The clock starts
//! at the build time and runs on the hardware timer.

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};

use wp_living::Framebuffer;
use wp_shell::prefs::Prefs;
use wp_shell::{
    Battery, CallEntry, Contact, DeviceInfo, DirEntry, Key, Platform, Shell, SimInfo, StkPage, StkResponse, UsbMode,
    WallTime,
};

extern "C" {
    fn malloc(n: usize) -> *mut u8;
    fn free(p: *mut u8);
    fn sys_brightness(v: u32);
    fn wos_c_log(p: *const u8, n: usize);
}

// ------------------------------------------------------------ allocator

struct CAlloc;

unsafe impl GlobalAlloc for CAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if l.align() <= 8 {
            return malloc(l.size().max(1));
        }
        // Over-allocate and keep the original pointer just below the block.
        let raw = malloc(l.size() + l.align() + 4);
        if raw.is_null() {
            return raw;
        }
        let p = ((raw as usize + 4 + l.align() - 1) & !(l.align() - 1)) as *mut u8;
        *(p as *mut *mut u8).sub(1) = raw;
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if l.align() <= 8 {
            free(p)
        } else {
            free(*(p as *mut *mut u8).sub(1))
        }
    }
}

#[global_allocator]
static ALLOC: CAlloc = CAlloc;

fn log(s: &str) {
    unsafe { wos_c_log(s.as_ptr(), s.len()) }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    use core::fmt::Write;
    let mut s = String::new();
    let _ = write!(s, "PANIC: {}", info);
    log(&s);
    loop {
        core::hint::spin_loop();
    }
}

// This Android-targeted prebuilt alloc library retains a few unwind
// references even though WeaverOS builds with panic=abort. Bare-metal
// RAM mode has no unwinder: reaching either entry is a fatal error.
#[no_mangle]
pub extern "C" fn rust_eh_personality() -> ! {
    halt_unwind()
}
#[no_mangle]
pub extern "C" fn _Unwind_Resume(_exception: *mut core::ffi::c_void) -> ! {
    halt_unwind()
}
fn halt_unwind() -> ! {
    log("FATAL: unexpected unwind in RAM mode");
    loop {
        core::hint::spin_loop();
    }
}

// ------------------------------------------------------------ the clock

/// Seconds since 2000-01-01 00:00 for a wall time.
fn to_secs(w: &WallTime) -> u64 {
    wp_shell::epoch_min(w) as u64 * 60 + w.second as u64
}

/// Wall time from seconds since 2000-01-01 (civil-from-days).
fn from_secs(s: u64) -> WallTime {
    let days = (s / 86400) as i64;
    let sod = (s % 86400) as u32;
    // Days since 0000-03-01 (Howard Hinnant's civil_from_days):
    // 1970-01-01 is 719468 and 2000-01-01 is 10957 days after it.
    let z = days + 719468 + 10957;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u8;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
    let y = (yoe + era * 400 + if m <= 2 { 1 } else { 0 }) as u16;
    WallTime {
        year: y,
        month: m,
        day: d,
        weekday: ((days + 5).rem_euclid(7)) as u8, // 2000-01-01 was a Saturday
        hour: (sod / 3600) as u8,
        minute: (sod / 60 % 60) as u8,
        second: (sod % 60) as u8,
    }
}

/// "YYYY MM DD HH MM SS" from build.sh, local time.
fn build_time() -> WallTime {
    let s = option_env!("WOS_BUILD_TIME").unwrap_or("2026 11 06 12 00 00");
    let mut it = s.split(' ').map(|x| x.parse::<u16>().unwrap_or(0));
    let mut n = || it.next().unwrap_or(0);
    let (y, mo, d, h, mi, se) = (n(), n(), n(), n(), n(), n());
    WallTime { year: y, month: mo as u8, day: d as u8, weekday: 0, hour: h as u8, minute: mi as u8, second: se as u8 }
}

// --------------------------------------------------------- the platform

const BOOK: &[u8] = include_bytes!("../../sim/sdcard/books/the-cell-keeper.txt");
const TODO: &[u8] = include_bytes!("../../sim/sdcard/notes/todo.md");
const FILES: [(&str, &[u8]); 2] = [("/books/the-cell-keeper.txt", BOOK), ("/notes/todo.md", TODO)];

struct RamPhone {
    now: u32,
    /// Wall seconds at timer ms 0.
    base_s: u64,
    usb: UsbMode,
    contacts: Vec<Contact>,
    prefs: Option<Vec<u8>>,
}

impl Platform for RamPhone {
    fn wall(&self) -> WallTime {
        from_secs(self.base_s + self.now as u64 / 1000)
    }
    fn battery(&self) -> Battery {
        Battery { pct: None, charging: false }
    }
    fn signal(&self) -> Option<u8> {
        None
    }
    fn operator(&self) -> Option<String> {
        None
    }
    fn usb_mode(&self) -> UsbMode {
        self.usb
    }
    fn set_usb_mode(&mut self, m: UsbMode) -> bool {
        // The USB port is the debug link in RAM mode; only "charge" is honest.
        m == UsbMode::Charge
    }
    fn set_brightness(&mut self, pct: u8) {
        unsafe { sys_brightness(pct as u32) }
    }
    fn play_sound(&mut self, _sound: wp_shell::sound::Sound) -> bool {
        // The RAM system layer does not initialise the audio hardware.
        false
    }
    fn stop_sound(&mut self) {}
    fn dial(&mut self, _number: &str) -> bool {
        false
    }
    fn send_sms(&mut self, _number: &str, _text: &str) -> bool {
        false
    }
    fn call_log(&self) -> Vec<CallEntry> {
        Vec::new()
    }
    fn contacts(&self) -> Vec<Contact> {
        self.contacts.clone()
    }
    fn save_contact(&mut self, c: &Contact) -> bool {
        self.contacts.push(c.clone());
        true
    }
    fn load_prefs(&self) -> Option<Vec<u8>> {
        self.prefs.clone()
    }
    fn save_prefs(&mut self, data: &[u8]) -> bool {
        // Kept until the phone resets; there is no storage in RAM mode.
        self.prefs = Some(data.to_vec());
        true
    }
    fn apply_prefs(&mut self, _p: &Prefs) {}
    fn set_wall(&mut self, w: WallTime) -> bool {
        self.base_s = to_secs(&w).saturating_sub(self.now as u64 / 1000);
        true
    }
    fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            model: String::from("itel IT9220"),
            imei: Vec::new(),
            sims: alloc::vec![SimInfo { slot: 0, present: false, operator: None, number: None }],
            storage_total_kb: None,
            storage_free_kb: None,
            ram_kb: Some(65536),
            base: String::from("RAM mode (no modem)"),
        }
    }
    fn stk_menu(&mut self, _slot: u8) -> Option<StkPage> {
        None
    }
    fn stk_respond(&mut self, _slot: u8, _r: StkResponse) -> StkPage {
        StkPage::End
    }
    fn list_dir(&self, path: &str) -> Vec<DirEntry> {
        let dir = path.trim_end_matches('/');
        let mut out: Vec<DirEntry> = Vec::new();
        for (p, data) in FILES {
            let Some(rest) = p.strip_prefix(dir).and_then(|r| r.strip_prefix('/')) else { continue };
            match rest.split_once('/') {
                Some((sub, _)) => {
                    if !out.iter().any(|e| e.name == sub) {
                        out.push(DirEntry { name: String::from(sub), dir: true, size: 0 });
                    }
                }
                None => out.push(DirEntry { name: String::from(rest), dir: false, size: data.len() as u32 }),
            }
        }
        out
    }
    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        FILES.iter().find(|(p, _)| *p == path).map(|(_, d)| d.to_vec())
    }
    fn read_file_prefix(&self, path: &str, limit: usize) -> Option<Vec<u8>> {
        FILES.iter().find(|(p, _)| *p == path).map(|(_, d)| d[..d.len().min(limit)].to_vec())
    }
    fn load_image(&self, _path: &str) -> Result<wp_shell::Picture, &'static str> {
        Err("Image decoding is not available in this RAM build.")
    }
    fn pdf_text(&self, _path: &str) -> Result<String, &'static str> {
        Err("PDF decoding is not available in this RAM build.")
    }
    fn document_text(&self, _path: &str) -> Result<String, &'static str> {
        Err("Document decoding is not available in this RAM build.")
    }
    fn open_media(&mut self, _path: &str, _video: bool) -> Result<wp_shell::MediaInfo, &'static str> {
        Err("Media playback needs the MOCOR audio/storage build.")
    }
    fn media_state(&self) -> wp_shell::MediaState {
        wp_shell::MediaState::default()
    }
    fn pause_media(&mut self, _paused: bool) {}
    fn seek_media(&mut self, _position_ms: u32) -> bool {
        false
    }
    fn media_volume(&mut self, _volume: u8) {}
    fn media_frame(&mut self) -> Option<wp_shell::Picture> {
        None
    }
    fn close_media(&mut self) {}
    fn log(&mut self, msg: &str) {
        log(msg);
    }
}

// ------------------------------------------------------------- the ABI

struct Os {
    shell: Shell,
    fb: Framebuffer,
    phone: RamPhone,
}

static mut OS: Option<Box<Os>> = None;

#[allow(static_mut_refs)]
fn os() -> &'static mut Os {
    unsafe { OS.as_mut().expect("wos_init first") }
}

/// Set everything up; returns the 240x320 RGB565 framebuffer to show.
#[no_mangle]
pub extern "C" fn wos_init(now: u32) -> *mut u16 {
    let base_s = to_secs(&build_time()).saturating_sub(now as u64 / 1000);
    let mut o = Box::new(Os {
        shell: Shell::new(),
        fb: Framebuffer::new(),
        phone: RamPhone {
            now,
            base_s,
            usb: UsbMode::Charge,
            contacts: alloc::vec![Contact { name: String::from("Youssef"), number: String::from("+201029914996") }],
            prefs: None,
        },
    });
    let p = o.fb.px.as_mut_ptr();
    unsafe { OS = Some(o) };
    log("WeaverOS: shell ready");
    p
}

/// fpdoom key codes (raw keymap passthrough) to shell keys.
fn key_of(code: u32) -> Option<Key> {
    Some(match code & 0x7fff {
        0x01 => Key::Call,
        0x04 => Key::Up,
        0x05 => Key::Down,
        0x06 => Key::Left,
        0x07 => Key::Right,
        0x08 => Key::SoftL,
        0x09 => Key::SoftR,
        0x0d => Key::Ok,
        0x2a => Key::Star,
        0x23 => Key::Hash,
        c @ 0x30..=0x39 => Key::Digit((c - 0x30) as u8),
        // Power held alone: treat as End (back to home).
        0 if code & 0x8000 != 0 => Key::End,
        _ => return None,
    })
}

#[no_mangle]
pub extern "C" fn wos_key(code: u32, now: u32) {
    let o = os();
    o.phone.now = now;
    match key_of(code) {
        Some(k) => o.shell.key(k, &mut o.phone, now),
        None => {
            use core::fmt::Write;
            let mut s = String::new();
            let _ = write!(s, "unmapped key 0x{:04x}", code);
            log(&s);
        }
    }
}

#[no_mangle]
pub extern "C" fn wos_key_up(code: u32) {
    if let Some(k) = key_of(code) {
        os().shell.key_up(k);
    }
}

/// Draw one frame. Bit 0: the framebuffer changed (refresh the LCD).
/// Bit 1: still animating (call again at `wos_fps`). Bit 2: the screen
/// is asleep (backlight off; only keys and alarms matter).
#[no_mangle]
pub extern "C" fn wos_frame(now: u32) -> u32 {
    let o = os();
    o.phone.now = now;
    let f = o.shell.frame(now, &mut o.fb, &mut o.phone);
    (f.changed as u32) | (f.animating as u32) << 1 | (o.shell.is_asleep() as u32) << 2
}

#[no_mangle]
pub extern "C" fn wos_fps() -> u32 {
    os().shell.fps()
}
