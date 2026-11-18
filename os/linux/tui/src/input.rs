//! The keypad: /dev/input/event0 (grabbed), or a FIFO of test letters.
//!
//! Key repeat is ours, not the kernel's: the kernel's autorepeat events are
//! dropped, arrows repeat at a steady rate after a delay, and a held key
//! gives one `Long` event. A press that comes within `DEBOUNCE_MS` of the
//! same key's release is taken as contact bounce and dropped; together this
//! stops keys "jumping" (double steps from a bounce or a late repeat).

use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, RawFd};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Ok,
    SoftL,
    SoftR,
    Call,
    End,
    Star,
    Hash,
    Digit(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ev {
    Press(Key),
    Repeat(Key),
    Long(Key),
    Release(Key),
}

pub const LONG_MS: u64 = 550;
const REPEAT_DELAY_MS: u64 = 380;
const REPEAT_MS: u64 = 95;
const DEBOUNCE_MS: u64 = 45;

fn key_of(code: u16) -> Option<Key> {
    Some(match code {
        103 => Key::Up,
        108 => Key::Down,
        105 => Key::Left,
        106 => Key::Right,
        28 => Key::Ok,
        14 => Key::SoftL,
        57 => Key::SoftR,
        15 => Key::Call,
        1 => Key::End,
        55 => Key::Star,
        0x20b => Key::Hash,
        2..=10 => Key::Digit((code - 1) as u8),
        11 => Key::Digit(0),
        _ => return None,
    })
}

/// Test letters (as in wtui --host): 0-9 * # o u d l r [ ] g e; capitals
/// are long presses of the same key (E = hold red, Z = hold 0, X = hold *).
pub fn key_of_letter(c: char) -> Option<(Key, bool)> {
    let long = c.is_ascii_uppercase();
    let k = match c.to_ascii_lowercase() {
        d @ '0'..='9' => Key::Digit(d as u8 - b'0'),
        'z' => Key::Digit(0),
        '*' | 'x' => Key::Star,
        '#' => Key::Hash,
        'o' => Key::Ok,
        'u' => Key::Up,
        'd' => Key::Down,
        'l' => Key::Left,
        'r' => Key::Right,
        '[' => Key::SoftL,
        ']' => Key::SoftR,
        'g' => Key::Call,
        'e' => Key::End,
        _ => return None,
    };
    Some((k, long))
}

pub struct Input {
    dev: Option<File>,
    fifo: Option<File>,
    held: Option<(Key, u64, u64, bool)>, // key, down at, next repeat, long sent
    released: [(Option<Key>, u64); 4],
    pub queue: Vec<Ev>,
}

const EV_SIZE: usize = 16; // struct input_event on 32-bit ARM (and 24 on x86_64)

impl Input {
    pub fn open(dev: Option<&str>, fifo: Option<&str>) -> Input {
        let dev = dev.and_then(|p| File::open(p).ok());
        if let Some(d) = &dev {
            unsafe {
                libc::ioctl(d.as_raw_fd(), 0x40044590u32 as _, 1); // EVIOCGRAB
                // reads happen after poll() even when only a timer is due
                libc::fcntl(d.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK);
            }
        }
        let fifo = fifo.and_then(|p| {
            let c = std::ffi::CString::new(p).ok()?;
            // a plain file there (written before the FIFO existed) would
            // poll readable forever and keep the loop spinning
            use std::os::unix::fs::FileTypeExt;
            if std::fs::metadata(p).is_ok_and(|m| !m.file_type().is_fifo()) {
                let _ = std::fs::remove_file(p);
            }
            unsafe { libc::mkfifo(c.as_ptr(), 0o600) };
            std::fs::OpenOptions::new().read(true).write(true).open(p).ok()
        });
        if let Some(f) = &fifo {
            unsafe { libc::fcntl(f.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
        }
        Input { dev, fifo, held: None, released: [(None, 0); 4], queue: Vec::new() }
    }
    pub fn fds(&self) -> Vec<RawFd> {
        self.dev.iter().chain(self.fifo.iter()).map(|f| f.as_raw_fd()).collect()
    }
    /// Let go of the keypad (another program takes it) and take it back.
    pub fn grab(&self, on: bool) {
        if let Some(d) = &self.dev {
            unsafe { libc::ioctl(d.as_raw_fd(), 0x40044590u32 as _, on as libc::c_int) };
            if on {
                // drop what was typed for the other program
                let fd = d.as_raw_fd();
                let mut b = [0u8; 512];
                while unsafe { libc::read(fd, b.as_mut_ptr() as _, b.len()) } > 0 {}
            }
        }
    }

    fn down(&mut self, k: Key, now: u64) {
        if self.released.iter().any(|&(rk, t)| rk == Some(k) && now.saturating_sub(t) < DEBOUNCE_MS) {
            return;
        }
        self.held = Some((k, now, now + REPEAT_DELAY_MS, false));
        self.queue.push(Ev::Press(k));
    }
    fn up(&mut self, k: Key, now: u64) {
        if self.held.is_some_and(|h| h.0 == k) {
            self.held = None;
            self.queue.push(Ev::Release(k));
        }
        self.released.rotate_right(1);
        self.released[0] = (Some(k), now);
    }

    /// Read what is waiting on the device and the FIFO.
    pub fn read(&mut self, now: u64) {
        if let Some(d) = &mut self.dev {
            let mut b = [0u8; 24 * 32];
            let sz = if cfg!(target_pointer_width = "64") { 24 } else { EV_SIZE };
            if let Ok(n) = d.read(&mut b) {
                let evs: Vec<(u16, u16, i32)> = b[..n - n % sz]
                    .chunks_exact(sz)
                    .map(|e| {
                        let o = sz - 8;
                        (
                            u16::from_le_bytes([e[o], e[o + 1]]),
                            u16::from_le_bytes([e[o + 2], e[o + 3]]),
                            i32::from_le_bytes([e[o + 4], e[o + 5], e[o + 6], e[o + 7]]),
                        )
                    })
                    .collect();
                for (ty, code, val) in evs {
                    if ty != 1 {
                        continue;
                    }
                    if std::env::var_os("WTUI_DEBUG").is_some() {
                        eprintln!("{now} key {code} {val}");
                    }
                    let Some(k) = key_of(code) else { continue };
                    match val {
                        1 => self.down(k, now),
                        0 => self.up(k, now),
                        _ => {} // the kernel's autorepeat: ours instead
                    }
                }
            }
        }
        if let Some(f) = &mut self.fifo {
            let mut b = [0u8; 64];
            while let Ok(n) = f.read(&mut b) {
                if n == 0 {
                    break;
                }
                for &c in &b[..n] {
                    if let Some((k, long)) = key_of_letter(c as char) {
                        self.queue.push(Ev::Press(k));
                        if long {
                            self.queue.push(Ev::Long(k));
                        }
                        self.queue.push(Ev::Release(k));
                    }
                }
            }
        }
    }

    /// Long presses and repeats, by time. Returns the ms until the next
    /// one is due (for the poll timeout), or None.
    pub fn timers(&mut self, now: u64) -> Option<u64> {
        let (k, at, next, long) = self.held?;
        let arrow = matches!(k, Key::Up | Key::Down | Key::Left | Key::Right);
        if !long && now >= at + LONG_MS {
            self.queue.push(Ev::Long(k));
            self.held = Some((k, at, next, true));
        }
        if arrow && now >= next {
            self.queue.push(Ev::Repeat(k));
            self.held = Some((k, at, now + REPEAT_MS, self.held.unwrap().3));
        }
        let (_, at, next, long) = self.held?;
        let mut due = if long { u64::MAX } else { at + LONG_MS };
        if arrow {
            due = due.min(next);
        }
        Some(due.saturating_sub(now))
    }
}
