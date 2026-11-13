//! WeaverOS on the phone in RAM mode.
//!
//! The C side (`glue.c`) owns the hardware through fpdoom's system layer
//! and calls in here: `wos_init` once, then `wos_key` for every key and
//! `wos_frame` every tick. Removable storage uses the native SDIO/FatFs
//! adapter. Modem and fuel gauge remain unavailable. The clock starts
//! at the build time and runs on the hardware timer.

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use alloc::ffi::CString;
use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use core::sync::atomic::{AtomicU32, Ordering};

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
    fn weaver_torch_set(on: i32) -> i32;
    fn weaver_torch_get() -> i32;
    fn weaver_vibrate_set(level: i32) -> i32;
    fn weaver_keylight_set(level: i32) -> i32;
    fn wos_c_log(p: *const u8, n: usize);
    fn wos_c_fatal_show();
    fn wos_c_halt() -> !;
    fn wos_storage_list(path: *const core::ffi::c_char, callback: extern "C" fn(*mut core::ffi::c_void, *const core::ffi::c_char, u32, u32), data: *mut core::ffi::c_void) -> i32;
    fn wos_storage_read(path: *const core::ffi::c_char, offset: u32, data: *mut u8, len: u32) -> i32;
    fn wos_storage_size(path: *const core::ffi::c_char) -> i32;
    fn wos_storage_status() -> i32;
    fn wos_storage_capacity_kb() -> u32;
    fn wos_storage_free_kb() -> u32;
    fn wos_storage_retry() -> i32;
    fn wos_storage_diag() -> *const core::ffi::c_char;
    fn wos_storage_mkdir(path: *const core::ffi::c_char) -> i32;
    fn wos_storage_write(path: *const core::ffi::c_char, data: *const u8, len: u32, overwrite: i32) -> i32;
    fn wos_storage_copy(from: *const core::ffi::c_char, to: *const core::ffi::c_char, move_file: i32) -> i32;
    fn wos_storage_remove(path: *const core::ffi::c_char) -> i32;
    fn wos_rtc_read(days: *mut u32, sod: *mut u32) -> i32;
    fn wos_rtc_write(days: u32, sod: u32) -> i32;
    fn wos_battery_mv() -> i32;
    fn wos_charger_present() -> i32;
    fn weaver_jpeg_decode(data: *const u8, len: u32, pixels: *mut u16, capacity: u32, width: *mut u32, height: *mut u32) -> i32;
}

// ------------------------------------------------------------ allocator

struct CAlloc;

/// Bytes currently allocated through Rust (apps are limited by this).
static HEAP_USED: AtomicU32 = AtomicU32::new(0);

fn heap_used() -> usize {
    HEAP_USED.load(Ordering::Relaxed) as usize
}

unsafe impl GlobalAlloc for CAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let p = self.alloc_inner(l);
        if !p.is_null() {
            // Plain load/store, not fetch_add: one thread, and exclusive
            // loads/stores are not safe on every memory type here.
            HEAP_USED.store(HEAP_USED.load(Ordering::Relaxed).wrapping_add(l.size() as u32), Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        HEAP_USED.store(HEAP_USED.load(Ordering::Relaxed).wrapping_sub(l.size() as u32), Ordering::Relaxed);
        self.dealloc_inner(p, l)
    }
}

impl CAlloc {
    unsafe fn alloc_inner(&self, l: Layout) -> *mut u8 {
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

    unsafe fn dealloc_inner(&self, p: *mut u8, l: Layout) {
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

/// The framebuffer the LCD shows, for the panic screen (0 before wos_init).
static FB_PTR: AtomicU32 = AtomicU32::new(0);

/// Fixed-size text for the panic path: it must not allocate (an allocation
/// failure is one of the panics it reports).
struct PanicText {
    b: [u8; 640],
    n: usize,
}

impl core::fmt::Write for PanicText {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &c in s.as_bytes() {
            if self.n < self.b.len() {
                self.b[self.n] = if c.is_ascii_graphic() || c == b' ' { c } else { b' ' };
                self.n += 1;
            }
        }
        Ok(())
    }
}

/// Paint `msg` on a red screen and push it to the LCD. Used for panics, and
/// by glue.c (`wos_fatal_text`) for CPU exceptions.
fn fatal_screen(msg: &[u8]) {
    let p = FB_PTR.load(Ordering::Relaxed);
    if p == 0 {
        return;
    }
    // SAFETY: FB_PTR is the shell's own W*H framebuffer; the wrapper is
    // forgotten below, never dropped.
    let mut fb = unsafe { Framebuffer::from_leaked(p as usize as *mut u16) };
    fb.rect(0, 0, 240, 320, [110, 0, 0]);
    let cols = (232 / wp_living::text::adv().max(1)) as usize;
    let mut y = 4;
    for chunk in msg.chunks(cols.max(1)) {
        if let Ok(s) = core::str::from_utf8(chunk) {
            wp_living::text::draw(&mut fb, 4, y, s, [255, 255, 255]);
        }
        y += wp_living::text::line();
        if y > 300 {
            break;
        }
    }
    core::mem::forget(fb);
    unsafe { wos_c_fatal_show() }
}

#[no_mangle]
pub extern "C" fn wos_fatal_text(p: *const u8, n: usize) {
    // SAFETY: glue.c passes a valid buffer.
    fatal_screen(unsafe { core::slice::from_raw_parts(p, n) })
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    use core::fmt::Write;
    let mut t = PanicText { b: [0; 640], n: 0 };
    let _ = write!(t, "PANIC: {}", info);
    unsafe { wos_c_log(t.b.as_ptr(), t.n) };
    fatal_screen(&t.b[..t.n]);
    // glue.c: spins, but keeps the USB debug link answering (WeaverOS-only).
    unsafe { wos_c_halt() }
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

// ------------------------------------------------------------ the RTC

/// Days from each candidate RTC epoch to 2000-01-01. The stock date code
/// counts from 1980; Linux's driver from 1970. Pick the one that gives a
/// plausible date, and keep writing in that one.
const RTC_EPOCHS: [i64; 3] = [7305, 10957, 0]; // 1980, 1970, 2000

/// RTC time as seconds since 2000-01-01, and the epoch it was read in.
fn rtc_now() -> Option<(u64, i64)> {
    let (mut days, mut sod) = (0u32, 0u32);
    if unsafe { wos_rtc_read(&mut days, &mut sod) } != 0 { return None; }
    for off in RTC_EPOCHS {
        let d = days as i64 - off;
        if d < 0 { continue; }
        let s = d as u64 * 86400 + sod as u64;
        let y = from_secs(s).year;
        // 10 years wide: the epochs are >= 10 years apart, so at most one
        // fits (2024..=2040 took a 1970 counter as 1980, 10 years ahead)
        if (2024..=2033).contains(&y) { return Some((s, off)); }
    }
    None
}

fn rtc_set(secs: u64, epoch: i64) -> bool {
    let days = (secs / 86400) as i64 + epoch;
    if !(0..=0xffff).contains(&days) { return false; }
    unsafe { wos_rtc_write(days as u32, (secs % 86400) as u32) == 0 }
}

// ------------------------------------------------------------ the battery

/// Open-circuit Li-ion curve, mV to percent (linear between points).
fn battery_pct(mv: i32) -> u8 {
    const CURVE: [(i32, i32); 9] = [
        (3400, 0), (3500, 5), (3600, 15), (3700, 30), (3800, 50),
        (3900, 65), (4000, 80), (4100, 90), (4200, 100),
    ];
    if mv <= CURVE[0].0 { return 0; }
    for w in CURVE.windows(2) {
        let ((v0, p0), (v1, p1)) = (w[0], w[1]);
        if mv <= v1 { return (p0 + (p1 - p0) * (mv - v0) / (v1 - v0)) as u8; }
    }
    100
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

fn sd_path(path: &str) -> Option<CString> {
    let path = path.strip_prefix("/sdcard")?;
    if !path.is_empty() && !path.starts_with('/') { return None; }
    if path.split('/').any(|s| s == ".." || s == ".") { return None; }
    CString::new(if path.is_empty() { "/" } else { path }).ok()
}

fn fs_result(result: i32) -> Result<(), &'static str> {
    match result {
        0 => Ok(()), 1 | 2 => Err("SD card I/O failed. A partial operation may remain."),
        3 => Err("No SD card is mounted."), 4 | 5 => Err("File or folder not found."),
        6 => Err("That file name is not valid."), 7 => Err("Operation denied: storage may be full or the folder too deep."),
        8 => Err("That name already exists. Choose another name."),
        10 => Err("The SD card is write protected."), 13 => Err("The card does not contain a supported filesystem."),
        _ => Err("The storage operation could not be completed."),
    }
}

extern "C" fn sd_entry(ctx: *mut core::ffi::c_void, name: *const core::ffi::c_char, dir: u32, size: u32) {
    unsafe {
        let entries = &mut *(ctx as *mut Vec<DirEntry>);
        if entries.len() >= 4096 { return; }
        let name = core::ffi::CStr::from_ptr(name).to_string_lossy().into_owned();
        entries.push(DirEntry { name, dir: dir != 0, size });
    }
}

struct RamPhone {
    now: u32,
    /// Wall seconds at timer ms 0.
    base_s: u64,
    usb: UsbMode,
    contacts: Vec<Contact>,
    prefs: Option<Vec<u8>>,
    last_list_result: Cell<i32>,
    /// RTC epoch in use (days to 2000-01-01); None if the RTC is unreadable.
    rtc_epoch: Option<i64>,
    /// Last battery reading: (timer ms, smoothed mV or -1, charger present).
    batt: Cell<(u32, i32, bool)>,
    /// Timer ms at which the vibration motor is switched off (0 = it is off).
    vibrate_until: u32,
}

/// The motor never runs longer than this in one go.
const VIBRATE_MAX_MS: u32 = 3000;

impl RamPhone {
    /// Called every frame: stop the motor when its time is up.
    fn vibrate_poll(&mut self) {
        if self.vibrate_until != 0 && self.now.wrapping_sub(self.vibrate_until) < 0x8000_0000 {
            self.vibrate_until = 0;
            unsafe { weaver_vibrate_set(0) };
        }
    }
}

impl Platform for RamPhone {
    fn wall(&self) -> WallTime {
        from_secs(self.base_s + self.now as u64 / 1000)
    }
    fn battery(&self) -> Battery {
        // The ADC takes a few ms; sample every 10 s, smooth out load spikes.
        let (at, mv, chg) = self.batt.get();
        let fresh = at != 0 && self.now.wrapping_sub(at) < 10_000;
        let (mv, chg) = if fresh { (mv, chg) } else {
            let m = unsafe { wos_battery_mv() };
            let c = unsafe { wos_charger_present() } != 0;
            let m = if m < 0 { -1 } else if mv < 0 || c != chg { m } else { (mv * 3 + m) / 4 };
            self.batt.set((self.now.max(1), m, c));
            (m, c)
        };
        Battery { pct: if mv < 0 { None } else { Some(battery_pct(mv)) }, charging: chg }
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
    fn flashlight(&self) -> Option<bool> {
        Some(unsafe { weaver_torch_get() != 0 })
    }
    fn set_flashlight(&mut self, on: bool) -> bool {
        let ok = unsafe { weaver_torch_set(on as i32) != 0 };
        log(if ok { if on { "WeaverOS: flashlight ON" } else { "WeaverOS: flashlight OFF" } } else { "WeaverOS: flashlight readback failed" });
        ok
    }
    fn vibrate(&mut self, ms: u32) -> bool {
        if ms == 0 {
            self.vibrate_until = 0;
            return unsafe { weaver_vibrate_set(0) } != 0;
        }
        // Strongest step, as stock uses for its alerts; bounded in time.
        self.vibrate_until = self.now.wrapping_add(ms.min(VIBRATE_MAX_MS)) | 1;
        unsafe { weaver_vibrate_set(7) != 0 }
    }
    fn set_key_light(&mut self, level: u8) -> bool {
        unsafe { weaver_keylight_set(level.min(15) as i32) != 0 }
    }
    fn play_sound(&mut self, _sound: wp_shell::sound::Sound) -> bool {
        // The RAM system layer does not initialise the audio hardware.
        false
    }
    fn stop_sound(&mut self) {}
    fn dial(&mut self, _number: &str) -> bool {
        log("WeaverOS: dial unavailable (RAM mode has no modem)");
        false
    }
    fn answer_call(&mut self) -> bool {
        log("WeaverOS: answer_call unavailable (MOCOR modem drivers are required in this build)");
        false
    }
    fn hangup_call(&mut self) -> bool {
        log("WeaverOS: hangup_call unavailable (MOCOR modem drivers are required in this build)");
        false
    }
    fn send_dtmf(&mut self, _digit: char) -> bool {
        log("WeaverOS: send_dtmf unavailable (MOCOR modem drivers are required in this build)");
        false
    }
    fn fm_freq(&self) -> Option<u32> {
        None
    }
    fn set_fm_freq(&mut self, _khz: u32) -> bool {
        // Called on each tuning key press, not per frame; one line each.
        log("WeaverOS: FM unavailable (RAM mode has no FM driver)");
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
        self.read_file_prefix("/sdcard/.weaveros/prefs.txt", 16384).or_else(|| self.prefs.clone())
    }
    fn save_prefs(&mut self, data: &[u8]) -> bool {
        // Keep a RAM fallback if no writable card is present.
        self.prefs = Some(data.to_vec());
        let _ = self.create_dir("/sdcard/.weaveros");
        self.write_file("/sdcard/.weaveros/prefs.txt", data, true).is_ok() || self.prefs.is_some()
    }
    fn apply_prefs(&mut self, _p: &Prefs) {}
    fn set_wall(&mut self, w: WallTime) -> bool {
        let secs = to_secs(&w);
        self.base_s = secs.saturating_sub(self.now as u64 / 1000);
        update_fat_time(w);
        // Keep the time across reboots (and for the stock OS) in the PMIC RTC.
        match self.rtc_epoch {
            Some(e) => rtc_set(secs, e),
            None => { let ok = rtc_set(secs, RTC_EPOCHS[0]); if ok { self.rtc_epoch = Some(RTC_EPOCHS[0]); } ok }
        };
        true
    }
    fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            model: String::from("itel IT9220"),
            imei: Vec::new(),
            sims: alloc::vec![SimInfo { slot: 0, present: false, operator: None, number: None }],
            storage_total_kb: match unsafe { wos_storage_capacity_kb() } { 0 => None, n => Some(n) },
            storage_free_kb: match unsafe { wos_storage_free_kb() } { 0 => None, n => Some(n) },
            ram_kb: Some(65536),
            base: String::from("RAM mode (no modem)"),
            network: String::new(),
        }
    }
    fn stk_menu(&mut self, _slot: u8) -> Option<StkPage> {
        None
    }
    fn stk_respond(&mut self, _slot: u8, _r: StkResponse) -> StkPage {
        StkPage::End
    }
    fn list_dir(&self, path: &str) -> Vec<DirEntry> {
        if let Some(path) = sd_path(path) {
            if path.as_bytes() == b"/" { unsafe { wos_storage_retry(); } }
            let mut entries: Vec<DirEntry> = Vec::new();
            let result = unsafe { wos_storage_list(path.as_ptr(), sd_entry, &mut entries as *mut _ as *mut core::ffi::c_void) };
            self.last_list_result.set(result);
            return entries;
        }
        let dir = path.trim_end_matches('/');
        let mut out: Vec<DirEntry> = Vec::new();
        if dir.is_empty() { out.push(DirEntry { name: String::from("sdcard"), dir: true, size: 0 }); }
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
        if sd_path(path).is_some() { return self.read_file_prefix(path, wp_shell::file::TEXT_LIMIT); }
        FILES.iter().find(|(p, _)| *p == path).map(|(_, d)| d.to_vec())
    }
    fn storage_error(&self, path: &str) -> Option<String> {
        if sd_path(path).is_some() {
            let mounted = unsafe { wos_storage_status() };
            let listed = self.last_list_result.get();
            let msg = fs_result(if mounted != 0 { mounted } else if listed < 0 { -listed } else { 0 }).err()?;
            if mounted == 0 { return Some(String::from(msg)); }
            // Not mounted: add what the card reader saw, for a photo.
            let diag = unsafe { core::ffi::CStr::from_ptr(wos_storage_diag()) }.to_string_lossy();
            Some(alloc::format!("{msg} ({diag})"))
        }
        else { None }
    }
    fn read_file_prefix(&self, path: &str, limit: usize) -> Option<Vec<u8>> {
        if let Some(path) = sd_path(path) {
            let size = unsafe { wos_storage_size(path.as_ptr()) };
            if size < 0 { return None; }
            let mut data = alloc::vec![0; (size as usize).min(limit)];
            let n = unsafe { wos_storage_read(path.as_ptr(), 0, data.as_mut_ptr(), data.len() as u32) };
            if n < 0 { return None; }
            data.truncate(n as usize);
            return Some(data);
        }
        FILES.iter().find(|(p, _)| *p == path).map(|(_, d)| d[..d.len().min(limit)].to_vec())
    }
    fn create_dir(&mut self, path: &str) -> Result<(), &'static str> {
        let path = sd_path(path).ok_or("Built-in files are read only. Use /sdcard.")?;
        fs_result(unsafe { wos_storage_mkdir(path.as_ptr()) })
    }
    fn write_file(&mut self, path: &str, data: &[u8], overwrite: bool) -> Result<(), &'static str> {
        let path = sd_path(path).ok_or("Built-in files are read only. Use /sdcard.")?;
        fs_result(unsafe { wos_storage_write(path.as_ptr(), data.as_ptr(), data.len() as u32, overwrite as i32) })
    }
    fn copy_file(&mut self, from: &str, to: &str, move_file: bool) -> Result<(), &'static str> {
        let from = sd_path(from).ok_or("Choose a source on /sdcard.")?;
        let to = sd_path(to).ok_or("Choose a destination on /sdcard.")?;
        fs_result(unsafe { wos_storage_copy(from.as_ptr(), to.as_ptr(), move_file as i32) })
    }
    fn remove_file(&mut self, path: &str) -> Result<(), &'static str> {
        let path = sd_path(path).ok_or("Built-in files are read only.")?;
        fs_result(unsafe { wos_storage_remove(path.as_ptr()) })
    }
    fn load_image(&self, path: &str) -> Result<wp_shell::Picture, &'static str> {
        let b = self.read_file_prefix(path, 4 * 1024 * 1024).ok_or("Could not read image from storage.")?;
        if b.starts_with(b"\xff\xd8") {
            const MAX_PIXELS: usize = 480 * 480;
            let mut pixels = alloc::vec![0u16; MAX_PIXELS];
            let mut width = 0u32;
            let mut height = 0u32;
            let code = unsafe {
                weaver_jpeg_decode(
                    b.as_ptr(),
                    b.len() as u32,
                    pixels.as_mut_ptr(),
                    MAX_PIXELS as u32,
                    &mut width,
                    &mut height,
                )
            };
            match code {
                0 => {
                    let total = (width as usize) * (height as usize);
                    pixels.truncate(total);
                    Ok(wp_shell::Picture { width, height, pixels })
                }
                2 => Err("Progressive or unusual JPEG is not supported in this build."),
                3 => Err("Image dimensions exceed 16 megapixels."),
                4 => Err("Decoded image is too large for the RAM buffer."),
                _ => Err("Unsupported or damaged JPEG image."),
            }
        } else {
            wp_shell::file::decode_bmp(&b)
        }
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

/// FAT timestamps use the same clock as the phone UI (build time plus
/// elapsed hardware ticks until the RTC integration is available).
#[no_mangle]
pub extern "C" fn wos_fat_time() -> u32 {
    FAT_TIME.load(Ordering::Relaxed)
}

static FAT_TIME: AtomicU32 = AtomicU32::new((1 << 21) | (1 << 16));
fn update_fat_time(w: WallTime) {
    FAT_TIME.store(fat_time(w), Ordering::Relaxed);
}
fn fat_time(w: WallTime) -> u32 {
    ((w.year.clamp(1980, 2107) as u32 - 1980) << 25) | ((w.month as u32) << 21)
        | ((w.day as u32) << 16) | ((w.hour as u32) << 11) | ((w.minute as u32) << 5) | (w.second as u32 / 2)
}

/// Set everything up; returns the 240x320 RGB565 framebuffer to show.
#[no_mangle]
pub extern "C" fn wos_init(now: u32) -> *mut u16 {
    wp_shell::script::set_mem_probe(heap_used);
    // The PMIC RTC keeps running across reboots; the build time is only a
    // fallback when it is unreadable or was never set.
    let rtc = rtc_now();
    let start = rtc.map(|(s, _)| s).unwrap_or_else(|| to_secs(&build_time()));
    update_fat_time(from_secs(start));
    let base_s = start.saturating_sub(now as u64 / 1000);
    log(if rtc.is_some() { "WeaverOS: clock from the PMIC RTC" } else { "WeaverOS: RTC unreadable, clock from build time" });
    let mut o = Box::new(Os {
        shell: Shell::new(),
        fb: Framebuffer::new(),
        phone: RamPhone {
            now,
            base_s,
            usb: UsbMode::Charge,
            contacts: alloc::vec![Contact { name: String::from("Youssef"), number: String::from("+201029914996"), is_sim: false }],
            prefs: None,
            last_list_result: Cell::new(0),
            rtc_epoch: rtc.map(|(_, e)| e),
            batt: Cell::new((0, -1, false)),
            vibrate_until: 0,
        },
    });
    let p = o.fb.px.as_mut_ptr();
    FB_PTR.store(p as usize as u32, Ordering::Relaxed);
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
    update_fat_time(o.phone.wall());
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
    o.phone.vibrate_poll();
    update_fat_time(o.phone.wall());
    let f = o.shell.frame(now, &mut o.fb, &mut o.phone);
    // While the motor runs, keep the frame rate so it stops on time.
    let ticking = f.animating || o.phone.vibrate_until != 0;
    (f.changed as u32) | (ticking as u32) << 1 | (o.shell.is_asleep() as u32) << 2
}

#[no_mangle]
pub extern "C" fn wos_fps() -> u32 {
    os().shell.fps()
}
