//! Files: browse /sdcard and open most file types (apps/fview). Options (left
//! soft key): open as text / hex, details, copy / cut / paste, rename, delete
//! (with confirm), new folder / text file, mark several files (#), sort,
//! hidden files, search by name, jump to the card or a recent folder, storage
//! free / used, install a .wasm app, import a .vcf. The set follows the old
//! WeaverOS file manager (os/shell/src/screens/files.rs).

use super::fview::{self, sniff::{self, human, Kind}, Force};
use super::{arrow, blink, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::t9::Mode;
use crate::ui::{self, List, BODY_H, ROW};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

struct Shared {
    clip: Vec<PathBuf>,
    cut: bool,
    sort: u8,
    hidden: bool,
    recent: Vec<PathBuf>,
}

/// Survives leaving and re-entering Files (clipboard, sort, recent folders).
static SH: Mutex<Shared> = Mutex::new(Shared { clip: Vec::new(), cut: false, sort: 0, hidden: false, recent: Vec::new() });

fn sh() -> std::sync::MutexGuard<'static, Shared> {
    SH.lock().unwrap_or_else(|e| e.into_inner())
}

const SORTS: [&str; 4] = ["Name", "Size", "Date", "Type"];

struct Ent {
    name: String,
    dir: bool,
    size: u64,
    mtime: i64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Open,
    OpenText,
    OpenHex,
    Details,
    Copy,
    Cut,
    Paste,
    Rename,
    Delete,
    NewFolder,
    NewText,
    Mark,
    MarkAll,
    ClearMarks,
    Sort,
    Hidden,
    Search,
    ClearSearch,
    Card,
    Recent,
    Storage,
    Install,
    Import,
    Refresh,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum NameAct {
    Rename,
    Folder,
    Text,
    Search,
}

enum Ov {
    None,
    Menu { list: List, items: Vec<Act> },
    Name { act: NameAct, field: Field, from: String },
    Delete(Vec<String>),
    Info { title: String, rows: Vec<(String, String)> },
    Recent { list: List, paths: Vec<PathBuf> },
    Busy(String, std::sync::mpsc::Receiver<String>),
}

pub struct Files {
    root: PathBuf,
    cwd: PathBuf,
    ents: Vec<Ent>,
    list: List,
    marked: BTreeSet<String>,
    filter: String,
    err: Option<String>,
    ov: Ov,
    free: Option<(u64, u64)>,
    started: bool,
}

fn fmt_time(secs: i64) -> String {
    // SAFETY: localtime_r fills the zeroed tm we give it.
    unsafe {
        let t = secs as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        format!("{:04}-{:02}-{:02} {:02}:{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min)
    }
}

fn short_date(secs: i64) -> String {
    fmt_time(secs).get(5..10).unwrap_or("").to_string()
}

/// (total, free) bytes of the filesystem holding `p`.
fn statvfs(p: &Path) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(p.to_string_lossy().as_bytes()).ok()?;
    // SAFETY: statvfs writes a struct statvfs; zeroed is a valid start.
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(c.as_ptr(), &mut s) != 0 {
            return None;
        }
        let fr = s.f_frsize as u64;
        Some((s.f_blocks as u64 * fr, s.f_bavail as u64 * fr))
    }
}

fn walk(p: &Path, count: &mut u64, bytes: &mut u64, depth: u32) {
    let Ok(rd) = std::fs::read_dir(p) else { return };
    for e in rd.flatten() {
        if *count >= 4000 {
            return;
        }
        *count += 1;
        if let Ok(m) = e.metadata() {
            if m.is_dir() && depth < 6 {
                walk(&e.path(), count, bytes, depth + 1);
            } else {
                *bytes += m.len();
            }
        }
    }
}

fn perms(mode: u32) -> String {
    let mut s = String::new();
    for sh in [6, 3, 0] {
        let b = (mode >> sh) & 7;
        s.push(if b & 4 != 0 { 'r' } else { '-' });
        s.push(if b & 2 != 0 { 'w' } else { '-' });
        s.push(if b & 1 != 0 { 'x' } else { '-' });
    }
    s
}

fn copy_rec(from: &Path, to: &Path) -> std::io::Result<()> {
    if to.starts_with(from) {
        return Err(std::io::Error::other("cannot copy a folder into itself"));
    }
    if from.is_dir() {
        std::fs::create_dir(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            copy_rec(&e.path(), &to.join(e.file_name()))?;
        }
        Ok(())
    } else {
        std::fs::copy(from, to).map(|_| ())
    }
}

fn remove_any(p: &Path) -> std::io::Result<()> {
    if p.is_dir() {
        std::fs::remove_dir_all(p)
    } else {
        std::fs::remove_file(p)
    }
}

/// `name`, or `name_copy`, `name_copy2` ... when it exists in `dir`.
fn unique(dir: &Path, name: &str) -> PathBuf {
    let p = dir.join(name);
    if !p.exists() {
        return p;
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s.to_string(), format!(".{e}")),
        _ => (name.to_string(), String::new()),
    };
    for n in 1.. {
        let c = dir.join(format!("{stem}_copy{}{ext}", if n == 1 { String::new() } else { n.to_string() }));
        if !c.exists() {
            return c;
        }
    }
    p
}

/// Paste the clipboard into `dir`; the count and the first error.
fn paste(dir: &Path) -> (usize, Option<String>) {
    let (clip, cut) = {
        let s = sh();
        (s.clip.clone(), s.cut)
    };
    let mut n = 0;
    for from in clip {
        let Some(name) = from.file_name().map(|s| s.to_string_lossy().to_string()) else { continue };
        if cut && from.parent() == Some(dir) {
            continue; // already here
        }
        let to = unique(dir, &name);
        let r = if cut {
            std::fs::rename(&from, &to).or_else(|_| copy_rec(&from, &to).and_then(|_| remove_any(&from)))
        } else {
            copy_rec(&from, &to)
        };
        match r {
            Ok(()) => n += 1,
            Err(e) => return (n, Some(format!("{name}: {e}"))),
        }
    }
    if cut {
        sh().clip.clear();
    }
    (n, None)
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains('/') && !s.contains('\0')
}

impl Files {
    pub fn new() -> Self {
        Files { root: "/sdcard".into(), cwd: "/sdcard".into(), ents: Vec::new(), list: List::new(), marked: BTreeSet::new(), filter: String::new(), err: None, ov: Ov::None, free: None, started: false }
    }

    fn init(&mut self, host: bool) {
        if host || !Path::new("/sdcard").exists() {
            // PC test: WTUI_FILES=dir, else the home folder
            let r: PathBuf = std::env::var("WTUI_FILES").or_else(|_| std::env::var("HOME")).unwrap_or("/".into()).into();
            if host || !Path::new("/sdcard").exists() {
                self.root = r.clone();
                self.cwd = r;
            }
        }
        self.started = true;
    }

    fn load(&mut self) {
        let (sort, hidden) = {
            let s = sh();
            (s.sort, s.hidden)
        };
        self.ents.clear();
        self.err = None;
        let q = self.filter.to_lowercase();
        match std::fs::read_dir(&self.cwd) {
            Ok(rd) => {
                for e in rd.flatten() {
                    let name: String = e.file_name().to_string_lossy().into();
                    if (!hidden && name.starts_with('.')) || (!q.is_empty() && !name.to_lowercase().contains(&q)) {
                        continue;
                    }
                    let m = e.metadata().ok();
                    let mtime = m.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
                    self.ents.push(Ent { dir: m.as_ref().is_some_and(|m| m.is_dir()), size: m.map_or(0, |m| m.len()), mtime, name });
                }
            }
            Err(e) => self.err = Some(e.to_string()),
        }
        self.ents.sort_by(|a, b| {
            let by = match sort {
                1 => b.size.cmp(&a.size),
                2 => b.mtime.cmp(&a.mtime),
                3 => sniff::ext(&a.name).cmp(&sniff::ext(&b.name)),
                _ => std::cmp::Ordering::Equal,
            };
            b.dir.cmp(&a.dir).then(by).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        self.marked.retain(|n| self.ents.iter().any(|e| &e.name == n));
        self.free = statvfs(&self.cwd);
        let sel = self.list.sel;
        self.list = List::new();
        self.list.n = self.ents.len();
        self.list.set(sel);
    }

    fn goto(&mut self, p: PathBuf) {
        self.cwd = p.clone();
        self.filter.clear();
        self.marked.clear();
        {
            let mut s = sh();
            s.recent.retain(|r| r != &p);
            s.recent.insert(0, p);
            s.recent.truncate(8);
        }
        self.list = List::new();
        self.load();
    }

    fn up(&mut self) -> bool {
        if self.cwd == self.root || self.cwd == Path::new("/") {
            return false;
        }
        let from = self.cwd.file_name().map(|s| s.to_string_lossy().to_string());
        self.cwd.pop();
        self.filter.clear();
        self.marked.clear();
        self.list = List::new();
        self.load();
        if let Some(i) = from.and_then(|f| self.ents.iter().position(|e| e.name == f)) {
            self.list.set(i);
        }
        true
    }

    fn focus(&self) -> Option<&Ent> {
        self.ents.get(self.list.sel)
    }

    /// The marked names, or the one under the cursor.
    fn targets(&self) -> Vec<String> {
        if self.marked.is_empty() {
            self.focus().map(|e| vec![e.name.clone()]).unwrap_or_default()
        } else {
            self.marked.iter().cloned().collect()
        }
    }

    fn menu(&self) -> Ov {
        let mut items = Vec::new();
        let foc = self.focus();
        let kind = foc.filter(|e| !e.dir).map(|e| fview::kind_of(&self.cwd.join(&e.name)));
        if foc.is_some() {
            items.push(Act::Open);
            if kind.is_some() {
                items.push(Act::OpenText);
                items.push(Act::OpenHex);
            }
            items.push(Act::Details);
        }
        if kind == Some(Kind::Wasm) {
            items.push(Act::Install);
        }
        if kind == Some(Kind::Vcf) {
            items.push(Act::Import);
        }
        if foc.is_some() {
            items.extend([Act::Copy, Act::Cut]);
        }
        if !sh().clip.is_empty() {
            items.push(Act::Paste);
        }
        if foc.is_some() {
            items.extend([Act::Rename, Act::Delete]);
        }
        items.extend([Act::NewFolder, Act::NewText]);
        if foc.is_some() {
            items.push(Act::Mark);
        }
        items.push(Act::MarkAll);
        if !self.marked.is_empty() {
            items.push(Act::ClearMarks);
        }
        items.extend([Act::Sort, Act::Hidden, Act::Search]);
        if !self.filter.is_empty() {
            items.push(Act::ClearSearch);
        }
        items.extend([Act::Card, Act::Recent, Act::Storage, Act::Refresh]);
        let mut list = List::new();
        list.n = items.len();
        Ov::Menu { list, items }
    }

    fn name_dialog(&mut self, act: NameAct, init: &str) {
        let mut field = Field::new(Mode::Lower, 80);
        field.s = init.to_string();
        self.ov = Ov::Name { act, field, from: init.to_string() };
    }

    fn open_focus(&mut self, cx: &mut Cx, force: Option<Force>) -> Nav {
        let Some(en) = self.focus() else { return Nav::Stay };
        let p = self.cwd.join(&en.name);
        if en.dir {
            self.goto(p);
            return Nav::Stay;
        }
        fview::open(&p, cx, force)
    }

    fn details(&self) -> Ov {
        let Some(en) = self.focus() else { return Ov::None };
        let p = self.cwd.join(&en.name);
        let md = std::fs::metadata(&p).ok();
        let mut rows = vec![("Name".to_string(), en.name.clone())];
        if en.dir {
            let (mut n, mut b) = (0, 0);
            walk(&p, &mut n, &mut b, 0);
            rows.push(("Type".into(), "Folder".into()));
            rows.push(("Items".into(), format!("{n}{}", if n >= 4000 { "+" } else { "" })));
            rows.push(("Size".into(), human(b)));
        } else {
            rows.push(("Type".into(), fview::kind_of(&p).label().into()));
            rows.push(("Size".into(), format!("{} ({} bytes)", human(en.size), en.size)));
        }
        rows.push(("Modified".into(), fmt_time(en.mtime)));
        if let Some(m) = md {
            use std::os::unix::fs::PermissionsExt;
            rows.push(("Mode".into(), perms(m.permissions().mode())));
        }
        let full = p.to_string_lossy().to_string();
        let chars: Vec<char> = full.chars().collect();
        for (i, c) in chars.chunks(26).enumerate() {
            rows.push((if i == 0 { "Path".into() } else { String::new() }, c.iter().collect()));
        }
        Ov::Info { title: "details".into(), rows }
    }

    fn storage(&self) -> Ov {
        let mut rows = Vec::new();
        let mut add = |label: &str, p: &Path| {
            if let Some((t, f)) = statvfs(p) {
                rows.push((label.to_string(), format!("{} of {}", human(t.saturating_sub(f)), human(t))));
                rows.push((String::new(), format!("{} free", human(f))));
            }
        };
        add("Here", &self.cwd);
        if Path::new("/sdcard").exists() && !self.cwd.starts_with("/sdcard") {
            add("Card", Path::new("/sdcard"));
        }
        if self.cwd.starts_with("/sdcard") || self.cwd != Path::new("/") {
            add("System", Path::new("/"));
        }
        if let Ok(s) = std::fs::read_to_string("/proc/meminfo") {
            let kb = |k: &str| s.lines().find(|l| l.starts_with(k)).and_then(|l| l.split_whitespace().nth(1)).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0) * 1024;
            rows.push(("RAM".into(), format!("{} free of {}", human(kb("MemAvailable")), human(kb("MemTotal")))));
            let st = kb("SwapTotal");
            if st > 0 {
                rows.push(("Swap".into(), format!("{} used of {}", human(st.saturating_sub(kb("SwapFree"))), human(st))));
            }
        }
        if rows.is_empty() {
            rows.push(("Storage".into(), "not available".into()));
        }
        Ov::Info { title: "storage".into(), rows }
    }

    fn act(&mut self, a: Act, cx: &mut Cx) -> Nav {
        match a {
            Act::Open => return self.open_focus(cx, None),
            Act::OpenText => return self.open_focus(cx, Some(Force::Text)),
            Act::OpenHex => return self.open_focus(cx, Some(Force::Hex)),
            Act::Details => self.ov = self.details(),
            Act::Copy | Act::Cut => {
                let t: Vec<PathBuf> = self.targets().iter().map(|n| self.cwd.join(n)).collect();
                if !t.is_empty() {
                    let n = t.len();
                    {
                        let mut s = sh();
                        s.clip = t;
                        s.cut = a == Act::Cut;
                    }
                    cx.say(format!("{} {n}: pick a folder, Options > Paste", if a == Act::Cut { "Cut" } else { "Copied" }));
                    self.marked.clear();
                }
            }
            Act::Paste => {
                let cwd = self.cwd.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                let _ = std::thread::Builder::new().name("files-paste".into()).stack_size(256 * 1024).spawn(move || {
                    let (n, err) = paste(&cwd);
                    let msg = match err {
                        Some(e) => format!("Pasted {n}, then: {e}"),
                        None => format!("Pasted {n}"),
                    };
                    let _ = tx.send(msg);
                });
                self.ov = Ov::Busy("Pasting...".into(), rx);
            }
            Act::Rename => {
                let t = self.targets();
                if t.len() == 1 {
                    self.name_dialog(NameAct::Rename, &t[0]);
                } else {
                    cx.say("Rename one item at a time");
                }
            }
            Act::Delete => {
                let t = self.targets();
                if !t.is_empty() {
                    self.ov = Ov::Delete(t);
                }
            }
            Act::NewFolder => self.name_dialog(NameAct::Folder, ""),
            Act::NewText => self.name_dialog(NameAct::Text, "new.txt"),
            Act::Mark => {
                if let Some(n) = self.focus().map(|e| e.name.clone()) {
                    if !self.marked.remove(&n) {
                        self.marked.insert(n);
                    }
                }
            }
            Act::MarkAll => self.marked = self.ents.iter().map(|e| e.name.clone()).collect(),
            Act::ClearMarks => self.marked.clear(),
            Act::Sort => {
                {
                    let mut s = sh();
                    s.sort = (s.sort + 1) % 4;
                }
                self.load();
                cx.say(format!("Sorted by {}", SORTS[sh().sort as usize]));
            }
            Act::Hidden => {
                let on = {
                    let mut s = sh();
                    s.hidden = !s.hidden;
                    s.hidden
                };
                self.load();
                cx.say(if on { "Hidden files shown" } else { "Hidden files off" });
            }
            Act::Search => {
                let f = self.filter.clone();
                self.name_dialog(NameAct::Search, &f);
            }
            Act::ClearSearch => {
                self.filter.clear();
                self.load();
            }
            Act::Card => {
                let r = self.root.clone();
                self.goto(r);
            }
            Act::Recent => {
                let paths: Vec<PathBuf> = sh().recent.iter().filter(|p| p.is_dir()).cloned().collect();
                if paths.is_empty() {
                    cx.say("No recent folders yet");
                } else {
                    let mut list = List::new();
                    list.n = paths.len();
                    self.ov = Ov::Recent { list, paths };
                }
            }
            Act::Storage => self.ov = self.storage(),
            Act::Install => {
                let Some(en) = self.focus() else { return Nav::Stay };
                let from = self.cwd.join(&en.name);
                let name = en.name.clone();
                let dir: PathBuf = if cx.host { std::env::var("WTUI_APPS").unwrap_or_else(|_| "apps".into()).into() } else { "/sdcard/apps".into() };
                let (tx, rx) = std::sync::mpsc::channel();
                let _ = std::thread::Builder::new().name("files-install".into()).stack_size(256 * 1024).spawn(move || {
                    let r = std::fs::create_dir_all(&dir).and_then(|_| std::fs::copy(&from, unique(&dir, &name)));
                    let msg = match r {
                        Ok(_) => "Installed: Apps > Reload".to_string(),
                        Err(e) => format!("Install failed: {e}"),
                    };
                    let _ = tx.send(msg);
                });
                self.ov = Ov::Busy("Installing...".into(), rx);
            }
            Act::Import => {
                let Some(en) = self.focus() else { return Nav::Stay };
                let t = String::from_utf8_lossy(&fview::head(&self.cwd.join(&en.name), 1 << 20)).into_owned();
                let list = fview::vcf::parse(&t);
                cx.say(match fview::vcf::import(cx, &list) {
                    Ok((a, s)) => format!("Imported {a}, {s} already there"),
                    Err(e) => format!("Import failed: {e}"),
                });
            }
            Act::Refresh => self.load(),
        }
        Nav::Stay
    }

    fn apply_name(&mut self, act: NameAct, from: &str, name: &str, cx: &mut Cx) {
        let name = name.trim();
        if act == NameAct::Search {
            self.filter = name.to_string();
            self.list = List::new();
            self.load();
            return;
        }
        if !valid_name(name) {
            cx.say("That name cannot be used");
            return;
        }
        let p = self.cwd.join(name);
        let r = match act {
            NameAct::Folder => std::fs::create_dir(&p),
            NameAct::Text => std::fs::OpenOptions::new().write(true).create_new(true).open(&p).map(|_| ()),
            _ => {
                if name == from {
                    return;
                }
                if p.exists() {
                    Err(std::io::Error::other("that name exists"))
                } else {
                    std::fs::rename(self.cwd.join(from), &p)
                }
            }
        };
        match r {
            Ok(()) => {
                self.load();
                if let Some(i) = self.ents.iter().position(|e| e.name == name) {
                    self.list.set(i);
                }
                cx.say(match act {
                    NameAct::Folder => "Folder created",
                    NameAct::Text => "File created",
                    _ => "Renamed",
                });
            }
            Err(e) => cx.say(format!("{e}")),
        }
    }

    fn overlay_key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        let ov = std::mem::replace(&mut self.ov, Ov::None);
        match ov {
            Ov::None => {}
            Ov::Menu { mut list, items } => {
                if let Some(k) = arrow(e) {
                    list.key(k);
                    self.ov = Ov::Menu { list, items };
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::Ok) => {
                        if let Some(&a) = items.get(list.sel) {
                            return self.act(a, cx);
                        }
                    }
                    Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) | Ev::Press(Key::End) => {}
                    _ => self.ov = Ov::Menu { list, items },
                }
            }
            Ov::Name { act, mut field, from } => {
                match e {
                    Ev::Press(Key::Ok) | Ev::Press(Key::SoftL) => {
                        let s = field.s.clone();
                        self.apply_name(act, &from, &s, cx);
                        return Nav::Stay;
                    }
                    Ev::Press(Key::SoftR) | Ev::Press(Key::End) if field.s.is_empty() => return Nav::Stay,
                    Ev::Press(Key::Star) => {
                        field.s.push('_');
                        field.tap.settle();
                    }
                    _ => {
                        field.key(e);
                    }
                }
                self.ov = Ov::Name { act, field, from };
            }
            Ov::Delete(names) => match e {
                Ev::Press(Key::Ok) | Ev::Press(Key::SoftL) => {
                    let cwd = self.cwd.clone();
                    self.marked.clear();
                    let (tx, rx) = std::sync::mpsc::channel();
                    let _ = std::thread::Builder::new().name("files-del".into()).stack_size(256 * 1024).spawn(move || {
                        let (mut n, mut bad) = (0, None);
                        for name in &names {
                            match remove_any(&cwd.join(name)) {
                                Ok(()) => n += 1,
                                Err(e) => {
                                    bad = Some(format!("{name}: {e}"));
                                    break;
                                }
                            }
                        }
                        let msg = match bad {
                            Some(b) => format!("Deleted {n}, then: {b}"),
                            None => format!("Deleted {n}"),
                        };
                        let _ = tx.send(msg);
                    });
                    self.ov = Ov::Busy("Deleting...".into(), rx);
                }
                Ev::Press(Key::SoftR) | Ev::Press(Key::End) => {}
                _ => self.ov = Ov::Delete(names),
            },
            Ov::Busy(label, rx) => {
                // Keep showing progress until the worker finishes (never SIGKILLed by HANG_MS).
                self.ov = Ov::Busy(label, rx);
            }
            Ov::Info { title, rows } => {
                if !matches!(e, Ev::Press(Key::SoftR | Key::Ok | Key::End | Key::SoftL)) {
                    self.ov = Ov::Info { title, rows };
                }
            }
            Ov::Recent { mut list, paths } => {
                if let Some(k) = arrow(e) {
                    list.key(k);
                    self.ov = Ov::Recent { list, paths };
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::Ok) => {
                        if let Some(p) = paths.get(list.sel) {
                            self.goto(p.clone());
                        }
                    }
                    Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) | Ev::Press(Key::End) => {}
                    _ => self.ov = Ov::Recent { list, paths },
                }
            }
        }
        Nav::Stay
    }
}

impl Screen for Files {
    fn title(&self) -> String {
        "Files".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match &self.ov {
            Ov::None => ("Options".into(), "Open".into(), if self.cwd == self.root { "Back".into() } else { "Up".into() }),
            Ov::Menu { .. } => (String::new(), "Select".into(), "Close".into()),
            Ov::Name { field, .. } => ("OK".into(), String::new(), if field.s.is_empty() { "Cancel".into() } else { "Del".into() }),
            Ov::Delete(_) => (String::new(), "Delete".into(), "Cancel".into()),
            Ov::Info { .. } => (String::new(), String::new(), "Close".into()),
            Ov::Recent { .. } => (String::new(), "Go".into(), "Close".into()),
            Ov::Busy(_, _) => (String::new(), "Wait".into(), String::new()),
        }
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        let done = match &self.ov {
            Ov::Busy(_, rx) => rx.try_recv().ok(),
            _ => None,
        };
        if let Some(msg) = done {
            self.ov = Ov::None;
            self.load();
            cx.say(msg);
        }
        Nav::Stay
    }
    fn enter(&mut self, cx: &mut Cx) {
        if !self.started {
            self.init(cx.host);
            let c = self.cwd.clone();
            self.goto(c);
        } else if matches!(self.ov, Ov::None) {
            self.load();
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if !matches!(self.ov, Ov::None) {
            return self.overlay_key(e, cx);
        }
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
                if self.up() {
                    Nav::Stay
                } else {
                    Nav::Pop
                }
            }
            Ev::Press(Key::Ok) => self.open_focus(cx, None),
            Ev::Press(Key::SoftL) => {
                self.ov = self.menu();
                Nav::Stay
            }
            Ev::Press(Key::Hash) => {
                self.act(Act::Mark, cx);
                self.list.key(Key::Down);
                Nav::Stay
            }
            Ev::Press(Key::Star) => {
                self.ov = self.details();
                Nav::Stay
            }
            Ev::Long(Key::Hash) => {
                self.act(Act::MarkAll, cx);
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        let a = self.list.advance(dt);
        match &mut self.ov {
            Ov::Menu { list, .. } | Ov::Recent { list, .. } => list.advance(dt) | a,
            Ov::Name { .. } => true, // cursor blink
            _ => a,
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let path = self.cwd.to_string_lossy().to_string();
        let mut shown: String = if path.chars().count() > 26 { format!("~{}", path.chars().rev().take(25).collect::<String>().chars().rev().collect::<String>()) } else { path };
        if !self.filter.is_empty() {
            shown.push_str(&format!(" ?{}", self.filter));
        }
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &shown);
        if !self.marked.is_empty() {
            let s = format!("{} marked", self.marked.len());
            g.text_right(ui::CX1, 2, &s, t.accent);
        }
        if let Some(e) = &self.err {
            g.text_fit(ui::CX0, 22, e, 35, t.danger);
        } else if self.ents.is_empty() {
            g.text(ui::CX0, 22, if self.filter.is_empty() { "empty folder" } else { "no names match" }, t.dim);
        } else {
            let (ents, marked) = (&self.ents, &self.marked);
            let by_date = sh().sort == 2;
            let (del, confirm) = (matches!(self.ov, Ov::Delete(_)), false);
            let _ = (del, confirm);
            self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 32 - 4, ROW + 2, |g, i, y, sel| {
                let e = &ents[i];
                let m = marked.contains(&e.name);
                g.icon(13, y + 1, if e.dir { &ICON_FOLDER } else { &ICON_FILE }, if m { t.accent } else if e.dir { t.accent } else { t.dim });
                let x = if m {
                    g.text(33, y + 3, "+", t.accent);
                    39
                } else {
                    32
                };
                g.text_fit(x, y + 3, &e.name, if m { 23 } else { 24 } - if e.dir { 0 } else { 4 }, if sel { t.ink } else { t.ink });
                if by_date {
                    g.text_right(W - ui::CX0, y + 3, &short_date(e.mtime), t.dim);
                } else if !e.dir {
                    g.text_right(W - ui::CX0, y + 3, &human(e.size), t.dim);
                }
            });
        }
        // footer: count and free space
        g.hline(8, BODY_H - 18, W - 20, t.line);
        let mut foot = format!("{} items", self.ents.len());
        if let Some((tot, free)) = self.free {
            if tot > 0 {
                foot.push_str(&format!("  {} free", human(free)));
            }
        }
        {
            let s = sh();
            if !s.clip.is_empty() {
                foot.push_str(&format!("  {} {}", if s.cut { "cut" } else { "copied" }, s.clip.len()));
            }
        }
        g.text_fit(ui::CX0, BODY_H - 14, &foot, 37, t.dim);

        // overlays
        match &mut self.ov {
            Ov::None => {}
            Ov::Menu { list, items } => {
                let h = (items.len() as i32 * (ROW + 2) + 10).min(((BODY_H - 44) / (ROW + 2)) * (ROW + 2) + 10);
                g.fill(10, 14, W - 20, h + 12, t.ground);
                ui::panel(g, t, 10, 20, W - 20, h + 6, "options");
                let labels: Vec<String> = items.iter().map(|a| Files::label_for(a, &self.ents, &self.marked, &self.filter, self.list.sel)).collect();
                list.draw(g, t, 12, 26, W - 26, h - 4, ROW + 2, |g, i, y, _sel| {
                    g.text_fit(22, y + 3, &labels[i], 34, t.ink);
                });
            }
            Ov::Name { act, field, .. } => {
                let title = match act {
                    NameAct::Rename => "rename",
                    NameAct::Folder => "new folder",
                    NameAct::Text => "new text file",
                    NameAct::Search => "search by name",
                };
                g.fill(10, 54, W - 20, 76, t.ground);
                ui::panel(g, t, 10, 60, W - 20, 70, title);
                field.draw(g, t, 18, 90, 34, blink());
                g.hline(18, 102, W - 36, t.line);
                g.text(18, 110, "* = _   # = abc/ABC/123", t.dim);
            }
            Ov::Delete(names) => {
                g.fill(10, 44, W - 20, 96, t.ground);
                ui::panel(g, t, 10, 50, W - 20, 90, "delete");
                g.text(18, 66, &format!("Delete {} item{}?", names.len(), if names.len() == 1 { "" } else { "s" }), t.danger);
                for (i, n) in names.iter().take(3).enumerate() {
                    g.text_fit(18, 82 + 10 * i as i32, n, 34, t.ink);
                }
                if names.len() > 3 {
                    g.text(18, 112, &format!("and {} more", names.len() - 3), t.dim);
                }
                g.text(18, 126, "This cannot be undone.", t.dim);
            }
            Ov::Info { title, rows } => {
                let h = (rows.len() as i32 * 12 + 14).min(BODY_H - 20);
                g.fill(8, 14, W - 16, h + 6, t.ground);
                ui::panel(g, t, 8, 20, W - 16, h, title);
                for (i, (k, v)) in rows.iter().enumerate() {
                    ui::kv(g, t, 16, 30 + 12 * i as i32, k, v, t.ink);
                }
            }
            Ov::Recent { list, paths } => {
                let h = (paths.len() as i32 * (ROW + 2) + 10).min(((BODY_H - 44) / (ROW + 2)) * (ROW + 2) + 10);
                g.fill(10, 14, W - 20, h + 12, t.ground);
                ui::panel(g, t, 10, 20, W - 20, h + 6, "recent folders");
                let ps = &*paths;
                list.draw(g, t, 12, 26, W - 26, h - 4, ROW + 2, |g, i, y, _sel| {
                    g.icon(14, y + 1, &ICON_FOLDER, t.accent);
                    let p = ps[i].to_string_lossy();
                    let s: String = if p.chars().count() > 30 { format!("~{}", p.chars().rev().take(29).collect::<String>().chars().rev().collect::<String>()) } else { p.to_string() };
                    g.text_fit(32, y + 3, &s, 30, t.ink);
                });
            }
            Ov::Busy(label, _) => {
                g.fill(24, 94, W - 48, 52, t.ground);
                ui::panel(g, t, 24, 100, W - 48, 46, "files");
                g.text_center(W / 2, 118, label, t.accent);
            }
        }
    }
}

impl Files {
    /// Menu label without borrowing the whole screen (the list is drawn mutably).
    fn label_for(a: &Act, ents: &[Ent], marked: &BTreeSet<String>, filter: &str, sel: usize) -> String {
        let foc = ents.get(sel);
        let n = if marked.is_empty() { foc.is_some() as usize } else { marked.len() };
        let many = |s: &str| if n > 1 { format!("{s} ({n})") } else { s.to_string() };
        match a {
            Act::Open => if foc.is_some_and(|e| e.dir) { "Open folder" } else { "Open" }.to_string(),
            Act::OpenText => "Open as text".into(),
            Act::OpenHex => "Open as hex".into(),
            Act::Details => "Details".into(),
            Act::Copy => many("Copy"),
            Act::Cut => many("Cut (move)"),
            Act::Paste => format!("Paste here ({})", sh().clip.len()),
            Act::Rename => "Rename".into(),
            Act::Delete => many("Delete"),
            Act::NewFolder => "New folder".into(),
            Act::NewText => "New text file".into(),
            Act::Mark => if foc.is_some_and(|e| marked.contains(&e.name)) { "Unmark" } else { "Mark" }.to_string(),
            Act::MarkAll => "Mark all".into(),
            Act::ClearMarks => "Clear marks".into(),
            Act::Sort => format!("Sort: {}", SORTS[sh().sort as usize % 4]),
            Act::Hidden => format!("Hidden files: {}", if sh().hidden { "shown" } else { "off" }),
            Act::Search => "Search by name".into(),
            Act::ClearSearch => format!("Clear search \"{filter}\""),
            Act::Card => "Go to card root".into(),
            Act::Recent => "Recent folders".into(),
            Act::Storage => "Storage free / used".into(),
            Act::Install => "Install app to Apps".into(),
            Act::Import => "Import contacts".into(),
            Act::Refresh => "Refresh".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_names() {
        let d = std::env::temp_dir().join(format!("wtui-files-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.txt"), b"x").unwrap();
        assert_eq!(unique(&d, "b.txt"), d.join("b.txt"));
        assert_eq!(unique(&d, "a.txt"), d.join("a_copy.txt"));
        std::fs::write(d.join("a_copy.txt"), b"x").unwrap();
        assert_eq!(unique(&d, "a.txt"), d.join("a_copy2.txt"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn copy_move_delete() {
        let d = std::env::temp_dir().join(format!("wtui-files2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("src/sub")).unwrap();
        std::fs::create_dir_all(d.join("dst")).unwrap();
        std::fs::write(d.join("src/sub/f"), b"hi").unwrap();
        copy_rec(&d.join("src"), &d.join("dst/src2")).unwrap();
        assert_eq!(std::fs::read(d.join("dst/src2/sub/f")).unwrap(), b"hi");
        assert!(copy_rec(&d.join("src"), &d.join("src/inner")).is_err());
        {
            let mut s = sh();
            s.clip = vec![d.join("src")];
            s.cut = true;
        }
        let (n, e) = paste(&d.join("dst"));
        assert_eq!((n, e), (1, None));
        assert!(!d.join("src").exists());
        assert!(d.join("dst/src/sub/f").exists());
        remove_any(&d.join("dst")).unwrap();
        assert!(!d.join("dst").exists());
        let _ = std::fs::remove_dir_all(&d);
    }
}
