//! WeaverOS for MOCOR UserImg (Stage 1).
//!
//! Code and rodata are demand-paged and read-only.
//! All writable state lives on the heap in WeaverState allocated by SCI_ALLOC_APP.
//! Zero mutable statics in the ELF.

#![no_std]

extern crate alloc;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::alloc::{GlobalAlloc, Layout};

use wp_living::Framebuffer;
use wp_shell::prefs::Prefs;
use wp_shell::{
    Battery, CallEntry, CallPhase, Contact, DeviceInfo, DirEntry, Key, MediaInfo, MediaState, Picture, Platform,
    Shell, SimInfo, StkPage, StkResponse, UsbMode, WallTime,
};

pub mod call_state;
pub mod services;
pub mod sms_codec;

extern "C" {
    fn malloc(n: usize) -> *mut u8;
    fn free(p: *mut u8);
    fn wos_c_log(p: *const u8, n: usize);
    fn wos_text_size_slot() -> *mut usize;
    fn wos_c_fault(p: *const u8, n: usize);
    fn wos_census_text(buf: *mut u8, cap: usize) -> usize;
}

// ------------------------------------------------------------ allocator

struct CAlloc;

unsafe impl GlobalAlloc for CAlloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        // SCI_MallocEx returns only four-byte alignment (stock metadata
        // adds 36 bytes). Rust's u64/f64 layouts require eight bytes.
        let p = if l.align() <= 4 {
            malloc(l.size().max(1))
        } else {
            let raw = malloc(l.size() + l.align() + 4);
            if raw.is_null() {
                core::ptr::null_mut()
            } else {
                let p = ((raw as usize + 4 + l.align() - 1) & !(l.align() - 1)) as *mut u8;
                *(p as *mut *mut u8).sub(1) = raw;
                p
            }
        };
        // A null here would otherwise reach Rust's default alloc-error handler,
        // which aborts silently (a bare reboot). Report it on the LCD instead.
        if p.is_null() {
            let msg = b"WEAVEROS OUT OF MEMORY";
            wos_c_fault(msg.as_ptr(), msg.len());
            loop {
                core::hint::spin_loop();
            }
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if l.align() <= 4 {
            free(p)
        } else {
            free(*(p as *mut *mut u8).sub(1))
        }
    }
}

#[global_allocator]
static ALLOC: CAlloc = CAlloc;

/// Largest file read into memory at once (one stock heap block).
const SD_READ_LIMIT: usize = 192 * 1024;

/// "/sdcard/a/b" -> "E:\\a\\b" as NUL-terminated UTF-16, the stock file
/// system's form. Stock mounts the card as E: during its own start-up.
fn sd_path(path: &str) -> Option<Vec<u16>> {
    let rest = path.strip_prefix("/sdcard")?;
    if !rest.is_empty() && !rest.starts_with('/') {
        return None;
    }
    let rest = rest.trim_end_matches('/');
    if rest.split('/').any(|s| s == ".." || s == ".") || rest.contains(['\\', ':', '*', '?']) || rest.len() > 240 {
        return None;
    }
    let mut out: Vec<u16> = alloc::vec![b'E' as u16, b':' as u16];
    out.extend(rest.encode_utf16().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }));
    out.push(0);
    Some(out)
}

fn fs_result(code: i32) -> Result<(), &'static str> {
    match code {
        0 => Ok(()),
        8 => Err("That name already exists. Choose another name."),
        _ => Err("The SD card refused: no card, card full, or a folder that is not empty."),
    }
}

fn log(s: &str) {
    unsafe { wos_c_log(s.as_ptr(), s.len()) }
}

/// Fixed sink so the panic handler never allocates: a panic may itself be an
/// allocation failure, and re-entering the allocator would double-fault.
struct FaultBuf {
    buf: [u8; 200],
    len: usize,
}
impl core::fmt::Write for FaultBuf {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        for &b in s.as_bytes() {
            if self.len < self.buf.len() {
                self.buf[self.len] = b;
                self.len += 1;
            }
        }
        Ok(())
    }
}

#[panic_handler]
fn panic(info: &core::panic::PanicInfo) -> ! {
    use core::fmt::Write;
    let mut fb = FaultBuf { buf: [0u8; 200], len: 0 };
    let _ = write!(fb, "{}", info);
    // Hand the message to C, which paints "WEAVEROS PANIC <file:line>" on the
    // LCD and holds it, instead of a silent reboot.
    unsafe { wos_c_fault(fb.buf.as_ptr(), fb.len) };
    loop {
        core::hint::spin_loop();
    }
}

#[no_mangle]
pub extern "C" fn rust_eh_personality() -> ! {
    halt_unwind()
}
#[no_mangle]
pub extern "C" fn _Unwind_Resume(_exception: *mut core::ffi::c_void) -> ! {
    halt_unwind()
}
fn halt_unwind() -> ! {
    log("FATAL: unwind in userimg blob");
    loop {
        core::hint::spin_loop();
    }
}

#[no_mangle]
pub extern "C" fn wp_text_size_slot() -> *mut usize {
    unsafe { wos_text_size_slot() }
}

// ------------------------------------------------------------ time

fn to_secs(w: &WallTime) -> u64 {
    wp_shell::epoch_min(w) as u64 * 60 + w.second as u64
}

fn from_secs(s: u64) -> WallTime {
    let days = (s / 86400) as i64;
    let sod = (s % 86400) as u32;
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
        weekday: ((days + 5).rem_euclid(7)) as u8,
        hour: (sod / 3600) as u8,
        minute: ((sod % 3600) / 60) as u8,
        second: (sod % 60) as u8,
    }
}

fn default_build_time() -> WallTime {
    WallTime {
        year: 2026,
        month: 11,
        day: 6,
        weekday: 5,
        hour: 15,
        minute: 0,
        second: 0,
    }
}

// ------------------------------------------------------------ MocorPhone

pub struct MocorPhone {
    pub now: u32,
    pub base_s: u64,
    pub contacts: Vec<Contact>,
    pub prefs: Option<Vec<u8>>,
    pub call_phase: CallPhase,
    pub active_call_number: Option<String>,
    /// The SIM slot in use (0 or 1): the first one stock reports ready.
    pub sim: u32,
    /// Tick since which stock has reported "no call" while WeaverOS still
    /// believes there is one (0 = not the case). See `sync_call`.
    pub call_gone_at: u32,
    /// Tick of the last check against stock's call state.
    pub call_sync_at: u32,
    /// Tick at which a signal last ended a call (0 = never). For a moment
    /// after it stock's table may still show that call.
    pub call_ended_at: u32,
    pub fm_power: bool,
    pub fm_khz: Option<u32>,
    pub fm_muted: bool,
    /// Radio status from the stock phone app, refreshed every second.
    pub radio: services::RadioStatus,
    pub operator: Option<String>,
    pub radio_at: u32,
    pub name_at: u32,
    /// Received messages this boot, oldest first (stock keeps its own copy).
    pub inbox: Vec<wp_shell::platform::SmsMessage>,
    pub sms_ref: u8,
    pub batt: Option<(u8, bool)>,
    /// pin_num from the SIM's last PIN request (0xA10D +0x10).
    pub pin_num: u32,
    /// Why the last HTTP request could not start (0 = it did).
    pub http_start_err: u32,
    /// Tick at which the vibration motor is switched off (0 = it is off).
    pub vibrate_until: u32,
    /// Sound is new on the phone: nothing plays until Settings > Hardware
    /// test > Sound has been tried in this boot, so an audio fault cannot
    /// hit every key press or an incoming call.
    pub sound_armed: bool,
    /// The sound being played as a run of plain tones: (sound, start tick,
    /// ms into it at which the next note starts).
    pub tune: Option<(wp_shell::sound::Sound, u32, u32)>,
    /// Microphone recording in progress: the service handle and the file
    /// name it was given (kept alive until the recording stops).
    pub recording: Option<(u32, Vec<u16>)>,
    /// Result of the last SD folder listing (entries, or -1).
    pub last_list_result: core::cell::Cell<i32>,
}

impl MocorPhone {
    /// Read the stock phone app's radio state (cheap getters) once a second,
    /// and the operator name (a heavier stock call) every 5 s.
    /// Play the next note of the current sound when it is due. Called on
    /// every tick (40 ms). False when the audio service refused the note.
    fn tune_poll(&mut self) -> bool {
        use wp_shell::sound::SoundKind;
        let Some((sound, start, next)) = self.tune else { return true };
        let t = self.now.wrapping_sub(start);
        if t < next {
            return true;
        }
        match sound.lead_note(t) {
            Some((hz, left)) => {
                self.tune = Some((sound, start, t + left));
                services::tone(hz, left, sound.volume as u32)
            }
            None if t < sound.duration_ms() => true, // the pause after the notes
            None if sound.kind == SoundKind::Alarm => {
                self.tune = Some((sound, self.now, 0)); // alarms repeat until stopped
                true
            }
            None => {
                self.tune = None;
                true
            }
        }
    }

    fn refresh_radio(&mut self) {
        if self.radio_at != 0 && self.now.wrapping_sub(self.radio_at) < 1000 {
            return;
        }
        self.radio_at = self.now | 1;
        // Use the slot that holds a ready SIM (the stock dialer does the
        // same); calls, SMS and the status bar all follow it.
        let sim = services::pick_sim(services::sim_ok());
        if sim != self.sim {
            self.sim = sim;
            self.operator = None;
            log(if sim == 0 { "WeaverOS: using SIM 1" } else { "WeaverOS: using SIM 2" });
        }
        self.radio = services::radio_status(self.sim);
        self.batt = services::battery();
        // The kernel clock is the phone's real (RTC-backed) time.
        if let Some(c) = services::clock() {
            let w = WallTime {
                year: c[0] as u16,
                month: c[1] as u8,
                day: c[2] as u8,
                weekday: 0,
                hour: c[3] as u8,
                minute: c[4] as u8,
                second: c[5] as u8,
            };
            self.base_s = to_secs(&w).saturating_sub(self.now as u64 / 1000);
        }
        if self.radio.registered() {
            if self.operator.is_none() || self.now.wrapping_sub(self.name_at) >= 5000 {
                self.name_at = self.now | 1;
                self.operator = services::network_name(self.sim);
            }
        } else {
            self.operator = None;
        }
    }
}

impl Platform for MocorPhone {
    fn wall(&self) -> WallTime {
        from_secs(self.base_s + self.now as u64 / 1000)
    }
    fn battery(&self) -> Battery {
        match self.batt {
            Some((pct, charging)) => Battery { pct: Some(pct), charging },
            None => Battery { pct: None, charging: false },
        }
    }
    fn submit_sim_pin(&mut self, pin: &str, new_pin: Option<&str>) -> bool {
        services::sim_pin(0, self.pin_num, pin, new_pin)
    }
    fn power_off(&mut self) -> bool {
        services::power_down(false);
        false
    }
    fn restart(&mut self) -> bool {
        services::power_down(true);
        false
    }
    fn signal(&self) -> Option<u8> {
        // The shell draws 0..4 bars; stock keeps 0..5.
        if self.radio.ps_ready { Some(((self.radio.bars as u32 * 4 + 4) / 5) as u8) } else { None }
    }
    fn operator(&self) -> Option<String> {
        if self.radio.registered() {
            self.operator.clone().or_else(|| Some(String::from("Network")))
        } else if self.radio.sim == 7 {
            Some(String::from("No SIM"))
        } else if self.radio.emergency_only() {
            Some(String::from("Emergency calls only"))
        } else if self.radio.ps_ready {
            Some(String::from("Searching..."))
        } else {
            None
        }
    }
    fn usb_mode(&self) -> UsbMode {
        UsbMode::Charge
    }
    fn set_usb_mode(&mut self, _m: UsbMode) -> bool {
        false
    }
    fn set_brightness(&mut self, _pct: u8) {}
    fn flashlight(&self) -> Option<bool> {
        Some(services::torch_get())
    }
    fn set_flashlight(&mut self, on: bool) -> bool {
        services::torch_set(on)
    }
    fn play_sound(&mut self, sound: wp_shell::sound::Sound) -> bool {
        use wp_shell::sound::SoundKind;
        // The recorder holds the audio path; a tone would end the recording.
        if !self.sound_armed || self.recording.is_some() {
            return false;
        }
        if sound.kind == SoundKind::Keypad {
            // A key click never interrupts a ringtone or an alarm.
            return self.tune.is_some()
                || sound.lead_note(0).is_some_and(|(hz, ms)| services::tone(hz, ms, sound.volume as u32));
        }
        self.tune = Some((sound, self.now, 0));
        if !self.tune_poll() {
            self.tune = None;
            return false;
        }
        true
    }
    fn sound_test(&mut self, sound: wp_shell::sound::Sound) -> bool {
        self.sound_armed = true;
        self.play_sound(sound)
    }
    fn stop_sound(&mut self) {
        if self.tune.take().is_some() {
            services::tone_stop();
        }
    }
    fn record_start(&mut self, path: &str) -> bool {
        let Some(name) = sd_path(path) else { return false };
        if self.recording.is_some() {
            return false;
        }
        self.stop_sound();
        let _ = services::fs_remove(&name); // the recorder wants a new file
        match services::rec_start(&name) {
            0 => false,
            h => {
                self.recording = Some((h, name));
                true
            }
        }
    }
    fn record_stop(&mut self) {
        if let Some((h, _name)) = self.recording.take() {
            services::rec_stop(h);
        }
    }
    fn dial(&mut self, number: &str) -> bool {
        if self.call_phase != CallPhase::Idle || services::stock_call() != services::StockCall::None {
            log("WeaverOS: dial refused, a call exists");
            return false;
        }
        // A ready SIM: dial on it. None: let stock pick, as its own dialer
        // does (an emergency number still goes out without a SIM).
        let ok = services::sim_ok();
        let sim = if ok[0] || ok[1] { services::pick_sim(ok) } else { services::SIM_AUTO };
        if services::make_call(sim, number) {
            self.active_call_number = Some(String::from(number));
            self.call_phase = CallPhase::Dialing;
            self.call_gone_at = 0;
            let mut msg = String::from("WeaverOS: Dialing ");
            msg.push_str(number);
            log(&msg);
            true
        } else {
            log("WeaverOS: stock refused the dial");
            false
        }
    }
    fn answer_call(&mut self) -> bool {
        if self.call_phase == CallPhase::Incoming && services::answer_call() {
            log("WeaverOS: Answer requested");
            true
        } else {
            false
        }
    }
    fn hangup_call(&mut self) -> bool {
        let cause = if self.call_phase == CallPhase::Incoming {
            services::CAUSE_USER_BUSY
        } else {
            services::CAUSE_NORMAL_CLEARING
        };
        if self.call_phase == CallPhase::Idle {
            return false;
        }
        if services::stock_call() == services::StockCall::None {
            // Stock has no call (it refused the dial, or the call ended and
            // the signal was missed): nothing to release, the call is over.
            self.call_phase = CallPhase::Idle;
            self.active_call_number = None;
            self.call_gone_at = 0;
            log("WeaverOS: hangup, stock has no call");
            return true;
        }
        if !services::hangup_call(cause) {
            log("WeaverOS: stock refused the hangup");
            return false;
        }
        // The modem indication confirms release; a queued request is not an ended call.
        log("WeaverOS: Hangup requested");
        true
    }
    fn send_dtmf(&mut self, digit: char) -> bool {
        self.call_phase == CallPhase::Active && services::send_dtmf(digit)
    }
    fn call_phase(&self) -> Option<CallPhase> {
        Some(self.call_phase)
    }
    fn set_call_mute(&mut self, on: bool) -> bool {
        services::set_mic_mute(on)
    }
    fn set_speaker(&mut self, on: bool) -> bool {
        // Stock's own audio-device switch (what its H-Free softkey calls).
        self.call_phase != CallPhase::Idle && services::set_speaker(on)
    }
    fn fm_freq(&self) -> Option<u32> {
        if self.fm_power {
            self.fm_khz
        } else {
            None
        }
    }
    fn set_fm_freq(&mut self, khz: u32) -> bool {
        if services::fm_tune_khz(khz) {
            self.fm_khz = Some(khz);
            true
        } else {
            false
        }
    }
    fn set_fm_power(&mut self, on: bool) -> bool {
        if on {
            if services::fm_open() {
                self.fm_power = true;
                if let Some(f) = self.fm_khz {
                    services::fm_tune_khz(f);
                }
                true
            } else {
                false
            }
        } else {
            services::fm_play_stop();
            services::fm_close();
            self.fm_power = false;
            true
        }
    }
    fn set_fm_mute(&mut self, on: bool) -> bool {
        self.fm_muted = on;
        services::fm_set_mute(on)
    }
    fn fm_signal(&self) -> Option<(u8, bool)> {
        if self.fm_power {
            Some((4, true))
        } else {
            None
        }
    }
    fn send_sms(&mut self, number: &str, text: &str) -> bool {
        self.sms_ref = self.sms_ref.wrapping_add(1);
        match services::send_sms(self.sim, number, text, self.sms_ref) {
            Ok(parts) => {
                let mut m = String::from("WeaverOS: SMS queued, parts ");
                let _ = core::fmt::write(&mut m, format_args!("{}", parts));
                log(&m);
                true
            }
            Err(e) => {
                log(e);
                false
            }
        }
    }
    fn messages(&self) -> Vec<wp_shell::platform::SmsMessage> {
        self.inbox.clone()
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
        self.prefs = Some(data.to_vec());
        true
    }
    fn apply_prefs(&mut self, _p: &Prefs) {}
    fn set_wall(&mut self, w: WallTime) -> bool {
        self.base_s = to_secs(&w).saturating_sub(self.now as u64 / 1000);
        services::set_clock([
            w.year as u32,
            w.month as u32,
            w.day as u32,
            w.hour as u32,
            w.minute as u32,
            w.second as u32,
        ])
    }
    fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            model: String::from("itel IT9220"),
            imei: Vec::new(),
            sims: alloc::vec![SimInfo { slot: 0, present: true, operator: Some(String::from("Vodafone EG")), number: Some(String::from("+201029914996")) }],
            storage_total_kb: None,
            storage_free_kb: None,
            ram_kb: Some(65536),
            base: String::from("WeaverOS UserImg Stage 2"),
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
        let dir = path.trim_end_matches('/');
        if dir.is_empty() {
            return alloc::vec![DirEntry { name: String::from("sdcard"), dir: true, size: 0 }];
        }
        let Some(mut pattern) = sd_path(dir) else { return Vec::new() };
        pattern.pop(); // the NUL
        pattern.extend_from_slice(&[b'\\' as u16, b'*' as u16, 0]);
        let mut entries: Vec<DirEntry> = Vec::new();
        let n = services::fs_list(&pattern, &mut entries);
        self.last_list_result.set(n);
        entries
    }
    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        self.read_file_prefix(path, SD_READ_LIMIT)
    }
    fn storage_error(&self, path: &str) -> Option<String> {
        sd_path(path)?;
        if self.last_list_result.get() < 0 {
            Some(String::from("Nothing here: no SD card, or the folder is empty or missing."))
        } else {
            None
        }
    }
    fn read_file_prefix(&self, path: &str, limit: usize) -> Option<Vec<u8>> {
        let path = sd_path(path)?;
        let size = services::fs_size(&path)?;
        // One stock heap block: a huge file must not exhaust it.
        let mut data = alloc::vec![0u8; size.min(limit).min(SD_READ_LIMIT)];
        let n = services::fs_read(&path, &mut data)?;
        data.truncate(n);
        Some(data)
    }
    fn create_dir(&mut self, path: &str) -> Result<(), &'static str> {
        let path = sd_path(path).ok_or("Use a folder on /sdcard.")?;
        fs_result(services::fs_mkdir(&path))
    }
    fn write_file(&mut self, path: &str, data: &[u8], overwrite: bool) -> Result<(), &'static str> {
        let path = sd_path(path).ok_or("Use a folder on /sdcard.")?;
        fs_result(services::fs_write(&path, data, overwrite))
    }
    fn copy_file(&mut self, from: &str, to: &str, move_file: bool) -> Result<(), &'static str> {
        let src = sd_path(from).ok_or("Choose a source on /sdcard.")?;
        let dst = sd_path(to).ok_or("Choose a destination on /sdcard.")?;
        let size = services::fs_size(&src).ok_or("Only single files can be copied in this build.")?;
        if size > SD_READ_LIMIT {
            return Err("That file is too large to copy in this build.");
        }
        let mut data = alloc::vec![0u8; size];
        let n = services::fs_read(&src, &mut data).ok_or("SD card read failed.")?;
        data.truncate(n);
        fs_result(services::fs_write(&dst, &data, false))?;
        if move_file {
            fs_result(services::fs_remove(&src))?;
        }
        Ok(())
    }
    fn remove_file(&mut self, path: &str) -> Result<(), &'static str> {
        let path = sd_path(path).ok_or("Use a file on /sdcard.")?;
        fs_result(services::fs_remove(&path))
    }
    fn load_image(&self, _path: &str) -> Result<Picture, &'static str> {
        Err("Image viewer is not available in Stage 1")
    }
    fn pdf_text(&self, _path: &str) -> Result<String, &'static str> {
        Err("PDF viewer is not available in Stage 1")
    }
    fn document_text(&self, _path: &str) -> Result<String, &'static str> {
        Err("Document viewer is not available in Stage 1")
    }
    fn open_media(&mut self, _path: &str, _video: bool) -> Result<MediaInfo, &'static str> {
        Err("Media player is not available in Stage 1")
    }
    fn media_state(&self) -> MediaState {
        MediaState::default()
    }
    fn pause_media(&mut self, _paused: bool) {}
    fn seek_media(&mut self, _position_ms: u32) -> bool {
        false
    }
    fn media_volume(&mut self, _volume: u8) {}
    fn media_frame(&mut self) -> Option<Picture> {
        None
    }
    fn close_media(&mut self) {}
    fn log(&mut self, msg: &str) {
        log(msg);
    }
    fn vibrate(&mut self, ms: u32) -> bool {
        if ms == 0 {
            self.vibrate_until = 0;
            return services::vibrate_set(0);
        }
        self.vibrate_until = self.now.wrapping_add(ms.min(3000)) | 1;
        services::vibrate_set(7)
    }
    fn set_key_light(&mut self, level: u8) -> bool {
        services::keylight_set(level as u32)
    }
    fn net_link(&self) -> wp_shell::platform::NetLink {
        use wp_shell::platform::NetLink;
        if !services::net_available() {
            return NetLink::Unavailable;
        }
        match services::net_status() {
            (1, _, _) => NetLink::Connecting,
            (2, _, _) => NetLink::Online,
            (3, e, _) => NetLink::Failed(services::net_error(e)),
            _ => NetLink::Off,
        }
    }
    fn net_connect(&mut self) -> bool {
        services::net_available() && services::net_connect()
    }
    fn net_disconnect(&mut self) {
        services::net_disconnect()
    }
    fn http_start(&mut self, req: &wp_shell::platform::HttpRequest) -> bool {
        self.http_start_err = services::http_start(req.url, req.body, req.trust_any_cert, req.max_body);
        self.http_start_err == 0
    }
    fn http_poll(&mut self) -> wp_shell::platform::HttpState {
        use wp_shell::platform::{HttpAnswer, HttpState};
        // A request that never started: say why once.
        if self.http_start_err != 0 {
            let e = core::mem::take(&mut self.http_start_err);
            return HttpState::Failed(String::from(services::net_error(e)));
        }
        let st = services::http_status();
        match st[0] {
            1 => HttpState::Busy(st[2]),
            2 => {
                let body = services::http_take(st[2]);
                HttpState::Done(HttpAnswer {
                    status: st[1].min(999) as u16,
                    body,
                    truncated: st[5] & 2 != 0,
                    untrusted: st[5] & 1 != 0,
                })
            }
            3 => {
                let _ = services::http_take(0);
                let mut msg = String::from(services::net_error(st[3]));
                if st[4] != 0 {
                    use core::fmt::Write;
                    let _ = write!(msg, " (code {})", st[4]);
                }
                HttpState::Failed(msg)
            }
            _ => HttpState::Idle,
        }
    }
    fn http_cancel(&mut self) {
        services::http_cancel()
    }
    fn signal_census(&self) -> Option<String> {
        let mut buf: Vec<u8> = alloc::vec![0u8; 4096];
        let n = unsafe { wos_census_text(buf.as_mut_ptr(), buf.len()) };
        if n == 0 || n > buf.len() {
            return None;
        }
        buf.truncate(n);
        String::from_utf8(buf).ok()
    }
}

// ------------------------------------------------------------ OS container

pub struct Os {
    pub shell: Shell,
    pub fb: Framebuffer,
    pub phone: MocorPhone,
}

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
        0 if code & 0x8000 != 0 => Key::End,
        _ => return None,
    })
}

#[no_mangle]
pub extern "C" fn wos_init(now: u32, fb_ptr: *mut u16) -> *mut Os {
    let base_s = to_secs(&default_build_time()).saturating_sub(now as u64 / 1000);
    let o = Box::new(Os {
        // Render straight into the stock LCD buffer; no 150 KB stock-heap
        // allocation (that is what faulted), and no second back-buffer.
        shell: Shell::new_minimal(),
        fb: unsafe { Framebuffer::from_leaked(fb_ptr) },
        phone: MocorPhone {
            now,
            base_s,
            contacts: alloc::vec![Contact {
                name: String::from("Owner"),
                number: String::from("+201029914996"),
                is_sim: true,
            }],
            prefs: None,
            call_phase: CallPhase::Idle,
            active_call_number: None,
            sim: 0,
            call_gone_at: 0,
            call_sync_at: 0,
            call_ended_at: 0,
            fm_power: false,
            fm_khz: Some(94900),
            fm_muted: false,
            radio: services::RadioStatus::default(),
            operator: None,
            radio_at: 0,
            name_at: 0,
            inbox: Vec::new(),
            sms_ref: 0,
            batt: None,
            pin_num: 1,
            http_start_err: 0,
            vibrate_until: 0,
            sound_armed: false,
            tune: None,
            recording: None,
            last_list_result: core::cell::Cell::new(0),
        },
    });
    log("WeaverOS UserImg: Os initialized");
    Box::into_raw(o)
}

/// The init the bisect image used on the device (and stayed up with): WeaverOS
/// owns its framebuffer and a back-buffer, both from the stock heap. Used by the
/// stable image (stable.c), which copies the frame into the LCD buffer itself.
#[no_mangle]
pub extern "C" fn wos_init_own(now: u32) -> *mut Os {
    let base_s = to_secs(&default_build_time()).saturating_sub(now as u64 / 1000);
    let fb = Framebuffer::new();
    let shell = Shell::new();
    let o = Box::new(Os {
        shell,
        fb,
        phone: MocorPhone {
            now,
            base_s,
            contacts: alloc::vec![Contact {
                name: String::from("Owner"),
                number: String::from("+201029914996"),
                is_sim: true,
            }],
            prefs: None,
            call_phase: CallPhase::Idle,
            active_call_number: None,
            sim: 0,
            call_gone_at: 0,
            call_sync_at: 0,
            call_ended_at: 0,
            fm_power: false,
            fm_khz: Some(94900),
            fm_muted: false,
            radio: services::RadioStatus::default(),
            operator: None,
            radio_at: 0,
            name_at: 0,
            inbox: Vec::new(),
            sms_ref: 0,
            batt: None,
            pin_num: 1,
            http_start_err: 0,
            vibrate_until: 0,
            sound_armed: false,
            tune: None,
            recording: None,
            last_list_result: core::cell::Cell::new(0),
        },
    });
    Box::into_raw(o)
}

/// Every non-key signal the stock UI task receives is shown here first (then
/// forwarded to stock, which keeps the radio state). Returns bit0 = swallow
/// (never, for now), bit1 = WeaverOS wants a redraw. Phase 2 (calls, SMS,
/// network, battery) extends the match.
#[no_mangle]
pub extern "C" fn wos_signal(os_ptr: *mut Os, sig_ptr: *const u8) -> u32 {
    if os_ptr.is_null() || sig_ptr.is_null() {
        return 0;
    }
    let code = unsafe { *(sig_ptr as *const u16) }; // signals are 4-byte aligned
    match code {
        41317 => {
            let _ = wos_incoming_call(os_ptr, sig_ptr);
            2
        }
        41311..=41318 => {
            wos_call_signal(os_ptr, code, sig_ptr);
            2
        }
        // SIM wants its PIN: pin_num u32 at +0x10, blocked (PUK) byte at
        // +0x14, dual_sys at +0x18 (handler 0x88386DCE, window 0x883854C2).
        // Stock still gets it and opens its own (never drawn) PIN window.
        0xa10d => {
            let o = unsafe { &mut *os_ptr };
            let sim = unsafe { *(sig_ptr.add(0x18) as *const u32) };
            if sim == 0 {
                o.phone.pin_num = unsafe { *(sig_ptr.add(0x10) as *const u32) };
                let puk = unsafe { *sig_ptr.add(0x14) } != 0;
                let now = o.phone.now;
                o.shell.sim_pin_needed(puk, &mut o.phone, now);
            }
            2
        }
        // SIM ready (dual_sys at +0x10).
        0xa10e => {
            let o = unsafe { &mut *os_ptr };
            if unsafe { *(sig_ptr.add(0x10) as *const u32) } == 0 {
                o.shell.sim_ready(&mut o.phone);
            }
            2
        }
        // APP_MN_SMS_IND: stock has stored it and keeps handling it.
        0xa1c8 => {
            let o = unsafe { &mut *os_ptr };
            if let Some(m) = services::decode_sms_ind(sig_ptr) {
                let when_min = wp_shell::platform::epoch_min(&o.phone.wall());
                let from = m.from.clone();
                let name = o.phone.contacts.iter().find(|c| c.number == from).map(|c| c.name.clone());
                o.phone.inbox.push(wp_shell::platform::SmsMessage { from: m.from, text: m.text, when_min });
                if o.phone.inbox.len() > 200 {
                    o.phone.inbox.remove(0);
                }
                let now = o.phone.now;
                o.shell.sms_arrived(name.as_deref().unwrap_or(&from), &mut o.phone, now);
            }
            2
        }
        // APP_MN_SEND_SMS_CNF: result u32 at +0x10, 0 = sent.
        0xa1c5 => {
            let o = unsafe { &mut *os_ptr };
            let r = unsafe { *(sig_ptr.add(0x10) as *const u32) };
            o.shell.sys.say(if r == 0 { "Message sent." } else { "Message not sent." });
            2
        }
        _ => 0,
    }
}

#[no_mangle]
pub extern "C" fn wos_incoming_call(os_ptr: *mut Os, sig_ptr: *const u8) -> i32 {
    if os_ptr.is_null() || sig_ptr.is_null() {
        return 0;
    }
    let o = unsafe { &mut *os_ptr };
    let sig_size = unsafe { *(sig_ptr.add(2) as *const u16) } as usize;
    if sig_size < 38 {
        return 0;
    }

    // Already ringing, dialing or in a call: a repeated SETUP_IND must not stack
    // a second ring screen, and a waiting call must not clobber the active
    // call's state (call waiting is not supported yet; stock still sees it).
    if o.phone.call_phase != CallPhase::Idle {
        return 0;
    }

    let raw = unsafe { core::slice::from_raw_parts(sig_ptr, sig_size.min(264)) };
    if !call_state::setup_ind_rings(raw) {
        log("WeaverOS: SETUP_IND that stock does not ring for");
        return 0;
    }
    if let Some(caller) = services::parse_setup_ind(raw) {
        let name = o.phone.contacts.iter()
            .find(|c| c.number == caller.number)
            .map(|c| c.name.clone());

        let mut msg = String::from("WeaverOS: incoming call from ");
        msg.push_str(&caller.number);
        log(&msg);

        o.phone.call_phase = CallPhase::Incoming;
        o.phone.active_call_number = Some(caller.number.clone());
        o.shell.show_incoming_call(caller.number, name, &mut o.phone);
        1
    } else {
        0
    }
}

#[no_mangle]
pub extern "C" fn wos_call_signal(os_ptr: *mut Os, code: u16, _sig_ptr: *const u8) {
    if os_ptr.is_null() {
        return;
    }
    let o = unsafe { &mut *os_ptr };
    match code {
        services::SIGNAL_APP_MN_CALL_START_IND => {
            o.phone.call_phase = CallPhase::Dialing;
            log("WeaverOS: Call start indication");
        }
        services::SIGNAL_APP_MN_ALERTING_IND => {
            o.phone.call_phase = CallPhase::Alerting;
            log("WeaverOS: Call alerting indication");
        }
        services::SIGNAL_APP_MN_SETUP_COMPLETE_IND | services::SIGNAL_APP_MN_CONNECT_CNF => {
            o.phone.call_phase = CallPhase::Active;
            log("WeaverOS: Call connected indication");
        }
        services::SIGNAL_APP_MN_CALL_DISCONNECTED_IND | services::SIGNAL_APP_MN_CALL_ERR_IND => {
            o.phone.call_phase = CallPhase::Idle;
            o.phone.active_call_number = None;
            o.phone.call_gone_at = 0;
            o.phone.call_ended_at = o.phone.now | 1;
            log("WeaverOS: Call disconnected indication");
        }
        _ => {}
    }
}

/// How long stock may report "no call" before WeaverOS drops a call it
/// believes in. A dial reaches stock's call table within one signal
/// round-trip; 4 s is far above that and still short for a person.
const CALL_GONE_MS: u32 = 4000;
/// After a signal ended a call, how long stock's table is not trusted to
/// start a new ringing screen.
const CALL_QUIET_MS: u32 = 1000;

/// Check WeaverOS's idea of the call against stock's call table (four
/// times a second; the getter is a few loads). Signals stay the fast path.
/// This makes the call screens correct even when a signal is missed, when
/// stock refuses a dial, and for an incoming call whose SETUP_IND could not
/// be parsed.
fn sync_call(o: &mut Os) {
    let now = o.phone.now;
    if o.phone.call_sync_at != 0 && now.wrapping_sub(o.phone.call_sync_at) < 250 {
        return;
    }
    o.phone.call_sync_at = now | 1;
    let stock = services::stock_call();
    let before = o.phone.call_phase;
    if before != CallPhase::Idle && stock == services::StockCall::None {
        if o.phone.call_gone_at == 0 {
            o.phone.call_gone_at = now | 1;
        }
    } else {
        o.phone.call_gone_at = 0;
    }
    let gone_for = if o.phone.call_gone_at == 0 { 0 } else { now.wrapping_sub(o.phone.call_gone_at) };
    let after = services::reconcile_call(before, stock, gone_for, CALL_GONE_MS);
    if after == before {
        return;
    }
    // Right after a signal ended a call, do not ring from the table: stock
    // handles that signal after WeaverOS has seen it. (Under emulation stock
    // clears its table in the same pass; one second is caution.)
    if before == CallPhase::Idle
        && o.phone.call_ended_at != 0
        && now.wrapping_sub(o.phone.call_ended_at) < CALL_QUIET_MS
    {
        return;
    }
    o.phone.call_phase = after;
    o.phone.call_gone_at = 0;
    match after {
        CallPhase::Idle => {
            o.phone.active_call_number = None;
            log("WeaverOS: call ended (stock has no call)");
        }
        CallPhase::Incoming => {
            // The signal was missed or unreadable: ring without a number.
            log("WeaverOS: incoming call (from stock's call state)");
            o.phone.active_call_number = None;
            o.shell.show_incoming_call(String::from("Unknown"), None, &mut o.phone);
        }
        _ => log("WeaverOS: call connected (from stock's call state)"),
    }
}

#[no_mangle]
pub extern "C" fn wos_key(os_ptr: *mut Os, code: u32, now: u32) {
    if os_ptr.is_null() {
        return;
    }
    let o = unsafe { &mut *os_ptr };
    o.phone.now = now;
    if let Some(k) = key_of(code) {
        o.shell.key(k, &mut o.phone, now);
    }
}

#[no_mangle]
pub extern "C" fn wos_key_up(os_ptr: *mut Os, code: u32) {
    if os_ptr.is_null() {
        return;
    }
    let o = unsafe { &mut *os_ptr };
    if let Some(k) = key_of(code) {
        o.shell.key_up(k);
    }
}

#[no_mangle]
pub extern "C" fn wos_frame(os_ptr: *mut Os, now: u32) -> u32 {
    if os_ptr.is_null() {
        return 0;
    }
    let o = unsafe { &mut *os_ptr };
    o.phone.now = now;
    o.phone.tune_poll();
    // Stop the vibration motor when its time is up (ticks come every 40 ms).
    if o.phone.vibrate_until != 0 && now.wrapping_sub(o.phone.vibrate_until) < 0x8000_0000 {
        o.phone.vibrate_until = 0;
        services::vibrate_set(0);
    }
    o.phone.refresh_radio();
    sync_call(o);
    let f = o.shell.frame(now, &mut o.fb, &mut o.phone);
    (f.changed as u32) | (f.animating as u32) << 1 | (o.shell.is_asleep() as u32) << 2
}

/// Hand-back to stock: end our tone and close a running recording, since
/// nothing polls them afterwards.
#[no_mangle]
pub extern "C" fn wos_audio_off(os_ptr: *mut Os) {
    if os_ptr.is_null() {
        return;
    }
    let o = unsafe { &mut *os_ptr };
    o.phone.stop_sound();
    o.phone.record_stop();
}

#[no_mangle]
pub extern "C" fn wos_fb_pixels(os_ptr: *mut Os) -> *const u16 {
    if os_ptr.is_null() {
        core::ptr::null()
    } else {
        unsafe { (*os_ptr).fb.px.as_ptr() }
    }
}

#[no_mangle]
pub extern "C" fn wos_fps(os_ptr: *mut Os) -> u32 {
    if os_ptr.is_null() {
        30
    } else {
        unsafe { (*os_ptr).shell.fps() }
    }
}
