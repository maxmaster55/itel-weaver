//! Music: a library from /sdcard/Music and /sdcard (mp3, wav, ogg) by song,
//! artist and folder, and a now-playing screen. The sound itself is
//! src/media.rs, which keeps playing in the background; the status bar
//! shows a note while it does.

use super::{arrow, dur, kit};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::media::{self, Repeat};
use crate::ui::{self, List, BODY_H, ROW};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct Song {
    path: PathBuf,
    title: String,
    artist: String,
    folder: String,
}

#[derive(Default)]
struct Lib {
    songs: Vec<Song>,
    done: bool,
}

const MAX_SONGS: usize = 1500;

fn scan(lib: Arc<Mutex<Lib>>, roots: Vec<PathBuf>) {
    fn walk(dir: &Path, depth: u32, skip: &Path, root: &Path, lib: &Arc<Mutex<Lib>>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        let mut ents: Vec<_> = rd.flatten().collect();
        ents.sort_by_key(|e| e.file_name());
        for e in ents {
            let p = e.path();
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(ft) = e.file_type() else { continue };
            if ft.is_dir() {
                if depth < 4 && p != skip && name != "apps" {
                    walk(&p, depth + 1, skip, root, lib);
                }
            } else if media::is_audio(&p) {
                let tags = media::read_tags(&p);
                let folder = p.parent().and_then(|d| d.strip_prefix(root).ok()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
                let title = if tags.title.is_empty() { p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default() } else { tags.title };
                let mut l = lib.lock().unwrap();
                if l.songs.len() >= MAX_SONGS {
                    return;
                }
                l.songs.push(Song { path: p, title, artist: tags.artist, folder });
            }
        }
    }
    for (i, r) in roots.iter().enumerate() {
        let skip = if i == 1 { roots[0].clone() } else { PathBuf::new() };
        walk(r, 0, &skip, &roots[1], &lib);
    }
    lib.lock().unwrap().done = true;
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Menu,
    Groups(bool), // true: artists, false: folders
    Tracks,
}

pub struct Music {
    lib: Arc<Mutex<Lib>>,
    mode: Mode,
    list: List,
    /// shown rows in Groups mode: name and member songs
    groups: Vec<(String, Vec<usize>)>,
    /// songs in Tracks mode
    tracks: Vec<usize>,
    heading: String,
    /// where to return to: the menu / group list and its selection
    back: Vec<(Mode, usize)>,
    started: bool,
}

impl Music {
    pub fn new() -> Self {
        Music { lib: Arc::new(Mutex::new(Lib::default())), mode: Mode::Menu, list: List::new(), groups: Vec::new(), tracks: Vec::new(), heading: String::new(), back: Vec::new(), started: false }
    }
    fn menu_items(&self) -> Vec<&'static str> {
        let mut v = Vec::new();
        if media::status().active {
            v.push("Now playing");
        }
        v.extend(["All songs", "Artists", "Folders", "Shuffle all"]);
        v
    }
    fn count(&self) -> usize {
        self.lib.lock().unwrap().songs.len()
    }
    fn goto(&mut self, m: Mode) {
        self.back.push((self.mode, self.list.sel));
        self.mode = m;
        self.list = List::new();
        self.list.n = self.rows();
    }
    fn rows(&self) -> usize {
        match self.mode {
            Mode::Menu => self.menu_items().len(),
            Mode::Groups(_) => self.groups.len(),
            Mode::Tracks => self.tracks.len(),
        }
    }
    fn play(&mut self, from: usize, cx: &Cx, shuffle: bool) {
        let l = self.lib.lock().unwrap();
        let q: Vec<PathBuf> = self.tracks.iter().map(|&i| l.songs[i].path.clone()).collect();
        drop(l);
        cx.snd.stop();
        if shuffle != media::status().shuffle {
            media::toggle_shuffle();
        }
        media::play_list(q, from, cx.host);
    }
    fn group(&mut self, artists: bool) {
        let l = self.lib.lock().unwrap();
        let mut g: Vec<(String, Vec<usize>)> = Vec::new();
        for (i, s) in l.songs.iter().enumerate() {
            let k = if artists {
                if s.artist.is_empty() { "Unknown artist".to_string() } else { s.artist.clone() }
            } else if s.folder.is_empty() {
                "Card".to_string()
            } else {
                s.folder.clone()
            };
            match g.iter_mut().find(|(n, _)| *n == k) {
                Some(e) => e.1.push(i),
                None => g.push((k, vec![i])),
            }
        }
        g.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        drop(l);
        self.groups = g;
    }
}

impl Screen for Music {
    fn title(&self) -> String {
        "Music".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        let back = if self.back.is_empty() { "Back" } else { "Up" };
        (String::new(), if self.count() == 0 && self.mode != Mode::Menu { String::new() } else { "Play".into() }, back.into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if !self.started {
            self.started = true;
            let card = kit::card(cx);
            let lib = self.lib.clone();
            let roots = vec![card.join("Music"), card];
            let _ = std::thread::Builder::new().name("scan".into()).stack_size(128 * 1024).spawn(move || scan(lib, roots));
        }
        if self.mode == Mode::Menu {
            self.list.n = self.menu_items().len();
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            if k == Key::Left {
                return self.key(Ev::Press(Key::SoftR), cx);
            }
            if k == Key::Right {
                return self.key(Ev::Press(Key::Ok), cx);
            }
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => {
                if let Some((m, sel)) = self.back.pop() {
                    self.mode = m;
                    self.list = List::new();
                    self.list.n = self.rows();
                    self.list.set(sel);
                    return Nav::Stay;
                }
                Nav::Pop
            }
            Ev::Press(Key::Ok | Key::SoftL) => {
                let sel = self.list.sel;
                match self.mode {
                    Mode::Menu => {
                        let item = self.menu_items().get(sel).copied().unwrap_or("");
                        match item {
                            "Now playing" => return Nav::Push(Box::new(NowPlaying::new())),
                            _ if self.count() == 0 => cx.say("No music found on the card"),
                            "All songs" => {
                                self.tracks = (0..self.count()).collect();
                                self.heading = "all songs".into();
                                self.goto(Mode::Tracks);
                            }
                            "Artists" | "Folders" => {
                                let a = item == "Artists";
                                self.group(a);
                                self.heading = item.to_lowercase();
                                self.goto(Mode::Groups(a));
                            }
                            _ => {
                                self.tracks = (0..self.count()).collect();
                                let n = self.tracks.len();
                                let at = (crate::media::status().count + sel * 7 + kit::now_nanos() as usize) % n.max(1);
                                self.play(at, cx, true);
                                return Nav::Push(Box::new(NowPlaying::new()));
                            }
                        }
                    }
                    Mode::Groups(_) => {
                        if let Some((n, m)) = self.groups.get(sel) {
                            self.heading = n.clone();
                            self.tracks = m.clone();
                            self.goto(Mode::Tracks);
                        }
                    }
                    Mode::Tracks => {
                        if sel < self.tracks.len() {
                            self.play(sel, cx, false);
                            return Nav::Push(Box::new(NowPlaying::new()));
                        }
                    }
                }
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let (n, done) = {
            let l = self.lib.lock().unwrap();
            (l.songs.len(), l.done)
        };
        let head = match self.mode {
            Mode::Menu => "library".to_string(),
            _ => self.heading.chars().take(26).collect(),
        };
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &head);
        let (bx, by, bw, bh) = (ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 24);
        match self.mode {
            Mode::Menu => {
                let items = self.menu_items();
                self.list.n = items.len();
                self.list.set(self.list.sel);
                let st = media::status();
                self.list.draw(g, t, bx, by, bw, bh - 14, ROW + 12, |g, i, y, sel| {
                    let it = items[i];
                    let ic: &[u8] = match it {
                        "Now playing" => &ICON_PLAY,
                        "All songs" => &ICON_NOTE,
                        "Artists" => &ICON_USER,
                        "Folders" => &ICON_FOLDER,
                        _ => &ICON_MUSIC,
                    };
                    g.icon(12, y + 6, ic, if sel { t.accent } else { t.ink });
                    g.text(32, y + 3, it, t.ink);
                    let sub = match it {
                        "Now playing" => st.title.clone(),
                        "All songs" => format!("{n} songs"),
                        "Artists" => "by artist tag".into(),
                        "Folders" => "by folder".into(),
                        _ => "random order".into(),
                    };
                    g.text_fit(32, y + 14, &sub, 30, t.dim);
                });
                let msg = if done { if n == 0 { "no music: put mp3/wav/ogg in /sdcard/Music".to_string() } else { format!("{n} songs found") } } else { format!("scanning the card... {n}") };
                g.tx_fit(&crate::gfx::assets::R11, ui::CX0, BODY_H - 12, &msg, ui::CX1 - ui::CX0, t.dim);
            }
            Mode::Groups(_) => {
                self.list.n = self.groups.len();
                self.list.set(self.list.sel);
                let groups = &self.groups;
                self.list.draw(g, t, bx, by, bw, bh, ROW + 12, |g, i, y, sel| {
                    g.icon(12, y + 6, if sel { &ICON_FOLDER } else { &ICON_NOTE }, if sel { t.accent } else { t.dim });
                    g.text_fit(32, y + 3, &groups[i].0, 28, t.ink);
                    g.text(32, y + 14, &format!("{} songs", groups[i].1.len()), t.dim);
                });
            }
            Mode::Tracks => {
                self.list.n = self.tracks.len();
                self.list.set(self.list.sel);
                let l = self.lib.lock().unwrap();
                let tracks = &self.tracks;
                let cur = media::status();
                self.list.draw(g, t, bx, by, bw, bh, ROW + 12, |g, i, y, _| {
                    let s = &l.songs[tracks[i]];
                    let on = cur.active && cur.title == s.title;
                    g.icon(12, y + 6, if on { &ICON_PLAY } else { &ICON_NOTE }, if on { t.accent } else { t.dim });
                    g.text_fit(32, y + 3, &s.title, 28, t.ink);
                    let sub = if s.artist.is_empty() { s.folder.clone() } else { s.artist.clone() };
                    g.text_fit(32, y + 14, &sub, 28, t.dim);
                });
            }
        }
    }
}

// ------------------------------------------------------------ now playing

pub struct NowPlaying;

impl NowPlaying {
    pub fn new() -> Self {
        NowPlaying
    }
}

impl Screen for NowPlaying {
    fn title(&self) -> String {
        "Now playing".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        let s = media::status();
        ("Stop".into(), if s.playing { "Pause".into() } else { "Play".into() }, "Back".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let s = media::status();
        match e {
            Ev::Press(Key::Ok) => {
                if s.active {
                    media::toggle_pause()
                } else if s.count > 0 {
                    media::next()
                }
            }
            Ev::Press(Key::Right) | Ev::Press(Key::Digit(6)) => media::next(),
            Ev::Press(Key::Left) | Ev::Press(Key::Digit(4)) => media::prev(),
            Ev::Long(Key::Right) | Ev::Press(Key::Digit(9)) => media::seek_by(15),
            Ev::Long(Key::Left) | Ev::Press(Key::Digit(7)) => media::seek_by(-15),
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => media::set_volume(s.volume + 1),
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => media::set_volume(s.volume.saturating_sub(1)),
            Ev::Press(Key::Digit(1)) => media::toggle_shuffle(),
            Ev::Press(Key::Digit(3)) => media::cycle_repeat(),
            Ev::Press(Key::SoftL) => media::stop(),
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let s = media::status();
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, if s.playing { "playing" } else if s.active { "paused" } else { "stopped" });
        // an equaliser that moves with the clock while playing
        let tick = kit::now_nanos() / 250_000_000;
        for i in 0..16u64 {
            let h = if s.playing {
                let v = (tick.wrapping_mul(2654435761).wrapping_add(i * 40503) >> 3) % 100;
                6 + (v as i32 * 36) / 100 + if i % 4 == 0 { 4 } else { 0 }
            } else {
                4
            };
            let x = 36 + i as i32 * 10;
            g.fill(x, 66 - h, 7, h, mix(t.accent, t.ground, 90 + (i as u32 * 6)));
        }
        let title: String = s.title.chars().take(28).collect();
        let tx = (W - 8 * title.chars().count() as i32) / 2;
        g.text_big(tx.max(4), 76, &title, t.ink);
        g.text_center(W / 2, 98, &s.artist.chars().take(36).collect::<String>(), t.dim);
        // progress
        let (x0, w) = (16, W - 32);
        g.fill(x0, 118, w, 4, t.faint);
        if s.total_s > 0 {
            g.fill(x0, 118, (w as u64 * s.pos_s.min(s.total_s) / s.total_s) as i32, 4, t.accent);
        }
        g.text(x0, 126, &dur(s.pos_s), t.dim);
        if s.total_s > 0 {
            g.text_right(x0 + w, 126, &dur(s.total_s), t.dim);
        }
        // transport
        g.text(60, 150, "|<", t.ink);
        g.icon(113, 147, if s.playing { &ICON_PAUSE } else { &ICON_PLAY }, t.accent);
        g.text(170, 150, ">|", t.ink);
        // volume
        g.text(16, 178, "vol", t.dim);
        ui::gauge(g, t, 44, 178, 120, 7, s.volume as f64 / 10.0, t.accent);
        g.text(172, 178, &format!("{}", s.volume), t.ink);
        let shuf = if s.shuffle { "on" } else { "off" };
        let rep = match s.repeat {
            Repeat::Off => "off",
            Repeat::All => "all",
            Repeat::One => "one",
        };
        g.text(16, 198, &format!("1 shuffle {shuf}"), if s.shuffle { t.accent } else { t.dim });
        g.text(130, 198, &format!("3 repeat {rep}"), if s.repeat != Repeat::Off { t.accent } else { t.dim });
        if s.count > 0 {
            g.text_center(W / 2, 218, &format!("track {} of {}", s.index + 1, s.count), t.dim);
        }
        if let Some(e) = &s.error {
            g.text_center(W / 2, 238, &e.chars().take(38).collect::<String>(), t.danger);
        }
        g.text_center(W / 2, BODY_H - 22, "up/dn volume  </> track", t.dim);
        g.text_center(W / 2, BODY_H - 12, "hold </> to seek", t.dim);
    }
}
