//! The app registry (docs/design-rune-drawer-claude.md 3.1): one table of
//! every app the phone can open, whatever runs it: a core screen (in this
//! process), a card app (`wtui-apps <id>`, apps/card.rs) or a wasm app
//! (`wtui-apps wasm FILE`, listed from the index the core can read without
//! a wasm runtime, apps/wasmidx.rs). The drawer, the Home dock and the
//! pins all speak of apps by their `id` here.

use super::card;
use super::wasmidx;
use crate::app::{Cx, Nav, Screen};
use crate::gfx::assets::*;
use crate::launcher::AppInfo;
use crate::rune::kit::AppIcon;
use std::path::{Path, PathBuf};

/// An app's picture: an icon, or a letter for a wasm app.
pub type Icon = AppIcon;

/// The drawer's groups, in their order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Phone,
    Media,
    Tools,
    Apps,
    System,
}

impl Section {
    pub const ALL: [Section; 5] = [Section::Phone, Section::Media, Section::Tools, Section::Apps, Section::System];
    pub fn name(self) -> &'static str {
        match self {
            Section::Phone => "Phone",
            Section::Media => "Media",
            Section::Tools => "Tools",
            Section::Apps => "Apps",
            Section::System => "System",
        }
    }
}

/// How an app opens.
#[derive(Clone)]
pub enum How {
    /// a screen of the core
    Core(fn() -> Box<dyn Screen>),
    /// a card app, its own process
    Card(&'static AppInfo),
    /// a wasm app file, run by `wtui-apps wasm FILE`
    Wasm(PathBuf),
}

/// One app as the drawer shows it.
#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub name: String,
    /// more words T9 finds it by
    pub keywords: String,
    pub icon: Icon,
    pub section: Section,
    pub how: How,
}

/// A built-in: a core screen or a card app (whose name and icon are its
/// `AppInfo`'s), with its search words and section.
struct Def {
    src: Src,
    keywords: &'static str,
    section: Section,
}
enum Src {
    Core { id: &'static str, name: &'static str, icon: &'static [u8], open: fn() -> Box<dyn Screen> },
    Card(&'static AppInfo),
}

const fn core(id: &'static str, name: &'static str, icon: &'static [u8], open: fn() -> Box<dyn Screen>, keywords: &'static str, section: Section) -> Def {
    Def { src: Src::Core { id, name, icon, open }, keywords, section }
}
const fn app(info: &'static AppInfo, keywords: &'static str, section: Section) -> Def {
    Def { src: Src::Card(info), keywords, section }
}

use Section::*;

/// Every built-in app, in the drawer's order within each section. The
/// search words avoid starting a word with what another app's name starts
/// with, so a few keys find one app (`252` is Claude, `225` Calculator and
/// Calendar: docs/design-rune-drawer-claude.md, section 7).
static BUILTIN: &[Def] = &[
    core("phone", "Phone", &ICON_PHONE, || Box::new(super::dial::Dial::new(String::new())), "dial keypad number", Phone),
    core("messages", "Messages", &ICON_MESSAGE, || Box::new(super::msgs::Inbox::new()), "sms texts inbox", Phone),
    core("contacts", "Contacts", &ICON_CONTACT, || Box::new(super::contacts::Contacts::new()), "people numbers address book", Phone),
    core("calllog", "History", &ICON_HISTORY, || Box::new(super::calllog::CallLog::new()), "missed log recent dialled", Phone),
    core("alerts", "Alerts", &ICON_BELL, || Box::new(super::notifs::screen()), "notifications bell", Phone),
    app(&card::MUSIC, "songs mp3 player", Media),
    app(&card::AUDIOBOOKS, "books listen", Media),
    app(&card::RADIO, "fm tuner", Media),
    app(&card::RECORDER, "voice mic memo", Media),
    app(&card::FILES, "folders sdcard documents pictures", Media),
    app(&card::READER, "epub txt read", Media),
    app(&card::GAMES, "play trail fuse", Media),
    app(&card::CLAUDE, "ai chat assistant ask", Tools),
    app(&card::AGENT, "ai cloud github", Tools),
    app(&card::CALC, "math sums", Tools),
    app(&card::CALENDAR, "events month date", Tools),
    app(&card::NOTES, "memo write", Tools),
    app(&card::CLOCK, "timer stopwatch wake", Tools),
    app(&card::WORLDCLOCK, "time zones cities", Tools),
    app(&card::UNITS, "units length weight temperature", Tools),
    app(&card::TORCH, "flashlight light lamp", Tools),
    app(&card::BROWSER, "web internet www", Tools),
    app(&card::TERMINAL, "shell console commands", Tools),
    app(&card::SETTINGS, "preferences theme sound display", System),
    app(&card::NETWORK, "data signal mobile wifi", System),
    app(&card::SIMTOOLS, "pin puk ussd", System),
    core("power", "Power", &ICON_POWER, || Box::new(super::power::screen()), "off restart lock", System),
];

/// The apps pinned on a fresh phone: the dock (design 3.4, the owner's).
pub const DEFAULT_PINS: [&str; 3] = ["phone", "messages", "claude"];

/// The built-in apps.
pub fn builtins() -> Vec<Entry> {
    BUILTIN
        .iter()
        .map(|d| {
            let (id, name, icon, how) = match d.src {
                Src::Core { id, name, icon, open } => (id, name, icon, How::Core(open)),
                Src::Card(i) => (i.id, i.name, i.icon, How::Card(i)),
            };
            Entry { id: id.into(), name: name.into(), keywords: d.keywords.into(), icon: AppIcon::Mask(icon), section: d.section, how }
        })
        .collect()
}

/// The wasm apps: the index's, and the files in `dirs` it does not know
/// (or that changed since), under their file names. The flag says the index
/// is behind (one index run would fix it).
pub fn wasm(data: &Path, dirs: &[PathBuf]) -> (Vec<Entry>, bool) {
    let idx = wasmidx::read(data);
    let files = wasmidx::files(dirs);
    let mut stale = false;
    let mut out: Vec<Entry> = Vec::new();
    for f in &files {
        let known = idx.iter().find(|e| &e.path == f && !e.stale());
        stale |= known.is_none();
        let stem = f.file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
        let name = known.map_or_else(|| stem.clone(), |e| e.name.clone());
        out.push(wasm_entry(&stem, &name, f));
    }
    // indexed files in folders not listed now (a test's WTUI_APPS): trust
    // the index while the file is there
    for e in idx.iter().filter(|e| !files.contains(&e.path) && !e.stale()) {
        let stem = e.path.file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
        out.push(wasm_entry(&stem, &e.name, &e.path));
    }
    (out, stale)
}

fn wasm_entry(stem: &str, name: &str, path: &Path) -> Entry {
    let id = format!("wasm:{stem}");
    let ch = name.chars().find(|c| c.is_alphanumeric()).map_or('?', |c| c.to_uppercase().next().unwrap_or(c));
    let hue = (crate::rune::Id::of(&id).0 % 5) as u8;
    Entry { id, name: name.into(), keywords: String::new(), icon: AppIcon::Letter(ch, hue), section: Section::Apps, how: How::Wasm(path.into()) }
}

/// Every app: the built-ins, then the wasm apps (with whether the index is
/// behind). `wasm_too` false leaves the card alone (in a call).
pub fn entries(data: &Path, wasm_too: bool) -> (Vec<Entry>, bool) {
    let mut v = builtins();
    if !wasm_too {
        return (v, false);
    }
    let (w, stale) = wasm(data, &wasmidx::dirs());
    v.extend(w);
    (v, stale)
}

/// The built-in app with this id.
pub fn builtin(id: &str) -> Option<Entry> {
    builtins().into_iter().find(|e| e.id == id)
}

/// What a typed key sequence matches in a word list: a word that starts
/// with letters on those keys (`t9::fits`).
fn words_fit(s: &str, digits: &[u8]) -> bool {
    s.split(|c: char| c.is_whitespace() || c == '-' || c == '_').any(|w| !w.is_empty() && crate::t9::fits(w, digits))
}

impl Entry {
    /// It runs from the card (a card or wasm app).
    pub fn on_card(&self) -> bool {
        !matches!(self.how, How::Core(_))
    }
    /// Does `digits` (T9 keys) find it: Some(0) by its name, Some(1) by a
    /// search word, None not at all.
    pub fn rank(&self, digits: &[u8]) -> Option<u8> {
        if digits.is_empty() {
            return Some(0);
        }
        if words_fit(&self.name, digits) {
            Some(0)
        } else if words_fit(&self.keywords, digits) {
            Some(1)
        } else {
            None
        }
    }
    /// The letters of its name `digits` matched ("252" on Claude: "Cla").
    pub fn matched(&self, digits: &[u8]) -> Option<String> {
        let w = self.name.split_whitespace().find(|w| crate::t9::fits(w, digits))?;
        Some(w.chars().take(digits.len()).collect())
    }
    /// Open it: a screen to push, or Stay (a toast says why not).
    pub fn open(&self, cx: &mut Cx) -> Nav {
        match &self.how {
            How::Core(f) => Nav::Push(f()),
            How::Card(info) => crate::launcher::open(cx, info),
            How::Wasm(p) => crate::launcher::open_with(cx, &card::WASM, &p.to_string_lossy()),
        }
    }
}

/// Sort a short list (tens of apps) in place, stably: an insertion sort, a
/// few bytes of code where `slice::sort` costs kilobytes per type in the
/// resident core.
pub fn small_sort<T: PartialOrd>(v: &mut [T]) {
    for i in 1..v.len() {
        let mut j = i;
        while j > 0 && v[j - 1] > v[j] {
            v.swap(j - 1, j);
            j -= 1;
        }
    }
}

/// The order T9 shows what `digits` finds: by name before by search word,
/// the more recently opened first within each, then the drawer's order.
/// Returns indices into `all`.
pub fn search(all: &[Entry], digits: &[u8], recent: &[String]) -> Vec<usize> {
    let mut hits: Vec<(u8, usize, usize)> = all
        .iter()
        .enumerate()
        .filter_map(|(i, e)| Some((e.rank(digits)?, recent.iter().position(|r| *r == e.id).unwrap_or(usize::MAX), i)))
        .collect();
    small_sort(&mut hits);
    hits.into_iter().map(|h| h.2).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(all: &[Entry], v: &[usize]) -> Vec<String> {
        v.iter().map(|&i| all[i].name.clone()).collect()
    }
    fn keys(s: &str) -> Vec<u8> {
        s.bytes().map(|b| b - b'0').collect()
    }

    #[test]
    fn ids_are_unique_and_every_card_app_but_the_wasm_ones_is_listed() {
        let all = builtins();
        let mut ids: Vec<&str> = all.iter().map(|e| e.id.as_str()).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), all.len(), "an id twice");
        for info in card::ALL.iter().filter(|i| !matches!(i.id, "wasm" | "wapps")) {
            assert!(all.iter().any(|e| e.id == info.id), "{} is not in the drawer", info.id);
        }
        for p in DEFAULT_PINS {
            assert!(builtin(p).is_some(), "{p}");
        }
        assert!(builtin("phone").is_some_and(|e| !e.on_card()));
        assert!(builtin("claude").is_some_and(|e| e.on_card() && e.section == Section::Tools));
    }

    #[test]
    fn t9_finds_by_name_then_search_word_recent_first() {
        let all = builtins();
        assert_eq!(names(&all, &search(&all, &keys("252"), &[])), ["Claude"]);
        assert_eq!(names(&all, &search(&all, &keys("225"), &[])), ["Calculator", "Calendar"]);
        // the one opened last comes first
        assert_eq!(names(&all, &search(&all, &keys("225"), &["calendar".into(), "music".into()])), ["Calendar", "Calculator"]);
        // a search word finds an app, after the names
        let v = names(&all, &search(&all, &keys("7"), &[]));
        let (p, f) = (v.iter().position(|n| n == "Phone").unwrap(), v.iter().position(|n| n == "Files").unwrap());
        assert!(p < f, "Phone by its name before Files by 'pictures': {v:?}");
        // a second word of a name counts ("FM radio" by "radio")
        assert!(names(&all, &search(&all, &keys("72346"), &[])).contains(&"FM radio".to_string()));
        assert!(search(&all, &keys("99999"), &[]).is_empty());
        assert_eq!(builtin("claude").unwrap().matched(&keys("252")).as_deref(), Some("Cla"));
    }

    #[test]
    fn wasm_apps_come_from_the_index_and_unknown_files_by_name() {
        let dir = std::env::temp_dir().join(format!("wtui-registry-{}", std::process::id()));
        let apps = dir.join("apps");
        std::fs::create_dir_all(&apps).unwrap();
        let (a, b) = (apps.join("hello.wasm"), apps.join("snake.wasm"));
        std::fs::write(&a, b"\0asm").unwrap();
        std::fs::write(&b, b"\0asm").unwrap();
        std::fs::write(apps.join("notes.txt"), b"x").unwrap();
        let (mtime, size) = wasmidx::stamp(&a).unwrap();
        wasmidx::write(&dir, &[wasmidx::Entry { path: a.clone(), mtime, size, id: "hi".into(), name: "Hello wasm".into() }]).unwrap();
        let (v, stale) = wasm(&dir, &[apps.clone()]);
        assert_eq!(v.iter().map(|e| (e.id.as_str(), e.name.as_str())).collect::<Vec<_>>(), [("wasm:hello", "Hello wasm"), ("wasm:snake", "snake")]);
        assert!(stale, "snake.wasm is not indexed");
        assert!(v.iter().all(|e| e.section == Section::Apps && e.on_card()));
        assert!(matches!(v[0].icon, AppIcon::Letter('H', _)));
        assert_eq!(v[0].rank(&keys("43556")), Some(0), "found by its indexed name");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
