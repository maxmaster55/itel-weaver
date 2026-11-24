//! Reader: text books from the card (/sdcard/Books, then anywhere on the
//! card): .txt, .md, .html and .epub (shown as plain text: the chapter
//! files of the book in name order). The place in each book is remembered
//! in <data>/reader.txt.

use super::browser::html_to_text;
use super::textview::TextView;
use super::{arrow, kit};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};
use std::path::{Path, PathBuf};

const MAX_TEXT: usize = 2_000_000;

fn is_book(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref(), Some("txt" | "md" | "epub" | "html" | "htm"))
}

fn find_books(root: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if e.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        if p.is_dir() {
            if depth < 3 && !p.ends_with("apps") && !p.ends_with("Music") {
                find_books(&p, depth + 1, out);
            }
        } else if is_book(&p) && out.len() < 400 {
            out.push(p);
        }
    }
}

// ---------------------------------------------------------------- epub

fn u16le(b: &[u8], i: usize) -> usize {
    b.get(i..i + 2).map_or(0, |x| u16::from_le_bytes([x[0], x[1]]) as usize)
}
fn u32le(b: &[u8], i: usize) -> usize {
    b.get(i..i + 4).map_or(0, |x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]) as usize)
}

/// The text of the xhtml files in a zip, in name order.
pub fn epub_text(z: &[u8]) -> Result<String, String> {
    let eocd = (0..z.len().saturating_sub(21)).rev().take(70_000).find(|&i| z[i..i + 4] == [0x50, 0x4b, 5, 6]).ok_or("Not a zip/epub file")?;
    let n = u16le(z, eocd + 10);
    let mut p = u32le(z, eocd + 16);
    let mut files: Vec<(String, usize, usize, usize, usize)> = Vec::new(); // name, method, csize, usize, local
    for _ in 0..n {
        if z.get(p..p + 4) != Some(&[0x50, 0x4b, 1, 2]) {
            break;
        }
        let (method, cs, us, nl, el, cl, lo) = (u16le(z, p + 10), u32le(z, p + 20), u32le(z, p + 24), u16le(z, p + 28), u16le(z, p + 30), u16le(z, p + 32), u32le(z, p + 42));
        let name = String::from_utf8_lossy(z.get(p + 46..p + 46 + nl).unwrap_or(&[])).into_owned();
        files.push((name, method, cs, us, lo));
        p += 46 + nl + el + cl;
    }
    files.retain(|f| {
        let l = f.0.to_ascii_lowercase();
        l.ends_with(".xhtml") || l.ends_with(".html") || l.ends_with(".htm")
    });
    files.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = String::new();
    for (_, method, cs, us, lo) in files {
        if us > 4_000_000 {
            continue;
        }
        let (nl, el) = (u16le(z, lo + 26), u16le(z, lo + 28));
        let start = lo + 30 + nl + el;
        let Some(data) = z.get(start..start + cs) else { continue };
        let raw = match method {
            0 => data.to_vec(),
            8 => match miniz_oxide::inflate::decompress_to_vec(data) {
                Ok(v) => v,
                Err(_) => continue,
            },
            _ => continue,
        };
        out.push_str(&html_to_text(&String::from_utf8_lossy(&raw), &mut Vec::new()));
        out.push_str("\n\n");
        if out.len() > MAX_TEXT {
            break;
        }
    }
    if out.trim().is_empty() {
        Err("No readable chapters in this book".into())
    } else {
        Ok(out)
    }
}

pub fn load_text(p: &Path) -> Result<String, String> {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let len = std::fs::metadata(p).map_err(|e| e.to_string())?.len();
    if len > 12_000_000 {
        return Err("File too big for the reader (12 MB max)".into());
    }
    let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
    match ext.as_str() {
        "epub" => epub_text(&bytes),
        "html" | "htm" => Ok(html_to_text(&String::from_utf8_lossy(&bytes), &mut Vec::new())),
        _ => {
            let mut s = String::from_utf8_lossy(&bytes).replace('\r', "").replace('\t', "    ");
            s.truncate(s.char_indices().nth(MAX_TEXT).map_or(s.len(), |(i, _)| i));
            Ok(s.chars().map(|c| if c == '\n' || (' '..='~').contains(&c) { c } else { '?' }).collect())
        }
    }
}

// ---------------------------------------------------------------- screens

pub struct Reader {
    list: List,
    books: Vec<PathBuf>,
    root: PathBuf,
    scanned: bool,
    scanning: Option<std::sync::mpsc::Receiver<Vec<PathBuf>>>,
}

impl Reader {
    pub fn new() -> Self {
        Reader { list: List::new(), books: Vec::new(), root: PathBuf::new(), scanned: false, scanning: None }
    }
}

impl Screen for Reader {
    fn title(&self) -> String {
        "Reader".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.books.is_empty() { String::new() } else { "Read".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if !self.scanned {
            self.scanned = true;
            self.root = kit::card(cx);
            let root = self.root.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            // Scan on a background thread so a full SD card never trips START_MS before Ready.
            let _ = std::thread::Builder::new().name("books-scan".into()).stack_size(256 * 1024).spawn(move || {
                let mut v = Vec::new();
                find_books(&root.join("Books"), 0, &mut v);
                find_books(&root, 0, &mut v);
                v.dedup();
                let mut seen = std::collections::HashSet::new();
                v.retain(|p| seen.insert(p.clone()));
                let _ = tx.send(v);
            });
            self.scanning = Some(rx);
        }
    }
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        if let Some(rx) = &self.scanning {
            if let Ok(v) = rx.try_recv() {
                self.books = v;
                self.list.n = self.books.len();
                self.list.set(self.list.sel);
                self.scanning = None;
            }
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                if let Some(p) = self.books.get(self.list.sel) {
                    return Nav::Push(Box::new(Book::new(p.clone(), cx)));
                }
            }
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "books");
        if self.scanning.is_some() && self.books.is_empty() {
            g.text(ui::CX0, 22, "scanning for books...", t.dim);
            return;
        }
        if self.books.is_empty() {
            g.text(ui::CX0, 22, "no books: put .txt or .epub", t.dim);
            g.text(ui::CX0, 34, "files in /sdcard/Books", t.dim);
            return;
        }
        let (books, root) = (&self.books, &self.root);
        self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 20 - 4, ROW + 12, |g, i, y, sel| {
            g.icon(12, y + 6, &ICON_BOOK, if sel { t.accent } else { t.dim });
            let n = books[i].file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            g.text_fit(30, y + 3, &n, 28, t.ink);
            let d = books[i].parent().and_then(|d| d.strip_prefix(root).ok()).map(|d| d.to_string_lossy().into_owned()).unwrap_or_default();
            let ext = books[i].extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
            g.text_fit(30, y + 14, &format!("{ext} {d}"), 28, t.dim);
        });
    }
}

/// An open book; also used to open a text file given by path.
pub struct Book {
    path: PathBuf,
    view: Option<TextView>,
    err: Option<String>,
    loading: Option<std::sync::mpsc::Receiver<Result<TextView, String>>>,
    dirty: bool,
}

fn pos_file(cx: &Cx) -> PathBuf {
    cx.path("reader.txt")
}

impl Book {
    pub fn new(path: PathBuf, cx: &Cx) -> Self {
        let p = path.clone();
        let pos = pos_file(cx);
        let (tx, rx) = std::sync::mpsc::channel();
        // Parse/inflate EPUB and wrap lines off the UI thread so large books
        // never block past HANG_MS; Back always escapes while loading.
        let _ = std::thread::Builder::new().name("book-load".into()).stack_size(512 * 1024).spawn(move || {
            let res = load_text(&p).map(|t| {
                let mut v = TextView::new(&t);
                let key = p.to_string_lossy().into_owned();
                if let Ok(s) = crate::cardq::read_to_string(pos) {
                    if let Some(n) = s.lines().find_map(|l| l.strip_prefix(&format!("{key}\t"))).and_then(|n| n.parse::<usize>().ok()) {
                        v.top = n.min(v.lines.len().saturating_sub(1));
                    }
                }
                v
            });
            let _ = tx.send(res);
        });
        Book { path, view: None, err: None, loading: Some(rx), dirty: false }
    }
    fn remember(&self, cx: &Cx) {
        let Some(v) = &self.view else { return };
        let key = self.path.to_string_lossy().into_owned();
        let old = crate::cardq::read_to_string(pos_file(cx)).unwrap_or_default();
        let mut keep: Vec<&str> = old.lines().filter(|l| !l.starts_with(&format!("{key}\t"))).collect();
        let me = format!("{key}\t{}", v.top);
        keep.push(&me);
        let from = keep.len().saturating_sub(30);
        let _ = crate::cardq::put(pos_file(cx), keep[from..].join("\n") + "\n", crate::cardq::When::Lazy);
    }
}

impl Screen for Book {
    fn title(&self) -> String {
        self.path.file_stem().map(|s| s.to_string_lossy().chars().take(14).collect()).unwrap_or_default()
    }
    fn bare(&self) -> bool {
        false
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), self.view.as_ref().map_or(String::new(), |v| format!("{}%", v.pct())), "Back".into())
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(v) = &mut self.view {
            if v.key(e) {
                self.dirty = true;
                return Nav::Stay;
            }
        }
        if let Ev::Press(Key::SoftR) = e {
            self.remember(cx);
            return Nav::Pop;
        }
        Nav::Stay
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if let Some(rx) = &self.loading {
            if let Ok(res) = rx.try_recv() {
                match res {
                    Ok(v) => self.view = Some(v),
                    Err(e) => self.err = Some(e),
                }
                self.loading = None;
            }
        }
        if std::mem::take(&mut self.dirty) {
            self.remember(cx);
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        if self.loading.is_some() {
            ui::panel(g, &cx.t, 2, 6, W - 4, BODY_H - 8, "reader");
            g.text_center(W / 2, BODY_H / 2 - 6, "opening...", cx.t.dim);
            return;
        }
        match (&self.view, &self.err) {
            (Some(v), _) => v.draw(g, &cx.t),
            (_, Some(e)) => {
                g.text(ui::CX0, 20, e, cx.t.danger);
            }
            _ => {}
        }
    }
}
