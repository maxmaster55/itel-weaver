//! File manager: browse folders and dispatch files to a suitable viewer.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::platform::{DirEntry, Key, Platform};
use crate::screens::viewer;
use crate::ui::{self, Ctx, List, Row, TextInput, InputMode};
use crate::{Nav, Screen, Sys};

#[derive(Default)]
pub struct FileState {
    pub revision: u32,
    clipboard: Vec<String>,
    cut: bool,
    hidden: bool,
    sort: u8,
    filter: String,
    filter_folder: String,
    selection: Option<(String, Selection)>,
}
enum Selection { Toggle(String), All, Clear }
fn toggle(selected: &mut Vec<String>, name: &str) {
    if let Some(i) = selected.iter().position(|s| s == name) { selected.remove(i); }
    else { selected.push(String::from(name)); }
}

pub struct Files {
    path: String,
    entries: Option<Vec<DirEntry>>,
    list: List,
    revision: u32,
    selected: Vec<String>,
    error: Option<String>,
}

pub fn join(dir: &str, name: &str) -> String {
    let mut s = String::from(dir.trim_end_matches('/'));
    s.push('/');
    s.push_str(name);
    s
}

fn human(n: u32) -> String {
    let mut s = String::new();
    let _ = if n >= 1 << 20 {
        write!(s, "{}.{}M", n >> 20, (n & 0xfffff) * 10 >> 20)
    } else if n >= 1 << 10 {
        write!(s, "{}K", n >> 10)
    } else {
        write!(s, "{}B", n)
    };
    s
}

impl Files {
    pub fn new(path: &str) -> Self {
        Files { path: String::from(path), entries: None, list: List::new(26), revision: 0, selected: Vec::new(), error: None }
    }
}

impl Screen for Files {
    fn tick(&mut self, sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if let Some((folder, command)) = sys.files.selection.take() {
            if folder == self.path {
                match command {
                    Selection::Toggle(name) => toggle(&mut self.selected, &name),
                    Selection::All => self.selected = self.entries.as_ref().map_or_else(Vec::new, |v| v.iter().map(|e| e.name.clone()).collect()),
                    Selection::Clear => self.selected.clear(),
                }
            }
        }
        if self.entries.is_none() || self.revision != sys.files.revision {
            let mut v = p.list_dir(&self.path);
            let filter = if sys.files.filter_folder == self.path { sys.files.filter.to_ascii_lowercase() } else { String::new() };
            v.retain(|e| (sys.files.hidden || !e.name.starts_with('.')) && e.name.to_ascii_lowercase().contains(&filter));
            v.sort_by(|a, b| b.dir.cmp(&a.dir).then_with(|| match sys.files.sort {
                1 => b.name.to_ascii_lowercase().cmp(&a.name.to_ascii_lowercase()),
                2 => b.size.cmp(&a.size).then(a.name.cmp(&b.name)),
                3 => a.name.rsplit('.').next().cmp(&b.name.rsplit('.').next()).then(a.name.cmp(&b.name)),
                _ => a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()),
            }));
            self.selected.retain(|name| v.iter().any(|e| &e.name == name));
            self.error = p.storage_error(&self.path);
            if let Some(error) = &self.error { sys.say(error); }
            self.revision = sys.files.revision;
            self.list.clamp(v.len());
            self.entries = Some(v);
        }
    }

    fn key(&mut self, k: Key, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        let n = self.entries.as_ref().map_or(0, |v| v.len());
        if self.list.key(k, n) {
            return Nav::Stay;
        }
        match k {
            Key::Ok | Key::Right => {
                let Some(e) = self.entries.as_ref().and_then(|v| v.get(self.list.sel)).cloned() else {
                    return Nav::Stay;
                };
                let full = join(&self.path, &e.name);
                if e.dir {
                    return Nav::Push(Box::new(Files::new(&full)));
                }
                viewer::open(&full, &e, p)
            }
            Key::SoftL => {
                let focus = self.entries.as_ref().and_then(|v| v.get(self.list.sel)).cloned();
                let names = if self.selected.is_empty() { focus.as_ref().map_or_else(Vec::new, |e| alloc::vec![e.name.clone()]) } else { self.selected.clone() };
                Nav::Push(Box::new(Options { folder: self.path.clone(), focus, names, list: List::new(28) }))
            }
            Key::Hash => {
                if let Some(e) = self.entries.as_ref().and_then(|v| v.get(self.list.sel)) { toggle(&mut self.selected, &e.name); }
                Nav::Stay
            }
            Key::Star => {
                let Some(e) = self.entries.as_ref().and_then(|v| v.get(self.list.sel)) else { return Nav::Stay };
                let full = join(&self.path, &e.name);
                let header = p.read_file_prefix(&full, 1024).unwrap_or_default();
                viewer::information(
                    &full,
                    e,
                    crate::file::identify(&e.name, &header),
                    "File details. Back returns to the folder.",
                )
            }
            Key::SoftR | Key::Left | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Options", "Open", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        text::small(|| {
            text::draw(fb, 8, ui::BODY_Y + 5, &self.path, P::ember());
            if !self.selected.is_empty() { text::right(fb, W as i32 - 8, ui::BODY_Y + 5, &format!("{} marked", self.selected.len()), P::accent()); }
        });
        fb.rect(8, ui::BODY_Y + 19, W as i32 - 16, 1, ui::SEAM);
        let Some(v) = &self.entries else { return true };
        if v.is_empty() {
            if let Some(error) = &self.error {
                text::wrap(Some(fb), 12, 100, ((W as i32 - 24) / text::adv()) as usize, error, 0, 8, P::INK);
            } else { text::centred(fb, W as i32 / 2, 140, "No matching files", P::DIM); }
            return false;
        }
        let sizes: Vec<String> = v.iter().map(|e| if e.dir { String::from(">") } else { human(e.size) }).collect();
        let names: Vec<String> = v.iter().enumerate().map(|(i, e)| {
            let prefix = if self.selected.contains(&e.name) { "+ " } else { "" };
            let max = ((W as i32 - 26 - text::width(&sizes[i])) / text::adv()).max(5) as usize;
            let full = format!("{prefix}{}", e.name);
            if full.chars().count() <= max { full } else { format!("{}~", full.chars().take(max-1).collect::<String>()) }
        }).collect();
        let rows: Vec<Row> = v
            .iter()
            .enumerate()
            .map(|(i, e)| Row {
                title: &names[i],
                sub: "",
                accent: if e.dir { P::ember() } else { P::DIM },
                right: &sizes[i],
            })
            .collect();
        self.list.draw(fb, cx, ui::BODY_Y + 22, ui::BODY_H - 24, &rows)
    }
}

const ACTIONS: [&str; 17] = ["Open", "Open as text", "File details", "Copy", "Cut / move", "Paste here", "Rename", "Delete", "New folder", "New text file", "Select / unselect", "Select all", "Clear selection", "Sort", "Show dotfiles", "Search this folder", "Refresh"];
fn replace_view(nav: Nav) -> Nav { if let Nav::Push(screen) = nav { Nav::Replace(screen) } else { nav } }
struct Options { folder: String, focus: Option<DirEntry>, names: Vec<String>, list: List }
impl Screen for Options {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if self.list.key(k, ACTIONS.len()) { return Nav::Stay; }
        if matches!(k, Key::SoftR | Key::Left | Key::End) { return Nav::Pop; }
        if !matches!(k, Key::Ok | Key::SoftL | Key::Right) { return Nav::Stay; }
        let focused = self.focus.as_ref();
        match self.list.sel {
            0..=2 => {
                let Some(e) = focused else { sys.say("Select a file or folder first."); return Nav::Stay };
                let path = join(&self.folder, &e.name);
                if self.list.sel == 0 {
                    return if e.dir { Nav::Replace(Box::new(Files::new(&path))) } else { replace_view(viewer::open(&path, e, p)) };
                }
                if self.list.sel == 1 {
                    if !e.dir {
                        if let Some(b) = p.read_file_prefix(&path, crate::file::TEXT_LIMIT) {
                            if let Some(t) = crate::file::decode_text(&b) { return Nav::Replace(Box::new(crate::screens::reader::Reader::new(&e.name, t.as_bytes()))); }
                        }
                    }
                    sys.say("That item cannot be read as text."); return Nav::Stay;
                }
                let header = p.read_file_prefix(&path, 1024).unwrap_or_default();
                return replace_view(viewer::information(&path, e, crate::file::identify(&e.name, &header), "File and folder details."));
            }
            3 | 4 => {
                if self.names.is_empty() { sys.say("Select something to copy or move."); return Nav::Stay; }
                sys.files.clipboard = self.names.iter().map(|s| join(&self.folder, s)).collect();
                sys.files.cut = self.list.sel == 4;
                sys.say("Choose a destination folder, then Options > Paste here.");
            }
            5 => {
                if sys.files.clipboard.is_empty() { sys.say("Copy or cut an item first."); return Nav::Stay; }
                let items = sys.files.clipboard.clone();
                let mut count = 0;
                for from in items {
                    let name = from.rsplit('/').next().unwrap_or("");
                    match p.copy_file(&from, &join(&self.folder, name), sys.files.cut) {
                        Ok(()) => { count += 1; if sys.files.cut { sys.files.clipboard.retain(|s| s != &from); } }
                        Err(e) => { sys.files.revision = sys.files.revision.wrapping_add(1); sys.say(&format!("{count} completed. {e}")); return Nav::Pop; }
                    }
                }
                sys.files.revision = sys.files.revision.wrapping_add(1);
                sys.say(&format!("{count} items completed."));
            }
            6 => {
                if self.names.len() != 1 { sys.say("Select one file or folder to rename."); return Nav::Stay; }
                return Nav::Replace(Box::new(NameEntry::new(&self.folder, &self.names[0], NameAction::Rename)));
            }
            7 => {
                if self.names.is_empty() { sys.say("Select something to delete."); return Nav::Stay; }
                return Nav::Replace(Box::new(Delete { folder: self.folder.clone(), names: self.names.clone() }));
            }
            8 => return Nav::Replace(Box::new(NameEntry::new(&self.folder, "", NameAction::Folder))),
            9 => return Nav::Replace(Box::new(NameEntry::new(&self.folder, "New.txt", NameAction::Text))),
            10 => { if let Some(e) = focused { sys.files.selection = Some((self.folder.clone(), Selection::Toggle(e.name.clone()))); } }
            11 => sys.files.selection = Some((self.folder.clone(), Selection::All)),
            12 => sys.files.selection = Some((self.folder.clone(), Selection::Clear)),
            13 => { sys.files.sort = (sys.files.sort + 1) % 4; sys.files.revision = sys.files.revision.wrapping_add(1); }
            14 => { sys.files.hidden = !sys.files.hidden; sys.files.revision = sys.files.revision.wrapping_add(1); }
            15 => return Nav::Replace(Box::new(NameEntry::new(&self.folder, if sys.files.filter_folder == self.folder { &sys.files.filter } else { "" }, NameAction::Search))),
            _ => sys.files.revision = sys.files.revision.wrapping_add(1),
        }
        Nav::Pop
    }
    fn softkeys(&self) -> (&str, &str, &str) { ("Choose", "", "Back") }
    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "File options", P::accent());
        let rows: Vec<Row> = ACTIONS.iter().enumerate().map(|(i, title)| Row { title, sub: "", accent: if i == 7 { P::decide() } else { P::accent() }, right: match i { 13 => ["name A-Z", "name Z-A", "size", "type"][sys.files.sort as usize], 14 => if sys.files.hidden { "on" } else { "off" }, _ => "" } }).collect();
        self.list.draw(fb, cx, ui::BODY_Y + 28, ui::BODY_H - 32, &rows)
    }
}

#[derive(Clone, Copy)]
enum NameAction { Rename, Folder, Text, Search }
struct NameEntry { folder: String, original: String, input: TextInput, action: NameAction }
impl NameEntry {
    fn new(folder: &str, name: &str, action: NameAction) -> Self { Self { folder: String::from(folder), original: String::from(name), input: TextInput::with(name, InputMode::Lower), action } }
}
impl Screen for NameEntry {
    fn uses_call(&self) -> bool { true }
    fn long(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav { self.input.long(k); Nav::Stay }
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        if self.input.key(k, now) { return Nav::Stay; }
        match k {
            Key::Call => self.input = TextInput::new(InputMode::Lower),
            Key::SoftR => { if !self.input.backspace() { return Nav::Pop; } }
            Key::Left | Key::End => return Nav::Pop,
            Key::Ok | Key::SoftL => {
                let name = self.input.text.trim();
                if matches!(self.action, NameAction::Search) {
                    sys.files.filter = String::from(name);
                    sys.files.filter_folder = self.folder.clone();
                }
                else {
                    if name.is_empty() || matches!(name, "." | "..") || name.chars().any(|c| c < ' ' || "/\\:*?\"<>|".contains(c)) || name.len() > 240 {
                        sys.say("Use a name without / \\ : * ? or other reserved characters."); return Nav::Stay;
                    }
                    let target = join(&self.folder, name);
                    let result = match self.action {
                        NameAction::Rename if name == self.original => Ok(()),
                        NameAction::Rename => p.copy_file(&join(&self.folder, &self.original), &target, true),
                        NameAction::Folder => p.create_dir(&target),
                        NameAction::Text => p.write_file(&target, b"", false),
                        NameAction::Search => Ok(()),
                    };
                    if let Err(error) = result { sys.say(error); return Nav::Stay; }
                    sys.say("Done.");
                }
                sys.files.revision = sys.files.revision.wrapping_add(1);
                return Nav::Pop;
            }
            _ => {}
        }
        Nav::Stay
    }
    fn softkeys(&self) -> (&str, &str, &str) { ("Save", "", "Del") }
    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let title = match self.action { NameAction::Rename => "Rename file / folder", NameAction::Folder => "New folder", NameAction::Text => "New text file", NameAction::Search => "Search this folder" };
        ui::title(fb, ui::BODY_Y + 6, title, P::accent());
        ui::field(fb, 12, 100, 216, &self.input, cx.now, P::accent());
        text::wrap(Some(fb), 12, 160, ((W as i32 - 24) / text::adv()) as usize, "Type with the keypad. Left soft or OK saves. Right soft deletes a letter. Call clears the name. Left arrow cancels.", 0, 6, P::DIM);
        true
    }
}
struct Delete { folder: String, names: Vec<String> }
impl Screen for Delete {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Ok | Key::SoftL => {
                let mut done = 0;
                for name in &self.names {
                    if let Err(e) = p.remove_file(&join(&self.folder, name)) {
                        sys.files.revision = sys.files.revision.wrapping_add(1);
                        sys.say(&format!("{done} deleted. {e}")); return Nav::Pop;
                    }
                    done += 1;
                }
                sys.files.revision = sys.files.revision.wrapping_add(1);
                sys.say(&format!("{done} {} deleted.", if done == 1 { "item" } else { "items" })); return Nav::Pop;
            }
            Key::SoftR | Key::Left | Key::End => return Nav::Pop, _ => {}
        }
        Nav::Stay
    }
    fn softkeys(&self) -> (&str, &str, &str) { ("Delete", "", "Cancel") }
    fn draw(&mut self, fb: &mut Framebuffer, _cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Delete permanently?", P::decide());
        let msg = format!("{} selected item(s).\n\n{}\n\nFolder contents are included. This cannot be undone.", self.names.len(), self.names.iter().take(3).cloned().collect::<Vec<_>>().join("\n"));
        text::wrap(Some(fb), 12, 70, ((W as i32 - 24) / text::adv()) as usize, &msg, 0, 12, P::INK);
        false
    }
}
