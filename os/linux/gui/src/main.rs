//! WeaverOS on Linux: run the phone shell (os/shell) as a Linux program.
//!
//!   weaveros [--fb /dev/fb0] [--input /dev/input/event0] [--tty /dev/tty1]
//!            [--root /sdcard] [--prefs /root/weaveros.prefs]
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
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileExt;
use std::path::{Component, Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use wp_living::{Framebuffer, H, W};
use wp_shell::prefs::Prefs;
use wp_shell::{
    epoch_min, Battery, CallEntry, Contact, DeviceInfo, DirEntry, Key, MediaInfo, MediaState, Picture, Platform, Shell,
    StkPage, StkResponse, UsbMode, WallTime,
};

// ------------------------------------------------------------ libc bits
// std already links libc; these are the few calls it does not wrap.

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[repr(C)]
struct Timespec {
    sec: c_long,
    nsec: c_long,
}

extern "C" {
    fn ioctl(fd: i32, req: std::ffi::c_ulong, ...) -> i32;
    fn poll(fds: *mut PollFd, n: std::ffi::c_ulong, timeout: i32) -> i32;
    fn clock_settime(clk: i32, ts: *const Timespec) -> i32;
}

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
    /// Local wall time (seconds since 2000) at `start`.
    base_s: i64,
    tz_min: i16,
    root: PathBuf,
    prefs_path: PathBuf,
    contacts: Vec<Contact>,
    terminal: bool,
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
        Battery { pct: None, charging: false }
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
    fn set_brightness(&mut self, _pct: u8) {}
    fn play_sound(&mut self, _sound: wp_shell::sound::Sound) -> bool {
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
        std::fs::read(&self.prefs_path).ok()
    }
    fn save_prefs(&mut self, data: &[u8]) -> bool {
        std::fs::write(&self.prefs_path, data).is_ok()
    }
    fn apply_prefs(&mut self, p: &Prefs) {
        self.tz_min = p.tz_offset_min;
    }
    fn set_wall(&mut self, w: WallTime) -> bool {
        self.base_s = to_secs(&w) - self.start.elapsed().as_secs() as i64;
        // The kernel clock is UTC; best effort, so `date` agrees.
        let ts = Timespec { sec: (to_secs(&w) - self.tz_min as i64 * 60 + Y2K) as c_long, nsec: 0 };
        unsafe { clock_settime(0, &ts) };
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
    // --exit-after MS: stop by itself (PC checks).
    let exit_after: Option<u32> = arg(&args, "--exit-after", "").parse().ok();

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
    let _ = std::fs::create_dir_all(root.join("apps"));

    // No RTC driver yet: if the kernel clock was never set, start from the
    // build time (local, like os/phone).
    let unix = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut phone = LinuxPhone {
        start: Instant::now(),
        base_s: if unix > Y2K + 24 * 365 * 86400 { unix - Y2K } else { build_time() },
        tz_min: 0,
        root,
        prefs_path,
        contacts: Vec::new(),
        terminal: false,
    };
    if let Some(p) = phone.load_prefs().and_then(|b| String::from_utf8(b).ok()) {
        let p = Prefs::from_text(&p);
        if unix > Y2K + 24 * 365 * 86400 {
            phone.base_s += p.tz_offset_min as i64 * 60;
        }
        phone.tz_min = p.tz_offset_min;
    }
    wp_shell::set_has_terminal(true);
    eprintln!("weaveros: started (keypad grab {}, fb stride {})", if grabbed { "ok" } else { "failed" }, screen.stride);

    let mut shell = Shell::new();
    let mut fb = Framebuffer::new();
    let mut held = 0u32; // keys down, so long presses get frames
    let mut ev = vec![0u8; EV_SIZE * 32];
    let mut input_ok = true;
    let mut timeout = 0i32;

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
        let f = shell.frame(now, &mut fb, &mut phone);
        if f.changed {
            screen.show(&fb.px, f.rows.0 as usize, f.rows.1 as usize);
        }
        if phone.terminal {
            eprintln!("weaveros: to the terminal");
            break;
        }
        if exit_after.is_some_and(|ms| now >= ms) {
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
    if grabbed {
        unsafe { ioctl(input.as_raw_fd(), EVIOCGRAB, 0 as c_long) };
    }
}
