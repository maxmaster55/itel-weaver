//! Audiobooks: /sdcard/Audiobooks/<book>/ holds one or more MP3 parts
//! (played in name order as one book), an optional info.txt (`title=`,
//! `author=`, chapter lines `HH:MM:SS Title`, with or without `chapters=`)
//! and an optional cover.jpg / cover.png. Sound goes through src/media.rs
//! (`play_book`: no length scan, byte seeks, Sonic speed, sleep timer), so
//! calls, the headset button and unplugging pause it as they pause music.
//!
//! What is remembered sits next to the book in `.position` (key=value:
//! `pos` ms, `speed` percent, `played` unix time, one `mark` ms per
//! bookmark). media.rs writes the position through `save` every 60 s and
//! on pause, call, sleep, leaving and power off. A `.position` that cannot
//! be read is kept as `.position.bad` and not written over.

use super::{arrow, dur, kit};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::media::{self, Sleep};
use crate::ui::{self, List, BODY_H, CX0, CX1};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const SPEEDS: [u32; 6] = [75, 100, 125, 150, 175, 200];
const SPEED_LABELS: [&str; 6] = ["0.75", "1", "1.25", "1.5", "1.75", "2"];
const SLEEPS: [(&str, u64); 6] = [("Off", 0), ("15 min", 15), ("30 min", 30), ("45 min", 45), ("60 min", 60), ("End of chapter", 1)];

#[derive(Clone, Default)]
struct State {
    pos: u64,
    speed: u32,
    played: u64,
    marks: Vec<u64>,
}

struct Book {
    dir: PathBuf,
    title: String,
    author: String,
    /// the MP3 parts and their lengths (ms)
    parts: Vec<(PathBuf, u64)>,
    /// (start ms in the book, title)
    chapters: Vec<(u64, String)>,
    st: State,
}

/// One writer at a time for the .position files (the save hook runs on
/// its own threads).
static IO: Mutex<()> = Mutex::new(());

fn hms(s: &str) -> Option<u64> {
    s.split(':').try_fold(0u64, |a, p| Some(a * 60 + p.trim().parse::<u64>().ok()?)).map(|v| v * 1000)
}

/// The book's state; None when `.position` is there but could not be read
/// (then set aside as `.position.bad`, see apps::read_state_file).
fn read_state(dir: &Path) -> Option<State> {
    let mut st = State { speed: 100, ..Default::default() };
    for l in super::read_state_file(&dir.join(".position"))?.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let v = v.trim().parse().unwrap_or(0);
        match k {
            "pos" => st.pos = v,
            "speed" if SPEEDS.contains(&(v as u32)) => st.speed = v as u32,
            "played" => st.played = v,
            "mark" => st.marks.push(v),
            _ => {}
        }
    }
    Some(st)
}

/// Change a book's .position under the lock. Written over in place (one
/// small block on the card, no new file and rename each time); a file that
/// could not be read is not written over.
fn update(dir: &Path, f: impl FnOnce(&mut State)) -> State {
    use std::io::Write;
    let _g = IO.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut st) = read_state(dir) else {
        let mut st = State { speed: 100, ..Default::default() };
        f(&mut st);
        return st;
    };
    f(&mut st);
    let mut s = format!("pos={}\nspeed={}\nplayed={}\n", st.pos, st.speed, st.played);
    for m in &st.marks {
        s += &format!("mark={m}\n");
    }
    if let Ok(mut fh) = std::fs::OpenOptions::new().write(true).create(true).truncate(false).open(dir.join(".position")) {
        let _ = fh.write_all(s.as_bytes()).and_then(|_| fh.set_len(s.len() as u64));
    }
    st
}

/// A part's length in ms (media::cbr reads its header), kept per file and
/// size: the save hook and the library ask for every part each time.
fn part_ms(p: &Path) -> u64 {
    use std::collections::HashMap;
    static CACHE: Mutex<Option<HashMap<PathBuf, (u64, u64)>>> = Mutex::new(None);
    let size = std::fs::metadata(p).map_or(0, |m| m.len());
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let c = c.get_or_insert_with(HashMap::new);
    if let Some(&(sz, ms)) = c.get(p) {
        if sz == size {
            return ms;
        }
    }
    let ms = media::cbr(p).map_or(0, |c| c.2);
    c.insert(p.to_path_buf(), (size, ms));
    ms
}

fn now_s() -> u64 {
    kit::now_nanos() / 1_000_000_000
}

/// media.rs's save hook: (part file, ms in it) to the book's position.
fn save(part: &Path, ms: u64) {
    let Some(b) = part.parent().and_then(Book::load) else { return };
    let off: u64 = b.parts.iter().take_while(|p| p.0 != part).map(|p| p.1).sum();
    update(&b.dir, |st| {
        st.pos = off + ms;
        st.played = now_s();
    });
}

impl Book {
    fn load(dir: &Path) -> Option<Book> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp3"))).collect();
        if files.is_empty() {
            return None;
        }
        files.sort();
        let mut b = Book {
            dir: dir.to_path_buf(),
            title: dir.file_name()?.to_string_lossy().into_owned(),
            author: String::new(),
            parts: files.into_iter().map(|p| (part_ms(&p), p)).map(|(l, p)| (p, l)).collect(),
            chapters: Vec::new(),
            st: read_state(dir).unwrap_or(State { speed: 100, ..Default::default() }),
        };
        for l in std::fs::read_to_string(dir.join("info.txt")).unwrap_or_default().lines() {
            let l = l.trim();
            match l.split_once('=') {
                Some(("title", v)) => b.title = v.trim().into(),
                Some(("author", v)) => b.author = v.trim().into(),
                _ => {
                    let l = l.strip_prefix("chapters=").unwrap_or(l);
                    if let Some((t, name)) = l.split_once(' ') {
                        if let Some(ms) = hms(t).filter(|_| t.contains(':')) {
                            let i = b.chapters.partition_point(|c| c.0 <= ms);
                            b.chapters.insert(i, (ms, name.trim().into()));
                        }
                    }
                }
            }
        }
        Some(b)
    }
    fn total(&self) -> u64 {
        self.parts.iter().map(|p| p.1).sum()
    }
    /// Part index and ms in it for a book position.
    fn locate(&self, mut ms: u64) -> (usize, u64) {
        for (i, p) in self.parts.iter().enumerate() {
            if ms < p.1 || i + 1 == self.parts.len() {
                return (i, ms.min(p.1.saturating_sub(1000)));
            }
            ms -= p.1;
        }
        (0, 0)
    }
    /// Is media.rs playing (or paused in) this book? Then where.
    fn live(&self) -> Option<u64> {
        let s = media::status();
        let f = s.file?;
        let i = self.parts.iter().position(|p| p.0 == f)?;
        Some(self.parts[..i].iter().map(|p| p.1).sum::<u64>() + s.pos_ms)
    }
    fn pos(&self) -> u64 {
        self.live().unwrap_or(self.st.pos).min(self.total())
    }
    /// The chapter at `ms`, if the book has chapters.
    fn chapter(&self, ms: u64) -> Option<usize> {
        self.chapters.iter().rposition(|c| c.0 <= ms)
    }
    fn chapter_end(&self, i: usize) -> u64 {
        self.chapters.get(i + 1).map_or(self.total(), |c| c.0)
    }
    /// The sleep timer for the end of the chapter at `pos` (it may end in
    /// a later part).
    fn eoc_sleep(&self, pos: u64) -> Option<Sleep> {
        let (i, ms) = self.locate(self.chapter_end(self.chapter(pos)?));
        Some(Sleep::Pos(i, ms))
    }
    /// Play (or move the playing book) from `ms`. An end-of-chapter sleep
    /// timer moves to the chapter jumped to.
    fn go(&mut self, ms: u64, cx: &Cx) {
        let ms = ms.min(self.total().saturating_sub(1000));
        // off while moving, so the worker never sees the old end with the new place
        let eoc = matches!(media::sleep(), Some(Sleep::Pos(..)));
        if eoc {
            media::set_sleep(None);
        }
        let (i, at) = self.locate(ms);
        if media::status().file.as_ref() == Some(&self.parts[i].0) {
            media::seek_ms(at);
        } else {
            cx.snd.stop();
            media::play_book(self.parts.iter().map(|p| p.0.clone()).collect(), i, at, self.st.speed, cx.host);
        }
        if eoc {
            media::set_sleep(self.eoc_sleep(ms));
        }
        self.st.pos = ms;
    }
    fn left_label(&self, pos: u64) -> String {
        let total = self.total();
        let left = total.saturating_sub(pos) / 1000 * 100 / self.st.speed.max(1) as u64;
        let pct = if total > 0 { pos * 100 / total } else { 0 };
        format!("{pct}% · {} left", short(left))
    }
}

/// "3h 10m" / "42m"
fn short(s: u64) -> String {
    if s >= 3600 {
        format!("{}h {:02}m", s / 3600, s / 60 % 60)
    } else {
        format!("{}m", s.div_ceil(60))
    }
}

fn root(cx: &Cx) -> PathBuf {
    kit::card(cx).join("Audiobooks")
}

/// Every book, last played first, then by title. (Sorted by inserting:
/// a slice sort for one more element type costs kilobytes of binary, and
/// the same goes for chapters and bookmarks.)
fn scan_dir(dir: &Path) -> Vec<Book> {
    let mut v: Vec<Book> = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        if let Some(b) = Book::load(&e.path()) {
            let key = |x: &Book| (u64::MAX - x.st.played, x.title.to_lowercase());
            let k = key(&b);
            let i = v.partition_point(|x| key(x) <= k);
            v.insert(i, b);
        }
    }
    v
}

// ------------------------------------------------------------ library

pub struct Library {
    books: Vec<Book>,
    list: List,
    scanning: Option<std::sync::mpsc::Receiver<Vec<Book>>>,
}

impl Library {
    pub fn new() -> Self {
        media::on_save(save);
        Library { books: Vec::new(), list: List::new(), scanning: None }
    }
    /// A "Continue" row on top once something was played.
    fn cont(&self) -> usize {
        usize::from(self.books.first().is_some_and(|b| b.st.played > 0))
    }
}

impl Screen for Library {
    fn title(&self) -> String {
        "Audiobooks".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.books.is_empty() { String::new() } else { "Open".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        let dir = root(cx);
        let (tx, rx) = std::sync::mpsc::channel();
        // Scan off the UI thread so opening many MP3 headers never trips START_MS/HANG_MS.
        let _ = std::thread::Builder::new().name("ab-scan".into()).stack_size(256 * 1024).spawn(move || {
            let _ = tx.send(scan_dir(&dir));
        });
        self.scanning = Some(rx);
    }
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        if let Some(rx) = &self.scanning {
            if let Ok(books) = rx.try_recv() {
                self.books = books;
                self.list.n = self.books.len() + self.cont();
                self.list.set(self.list.sel);
                self.scanning = None;
            }
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match arrow(e) {
            Some(Key::Left) => return Nav::Pop,
            Some(Key::Right) => return self.key(Ev::Press(Key::Ok), cx),
            Some(k) => {
                self.list.key(k);
                return Nav::Stay;
            }
            None => {}
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::Ok) if !self.books.is_empty() => {
                let i = self.list.sel.saturating_sub(self.cont());
                Book::load(&self.books[i].dir).map_or(Nav::Stay, |b| Nav::Push(Box::new(Player::new(b, cx))))
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if self.books.is_empty() {
            if self.scanning.is_some() {
                ui::empty(g, t, cx, "Scanning...", "Looking in /sdcard/Audiobooks");
            } else {
                ui::empty(g, t, cx, "No audiobooks", "Put books in /sdcard/Audiobooks");
            }
            return;
        }
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "library");
        let (books, cont) = (&self.books, self.cont());
        let x = ui::GUTTER + 2;
        self.list.draw(g, t, x, 14, W - 2 * x, BODY_H - 22, 40, |g, i, y, sel| {
            let b = &books[i.saturating_sub(cont)];
            let (head, ic): (String, &[u8]) = if i < cont { (format!("Continue {}", b.title), &ICON_PLAY) } else { (b.title.clone(), &ICON_BOOK) };
            g.icon(CX0, y + 13, ic, if sel || i < cont { t.accent } else { t.dim });
            let tx = CX0 + 22;
            g.tx_fit(&SB13, tx, y + 16, &head, CX1 - tx, t.ink);
            let sub = if b.author.is_empty() { b.left_label(b.st.pos) } else { format!("{} · {}", b.author, b.left_label(b.st.pos)) };
            g.tx_fit(&R11, tx, y + 31, &sub, CX1 - tx, t.dim);
        });
    }
}

// ------------------------------------------------------------ player

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Main,
    Menu,
    Chapters,
    Marks,
    Sleep,
    Jump,
}

pub struct Player {
    b: Book,
    mode: Mode,
    list: List,
    menu: Vec<&'static str>,
    /// digits typed for "jump to", as HHMM
    jump: String,
    /// the cover, fitted: (w, h, RGB565)
    cover: Option<(u32, u32, Vec<u16>)>,
}

impl Player {
    fn new(b: Book, cx: &Cx) -> Self {
        let cover = ["cover.jpg", "cover.png"].iter().map(|n| b.dir.join(n)).find(|p| p.is_file()).and_then(|p| {
            let k = if p.extension().is_some_and(|e| e == "png") { super::fview::sniff::Kind::Png } else { super::fview::sniff::Kind::Jpeg };
            super::fview::image::decode(k, Some(&p), None).ok().map(|pic| super::fview::image::fit_copy(&pic, 48, 48))
        });
        let mut p = Player { b, mode: Mode::Main, list: List::new(), menu: Vec::new(), jump: String::new(), cover };
        if p.b.live().is_none() {
            // resume a little before where it stopped
            let at = p.b.st.pos.saturating_sub(5000);
            p.b.go(if at + 2000 >= p.b.total() { 0 } else { at }, cx);
        }
        p
    }
    fn open(&mut self, m: Mode, n: usize, sel: usize) {
        self.mode = m;
        self.list = List::new();
        self.list.n = n;
        self.list.set(sel);
    }
    fn skip(&mut self, ds: i64, cx: &Cx) {
        let p = self.b.pos() as i64 + ds * 1000;
        self.b.go(p.max(0) as u64, cx);
    }
    /// Next / previous chapter, or 5 minutes without chapters.
    fn chapter_step(&mut self, fwd: bool, cx: &Cx) {
        let pos = self.b.pos();
        let Some(c) = self.b.chapter(pos) else { return self.skip(if fwd { 300 } else { -300 }, cx) };
        let to = if fwd {
            self.b.chapter_end(c)
        } else if pos > self.b.chapters[c].0 + 3000 || c == 0 {
            self.b.chapters[c].0
        } else {
            self.b.chapters[c - 1].0
        };
        self.b.go(to, cx);
    }
    fn set_speed(&mut self, d: i32) {
        let i = SPEEDS.iter().position(|&s| s == self.b.st.speed).unwrap_or(1) as i32;
        let s = SPEEDS[(i + d).clamp(0, 5) as usize];
        self.b.st.speed = s;
        if self.b.live().is_some() {
            media::set_speed(s);
        }
        update(&self.b.dir, |st| st.speed = s);
    }
    fn set_sleep(&mut self, i: usize, cx: &mut Cx) {
        let (name, min) = SLEEPS[i];
        let s = match i {
            0 => None,
            5 => {
                let Some(s) = self.b.eoc_sleep(self.b.pos()) else { return cx.say("This book has no chapters") };
                Some(s)
            }
            _ => Some(Sleep::At(std::time::Instant::now() + std::time::Duration::from_secs(min * 60))),
        };
        media::set_sleep(s);
        cx.say(format!("Sleep timer: {}", name.to_lowercase()));
    }
    fn add_mark(&mut self, cx: &mut Cx) {
        let p = self.b.pos();
        self.b.st = update(&self.b.dir, |st| {
            let i = st.marks.partition_point(|&m| m <= p);
            st.marks.insert(i, p);
        });
        cx.say(format!("Bookmark at {}", dur(p / 1000)));
    }
    fn chapter_name(&self, ms: u64) -> String {
        self.b.chapter(ms).map_or(String::new(), |c| self.b.chapters[c].1.clone())
    }
}

impl Screen for Player {
    fn title(&self) -> String {
        match self.mode {
            Mode::Main => "Audiobook",
            Mode::Menu => "Options",
            Mode::Chapters => "Chapters",
            Mode::Marks => "Bookmarks",
            Mode::Sleep => "Sleep timer",
            Mode::Jump => "Jump to",
        }
        .into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        let s = |x: &str| x.to_string();
        match self.mode {
            Mode::Main => (s("Options"), s(if media::status().playing && self.b.live().is_some() { "Pause" } else { "Play" }), s("Back")),
            Mode::Marks if self.list.n > 0 => (s("Delete"), s("Go"), s("Back")),
            Mode::Jump => (String::new(), s("Go"), s(if self.jump.is_empty() { "Back" } else { "Delete" })),
            _ => (String::new(), s("OK"), s("Back")),
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.mode != Mode::Main {
            if let (Some(k @ (Key::Up | Key::Down)), true) = (arrow(e), self.mode != Mode::Jump) {
                self.list.key(k);
                return Nav::Stay;
            }
            let sel = self.list.sel;
            match (self.mode, e) {
                (Mode::Jump, Ev::Press(Key::Digit(d))) if self.jump.len() < 4 => self.jump.push((b'0' + d) as char),
                (Mode::Jump, Ev::Press(Key::SoftR)) if !self.jump.is_empty() => {
                    self.jump.pop();
                }
                (Mode::Jump, Ev::Press(Key::Ok)) => {
                    let v: u64 = self.jump.parse().unwrap_or(0);
                    let ms = (v / 100 * 3600 + v % 100 * 60) * 1000;
                    if ms >= self.b.total() {
                        cx.say(format!("The book is {} long", dur(self.b.total() / 1000)));
                    } else {
                        self.b.go(ms, cx);
                        self.mode = Mode::Main;
                    }
                }
                (Mode::Menu | Mode::Jump, Ev::Press(Key::SoftR)) => self.mode = Mode::Main,
                // back to the options, on the entry that was open
                (m, Ev::Press(Key::SoftR)) => {
                    let name = match m {
                        Mode::Chapters => "Chapters",
                        Mode::Marks => "Bookmarks",
                        _ => "Sleep timer",
                    };
                    let i = self.menu.iter().position(|&x| x == name).unwrap_or(0);
                    self.open(Mode::Menu, self.menu.len(), i);
                }
                (Mode::Marks, Ev::Press(Key::SoftL)) if sel < self.b.st.marks.len() => {
                    let m = self.b.st.marks[sel];
                    self.b.st = update(&self.b.dir, |st| st.marks.retain(|&x| x != m));
                    self.list.n = self.b.st.marks.len();
                    self.list.set(sel);
                }
                (_, Ev::Press(Key::Ok)) => match self.mode {
                    Mode::Menu => match self.menu[sel] {
                        "Chapters" => {
                            let c = self.b.chapter(self.b.pos()).unwrap_or(0);
                            self.open(Mode::Chapters, self.b.chapters.len(), c);
                        }
                        "Bookmarks" => self.open(Mode::Marks, self.b.st.marks.len(), 0),
                        "Add bookmark" => {
                            self.add_mark(cx);
                            self.mode = Mode::Main;
                        }
                        "Jump to time" => {
                            self.jump.clear();
                            self.mode = Mode::Jump;
                        }
                        _ => self.open(Mode::Sleep, SLEEPS.len(), 0),
                    },
                    Mode::Chapters => {
                        self.b.go(self.b.chapters[sel].0, cx);
                        self.mode = Mode::Main;
                    }
                    Mode::Marks if sel < self.b.st.marks.len() => {
                        self.b.go(self.b.st.marks[sel], cx);
                        self.mode = Mode::Main;
                    }
                    Mode::Sleep => {
                        self.set_sleep(sel, cx);
                        self.mode = Mode::Main;
                    }
                    _ => {}
                },
                _ => {}
            }
            return Nav::Stay;
        }
        let s = media::status();
        match e {
            Ev::Press(Key::Ok) => {
                if self.b.live().is_some() {
                    media::toggle_pause();
                } else {
                    self.b.go(self.b.st.pos, cx);
                }
            }
            Ev::Press(Key::Left | Key::Digit(4)) | Ev::Repeat(Key::Left) => self.skip(-30, cx),
            Ev::Press(Key::Right | Key::Digit(6)) | Ev::Repeat(Key::Right) => self.skip(30, cx),
            Ev::Press(Key::Digit(1)) => self.chapter_step(false, cx),
            Ev::Press(Key::Digit(3)) => self.chapter_step(true, cx),
            Ev::Press(Key::Star) => self.set_speed(-1),
            Ev::Press(Key::Hash) => self.set_speed(1),
            Ev::Press(Key::Digit(5)) => self.add_mark(cx),
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => media::set_volume(s.volume + 1),
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => media::set_volume(s.volume.saturating_sub(1)),
            Ev::Press(Key::SoftL) => {
                self.menu = ["Chapters", "Bookmarks", "Add bookmark", "Jump to time", "Sleep timer"].into_iter().filter(|m| *m != "Chapters" || !self.b.chapters.is_empty()).collect();
                self.open(Mode::Menu, self.menu.len(), 0);
            }
            Ev::Press(Key::SoftR) => {
                media::save_now();
                return Nav::Pop;
            }
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let s = media::status();
        let live = self.b.live().is_some();
        let pos = self.b.pos();
        if self.mode != Mode::Main {
            ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &self.title().to_lowercase());
            let x = ui::GUTTER + 2;
            let (b, menu) = (&self.b, &self.menu);
            match self.mode {
                Mode::Jump => {
                    let d = format!("{:0>4}", self.jump);
                    g.tx_center(&M52, W / 2, 110, &format!("{}:{}", &d[..2], &d[2..]), if self.jump.is_empty() { t.dim } else { t.ink });
                    g.tx_center(&R11, W / 2, 140, "type hours and minutes", t.dim);
                    g.tx_center(&R11, W / 2, 156, &format!("the book is {} long", dur(b.total() / 1000)), t.dim);
                }
                Mode::Marks if b.st.marks.is_empty() => {
                    g.tx_center(&SB13, W / 2, 110, "No bookmarks yet", t.ink);
                    g.tx_center(&R11, W / 2, 128, "press 5 while listening", t.dim);
                }
                m => self.list.draw(g, t, x, 14, W - 2 * x, BODY_H - 22, 26, |g, i, y, _| {
                    let (a, z) = match m {
                        Mode::Menu => (menu[i].to_string(), String::new()),
                        Mode::Chapters => (b.chapters[i].1.clone(), dur(b.chapters[i].0 / 1000)),
                        Mode::Marks => (dur(b.st.marks[i] / 1000), b.chapter(b.st.marks[i]).map_or(String::new(), |c| b.chapters[c].1.clone())),
                        _ => (SLEEPS[i].0.to_string(), String::new()),
                    };
                    let zw = if z.is_empty() { 0 } else { g.tx_right(&R11, CX1, y + 17, &z, t.dim) + 8 };
                    g.tx_fit(&M13, CX0, y + 17, &a, CX1 - CX0 - zw, t.ink);
                }),
            }
            return;
        }
        // the book: cover, title, author, chapter
        let state = if !live { "stopped" } else if s.playing { "playing" } else { "paused" };
        ui::panel(g, t, 2, 6, W - 4, 66, state);
        let mut tx = CX0;
        if let Some((w, h, px)) = &self.cover {
            for y in 0..*h {
                for x in 0..*w {
                    let c = px[(y * w + x) as usize] as u32;
                    g.pixel(CX0 + x as i32, 18 + y as i32, ((c >> 11) << 19) | (((c >> 5) & 63) << 10) | ((c & 31) << 3));
                }
            }
            tx += *w as i32 + 8;
        }
        g.tx_fit(&SB13, tx, 30, &self.b.title, CX1 - tx, t.ink);
        g.tx_fit(&R11, tx, 46, &self.b.author, CX1 - tx, t.dim);
        g.tx_fit(&M11, tx, 62, &self.chapter_name(pos), CX1 - tx, t.accent);
        // time: big elapsed, the total, a bar
        let total = self.b.total();
        ui::panel(g, t, 2, 80, W - 4, 74, "");
        g.tx_center(&M52, W / 2, 124, &dur(pos / 1000), t.ink);
        ui::gauge(g, t, CX0, 132, CX1 - CX0, 5, if total > 0 { pos as f64 / total as f64 } else { 0.0 }, t.accent);
        g.tx(&R11, CX0, 150, &self.b.left_label(pos), t.dim);
        g.tx_right(&R11, CX1, 150, &dur(total / 1000), t.dim);
        // speed
        g.tx(&M11, CX0, 172, "SPEED", t.dim);
        g.tx_right(&R11, CX1, 172, "* slower  # faster", t.dim);
        let sel = SPEEDS.iter().position(|&v| v == self.b.st.speed).unwrap_or(1);
        ui::segmented(g, t, ui::GUTTER, 178, W - 2 * ui::GUTTER, 22, &SPEED_LABELS, sel as f64, sel);
        // sleep timer and keys
        ui::panel(g, t, 2, 208, W - 4, BODY_H - 212, "");
        let sl = match s.sleep_s {
            Some(v) if live && v > 99 * 3600 => "Sleep at the chapter's end".into(), // in a later part
            Some(v) if live => format!("Sleep in {}", if v >= 60 { short(v) } else { format!("{v} s") }),
            _ => "Sleep off".into(),
        };
        g.tx(&R11, CX0, 224, &sl, if s.sleep_s.is_some() { t.accent } else { t.dim });
        g.tx_right(&R11, CX1, 224, &format!("{} marks", self.b.st.marks.len()), t.dim);
        let ch = if self.b.chapters.is_empty() { "-/+5 min" } else { "chapter" };
        g.tx(&R11, CX0, 240, &format!("4/6 -/+30 s · 1/3 {ch} · 5 mark"), t.dim);
        if let Some(e) = s.error.filter(|_| !live) {
            g.tx_fit(&R11, CX0, 256, &e, CX1 - CX0, t.danger);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(parts: &[u64], chapters: &[u64]) -> Book {
        Book {
            dir: PathBuf::new(),
            title: String::new(),
            author: String::new(),
            parts: parts.iter().map(|&l| (PathBuf::new(), l)).collect(),
            chapters: chapters.iter().map(|&c| (c, String::new())).collect(),
            st: State { speed: 100, ..Default::default() },
        }
    }

    #[test]
    fn times() {
        assert_eq!(hms("01:02:03"), Some(3_723_000));
        assert_eq!(hms("4:05"), Some(245_000));
        assert_eq!(hms("x:05"), None);
    }

    #[test]
    fn parts_and_chapters() {
        let b = book(&[10_000, 20_000], &[0, 15_000]);
        assert_eq!(b.total(), 30_000);
        assert_eq!(b.locate(5_000), (0, 5_000));
        assert_eq!(b.locate(12_000), (1, 2_000));
        assert_eq!(b.locate(99_000), (1, 19_000)); // past the end: near the end
        assert_eq!(b.chapter(14_999), Some(0));
        assert_eq!(b.chapter(15_000), Some(1));
        assert_eq!(b.chapter_end(0), 15_000);
        assert_eq!(b.chapter_end(1), 30_000);
        assert_eq!(book(&[1], &[]).chapter(0), None);
        // the first chapter ends 5 s into the second part
        assert!(b.eoc_sleep(5_000) == Some(Sleep::Pos(1, 5_000)));
        assert!(b.eoc_sleep(16_000) == Some(Sleep::Pos(1, 19_000)));
    }

    #[test]
    fn state_file() {
        let d = std::env::temp_dir().join(format!("wtui-ab-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        update(&d, |s| {
            s.pos = 42;
            s.speed = 150;
            s.marks = vec![1, 2];
        });
        let s = read_state(&d).unwrap();
        assert_eq!((s.pos, s.speed, s.marks), (42, 150, vec![1, 2]));
        // a shorter state written over a longer one leaves no tail
        update(&d, |s| s.marks.clear());
        assert_eq!(std::fs::read_to_string(d.join(".position")).unwrap(), "pos=42\nspeed=150\nplayed=0\n");
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn unreadable_state_is_kept_not_overwritten() {
        let d = std::env::temp_dir().join(format!("wtui-ab-bad-{}", std::process::id()));
        std::fs::create_dir_all(d.join(".position")).unwrap(); // a directory: read fails
        let st = update(&d, |s| s.pos = 7);
        assert_eq!(st.pos, 7);
        assert!(d.join(".position.bad").is_dir(), "set aside");
        assert!(!d.join(".position").exists(), "not written over");
        std::fs::remove_dir_all(d).unwrap();
    }
}
