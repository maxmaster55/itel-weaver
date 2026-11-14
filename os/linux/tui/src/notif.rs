//! Notifications: a list kept on the card (<data>/notifs.txt) and a banner
//! that drops in from under the status bar when one arrives. Missed calls,
//! new messages, low battery and messages from devlink/agents post here; the
//! Alerts screen (apps/notifs.rs) lists them, the status bar shows a dot and
//! the lock screen the count while any are unread.

use crate::gfx::{assets::*, mix, Canvas, W};
use crate::theme::Theme;
use crate::ui::STATUS_H;
use std::path::{Path, PathBuf};
use std::time::Instant;

const KEEP: usize = 40;
const SHOW_S: f64 = 3.6;
const BH: i32 = 38;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NKind {
    Missed,
    Sms,
    Battery,
    Info,
}

impl NKind {
    fn ch(self) -> char {
        match self {
            NKind::Missed => 'm',
            NKind::Sms => 's',
            NKind::Battery => 'b',
            NKind::Info => 'i',
        }
    }
    fn from(c: char) -> NKind {
        match c {
            'm' => NKind::Missed,
            's' => NKind::Sms,
            'b' => NKind::Battery,
            _ => NKind::Info,
        }
    }
    pub fn icon(self) -> &'static [u8] {
        match self {
            NKind::Missed => &ICON_PHONE_OFF,
            NKind::Sms => &ICON_MESSAGE,
            NKind::Battery => &ICON_BATTERY,
            NKind::Info => &ICON_BELL,
        }
    }
    pub fn color(self, t: &Theme) -> u32 {
        match self {
            NKind::Missed => t.danger,
            NKind::Battery => t.danger,
            NKind::Sms => t.accent,
            NKind::Info => t.ok,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Notif {
    pub kind: NKind,
    pub when: i64,
    pub read: bool,
    pub title: String,
    pub body: String,
    /// what OK opens: a phone number for calls and messages
    pub num: String,
}

pub struct Store {
    path: PathBuf,
    pub list: Vec<Notif>,
    /// set by `post`, taken by the shell to show the banner
    pub fresh: Option<Notif>,
}

fn clean(s: &str) -> String {
    s.chars().map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c }).collect()
}

fn now() -> i64 {
    unsafe { libc::time(std::ptr::null_mut()) as i64 }
}

impl Store {
    pub fn open(data: &Path) -> Store {
        let path = data.join("notifs.txt");
        let list = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(6, '\t').collect();
                Some(Notif {
                    kind: NKind::from(f.first()?.chars().next()?),
                    when: f.get(1)?.parse().ok()?,
                    read: *f.get(2)? == "1",
                    num: f.get(3)?.to_string(),
                    title: f.get(4)?.to_string(),
                    body: f.get(5).unwrap_or(&"").to_string(),
                })
            })
            .collect();
        Store { path, list, fresh: None }
    }
    fn save(&self) {
        let s: String = self
            .list
            .iter()
            .map(|n| format!("{}\t{}\t{}\t{}\t{}\t{}\n", n.kind.ch(), n.when, n.read as u8, clean(&n.num), clean(&n.title), clean(&n.body)))
            .collect();
        let tmp = self.path.with_extension("tmp");
        if std::fs::write(&tmp, s).is_ok() {
            let _ = std::fs::rename(tmp, &self.path);
        }
    }
    /// Newest first.
    pub fn post(&mut self, kind: NKind, title: impl Into<String>, body: impl Into<String>, num: impl Into<String>) {
        let n = Notif { kind, when: now(), read: false, title: title.into(), body: body.into(), num: num.into() };
        // the same thing again (e.g. a second missed call from one number):
        // one entry, moved to the top
        self.list.retain(|o| !(o.kind == n.kind && o.title == n.title && o.body == n.body && !o.read));
        self.list.insert(0, n.clone());
        self.list.truncate(KEEP);
        self.fresh = Some(n);
        self.save();
    }
    pub fn unread(&self) -> usize {
        self.list.iter().filter(|n| !n.read).count()
    }
    pub fn mark_all_read(&mut self) {
        if self.list.iter().any(|n| !n.read) {
            self.list.iter_mut().for_each(|n| n.read = true);
            self.save();
        }
    }
    pub fn remove(&mut self, i: usize) {
        if i < self.list.len() {
            self.list.remove(i);
            self.save();
        }
    }
    pub fn clear(&mut self) {
        self.list.clear();
        self.save();
    }
}

/// The banner: a card that drops in, waits, and rises away.
pub struct Banner {
    shown: Option<(Instant, Notif)>,
}

impl Banner {
    pub fn new() -> Self {
        Banner { shown: None }
    }
    pub fn show(&mut self, n: Notif) {
        self.shown = Some((Instant::now(), n));
    }
    /// Pressing a key while it is up sends it away early.
    pub fn dismiss(&mut self) -> bool {
        match &mut self.shown {
            Some((at, _)) if at.elapsed().as_secs_f64() < SHOW_S - 0.35 => {
                *at = Instant::now() - std::time::Duration::from_secs_f64(SHOW_S - 0.35);
                true
            }
            _ => false,
        }
    }
    pub fn active(&mut self) -> bool {
        if self.shown.as_ref().is_some_and(|s| s.0.elapsed().as_secs_f64() > SHOW_S) {
            self.shown = None;
        }
        self.shown.is_some()
    }
    pub fn draw(&self, g: &mut Canvas, t: &Theme) {
        let Some((at, n)) = &self.shown else { return };
        let s = at.elapsed().as_secs_f64();
        let drop = if s < 0.4 {
            let k = s / 0.4;
            1.0 - (1.0 - k).powi(3) + (k * std::f64::consts::PI).sin() * 0.1
        } else if s > SHOW_S - 0.35 {
            ((SHOW_S - s) / 0.35).max(0.0)
        } else {
            1.0
        };
        if crate::ui::calm() && drop < 1.0 && s < 1.0 {
            // calm mode: no motion, just there
        }
        let y = STATUS_H - BH + ((BH + 4) as f64 * drop) as i32;
        let (x, w) = (6, W - 12);
        let c = n.kind.color(t);
        g.rfill(x + 3, y + 3, w, BH, 0x000000);
        g.rfill(x, y, w, BH, t.panel);
        g.rbox(x, y, w, BH, mix(c, t.panel, 120));
        g.fill(x + 1, y + 3, 3, BH - 6, c);
        // icon in a soft disc
        g.rfill(x + 9, y + 7, 24, 24, mix(c, t.panel, 60));
        g.icon(x + 14, y + 12, n.kind.icon(), c);
        let tx = x + 40;
        g.text_fit(tx, y + 6, &n.title, ((w - 40 - 40) / 6) as usize, t.ink);
        g.text_right(x + w - 6, y + 6, "now", t.dim);
        g.text_fit(tx, y + 20, &n.body, ((w - 46) / 6) as usize, t.dim);
        // time left: a thin bar that runs down along the bottom
        let left = (1.0 - (s / SHOW_S)).clamp(0.0, 1.0);
        g.fill(x + 6, y + BH - 3, ((w - 12) as f64 * left) as i32, 1, mix(c, t.panel, 160));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keeps_and_reloads() {
        let d = std::env::temp_dir().join(format!("wtui-notif-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let mut s = Store::open(&d);
        s.clear();
        s.post(NKind::Missed, "Missed call", "Mum\t+20100", "+20100");
        s.post(NKind::Sms, "Ali", "hi\nthere", "+20111");
        s.post(NKind::Missed, "Missed call", "Mum\t+20100", "+20100");
        assert_eq!(s.list.len(), 2);
        assert_eq!(s.list[0].kind, NKind::Missed);
        let r = Store::open(&d);
        assert_eq!(r.list.len(), 2);
        assert_eq!(r.list[1].body, "hi there");
        assert_eq!(r.unread(), 2);
        let _ = std::fs::remove_dir_all(&d);
    }
}
