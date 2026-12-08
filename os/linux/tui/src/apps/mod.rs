//! The screens. Core screens are plain modules; card apps (apps::card,
//! run in `wtui-apps`) are `#[cfg(feature = "apps")]`, so the core build
//! (`--no-default-features`) cannot reach them.

// ---- core: in the resident `wtui`
pub mod alarm;
pub mod call;
pub mod calllog;
pub mod card;
pub mod contacts;
pub mod dial;
pub mod drawer;
pub mod emergency;
pub mod home;
pub mod lock;
pub mod msgs;
pub mod notifs;
pub mod ota;
pub mod power;
pub mod registry;
pub mod route;
pub mod sims;
pub mod wasmidx;

// ---- still in the core, moving out in later batches of phase 2

// ---- card apps (wtui-apps)
#[cfg(feature = "apps")]
pub mod mic;
#[cfg(feature = "apps")]
pub mod radio;
#[cfg(feature = "apps")]
pub mod wapps;
#[cfg(feature = "apps")]
pub mod agent;
#[cfg(feature = "apps")]
pub mod setfx;
#[cfg(feature = "apps")]
pub mod browser;
#[cfg(feature = "apps")]
pub mod youtube;
#[cfg(feature = "apps")]
pub mod claude;
#[cfg(feature = "apps")]
pub mod kit;
#[cfg(feature = "apps")]
pub mod notes;
#[cfg(feature = "apps")]
pub mod term;
#[cfg(feature = "apps")]
pub mod textview;
#[cfg(feature = "apps")]
pub mod recorder;
#[cfg(feature = "apps")]
pub mod audiobooks;
#[cfg(feature = "apps")]
pub mod files;
#[cfg(feature = "apps")]
pub mod fview;
#[cfg(feature = "apps")]
pub mod music;
#[cfg(feature = "apps")]
pub mod appearance;
#[cfg(feature = "apps")]
pub mod appperms;
#[cfg(feature = "apps")]
pub mod callset;
#[cfg(feature = "apps")]
pub mod data;
#[cfg(feature = "apps")]
pub mod ossel;
#[cfg(feature = "apps")]
pub mod settings;
#[cfg(feature = "apps")]
pub mod simcards;
#[cfg(feature = "apps")]
pub mod simtools;
#[cfg(feature = "apps")]
pub mod usbhid;
#[cfg(feature = "apps")]
pub mod wifi;
#[cfg(feature = "apps")]
pub mod calc;
#[cfg(feature = "apps")]
pub mod calendar;
#[cfg(feature = "apps")]
pub mod clock;
#[cfg(feature = "apps")]
pub mod games;
#[cfg(feature = "apps")]
pub mod reader;
#[cfg(feature = "apps")]
pub mod torch;
#[cfg(feature = "apps")]
pub mod units;
#[cfg(feature = "apps")]
pub mod weather;
#[cfg(feature = "apps")]
pub mod worldclock;

/// The modem service's control script (phoned data on|off, sim2 on, restart).
pub const PHONED: &str = "/sdcard/.weaveros/mocord/phoned";

use crate::gfx::Canvas;
use crate::input::{Ev, Key};
use crate::t9::{self, MultiTap};
use crate::theme::Theme;

/// A one-line text field typed with multi-tap; the right soft key deletes.
pub struct Field {
    pub s: String,
    pub tap: MultiTap,
    pub max: usize,
}

impl Field {
    pub fn new(mode: t9::Mode, max: usize) -> Self {
        Field { s: String::new(), tap: MultiTap::new(mode, false), max }
    }
    /// true if the key was used
    pub fn key(&mut self, e: Ev) -> bool {
        match e {
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) if !self.s.is_empty() => {
                self.s.pop();
                self.tap.settle();
                true
            }
            Ev::Long(Key::SoftR) => {
                self.s.clear();
                true
            }
            _ => match self.tap.key(e) {
                Some(Some(ed)) => {
                    t9::apply(&mut self.s, ed, self.max);
                    true
                }
                Some(None) => true,
                None => false,
            },
        }
    }
    /// Draw the field at (x,y), `cols` characters wide, with a cursor and the
    /// letters of the key being tapped above it.
    pub fn draw(&self, g: &mut Canvas, t: &Theme, x: i32, y: i32, cols: usize, blink: bool) {
        let vis = tail_fit(&self.s, 6 * cols as i32 - 6);
        if crate::gfx::rtl(&self.s) {
            // Arabic: right-aligned in the field, the cursor on its left
            let right = x + 6 * cols as i32;
            let w = crate::gfx::tw(&crate::gfx::assets::R11, &vis);
            g.text(right - w, y, &vis, t.ink);
            if blink {
                g.fill(right - w - 3, y, 2, 10, t.accent);
            }
        } else {
            let w = g.text(x, y, &vis, t.ink);
            if blink {
                g.fill(x + w, y, 5, 10, t.accent);
            }
        }
        if let Some((set, idx)) = self.tap.pending() {
            pending_row(g, t, x, y - 13, &set, idx);
        }
    }
}

/// The end of `s` that fits `maxw` px in the UI face (what a one-line
/// field shows while typing).
pub fn tail_fit(s: &str, maxw: i32) -> String {
    tail_fit_in(&crate::gfx::assets::R11, s, maxw)
}

/// The end of `s` that fits `maxw` px in face `f`.
pub fn tail_fit_in(f: &crate::gfx::Face, s: &str, maxw: i32) -> String {
    if crate::gfx::tw(f, s) <= maxw {
        return s.to_string();
    }
    let v: Vec<char> = s.chars().collect();
    let mut lo = 0;
    while lo < v.len() && crate::gfx::tw(f, &v[lo..].iter().collect::<String>()) > maxw {
        lo += 1 + (v.len() - lo) / 16;
    }
    v[lo.min(v.len())..].iter().collect()
}

/// The letters of the key being tapped, the next one lit, in a bar whose
/// top is at `top` (cells as wide as the widest letter, so Arabic fits).
pub fn pending_row(g: &mut Canvas, t: &Theme, x: i32, top: i32, set: &[char], idx: usize) {
    let f = &crate::gfx::assets::R11;
    let cell = set.iter().map(|c| crate::gfx::tw(f, &c.to_string())).max().unwrap_or(6).max(6) + 2;
    g.fill(x - 2, top, cell * set.len() as i32 + 4, 12, t.bar);
    let mut cx = x;
    for (i, c) in set.iter().enumerate() {
        let s = c.to_string();
        let w = crate::gfx::tw(f, &s);
        if i == idx {
            g.fill(cx, top, cell, 12, t.accent);
            g.text(cx + (cell - w) / 2, top + 1, &s, t.on_accent);
        } else {
            g.text(cx + (cell - w) / 2, top + 1, &s, t.dim);
        }
        cx += cell;
    }
}

/// Read an app's state file. A missing file is empty (Some("")); bytes that
/// are not UTF-8 are read as well as they go. A file that cannot be read
/// (card error) is renamed to `<name>.bad` and None returned: the caller must
/// then neither clean up by it nor write over it from an empty state.
pub fn read_state_file(p: &std::path::Path) -> Option<String> {
    match std::fs::read(p) {
        Ok(b) => Some(String::from_utf8_lossy(&b).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(String::new()),
        Err(e) => {
            let mut bad = p.as_os_str().to_owned();
            bad.push(".bad");
            let kept = std::fs::rename(p, &bad).is_ok();
            eprintln!("{}: {e}; {}", p.display(), if kept { "kept as .bad" } else { "left alone" });
            None
        }
    }
}

/// Arrows from presses and repeats alike.
pub fn arrow(e: Ev) -> Option<Key> {
    match e {
        Ev::Press(k) | Ev::Repeat(k) if matches!(k, Key::Up | Key::Down | Key::Left | Key::Right) => Some(k),
        _ => None,
    }
}

/// Cursor blink phase from the wall clock.
pub fn blink() -> bool {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis()) % 1000 < 600
}

/// Run a command in the background (no wait), for actions like data on/off.
/// Double-forks through `/bin/sh` and reaps the intermediate shell immediately
/// so exited children are reparented to init and never accumulate as zombies.
pub fn spawn(cmd: &str) {
    let _ = std::process::Command::new("/bin/sh")
        .args(["-c", "/bin/sh -c \"$1\" </dev/null >/dev/null 2>&1 &", "sh", cmd])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
}

/// "hh:mm" or "m:ss" for durations
pub fn dur(s: u64) -> String {
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{:02}:{:02}", s / 60, s % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spawn_leaves_no_zombies() {
        let me = std::process::id().to_string();
        let done = std::env::temp_dir().join(format!("wtui-spawn-done-{}", std::process::id()));
        let _ = std::fs::remove_file(&done);
        for _ in 0..4 {
            spawn("true");
        }
        spawn(&format!("echo ok > {}", done.display()));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while !done.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(done.exists(), "apps::spawn command did not run");
        let _ = std::fs::remove_file(&done);
        // Wait briefly in case a parallel unit test (e.g. devrun::exec) has a
        // child between exit and its 30 ms try_wait() poll; un-reaped zombies
        // from spawn() would remain forever.
        let mut zombies = Vec::new();
        while std::time::Instant::now() < deadline {
            zombies = std::fs::read_dir("/proc")
                .unwrap()
                .flatten()
                .filter_map(|e| {
                    let p = e.file_name().to_str()?.parse::<i32>().ok()?;
                    let stat = std::fs::read_to_string(format!("/proc/{p}/stat")).ok()?;
                    let (comm, rest) = stat.split_once(") ")?;
                    let mut parts = rest.split(' ');
                    let state = parts.next()?;
                    let ppid = parts.next()?;
                    (state == "Z" && ppid == me && comm.ends_with("(sh")).then(|| format!("{p}: {comm})"))
                })
                .collect();
            if zombies.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        assert!(zombies.is_empty(), "zombie children left by apps::spawn: {zombies:?}");
    }
}
