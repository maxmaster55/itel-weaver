//! WeaverOS on Linux: run the phone shell (os/shell) as a Linux program.
//!
//!   weaveros [--fb /dev/fb0] [--input /dev/input/event0] [--tty /dev/tty1]
//!            [--root /sdcard] [--prefs /root/weaveros.prefs]
//!            [--contacts /root/contacts.vcf] [--sys /sys] [--rtc /dev/rtc0]
//!            [--pcm /dev/snd/pcmC0D0p]
//!
//! Hardware through the itel kernel drivers: the battery and charger
//! (/sys/class/power_supply), flashlight, keypad light and vibrator
//! (/sys/class/leds), the PMIC RTC (/dev/rtc0, local time like stock), and
//! power off / restart (reboot(2); the PMIC driver does the work). Sound is
//! the shell's synthesized tones on the loudspeaker PCM (audio.rs).
//!
//! With a microSD card, getty-loop passes /sdcard/.weaveros/prefs.txt and
//! /sdcard/.weaveros/contacts.vcf (the bare-metal build's prefs path), so
//! settings and contacts survive power-off.
//!
//! The screen is the itel LCD's fbdev (240x320 RGB565, 480-byte lines): every
//! changed frame is written with pwrite, and the driver pushes it to the
//! panel (ums9117-lcd.c marks the frame dirty on write). The keypad is the
//! ums9117-keypad evdev device, grabbed so nothing else sees its keys. The
//! tty is switched to graphics mode so fbcon stops drawing over us, and
//! back to text on exit.
//!
//! Hold the red key, Power, Terminal: the program exits with status 0 and
//! /bin/getty-loop starts the text shell; `exit` there comes back here.
//!
//! On a PC, point --fb at a plain file and --input at a FIFO of
//! `struct input_event` records (see src/re/linux_gui_check.py).

use std::ffi::c_long;
use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Component, Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use wp_living::{Framebuffer, H, W};
use wp_shell::prefs::Prefs;
use wp_shell::{
    epoch_min, Battery, CallEntry, Contact, DeviceInfo, DirEntry, Key, MediaInfo, MediaState, Picture, Platform, Shell,
    HttpRequest, HttpState, NetLink, StkPage, StkResponse, UsbMode, WallTime,
};

mod audio;
mod net;

// ------------------------------------------------------------ libc bits
// std already links libc; these are the few calls it does not wrap.

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[cfg(not(target_arch = "arm"))]
#[repr(C)]
struct Timespec {
    sec: c_long,
    nsec: c_long,
}

extern "C" {
    fn ioctl(fd: i32, req: std::ffi::c_ulong, ...) -> i32;
    fn poll(fds: *mut PollFd, n: std::ffi::c_ulong, timeout: i32) -> i32;
    #[cfg(not(target_arch = "arm"))]
    fn clock_settime(clk: i32, ts: *const Timespec) -> i32;
    #[cfg(target_arch = "arm")]
    fn syscall(n: c_long, ...) -> c_long;
    fn sync();
    fn reboot(cmd: i32) -> i32;
}

/// struct rtc_time (linux/rtc.h): nine ints, tm-style.
#[repr(C)]
#[derive(Default)]
struct RtcTime {
    sec: i32,
    min: i32,
    hour: i32,
    mday: i32,
    mon: i32,  // 0..=11
    year: i32, // since 1900
    wday: i32,
    yday: i32,
    isdst: i32,
}
const RTC_RD_TIME: std::ffi::c_ulong = 0x8024_7009; // _IOR('p', 0x09, struct rtc_time)
const RTC_SET_TIME: std::ffi::c_ulong = 0x4024_700a; // _IOW('p', 0x0a, struct rtc_time)
const REBOOT_POWER_OFF: i32 = 0x4321_fedc_u32 as i32;
const REBOOT_RESTART: i32 = 0x0123_4567;

/// The motor never runs longer than this in one go (as os/phone).
const VIBRATE_MAX_MS: u32 = 3000;

const EVIOCGRAB: std::ffi::c_ulong = 0x4004_4590; // _IOW('E', 0x90, int)
const KDSETMODE: std::ffi::c_ulong = 0x4b3a;
const KD_TEXT: c_long = 0;
const KD_GRAPHICS: c_long = 1;
const POLLIN: i16 = 1;

/// `struct input_event`: struct timeval, u16 type, u16 code, s32 value.
const EV_SIZE: usize = 2 * std::mem::size_of::<c_long>() + 8;
const EV_KEY: u16 = 1;

/// The keypad driver's Linux keys (ums9117-keypad.c) to shell keys.
fn key_of(code: u16) -> Option<Key> {
    Some(match code {
        103 => Key::Up,
        108 => Key::Down,
        105 => Key::Left,
        106 => Key::Right,
        28 | 96 => Key::Ok,     // KEY_ENTER (centre key), KEY_KPENTER
        14 => Key::SoftL,       // KEY_BACKSPACE (left soft key)
        57 => Key::SoftR,       // KEY_SPACE (right soft key)
        15 => Key::Call,        // KEY_TAB (green key)
        1 => Key::End,          // KEY_ESC (red key)
        55 => Key::Star,        // KEY_KPASTERISK
        0x20b => Key::Hash,     // KEY_NUMERIC_POUND
        2..=10 => Key::Digit((code - 1) as u8), // KEY_1..KEY_9
        11 => Key::Digit(0),
        _ => return None,
    })
}

// ------------------------------------------------------------ the clock

/// Seconds since 2000-01-01 00:00 for a wall time.
fn to_secs(w: &WallTime) -> i64 {
    epoch_min(w) as i64 * 60 + w.second as i64
}

/// Wall time from seconds since 2000-01-01 (Howard Hinnant's
/// civil_from_days, as in os/phone).
fn from_secs(s: i64) -> WallTime {
    let days = s.div_euclid(86400);
    let sod = s.rem_euclid(86400) as u32;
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

/// A frame (or the wait for it) slower than this is logged to stderr.
const HITCH_MS: u32 = 50;

/// Unix time 2000-01-01.
const Y2K: i64 = 946_684_800;

fn build_time() -> i64 {
    let s = option_env!("WOS_BUILD_TIME").unwrap_or("2026 11 13 12 00 00");
    let mut it = s.split(' ').map(|x| x.parse::<u16>().unwrap_or(0));
    let mut n = || it.next().unwrap_or(0);
    let (year, month, day, hour, minute, second) = (n(), n() as u8, n() as u8, n() as u8, n() as u8, n() as u8);
    to_secs(&WallTime { year, month, day, weekday: 0, hour, minute, second })
}

// ------------------------------------------------------------ the phone

struct LinuxPhone {
    start: Instant,
    /// The framebuffer, blanked while the shell sleeps (None in tests).
    fb_path: Option<PathBuf>,
    /// Last level given to set_brightness, to log sleep and wake once.
    last_pct: Option<u8>,
    /// Local wall time (seconds since 2000) at `start`.
    base_s: i64,
    tz_min: i16,
    root: PathBuf,
    prefs_path: PathBuf,
    contacts_path: PathBuf,
    contacts: Vec<Contact>,
    /// False when the contacts file exists but could not be read: saving
    /// then would replace the owner's contacts with the few added since.
    contacts_writable: bool,
    terminal: bool,
    sys: PathBuf,
    rtc: PathBuf,
    /// Last battery reading: (ms, percent, charging); refreshed every 5 s.
    batt: std::cell::Cell<Option<(u32, Option<u8>, bool)>>,
    /// ms at which the vibration motor is switched off (0 = it is off).
    vibrate_until: u32,
    /// The loudspeaker PCM's sound thread (audio.rs).
    audio: audio::Player,
    /// Internet over the USB cable (net.rs).
    net: net::Net,
}

impl LinuxPhone {
    fn sys_read(&self, rel: &str) -> Option<String> {
        std::fs::read_to_string(self.sys.join(rel)).ok().map(|s| s.trim().to_string())
    }
    fn sys_write(&self, rel: &str, v: &str) -> bool {
        std::fs::write(self.sys.join(rel), v).is_ok()
    }
    /// Set the first /sys/class/backlight device to `pct` percent (0 = off,
    /// anything else at least raw 1). False when there is none.
    fn backlight(&self, pct: u8) -> bool {
        let Ok(rd) = std::fs::read_dir(self.sys.join("class/backlight")) else { return false };
        let mut names: Vec<String> = rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        let Some(name) = names.first() else { return false };
        let max: u32 = self
            .sys_read(&format!("class/backlight/{name}/max_brightness"))
            .and_then(|v| v.parse().ok())
            .filter(|&m| m > 0)
            .unwrap_or(255);
        let pct = pct.min(100) as u32;
        let raw = if pct == 0 { 0 } else { (pct * max / 100).max(1) };
        self.sys_write(&format!("class/backlight/{name}/brightness"), &raw.to_string())
    }
    /// FBIOBLANK: FB_BLANK_POWERDOWN or FB_BLANK_UNBLANK.
    fn fb_blank(&self, off: bool) -> bool {
        const FBIOBLANK: std::ffi::c_ulong = 0x4611;
        let Some(path) = &self.fb_path else { return false };
        let Ok(f) = OpenOptions::new().read(true).write(true).open(path) else { return false };
        let arg: c_long = if off { 4 } else { 0 };
        unsafe { ioctl(f.as_raw_fd(), FBIOBLANK, arg) == 0 }
    }
    fn led(&mut self, name: &str, level: u32) -> bool {
        self.sys_write(&format!("class/leds/{name}/brightness"), &level.to_string())
    }
    /// Called every frame: stop the motor when its time is up.
    fn vibrate_poll(&mut self) {
        if self.vibrate_until != 0 && self.now_ms().wrapping_sub(self.vibrate_until) < 0x8000_0000 {
            self.vibrate_until = 0;
            self.led("vibrator", 0);
        }
    }
    /// The PMIC RTC as local wall time (seconds since 2000), if it is set.
    fn rtc_read(&self) -> Option<i64> {
        let f = File::open(&self.rtc).ok()?;
        let mut t = RtcTime::default();
        if unsafe { ioctl(f.as_raw_fd(), RTC_RD_TIME, &mut t as *mut RtcTime) } != 0 {
            return None;
        }
        let w = WallTime {
            year: (t.year + 1900) as u16,
            month: (t.mon + 1) as u8,
            day: t.mday as u8,
            weekday: 0,
            hour: t.hour as u8,
            minute: t.min as u8,
            second: t.sec as u8,
        };
        (2024..=2040).contains(&w.year).then(|| to_secs(&w))
    }
    fn rtc_write(&self, w: &WallTime) -> bool {
        let Ok(f) = OpenOptions::new().write(true).open(&self.rtc) else { return false };
        let t = RtcTime {
            sec: w.second as i32,
            min: w.minute as i32,
            hour: w.hour as i32,
            mday: w.day as i32,
            mon: w.month as i32 - 1,
            year: w.year as i32 - 1900,
            ..Default::default()
        };
        unsafe { ioctl(f.as_raw_fd(), RTC_SET_TIME, &t as *const RtcTime) == 0 }
    }
    /// Set the kernel clock (UTC) from local wall time, so `date` agrees.
    /// On 32-bit ARM this is clock_settime64 (nr 404) with 64-bit seconds,
    /// whatever time_t the C library was built with: a 32-bit time_t would
    /// wrap in 2038 and set a wrong clock rather than fail.
    fn set_kernel_clock(&self, local_s: i64) -> bool {
        let utc = local_s - self.tz_min as i64 * 60 + Y2K;
        #[cfg(target_arch = "arm")]
        unsafe {
            #[repr(C)]
            struct Timespec64 {
                sec: i64,
                nsec: i64,
            }
            const SYS_CLOCK_SETTIME64: c_long = 404;
            let ts = Timespec64 { sec: utc, nsec: 0 };
            syscall(SYS_CLOCK_SETTIME64, 0 as c_long, &ts as *const Timespec64) == 0
        }
        #[cfg(not(target_arch = "arm"))]
        {
            let Ok(sec) = c_long::try_from(utc) else { return false };
            let ts = Timespec { sec, nsec: 0 };
            unsafe { clock_settime(0, &ts) == 0 }
        }
    }
    fn shut_down(&mut self, cmd: i32) -> bool {
        self.led("vibrator", 0);
        self.led("white:flash", 0);
        unsafe {
            sync();
            reboot(cmd);
        }
        false // still here: the kernel refused (not root, or no handler)
    }
}

/// Replace `path` safely on a card that can lose power at any moment: write a
/// sibling temp file, fsync it, rename it over, fsync the folder.
fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".new");
    let tmp = PathBuf::from(tmp);
    {
        let mut f = File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)?;
    // the rename is only durable once the folder is: report it if not
    File::open(dir)?.sync_all()?;
    Ok(())
}

/// vCard 3.0 text value: escape what the shell's parser (file::unescape) undoes.
fn vcard_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            ',' => out.push_str("\\,"),
            ';' => out.push_str("\\;"),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            c => out.push(c),
        }
    }
    out
}

/// Contacts the shell's vCard reader takes (os/shell/src/file.rs).
const MAX_CONTACTS: usize = 256;

fn contacts_vcf(list: &[Contact]) -> String {
    let mut out = String::new();
    for c in list.iter().filter(|c| !c.is_sim) {
        out.push_str("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:");
        out.push_str(&vcard_text(&c.name));
        out.push_str("\r\nTEL;TYPE=CELL:");
        out.push_str(&c.number);
        out.push_str("\r\nEND:VCARD\r\n");
    }
    out
}

impl LinuxPhone {
    fn now_ms(&self) -> u32 {
        self.start.elapsed().as_millis() as u32
    }

    /// A shell path ("/notes/a.txt") inside the storage root. Refuses `..`
    /// and anything that is not a plain name.
    fn path(&self, p: &str) -> Option<PathBuf> {
        let rel = Path::new(p.trim_start_matches('/'));
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
            return None;
        }
        Some(self.root.join(rel))
    }

    fn statfs_kb(&self) -> (Option<u32>, Option<u32>) {
        // No statvfs in std; MemTotal/MemFree is the honest answer for a
        // RAM-backed root, which is all this build has.
        let mut total = None;
        let mut free = None;
        if let Ok(s) = std::fs::read_to_string("/proc/meminfo") {
            for l in s.lines() {
                let kb = || l.split_whitespace().nth(1).and_then(|v| v.parse().ok());
                if l.starts_with("MemTotal:") {
                    total = kb();
                } else if l.starts_with("MemAvailable:") {
                    free = kb();
                }
            }
        }
        (total, free)
    }
}

const NO_MEDIA: &str = "Not in the Linux build yet.";

impl Platform for LinuxPhone {
    fn wall(&self) -> WallTime {
        from_secs(self.base_s + self.start.elapsed().as_secs() as i64)
    }
    fn battery(&self) -> Battery {
        let now = self.now_ms();
        let (pct, charging) = match self.batt.get() {
            Some((at, pct, chg)) if now.wrapping_sub(at) < 5000 => (pct, chg),
            _ => {
                // capacity is missing (-ENODATA) when the ADC reading is bad:
                // then the shell shows "--", never a made-up level
                let pct = self.sys_read("class/power_supply/battery/capacity").and_then(|v| v.parse::<u8>().ok());
                let chg = self.sys_read("class/power_supply/charger/online").is_some_and(|v| v == "1");
                self.batt.set(Some((now, pct, chg)));
                (pct, chg)
            }
        };
        Battery { pct, charging }
    }
    fn flashlight(&self) -> Option<bool> {
        self.sys_read("class/leds/white:flash/brightness").map(|v| v != "0")
    }
    fn set_flashlight(&mut self, on: bool) -> bool {
        self.led("white:flash", on as u32) && self.flashlight() == Some(on)
    }
    fn vibrate(&mut self, ms: u32) -> bool {
        if ms == 0 {
            self.vibrate_until = 0;
            return self.led("vibrator", 0);
        }
        // strongest step, as stock uses for alerts; bounded in time here and
        // by the kernel driver's own auto-off
        self.vibrate_until = self.now_ms().wrapping_add(ms.min(VIBRATE_MAX_MS)) | 1;
        self.led("vibrator", 7)
    }
    fn set_key_light(&mut self, level: u8) -> bool {
        self.led("white:kbd_backlight", level.min(15) as u32)
    }
    fn power_off(&mut self) -> bool {
        self.shut_down(REBOOT_POWER_OFF)
    }
    fn restart(&mut self) -> bool {
        self.shut_down(REBOOT_RESTART)
    }
    fn signal(&self) -> Option<u8> {
        None
    }
    fn operator(&self) -> Option<String> {
        None
    }
    fn usb_mode(&self) -> UsbMode {
        UsbMode::Charge
    }
    fn set_usb_mode(&mut self, _m: UsbMode) -> bool {
        false
    }
    fn set_brightness(&mut self, pct: u8) {
        // 0 is the shell's "asleep": backlight off, and the framebuffer
        // blanked (the LCD driver stops refreshing, and the backlight core
        // turns the light off through its fb notifier as well).
        let was_off = self.last_pct == Some(0);
        let bl = self.backlight(pct);
        let blank = self.fb_blank(pct == 0);
        if (pct == 0) != was_off || self.last_pct.is_none() {
            eprintln!(
                "weaveros: screen {} at {} ms (backlight {}, fb blank {})",
                if pct == 0 { "off" } else { "on" },
                self.now_ms(),
                if bl { "ok" } else { "FAILED" },
                if blank { "ok" } else { "FAILED" },
            );
        }
        self.last_pct = Some(pct);
    }
    fn play_sound(&mut self, sound: wp_shell::sound::Sound) -> bool {
        // false without the kernel's PCM device or when it does not work
        self.audio.play(sound)
    }
    fn stop_sound(&mut self) {
        self.audio.stop();
    }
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
        if !self.contacts_writable {
            eprintln!("weaveros: {}: not saved, the file could not be read", self.contacts_path.display());
            return false;
        }
        // the reader (wp_shell::file::contacts) stops at MAX_CONTACTS:
        // anything past it would be written and then never seen again
        if self.contacts.iter().filter(|c| !c.is_sim).count() >= MAX_CONTACTS {
            return false;
        }
        self.contacts.push(c.clone());
        match write_atomic(&self.contacts_path, contacts_vcf(&self.contacts).as_bytes()) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("weaveros: {}: {e}", self.contacts_path.display());
                self.contacts.pop();
                false
            }
        }
    }
    fn load_prefs(&self) -> Option<Vec<u8>> {
        std::fs::read(&self.prefs_path).ok()
    }
    fn save_prefs(&mut self, data: &[u8]) -> bool {
        match write_atomic(&self.prefs_path, data) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("weaveros: {}: {e}", self.prefs_path.display());
                false
            }
        }
    }
    fn apply_prefs(&mut self, p: &Prefs) {
        self.tz_min = p.tz_offset_min;
    }
    fn set_wall(&mut self, w: WallTime) -> bool {
        self.base_s = to_secs(&w) - self.start.elapsed().as_secs() as i64;
        // The kernel clock is UTC (best effort, so `date` agrees); the RTC
        // keeps local time, as stock and the bare-metal build do.
        if !self.set_kernel_clock(to_secs(&w)) {
            eprintln!("weaveros: kernel clock not set: {}", std::io::Error::last_os_error());
        }
        if !self.rtc_write(&w) {
            eprintln!("weaveros: {}: time not kept across power-off", self.rtc.display());
        }
        true
    }
    fn device_info(&self) -> DeviceInfo {
        let (total, free) = self.statfs_kb();
        let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
        DeviceInfo {
            model: "itel IT9220".into(),
            imei: Vec::new(),
            sims: Vec::new(),
            storage_total_kb: total,
            storage_free_kb: free,
            ram_kb: total,
            base: format!("Linux {}", kernel.trim()),
            network: self.net.summary(),
        }
    }
    fn stk_menu(&mut self, _slot: u8) -> Option<StkPage> {
        None
    }
    fn stk_respond(&mut self, _slot: u8, _r: StkResponse) -> StkPage {
        StkPage::End
    }
    fn apps_dir(&self) -> &'static str {
        "/apps"
    }
    fn list_dir(&self, path: &str) -> Vec<DirEntry> {
        let Some(p) = self.path(path) else { return Vec::new() };
        let Ok(rd) = std::fs::read_dir(p) else { return Vec::new() };
        let mut v: Vec<DirEntry> = rd
            .flatten()
            .map(|e| {
                let md = e.metadata().ok();
                DirEntry {
                    name: e.file_name().to_string_lossy().into_owned(),
                    dir: md.as_ref().is_some_and(|m| m.is_dir()),
                    size: md.map_or(0, |m| m.len().min(u32::MAX as u64) as u32),
                }
            })
            .collect();
        v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| a.name.cmp(&b.name)));
        v
    }
    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.path(path)?).ok()
    }
    fn read_file_prefix(&self, path: &str, limit: usize) -> Option<Vec<u8>> {
        let f = File::open(self.path(path)?).ok()?;
        let mut b = Vec::new();
        f.take(limit as u64).read_to_end(&mut b).ok()?;
        Some(b)
    }
    fn create_dir(&mut self, path: &str) -> Result<(), &'static str> {
        std::fs::create_dir(self.path(path).ok_or("Invalid file path.")?)
            .map_err(|_| "Could not create folder; the name may already exist.")
    }
    fn write_file(&mut self, path: &str, data: &[u8], overwrite: bool) -> Result<(), &'static str> {
        let p = self.path(path).ok_or("Invalid file path.")?;
        let mut o = OpenOptions::new();
        o.write(true);
        if overwrite {
            o.create(true).truncate(true);
        } else {
            o.create_new(true);
        }
        let mut f = o.open(p).map_err(|_| "Could not write file; it may already exist or storage may be full.")?;
        std::io::Write::write_all(&mut f, data).map_err(|_| "Write failed; storage may be full.")
    }
    fn copy_file(&mut self, from: &str, to: &str, move_file: bool) -> Result<(), &'static str> {
        let a = self.path(from).ok_or("Invalid file path.")?;
        let b = self.path(to).ok_or("Invalid file path.")?;
        if b.symlink_metadata().is_ok() {
            return Err("The destination already exists. Rename it first.");
        }
        if move_file {
            std::fs::rename(&a, &b).map_err(|_| "Move failed.")
        } else if a.is_dir() {
            Err("Folders cannot be copied in this build.")
        } else {
            std::fs::copy(&a, &b).map(|_| ()).map_err(|_| "Copy failed; storage may be full.")
        }
    }
    fn remove_file(&mut self, path: &str) -> Result<(), &'static str> {
        let p = self.path(path).ok_or("Invalid file path.")?;
        if p == self.root {
            return Err("Invalid file path.");
        }
        if p.is_dir() { std::fs::remove_dir_all(p) } else { std::fs::remove_file(p) }.map_err(|_| "Delete failed.")
    }
    fn load_image(&self, _path: &str) -> Result<Picture, &'static str> {
        Err(NO_MEDIA)
    }
    fn pdf_text(&self, _path: &str) -> Result<String, &'static str> {
        Err(NO_MEDIA)
    }
    fn document_text(&self, _path: &str) -> Result<String, &'static str> {
        Err(NO_MEDIA)
    }
    fn open_media(&mut self, _path: &str, _video: bool) -> Result<MediaInfo, &'static str> {
        Err(NO_MEDIA)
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
        eprintln!("weaveros: {msg}");
    }
    fn net_link(&self) -> NetLink {
        self.net.link()
    }
    fn net_via(&self) -> (&'static str, &'static str) {
        ("USB internet", "through the PC's cable")
    }
    fn net_connect(&mut self) -> bool {
        self.net.connect()
    }
    fn net_disconnect(&mut self) {
        self.net.disconnect()
    }
    fn http_start(&mut self, req: &HttpRequest) -> bool {
        self.net.start(req)
    }
    fn http_poll(&mut self) -> HttpState {
        self.net.poll()
    }
    fn http_cancel(&mut self) {
        self.net.cancel()
    }
    fn open_terminal(&mut self) -> bool {
        self.terminal = true;
        true
    }
}

// ------------------------------------------------------------ the screen

struct Screen {
    fb: File,
    stride: usize,
    bytes: Vec<u8>,
}

impl Screen {
    fn open(path: &str) -> std::io::Result<Self> {
        let fb = OpenOptions::new().read(true).write(true).create(false).open(path)?;
        let stride = std::fs::read_to_string("/sys/class/graphics/fb0/stride")
            .ok()
            .and_then(|s| s.trim().parse().ok())
            .filter(|&s: &usize| s >= W * 2 && path == "/dev/fb0")
            .unwrap_or(W * 2);
        Ok(Screen { fb, stride, bytes: Vec::with_capacity(W * 2 * H) })
    }

    /// Write rows first..=last of the shell's framebuffer.
    fn show(&mut self, px: &[u16], first: usize, last: usize) {
        let last = last.min(H - 1);
        if first > last {
            return;
        }
        self.bytes.clear();
        for y in first..=last {
            for &p in &px[y * W..(y + 1) * W] {
                self.bytes.extend_from_slice(&p.to_le_bytes());
            }
            self.bytes.resize(self.bytes.len() + (self.stride - W * 2), 0);
        }
        // One write for the whole band: the driver marks the frame dirty
        // once, and the panel gets a single push.
        let _ = self.fb.write_all_at(&self.bytes, (first * self.stride) as u64);
    }
}

/// Switch the console to graphics (fbcon stops drawing, no cursor) and back.
struct Tty(Option<File>);

impl Tty {
    fn graphics(path: &str) -> Self {
        let f = OpenOptions::new().read(true).write(true).open(path).ok();
        if let Some(f) = &f {
            unsafe { ioctl(f.as_raw_fd(), KDSETMODE, KD_GRAPHICS) };
        }
        Tty(f)
    }
}

impl Drop for Tty {
    fn drop(&mut self) {
        if let Some(f) = &self.0 {
            unsafe { ioctl(f.as_raw_fd(), KDSETMODE, KD_TEXT) };
        }
    }
}

// ------------------------------------------------------------ main

fn arg(args: &[String], name: &str, default: &str) -> String {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| default.into())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let fb_path = arg(&args, "--fb", "/dev/fb0");
    let input_path = arg(&args, "--input", "/dev/input/event0");
    let tty_path = arg(&args, "--tty", "/dev/tty1");
    let root = PathBuf::from(arg(&args, "--root", "/sdcard"));
    let prefs_path = PathBuf::from(arg(&args, "--prefs", "/root/weaveros.prefs"));
    let contacts_path = PathBuf::from(arg(&args, "--contacts", "/root/contacts.vcf"));
    // No file yet: start empty. Any other error (card glitch, permissions)
    // leaves the list empty but read-only, so it cannot overwrite the file.
    let (contacts, contacts_writable) = match std::fs::read(&contacts_path) {
        Ok(b) => (wp_shell::file::contacts(&String::from_utf8_lossy(&b)), true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (Vec::new(), true),
        Err(e) => {
            eprintln!("weaveros: {}: {e}; contacts are read-only", contacts_path.display());
            (Vec::new(), false)
        }
    };
    // --exit-after MS: stop by itself (PC checks).
    let exit_after: Option<u32> = arg(&args, "--exit-after", "").parse().ok();

    let _ = std::fs::create_dir_all(root.join("apps"));

    // Clock: the PMIC RTC (local time) when it holds a sane date; else the
    // kernel clock (UTC) plus the time zone; else the build time.
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut phone = LinuxPhone {
        fb_path: Some(PathBuf::from(&fb_path)),
        last_pct: None,
        start: Instant::now(),
        base_s: if unix > Y2K + 24 * 365 * 86400 { unix - Y2K } else { build_time() },
        tz_min: 0,
        root,
        prefs_path,
        contacts_path,
        contacts,
        contacts_writable,
        terminal: false,
        sys: PathBuf::from(arg(&args, "--sys", "/sys")),
        rtc: PathBuf::from(arg(&args, "--rtc", "/dev/rtc0")),
        batt: std::cell::Cell::new(None),
        vibrate_until: 0,
        audio: audio::Player::new(Path::new(&arg(&args, "--pcm", "/dev/snd/pcmC0D0p"))),
        net: net::Net::new(
            Path::new(&arg(&args, "--sys", "/sys")),
            Path::new(&arg(&args, "--net-tool", "/bin/net")),
            Path::new("wget"),
            Path::new("/tmp"),
        ),
    };
    if let Some(p) = phone.load_prefs().and_then(|b| String::from_utf8(b).ok()) {
        let p = Prefs::from_text(&p);
        phone.tz_min = p.tz_offset_min;
    }
    let rtc = phone.rtc_read();
    match rtc {
        Some(local) => {
            phone.base_s = local;
            // run by wtui (--app, --list-apps): wtui owns the system clock (UTC from the network)
            if !args.iter().any(|a| a == "--app" || a == "--list-apps") {
                phone.set_kernel_clock(local);
            }
        }
        None if unix > Y2K + 24 * 365 * 86400 => phone.base_s += phone.tz_min as i64 * 60,
        None => {}
    }
    eprintln!("weaveros: clock from {}", if rtc.is_some() { "the RTC" } else { "the build time / kernel" });
    wp_shell::set_has_terminal(true);
    // --list-apps: print the wapps (id, name, "builtin"/"card", tab
    // separated) for the terminal interface, and stop.
    if args.iter().any(|a| a == "--list-apps") {
        for (id, name, builtin) in wp_shell::screens::apps::installed(&mut phone) {
            println!("{id}\t{name}\t{}", if builtin { "builtin" } else { "card" });
        }
        return;
    }
    let mut screen = match Screen::open(&fb_path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("weaveros: {fb_path}: {e}");
            std::process::exit(1);
        }
    };
    let mut input = match File::open(&input_path) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("weaveros: {input_path}: {e}");
            std::process::exit(1);
        }
    };
    let grabbed = unsafe { ioctl(input.as_raw_fd(), EVIOCGRAB, 1 as c_long) } == 0;
    let _tty = (tty_path != "none").then(|| Tty::graphics(&tty_path));
    eprintln!("weaveros: started (keypad grab {}, fb stride {})", if grabbed { "ok" } else { "failed" }, screen.stride);

    let mut shell = Shell::new();
    // --app ID: run that one wapp, and stop when it closes (wtui's Apps)
    let app_mode = args.iter().any(|a| a == "--app");
    if app_mode {
        let id = arg(&args, "--app", "");
        let now = phone.now_ms();
        match wp_shell::screens::apps::open_id(&id, &mut phone, now) {
            Some(r) => shell.open_only(Box::new(r)),
            None => {
                eprintln!("weaveros: no app {id:?}");
                std::process::exit(2);
            }
        }
    }
    let mut fb = Framebuffer::new();
    let mut held = 0u32; // keys down, so long presses get frames
    let mut ev = vec![0u8; EV_SIZE * 32];
    let mut input_ok = true;
    let mut timeout = 0i32;
    let mut last_frame: Option<u32> = None;
    let mut was_animating = false;

    loop {
        // Wait for a key or the next frame.
        if input_ok {
            let mut pfd = PollFd { fd: input.as_raw_fd(), events: POLLIN, revents: 0 };
            let r = unsafe { poll(&mut pfd, 1, timeout) };
            if r > 0 && pfd.revents & POLLIN != 0 {
                match input.read(&mut ev) {
                    Ok(0) => input_ok = false, // PC check: the FIFO closed
                    Ok(n) => {
                        let now = phone.now_ms();
                        for e in ev[..n - n % EV_SIZE].chunks_exact(EV_SIZE) {
                            let o = EV_SIZE - 8;
                            let ty = u16::from_le_bytes([e[o], e[o + 1]]);
                            let code = u16::from_le_bytes([e[o + 2], e[o + 3]]);
                            let value = i32::from_le_bytes([e[o + 4], e[o + 5], e[o + 6], e[o + 7]]);
                            if ty != EV_KEY {
                                continue;
                            }
                            let Some(k) = key_of(code) else { continue };
                            match value {
                                1 => {
                                    held += 1;
                                    if shell.is_asleep() {
                                        eprintln!("weaveros: woken by key code {code}");
                                    }
                                    shell.key(k, &mut phone, now);
                                }
                                0 => {
                                    held = held.saturating_sub(1);
                                    shell.key_up(k);
                                }
                                _ => {} // autorepeat: the shell repeats by itself
                            }
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(e) => {
                        eprintln!("weaveros: {input_path}: {e}");
                        input_ok = false;
                    }
                }
            } else if r < 0 {
                let e = std::io::Error::last_os_error();
                if e.kind() != std::io::ErrorKind::Interrupted {
                    eprintln!("weaveros: poll: {e}");
                    input_ok = false;
                }
            }
        } else {
            std::thread::sleep(std::time::Duration::from_millis(timeout.max(1) as u64));
        }

        let now = phone.now_ms();
        phone.vibrate_poll();
        let work = Instant::now();
        let f = shell.frame(now, &mut fb, &mut phone);
        if f.changed {
            screen.show(&fb.px, f.rows.0 as usize, f.rows.1 as usize);
        }
        // Hitch hunting (docs/linux.md): a slow frame, or an animation frame that
        // came much later than asked, goes to the log with its timestamp.
        let took = work.elapsed().as_millis() as u32;
        if took > HITCH_MS {
            eprintln!("weaveros: slow frame at {now} ms: {took} ms (rows {}..{})", f.rows.0, f.rows.1);
        }
        if let Some(prev) = last_frame {
            let gap = now.wrapping_sub(prev);
            if was_animating && gap > timeout as u32 + HITCH_MS {
                eprintln!("weaveros: late frame at {now} ms: {gap} ms since the last, wanted {timeout}");
            }
        }
        last_frame = Some(now);
        was_animating = f.animating;
        if phone.terminal {
            eprintln!("weaveros: to the terminal");
            break;
        }
        if exit_after.is_some_and(|ms| now >= ms) || (app_mode && shell.depth() <= 1) {
            break;
        }
        timeout = if f.animating || held > 0 {
            (1000 / shell.fps().max(1)) as i32
        } else if shell.is_asleep() {
            1000
        } else {
            250 // clock, screen timeout, toasts
        };
    }
    phone.vibrate(0);
    if grabbed {
        unsafe { ioctl(input.as_raw_fd(), EVIOCGRAB, 0 as c_long) };
    }
}

#[cfg(test)]
mod storage_tests {
    use super::*;

    #[test]
    fn contacts_round_trip_through_the_shell_parser() {
        let list = vec![
            Contact { name: "Ann, \"Bee\"; C\\D".into(), number: "+201234567".into(), is_sim: false },
            Contact { name: "Plain".into(), number: "555".into(), is_sim: false },
            Contact { name: "On SIM".into(), number: "999".into(), is_sim: true },
        ];
        let back = wp_shell::file::contacts(&contacts_vcf(&list));
        assert_eq!(back.len(), 2, "SIM contacts are not written to the card");
        assert_eq!(back[0].name, list[0].name);
        assert_eq!(back[0].number, list[0].number);
        assert_eq!(back[1].name, "Plain");
    }

    #[test]
    fn write_atomic_creates_the_folder_and_replaces() {
        let dir = std::env::temp_dir().join(format!("wos-store-{}", std::process::id()));
        let p = dir.join(".weaveros/prefs.txt");
        write_atomic(&p, b"one").unwrap();
        write_atomic(&p, b"two").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), b"two");
        assert!(!dir.join(".weaveros/prefs.txt.new").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod hw_tests {
    use super::*;

    fn phone(sys: &Path) -> LinuxPhone {
        LinuxPhone {
            fb_path: None,
            last_pct: None,
            start: Instant::now(),
            base_s: 0,
            tz_min: 0,
            root: sys.join("sd"),
            prefs_path: sys.join("prefs"),
            contacts_path: sys.join("contacts.vcf"),
            contacts: Vec::new(),
            contacts_writable: true,
            terminal: false,
            sys: sys.to_path_buf(),
            rtc: sys.join("no-rtc"),
            batt: std::cell::Cell::new(None),
            vibrate_until: 0,
            audio: audio::Player::new(&sys.join("no-pcm")),
            net: net::Net::new(sys, &sys.join("no-net"), &sys.join("no-wget"), sys),
        }
    }

    fn fake_sys(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wos-sys-{tag}-{}", std::process::id()));
        for led in ["white:flash", "white:kbd_backlight", "vibrator"] {
            std::fs::create_dir_all(d.join("class/leds").join(led)).unwrap();
            std::fs::write(d.join("class/leds").join(led).join("brightness"), "0\n").unwrap();
        }
        std::fs::create_dir_all(d.join("class/power_supply/battery")).unwrap();
        std::fs::create_dir_all(d.join("class/power_supply/charger")).unwrap();
        d
    }

    #[test]
    fn battery_from_sysfs_and_unreadable_adc() {
        let d = fake_sys("bat");
        std::fs::write(d.join("class/power_supply/battery/capacity"), "73\n").unwrap();
        std::fs::write(d.join("class/power_supply/charger/online"), "1\n").unwrap();
        let p = phone(&d);
        let b = p.battery();
        assert_eq!((b.pct, b.charging), (Some(73), true));
        // no capacity file (the driver returns -ENODATA): "--", not a guess
        std::fs::remove_file(d.join("class/power_supply/battery/capacity")).unwrap();
        let p = phone(&d);
        assert_eq!(p.battery().pct, None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn leds_and_bounded_vibration() {
        let d = fake_sys("led");
        let mut p = phone(&d);
        assert!(p.set_flashlight(true));
        assert_eq!(p.flashlight(), Some(true));
        assert!(p.set_key_light(40));
        assert_eq!(std::fs::read_to_string(d.join("class/leds/white:kbd_backlight/brightness")).unwrap(), "15");
        assert!(p.vibrate(10));
        assert_eq!(std::fs::read_to_string(d.join("class/leds/vibrator/brightness")).unwrap(), "7");
        std::thread::sleep(std::time::Duration::from_millis(30));
        p.vibrate_poll();
        assert_eq!(std::fs::read_to_string(d.join("class/leds/vibrator/brightness")).unwrap(), "0");
        assert_eq!(p.vibrate_until, 0);
        let _ = std::fs::remove_dir_all(&d);
    }

    fn fake_backlight(d: &Path, max: &str) -> PathBuf {
        let b = d.join("class/backlight/ums9117-bl");
        std::fs::create_dir_all(&b).unwrap();
        std::fs::write(b.join("max_brightness"), format!("{max}\n")).unwrap();
        std::fs::write(b.join("brightness"), "255\n").unwrap();
        b.join("brightness")
    }

    #[test]
    fn brightness_scales_and_sleep_turns_it_off() {
        let d = fake_sys("bl");
        let f = fake_backlight(&d, "255");
        let mut p = phone(&d);
        p.set_brightness(100);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "255");
        p.set_brightness(50);
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "127");
        p.set_brightness(1); // dim but never off
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "2");
        p.set_brightness(0); // what the shell does when it sleeps
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "0");
        p.set_brightness(250); // out of range is clamped
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "255");
        let f2 = fake_backlight(&d, "10"); // another panel scale: max 10
        p.set_brightness(55);
        assert_eq!(std::fs::read_to_string(&f2).unwrap(), "5");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_backlight_device_is_not_an_error() {
        let d = fake_sys("nobl");
        let mut p = phone(&d);
        assert!(!p.backlight(50));
        p.set_brightness(0); // must not panic or create files
        assert!(!d.join("class/backlight").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn missing_hardware_says_so() {
        let d = std::env::temp_dir().join(format!("wos-sys-none-{}", std::process::id()));
        let mut p = phone(&d);
        assert_eq!(p.flashlight(), None);
        assert!(!p.vibrate(100));
        assert!(!p.set_key_light(8));
        assert_eq!(p.rtc_read(), None);
    }
    #[test]
    fn contacts_refuse_what_they_cannot_keep() {
        let sys = fake_sys("contacts");
        let c = Contact { name: "A".into(), number: "1".into(), is_sim: false };

        // unreadable file: nothing written over it
        let mut p = phone(&sys);
        p.contacts_writable = false;
        assert!(!p.save_contact(&c));
        assert!(!p.contacts_path.exists());

        // full: the reader would drop the 257th
        let mut p = phone(&sys);
        p.contacts = vec![c.clone(); MAX_CONTACTS];
        assert!(!p.save_contact(&c));
        assert_eq!(p.contacts.len(), MAX_CONTACTS);

        // failed write: not kept in memory either
        let mut p = phone(&sys);
        p.contacts_path = sys.join("no-such-dir-file").join("x\0");
        std::fs::write(sys.join("no-such-dir-file"), "a file, not a folder").unwrap();
        assert!(!p.save_contact(&c));
        assert!(p.contacts.is_empty());

        // and the normal case
        let mut p = phone(&sys);
        assert!(p.save_contact(&c));
        assert_eq!(wp_shell::file::contacts(&std::fs::read_to_string(&p.contacts_path).unwrap()).len(), 1);
        let _ = std::fs::remove_dir_all(&sys);
    }
}
