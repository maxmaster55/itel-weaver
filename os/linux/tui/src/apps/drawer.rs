//! The app drawer (docs/design-rune-drawer-claude.md, section 3), a Rune
//! view: every app of the registry (apps/registry.rs) as tiles in a
//! three-column grid, or as a list (`#`), in groups: Recent (the three
//! latest), Pinned, then Phone, Media, Tools, Apps (wasm) and System.
//!
//! The digit keys search by T9: each press adds a key, an app stays when a
//! word of its name or search words starts with letters on those keys,
//! names first, the more recently opened first; the groups become one
//! "Results" grid whose tiles glide to their new places. Options (left soft
//! key, or hold OK) pins and moves apps (the Home dock is the first three
//! pins), jumps to a group, changes the view and removes a wasm app from
//! the card. Card apps are greyed without the memory card, and during a
//! call (they open after it: the owner's rule, 1.5).
//!
//! Pins, recents and the view are kept in `<data>/drawer.conf` (`Conf`),
//! read once and written when they change (never during a call).

use super::registry::{self, Entry, How, Section};
use crate::app::{Cx, Nav};
use crate::gfx::assets::*;
use crate::input::{Ev, Key};
use crate::rune::kit::{self, type_, AppIcon, Comp, Kit};
use crate::rune::{act, act_arg, act_tag, col, el, grid, icon, row, spacer, text, Act, El, Hl, Id, Tok, View, ViewScreen, Vx, C};
use rune_motion::Transition;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

// ---------------------------------------------------------------- state on the card

/// How many launches Recent remembers (it shows the first three).
pub const RECENT_MAX: usize = 6;
/// Recent's tiles.
const RECENT_SHOWN: usize = 3;

/// `<data>/drawer.conf`: `pinned=` ids in order, `recent=` the latest
/// launches first, `view=grid|list`.
#[derive(Clone, Debug, PartialEq)]
pub struct Conf {
    pub pinned: Vec<String>,
    pub recent: Vec<String>,
    pub list: bool,
}

impl Default for Conf {
    fn default() -> Conf {
        Conf { pinned: registry::DEFAULT_PINS.iter().map(|s| s.to_string()).collect(), recent: Vec::new(), list: false }
    }
}

fn ids(v: &str) -> Vec<String> {
    v.split(',').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect()
}

impl Conf {
    /// From the file's text; what is missing keeps its default.
    pub fn parse(text: &str) -> Conf {
        let mut c = Conf::default();
        for (k, v) in crate::conf::pairs(text) {
            match k {
                "pinned" => c.pinned = ids(&v),
                "recent" => c.recent = ids(&v).into_iter().take(RECENT_MAX).collect(),
                "view" => c.list = v == "list",
                _ => {}
            }
        }
        c
    }
    pub fn format(&self) -> String {
        format!("pinned={}\nrecent={}\nview={}\n", self.pinned.join(","), self.recent.join(","), if self.list { "list" } else { "grid" })
    }
    pub fn is_pinned(&self, id: &str) -> bool {
        self.pinned.iter().any(|p| p == id)
    }
    pub fn pin(&mut self, id: &str) {
        if !self.is_pinned(id) {
            self.pinned.push(id.into());
        }
    }
    pub fn unpin(&mut self, id: &str) {
        self.pinned.retain(|p| p != id);
    }
    /// Move a pin one place left (-1) or right (+1); false at an end.
    pub fn move_pin(&mut self, id: &str, by: i32) -> bool {
        let Some(i) = self.pinned.iter().position(|p| p == id) else { return false };
        let j = i as i32 + by;
        if j < 0 || j as usize >= self.pinned.len() {
            return false;
        }
        self.pinned.swap(i, j as usize);
        true
    }
    /// An app was opened: first in Recent.
    pub fn launched(&mut self, id: &str) {
        self.recent.retain(|r| r != id);
        self.recent.insert(0, id.into());
        self.recent.truncate(RECENT_MAX);
    }
    /// An app went (a removed wasm file).
    pub fn forget(&mut self, id: &str) {
        self.unpin(id);
        self.recent.retain(|r| r != id);
    }
}

struct Cache {
    data: PathBuf,
    conf: Conf,
    /// changed since it was written (a change in a call waits)
    dirty: bool,
    gen: u64,
}

static STATE: Mutex<Option<Cache>> = Mutex::new(None);

fn file(data: &Path) -> PathBuf {
    data.join("drawer.conf")
}

/// Through the card queue (phase 3): atomic, fsynced, and held while a call is up.
fn save(data: &Path, c: &Conf) -> std::io::Result<()> {
    crate::cardq::put(file(data), c.format(), crate::cardq::When::Now)
}

/// The cached state of `data` (read from the card the first time), locked.
/// Not generic: every caller shares this one body.
fn cache(data: &Path) -> std::sync::MutexGuard<'static, Option<Cache>> {
    let mut st = STATE.lock().unwrap_or_else(|e| e.into_inner());
    if st.as_ref().is_none_or(|c| c.data != data) {
        // another folder (tests): what waited is written before it goes
        if let Some(old) = st.as_ref().filter(|c| c.dirty) {
            let _ = save(&old.data, &old.conf);
        }
        let conf = super::read_state_file(&file(data)).map_or_else(Conf::default, |t| if t.is_empty() { Conf::default() } else { Conf::parse(&t) });
        let gen = st.as_ref().map_or(1, |c| c.gen + 1);
        *st = Some(Cache { data: data.into(), conf, dirty: false, gen });
    }
    st
}

/// The pins, recents and view.
pub fn conf(data: &Path) -> Conf {
    cache(data).as_ref().map(|c| c.conf.clone()).unwrap_or_default()
}

/// Changes on every change of the state (views rebuild on it).
pub fn generation(data: &Path) -> u64 {
    cache(data).as_ref().map_or(0, |c| c.gen)
}

/// Change the state and write it, unless a call is up (then `flush` writes
/// it after the call). `f` is `dyn`: one body for every change.
pub fn update(data: &Path, in_call: bool, f: &mut dyn FnMut(&mut Conf)) {
    if let Some(c) = cache(data).as_mut() {
        let before = c.conf.clone();
        f(&mut c.conf);
        if c.conf != before {
            c.gen += 1;
            c.dirty = true;
        }
    }
    flush(data, in_call);
}

/// Write a change that waited for the call to end.
pub fn flush(data: &Path, in_call: bool) {
    if in_call {
        return;
    }
    if let Some(c) = cache(data).as_mut().filter(|c| c.dirty) {
        match save(data, &c.conf) {
            Ok(()) => c.dirty = false,
            Err(e) => eprintln!("wtui: {}: {e}", file(data).display()),
        }
    }
}

/// Forget the cached state (tests: as after a restart).
#[cfg(test)]
fn drop_cache() {
    *STATE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Tests that use the state take this (there is one per process).
#[cfg(test)]
pub(crate) fn test_lock() -> std::sync::MutexGuard<'static, ()> {
    static L: Mutex<()> = Mutex::new(());
    L.lock().unwrap_or_else(|e| e.into_inner())
}

// ---------------------------------------------------------------- the wasm index run

/// The one `wtui-apps wasm --index` run in flight (started when the drawer
/// finds wasm files the index does not know).
static INDEXING: Mutex<Option<std::process::Child>> = Mutex::new(None);

fn start_index(data: &Path) {
    // once per set of files: a file the index run cannot read (not wasm)
    // stays unknown, and must not start a run at every opening
    static SEEN: Mutex<u64> = Mutex::new(0);
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let files = super::wasmidx::files(&super::wasmidx::dirs());
    let sig = files.iter().fold(Id::of(&data.to_string_lossy()), |h, f| {
        let (m, s) = super::wasmidx::stamp(f).unwrap_or_default();
        h.bytes(f.as_os_str().as_encoded_bytes()).mix(m as u64).mix(s)
    });
    let mut run = INDEXING.lock().unwrap_or_else(|e| e.into_inner());
    if run.is_some() || *seen == sig.0 {
        return;
    }
    *seen = sig.0;
    let Some(bin) = crate::launcher::apps_bin() else { return };
    let child = std::process::Command::new(bin)
        .args(["wasm", "--index"])
        .arg(data)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
    match child {
        Ok(c) => *run = Some(c),
        Err(e) => eprintln!("wtui: wasm index: {e}"),
    }
}

/// True once when the index run has finished (and is reaped).
fn index_done() -> bool {
    let mut run = INDEXING.lock().unwrap_or_else(|e| e.into_inner());
    match run.as_mut().map(|c| c.try_wait()) {
        Some(Ok(Some(_))) | Some(Err(_)) => {
            *run = None;
            true
        }
        _ => false,
    }
}

// ---------------------------------------------------------------- the view

const OPEN: u16 = 1;
const OPT: u16 = 2;
const JUMP: u16 = 3;
const CONFIRM: u16 = 4;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Opt {
    Pin,
    Unpin,
    Left,
    Right,
    Jump,
    View,
    Remove,
}
const OPTS: [Opt; 7] = [Opt::Pin, Opt::Unpin, Opt::Left, Opt::Right, Opt::Jump, Opt::View, Opt::Remove];

#[derive(Clone, Copy)]
enum Sheet {
    /// about this entry
    Options(usize),
    Jump,
    Remove(usize),
}

/// A group of tiles: the key its elements are keyed under, its title, the
/// entries in it.
struct Group {
    tag: &'static str,
    title: &'static str,
    items: Vec<usize>,
}

/// The drawer's longest search, in keys.
const MAX_KEYS: usize = 12;
/// A grid cell (76 x 62 at three columns) and its tile.
const CELL_H: i32 = 62;
const TILE: i32 = 40;
/// A list row.
const ROW_H: i32 = 30;

pub struct Drawer {
    all: Vec<Entry>,
    /// the T9 keys typed
    q: Vec<u8>,
    /// the memory card (wtui-apps) is there
    card: bool,
    sheet: Option<Sheet>,
    /// the tile focused when a sheet opened (it gets the focus back)
    back: Option<Id>,
    /// OK went down here (it opens on release: holding it is Options)
    ok_down: bool,
}

pub fn screen() -> ViewScreen {
    ViewScreen::new(Drawer::new())
}

/// The key of entry `id`'s tile in group `tag` (an app can be in Recent,
/// Pinned and its section at once: the focus is by key, so each differs).
fn tile_key(tag: &str, id: &str) -> Id {
    Id::of(tag).mix(Id::of(id).0)
}

impl Drawer {
    fn new() -> Drawer {
        Drawer { all: Vec::new(), q: Vec::new(), card: true, sheet: None, back: None, ok_down: false }
    }

    fn open_sheet(&mut self, s: Sheet, vx: &Vx) {
        if self.sheet.is_none() {
            self.back = vx.focus_key();
        }
        self.sheet = Some(s);
    }

    /// Close the sheet; the focus goes back to the tile it was about.
    fn close_sheet(&mut self, vx: &mut Vx) {
        self.sheet = None;
        if let Some(k) = self.back {
            vx.set_focus(k);
        }
    }

    fn in_call(cx: &Cx) -> bool {
        !cx.calls.is_empty()
    }

    fn reload(&mut self, cx: &Cx) {
        let in_call = Self::in_call(cx);
        // in a call the card is left alone (no wasm scan, no stat)
        if !in_call {
            self.card = crate::launcher::apps_bin().is_some();
        }
        let (all, stale) = registry::entries(&cx.data, !in_call && self.card);
        self.all = all;
        if stale && !in_call {
            start_index(&cx.data);
        }
    }

    /// Why entry `e` cannot open now, if it cannot.
    fn blocked(&self, e: &Entry, cx: &Cx) -> Option<&'static str> {
        if !e.on_card() {
            None
        } else if !self.card {
            Some("needs the memory card")
        } else if Self::in_call(cx) {
            Some("opens after the call")
        } else {
            None
        }
    }

    fn index_of(&self, id: &str) -> Option<usize> {
        self.all.iter().position(|e| e.id == id)
    }

    fn groups(&self, conf: &Conf) -> Vec<Group> {
        if !self.q.is_empty() {
            return vec![Group { tag: "results", title: "Results", items: registry::search(&self.all, &self.q, &conf.recent) }];
        }
        let mut g = Vec::new();
        let recent: Vec<usize> = conf.recent.iter().filter_map(|id| self.index_of(id)).take(RECENT_SHOWN).collect();
        if !recent.is_empty() {
            g.push(Group { tag: "recent", title: "Recent", items: recent });
        }
        let pinned: Vec<usize> = conf.pinned.iter().filter_map(|id| self.index_of(id)).collect();
        if !pinned.is_empty() {
            g.push(Group { tag: "pinned", title: "Pinned", items: pinned });
        }
        for s in Section::ALL {
            let items: Vec<usize> = (0..self.all.len()).filter(|&i| self.all[i].section == s).collect();
            if !items.is_empty() {
                g.push(Group { tag: s.name(), title: s.name(), items });
            }
        }
        g
    }

    /// The group holding the focus, and the entry focused.
    fn focused(&self, vx: &Vx, groups: &[Group]) -> Option<(usize, usize)> {
        let f = vx.focus_key()?;
        groups.iter().enumerate().find_map(|(gi, g)| g.items.iter().find(|&&i| tile_key(g.tag, &self.all[i].id) == f).map(|&i| (gi, i)))
    }

    /// The entry the focus is on.
    fn focus_entry(&self, vx: &Vx) -> Option<usize> {
        vx.focus_act().filter(|&a| act_tag(a) == OPEN).map(|a| act_arg(a) as usize).filter(|&i| i < self.all.len())
    }

    /// Focus the first tile of group `gi`.
    fn focus_group(&self, vx: &mut Vx, groups: &[Group], gi: usize) {
        if let Some(g) = groups.get(gi) {
            if let Some(&i) = g.items.first() {
                vx.set_focus(tile_key(g.tag, &self.all[i].id));
            }
        }
    }

    fn set_query(&mut self, q: Vec<u8>, vx: &mut Vx, cx: &Cx) {
        self.q = q;
        let groups = self.groups(&conf(&cx.data));
        self.focus_group(vx, &groups, 0);
    }

    /// The count on a tile, or the dot of an app at work off screen.
    fn badge(&self, e: &Entry, cx: &Cx) -> (usize, Option<String>) {
        let n = match e.id.as_str() {
            "messages" => cx.notifs.list.iter().filter(|n| !n.read && n.kind == crate::notif::NKind::Sms).count(),
            "alerts" => cx.notifs.unread(),
            _ => 0,
        };
        let bg = match &e.how {
            How::Card(info) => cx.apps.background().into_iter().find(|b| b.0.id == info.id).map(|b| b.1),
            _ => None,
        };
        (n, bg)
    }

    fn cell(&self, vx: &Vx, cx: &Cx, g: &Group, i: usize) -> El {
        let k = vx.kit();
        let e = &self.all[i];
        let key = tile_key(g.tag, &e.id);
        let focus = vx.focused(key);
        let dim = self.blocked(e, cx).is_some();
        let (n, bg) = self.badge(e, cx);
        let label_c = if focus && !dim { k.c.text_base } else { k.c.text_muted };
        let mut cell = col()
            .key(key.mix(1))
            .h(CELL_H)
            .pt(4)
            .items_center()
            .focus_highlight(Hl::Tile)
            .child(kit::app_tile(e.icon, focus, dim, TILE).key(key).on_press(act(OPEN, i as u16)))
            .child(text(e.name.clone()).font(type_::LABEL).color(label_c).truncate().max_w(72).mt(4));
        // the tile's top right corner: (58, 4) in a 76 px cell
        if n > 0 {
            let w = Comp::Badge(n.min(99) as u8).size().0;
            cell = cell.child(kit::badge(k, n).absolute(57 - w / 2, -1));
        } else if bg.is_some() {
            cell = cell.child(el().absolute(50, 0).size(11, 11).radius(6).fill(k.c.bg_base).center().child(kit::dot(k.c.accent).size(7, 7)));
        }
        if g.tag == "results" {
            // T9: tiles that stay glide to their new cells, new ones pop in
            let pop = Transition::scale(0.9).combined(Transition::opacity()).springs(k.motion.presence);
            cell = cell.transition(pop).animate_layout(k.motion.reflow);
        }
        cell
    }

    fn list_row(&self, vx: &Vx, cx: &Cx, g: &Group, i: usize) -> El {
        let k = vx.kit();
        let e = &self.all[i];
        let key = tile_key(g.tag, &e.id);
        let focus = vx.focused(key);
        let why = self.blocked(e, cx);
        let (n, bg) = self.badge(e, cx);
        let (bg_c, fg_c) = if why.is_some() {
            (k.c.layer_raised, C::T(Tok::Line))
        } else if focus {
            (k.c.accent, k.c.text_on_accent)
        } else {
            (k.c.layer_raised, k.c.text_muted)
        };
        let pic = match e.icon {
            AppIcon::Mask(m) => icon(m).color(fg_c),
            AppIcon::Letter(ch, hue) => {
                let c = if focus || why.is_some() { fg_c } else { C::Rgb(crate::gfx::mix(cx.t.tiles[hue as usize % 5], cx.t.ink, 128)) };
                text(ch.to_string()).font(type_::BODY_STRONG).color(c)
            }
        };
        let (sub, sub_c) = match (&bg, why) {
            (Some(l), _) => (l.clone(), k.c.accent),
            (None, Some(w)) => (capital(w), k.c.text_muted),
            (None, None) if e.keywords.is_empty() => ("Wasm app on the card".to_string(), k.c.text_muted),
            (None, None) => (e.keywords.split_whitespace().collect::<Vec<_>>().join(" \u{b7} "), k.c.text_muted),
        };
        row()
            .key(key)
            .h(ROW_H)
            .items_center()
            .focusable()
            .on_press(act(OPEN, i as u16))
            .child(el().size(22, 22).ml(3).radius(k.radius.sm + 1).fill(bg_c).motion(k.motion.control).key(key.mix(2)).center().child(pic))
            .child(
                col().grow().shrink().ml(9).mr(4)
                    .child(text(e.name.clone()).font(if focus { type_::BODY_STRONG } else { type_::BODY }).color(if why.is_some() { k.c.text_muted } else { k.c.text_base }).truncate())
                    .maybe((!sub.is_empty()).then(|| text(sub).font(type_::CAPTION).color(sub_c).truncate().mt(-3))),
            )
            .maybe((n > 0).then(|| kit::badge(k, n).mr(6)))
    }

    /// The search strip: what was typed (as the letters of the first app it
    /// finds), and how many apps show.
    fn strip(&self, vx: &Vx, conf: &Conf, shown: usize) -> El {
        let k = vx.kit();
        let count = match shown {
            0 => "No apps".to_string(),
            1 => "1 app".to_string(),
            n => format!("{n} apps"),
        };
        let typed: String = self.q.iter().map(|d| (b'0' + d) as char).collect();
        let mut s = row().key("strip").h(26).mx(k.gutter).mt(3).px(9).items_center().radius(k.radius.md).fill(k.c.layer).edge(if self.q.is_empty() { k.c.border_base } else { k.c.border_focus });
        s = s.child(icon(&ICON_SEARCH).color(if self.q.is_empty() { k.c.text_muted } else { k.c.accent }));
        if self.q.is_empty() {
            s = s.child(text("Type a name on the keys").font(type_::CAPTION).color(k.c.text_muted).truncate().ml(7).grow());
        } else {
            let first = registry::search(&self.all, &self.q, &conf.recent).first().and_then(|&i| self.all[i].matched(&self.q));
            s = s
                .maybe(first.map(|l| text(l).font(type_::BODY_STRONG).ml(7)))
                // the caret
                .child(el().size(2, 14).ml(1).radius(1).fill(k.c.accent))
                .child(text(typed).font(type_::CAPTION).color(k.c.text_muted).ml(7).truncate())
                .child(spacer());
        }
        s.child(text(count).font(type_::CAPTION).color(k.c.text_muted).ml(6))
    }

    /// A line under the strip when card apps cannot open.
    fn notice(&self, vx: &Vx, cx: &Cx) -> Option<El> {
        let k = vx.kit();
        let (ic, msg): (&'static [u8], &str) = if !self.card {
            (&ICON_SDCARD, "No memory card: card apps are off")
        } else if Self::in_call(cx) {
            (&ICON_PHONE, "In a call: card apps open after it")
        } else {
            return None;
        };
        Some(row().key("notice").mx(k.gutter + k.pad).mt(6).items_center().child(icon(ic).color(k.c.warning)).child(text(msg).font(type_::CAPTION).color(k.c.warning).truncate().ml(6)))
    }

    fn overlay(&self, vx: &Vx, cx: &Cx, conf: &Conf, groups: &[Group]) -> Option<El> {
        let k = vx.kit();
        Some(match self.sheet? {
            Sheet::Options(i) => {
                let e = self.all.get(i)?;
                let pinned = conf.is_pinned(&e.id);
                let at = conf.pinned.iter().position(|p| *p == e.id);
                let items = OPTS.into_iter().filter(|o| match o {
                    Opt::Pin => !pinned,
                    Opt::Unpin => pinned,
                    Opt::Left => at.is_some_and(|a| a > 0),
                    Opt::Right => at.is_some_and(|a| a + 1 < conf.pinned.len()),
                    Opt::Jump => self.q.is_empty() && groups.len() > 1,
                    Opt::View => true,
                    Opt::Remove => removable(e),
                });
                // one `menu` instantiation for both sheets: a String and a Vec
                let rows: Vec<El> = items
                    .map(|o| {
                        let (label, ic): (&str, &'static [u8]) = match o {
                            Opt::Pin => ("Pin", &ICON_PIN),
                            Opt::Unpin => ("Unpin", &ICON_PIN_OFF),
                            Opt::Left => ("Move left", &ICON_LEFT),
                            Opt::Right => ("Move right", &ICON_RIGHT),
                            Opt::Jump => ("Jump to group", &ICON_CHEVRON),
                            Opt::View if conf.list => ("Show as grid", &ICON_APPS),
                            Opt::View => ("Show as list", &ICON_LIST),
                            Opt::Remove => ("Remove from card", &ICON_TRASH),
                        };
                        let it = kit::menu_item(k, label, Some(ic), o == Opt::Remove).key(o as usize).on_press(act(OPT, o as u16));
                        // where a pin goes: the dock is the first three
                        match (o, at) {
                            (Opt::Pin, _) if conf.pinned.len() < 3 => it.child(hint(k, "on the Home dock")),
                            (Opt::Unpin, Some(a)) if a < 3 => it.child(hint(k, "from the dock")),
                            _ => it,
                        }
                    })
                    .collect();
                kit::menu(k, e.name.clone(), rows)
            }
            Sheet::Jump => {
                let rows: Vec<El> = groups
                    .iter()
                    .enumerate()
                    .map(|(gi, g)| kit::menu_item(k, g.title, None, false).key(Id::of("jump").mix(gi as u64)).on_press(act(JUMP, gi as u16)).child(hint(k, &g.items.len().to_string())))
                    .collect();
                kit::menu(k, String::from("Jump to"), rows)
            }
            Sheet::Remove(i) => {
                let e = self.all.get(i)?;
                let yes = [
                    kit::dialog_button(k, "Cancel", vx.focused("no"), false).key("no").on_press(act(CONFIRM, 0)),
                    kit::dialog_button(k, "Remove", vx.focused("yes"), true).key("yes").on_press(act(CONFIRM, 1)),
                ];
                let _ = cx;
                kit::dialog(k, format!("Remove {}?", crate::gfx::fit(&R11, &e.name, 140)), "Its .wasm file is deleted from the memory card.", yes)
            }
        })
    }

    fn on_opt(&mut self, o: Opt, i: usize, vx: &mut Vx, cx: &mut Cx) {
        self.close_sheet(vx);
        let Some(id) = self.all.get(i).map(|e| e.id.clone()) else { return };
        let in_call = Self::in_call(cx);
        match o {
            Opt::Pin => {
                update(&cx.data, in_call, &mut |c| c.pin(&id));
                cx.say(format!("Pinned {}", self.all[i].name));
            }
            Opt::Unpin => {
                update(&cx.data, in_call, &mut |c| c.unpin(&id));
                cx.say(format!("Unpinned {}", self.all[i].name));
            }
            Opt::Left | Opt::Right => {
                update(&cx.data, in_call, &mut |c| {
                    c.move_pin(&id, if o == Opt::Left { -1 } else { 1 });
                });
                // the focus follows it among the pins
                vx.set_focus(tile_key("pinned", &id));
            }
            Opt::Jump => {
                self.sheet = Some(Sheet::Jump);
            }
            Opt::View => update(&cx.data, in_call, &mut |c| c.list = !c.list),
            Opt::Remove => {
                self.sheet = Some(Sheet::Remove(i));
                vx.set_focus("no");
            }
        }
    }

    /// Delete a wasm app's file, its pin and recent (its index line goes
    /// stale with the file, so it is not listed; the next index run drops it).
    fn remove(&mut self, i: usize, cx: &mut Cx) {
        let Some(e) = self.all.get(i) else { return };
        let How::Wasm(p) = &e.how else { return };
        if let Err(err) = std::fs::remove_file(p) {
            cx.say(format!("Could not remove it: {err}"));
            return;
        }
        let (id, name) = (e.id.clone(), e.name.clone());
        update(&cx.data, Self::in_call(cx), &mut |c| c.forget(&id));
        cx.say(format!("{name} removed"));
        self.reload(cx);
    }

    fn launch(&mut self, i: usize, vx: &mut Vx, cx: &mut Cx) -> Nav {
        let Some(e) = self.all.get(i) else { return Nav::Stay };
        if let Some(why) = self.blocked(e, cx) {
            cx.say(if self.card { format!("{} {why}", e.name) } else { format!("{}: no memory card", e.name) });
            return Nav::Stay;
        }
        let id = e.id.clone();
        let nav = e.open(cx);
        if matches!(nav, Nav::Push(_)) {
            update(&cx.data, Self::in_call(cx), &mut |c| c.launched(&id));
            // back from it: the whole drawer, the app first in Recent
            self.q.clear();
            vx.set_focus(tile_key("recent", &id));
        }
        nav
    }
}

/// Can this app be removed from the drawer (a wasm file not in the image)?
fn removable(e: &Entry) -> bool {
    matches!(&e.how, How::Wasm(p) if !p.starts_with(super::wasmidx::DIRS[0]))
}

fn hint(k: &Kit, s: &str) -> El {
    text(s.to_string()).font(type_::CAPTION).color(k.c.text_muted).ml(6)
}

/// "needs the card" -> "Needs the card"
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
}

impl View for Drawer {
    fn title(&self) -> String {
        "Apps".into()
    }
    fn rises(&self) -> bool {
        true
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.reload(cx);
        self.ok_down = false;
    }
    fn stamp(&self, cx: &Cx) -> u64 {
        let sms = cx.notifs.list.iter().filter(|n| !n.read && n.kind == crate::notif::NKind::Sms).count();
        let bg: Vec<&str> = cx.apps.background().iter().map(|b| b.0.id).collect();
        Id(0).mix(generation(&cx.data)).mix(self.all.len() as u64).mix(cx.notifs.unread() as u64).mix(sms as u64).mix(cx.calls.is_empty() as u64).bytes(bg.join(",").as_bytes()).0
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        let in_call = Self::in_call(cx);
        flush(&cx.data, in_call);
        if index_done() {
            self.reload(cx);
        }
        Nav::Stay
    }
    fn keys(&self, _vx: &Vx, _cx: &Cx) -> (String, String, String) {
        match self.sheet {
            Some(Sheet::Remove(_)) => (String::new(), "OK".into(), "Cancel".into()),
            Some(_) => (String::new(), "Select".into(), "Back".into()),
            None => ("Options".into(), "Open".into(), if self.q.is_empty() { "Back" } else { "Delete" }.into()),
        }
    }
    fn key(&mut self, e: Ev, vx: &mut Vx, cx: &mut Cx) -> Option<Nav> {
        if self.sheet.is_some() {
            return match e {
                Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) => {
                    self.close_sheet(vx);
                    Some(Nav::Stay)
                }
                _ if crate::apps::arrow(e).is_some() || e == Ev::Press(Key::Ok) => None,
                _ => Some(Nav::Stay),
            };
        }
        match e {
            // OK opens on release: holding it opens Options instead
            Ev::Press(Key::Ok) => {
                self.ok_down = true;
                Some(Nav::Stay)
            }
            Ev::Release(Key::Ok) if self.ok_down => {
                self.ok_down = false;
                Some(self.focus_entry(vx).map_or(Nav::Stay, |i| self.launch(i, vx, cx)))
            }
            Ev::Long(Key::Ok) | Ev::Press(Key::SoftL) => {
                self.ok_down = false;
                if let Some(i) = self.focus_entry(vx) {
                    self.open_sheet(Sheet::Options(i), vx);
                }
                Some(Nav::Stay)
            }
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) if !self.q.is_empty() => {
                let mut q = self.q.clone();
                q.pop();
                self.set_query(q, vx, cx);
                Some(Nav::Stay)
            }
            Ev::Long(Key::SoftR) | Ev::Press(Key::Digit(0)) if !self.q.is_empty() => {
                self.set_query(Vec::new(), vx, cx);
                Some(Nav::Stay)
            }
            Ev::Press(Key::SoftR) => Some(Nav::Pop),
            Ev::Press(Key::Digit(d)) if (2..=9).contains(&d) => {
                if self.q.len() < MAX_KEYS {
                    let mut q = self.q.clone();
                    q.push(d);
                    self.set_query(q, vx, cx);
                }
                Some(Nav::Stay)
            }
            Ev::Press(Key::Star) => {
                let groups = self.groups(&conf(&cx.data));
                let next = self.focused(vx, &groups).map_or(0, |(gi, _)| (gi + 1) % groups.len().max(1));
                self.focus_group(vx, &groups, next);
                Some(Nav::Stay)
            }
            Ev::Press(Key::Hash) => {
                update(&cx.data, Self::in_call(cx), &mut |c| c.list = !c.list);
                Some(Nav::Stay)
            }
            Ev::Press(Key::Call) => Some(Nav::Push(Box::new(super::calllog::CallLog::new()))),
            _ => None,
        }
    }
    fn on(&mut self, a: Act, vx: &mut Vx, cx: &mut Cx) -> Nav {
        let arg = act_arg(a) as usize;
        match act_tag(a) {
            OPEN => self.launch(arg, vx, cx),
            OPT => {
                if let (Some(Sheet::Options(i)), Some(&o)) = (self.sheet, OPTS.get(arg)) {
                    self.on_opt(o, i, vx, cx);
                }
                Nav::Stay
            }
            JUMP => {
                self.sheet = None;
                let groups = self.groups(&conf(&cx.data));
                self.focus_group(vx, &groups, arg);
                Nav::Stay
            }
            CONFIRM => {
                let sheet = self.sheet;
                self.close_sheet(vx);
                if let (Some(Sheet::Remove(i)), 1) = (sheet, arg) {
                    self.remove(i, cx);
                }
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn view(&self, vx: &Vx, cx: &Cx) -> El {
        let k = vx.kit();
        let conf = conf(&cx.data);
        let groups = self.groups(&conf);
        let shown = if self.q.is_empty() { self.all.len() } else { groups.first().map_or(0, |g| g.items.len()) };
        let mut body = col().key("body").w_full().grow().shrink().min_h(0).scroll_y().px(k.gutter).pb(4);
        if groups.iter().all(|g| g.items.is_empty()) {
            body = body.child(
                col().w_full().items_center().mt(36)
                    .child(icon(&ICON20_SEARCH).color(k.c.text_muted))
                    .child(text("No app matches").font(type_::BODY_STRONG).mt(10))
                    .child(text("Delete a key, or 0 to start again").font(type_::CAPTION).color(k.c.text_muted).mt(3)),
            );
        }
        for g in groups.iter().filter(|g| !g.items.is_empty()) {
            body = body.child(kit::section(k, g.title).key(Id::of(g.tag).mix(7)).mt(if conf.list { 8 } else { 6 }).mb(if conf.list { 4 } else { 0 }));
            body = body.child(if conf.list {
                kit::card(k).key(g.tag).role("list").focus_group().padding(k.list_pad).separators().children(g.items.iter().map(|&i| self.list_row(vx, cx, g, i)))
            } else {
                grid(3).key(g.tag).role("grid").focus_group().animate_layout(k.motion.reflow).children(g.items.iter().map(|&i| self.cell(vx, cx, g, i)))
            });
        }
        let body = if self.sheet.is_some() { body.inert() } else { body };
        col().w_full().h_full().child(self.strip(vx, &conf, shown)).maybe(self.notice(vx, cx)).child(body).maybe(self.overlay(vx, cx, &conf, &groups))
    }
}

/// The T9 keys after which app `name` is the first result, so OK opens it
/// (with nothing opened yet): the shortest start of a word of its name
/// that finds it alone, else that finds it first ("Clock" is also in
/// "World clock"). How tests and scripts open an app from the drawer
/// without knowing where its tile is.
pub fn keys_for(name: &str) -> Option<String> {
    let all = registry::builtins();
    let i = all.iter().position(|e| e.name == name)?;
    let shortest = |ok: &dyn Fn(&[usize]) -> bool| -> Option<Vec<u8>> {
        let mut best: Option<Vec<u8>> = None;
        for w in all[i].name.split_whitespace() {
            let w: Vec<u8> = w.chars().map(crate::t9::key_of).collect();
            if let Some(q) = (1..=w.len()).map(|n| &w[..n]).find(|q| ok(&registry::search(&all, q, &[]))) {
                if best.as_ref().is_none_or(|b| q.len() < b.len()) {
                    best = Some(q.to_vec());
                }
            }
        }
        best
    };
    let q = shortest(&|r| r == [i]).or_else(|| shortest(&|r| r.first() == Some(&i)))?;
    Some(q.iter().map(|d| (b'0' + d) as char).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rune::focus::Dir;
    use crate::rune::tree::Tree;
    use crate::theme::Theme;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wtui-drawer-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn conf_round_trips_and_has_the_owners_dock() {
        let c = Conf::default();
        assert_eq!(c.pinned, ["phone", "messages", "claude"]);
        assert_eq!(Conf::parse(&c.format()), c);
        let c = Conf::parse("# mine\npinned=claude, music\nrecent=a,b,c,d,e,f,g,h\nview=list\n");
        assert_eq!(c.pinned, ["claude", "music"]);
        assert_eq!(c.recent.len(), RECENT_MAX);
        assert!(c.list);
        assert!(Conf::parse("pinned=\n").pinned.is_empty(), "no pins is a choice, not the default");
    }

    #[test]
    fn pins_move_and_recents_keep_the_latest_first() {
        let mut c = Conf::default();
        assert!(c.move_pin("claude", -1));
        assert_eq!(c.pinned, ["phone", "claude", "messages"]);
        assert!(!c.move_pin("phone", -1), "already first");
        c.pin("music");
        c.pin("music");
        assert_eq!(c.pinned.len(), 4);
        c.unpin("phone");
        assert_eq!(c.pinned, ["claude", "messages", "music"]);
        for id in ["a", "b", "c", "a", "d", "e", "f", "g"] {
            c.launched(id);
        }
        assert_eq!(c.recent, ["g", "f", "e", "d", "a", "c"]);
        c.forget("music");
        assert!(!c.is_pinned("music"));
    }

    #[test]
    fn pins_survive_a_restart_and_wait_for_the_call() {
        let _l = test_lock();
        let d = tmp("persist");
        update(&d, false, &mut |c| {
            c.unpin("messages");
            c.pin("music");
            c.launched("calc");
        });
        drop_cache();
        let c = conf(&d);
        assert_eq!(c.pinned, ["phone", "claude", "music"]);
        assert_eq!(c.recent, ["calc"]);
        // in a call nothing is written; it is after
        update(&d, true, &mut |c| c.list = true);
        assert!(!std::fs::read_to_string(file(&d)).unwrap().contains("view=list"));
        flush(&d, false);
        assert!(std::fs::read_to_string(file(&d)).unwrap().contains("view=list"));
        drop_cache();
        assert!(conf(&d).list);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn keys_for_puts_each_app_first() {
        assert_eq!(keys_for("Claude").as_deref(), Some("252"));
        let all = registry::builtins();
        for (i, e) in all.iter().enumerate() {
            let k = keys_for(&e.name).unwrap_or_else(|| panic!("no keys find {} first", e.name));
            let q: Vec<u8> = k.bytes().map(|b| b - b'0').collect();
            assert_eq!(registry::search(&all, &q, &[]).first(), Some(&i), "{} by {k}", e.name);
        }
    }

    /// The drawer's view laid out as the screen would, with a context on a
    /// fresh data folder.
    fn laid(d: &Drawer, cx: &Cx) -> Tree {
        let mut t = Tree::new(240, crate::ui::BODY_H);
        t.commit(d.view(&Vx::default(), cx), &Theme::default_theme());
        t
    }

    fn cx_at(d: &Path) -> Cx {
        Cx::new(d.into(), true, crate::modem::Modem::proxy().0, crate::notif::Store::memory())
    }

    #[test]
    fn the_grid_moves_four_ways_and_down_into_the_next_group() {
        let _l = test_lock();
        let dir = tmp("grid");
        let cx = cx_at(&dir);
        let mut d = Drawer::new();
        d.reload(&cx);
        let mut t = laid(&d, &cx);
        let key = |tag: &str, id: &str| tile_key(tag, id);
        // the first tile: Pinned's Phone (nothing opened yet)
        assert_eq!(t.focus_key(), Some(key("pinned", "phone")));
        assert!(t.move_focus(Dir::Right));
        assert_eq!(t.focus_key(), Some(key("pinned", "messages")));
        assert!(!t.move_focus(Dir::Up), "nothing above the first group");
        // down from Pinned's one row: Phone's first row, same column
        assert!(t.move_focus(Dir::Down));
        assert_eq!(t.focus_key(), Some(key("Phone", "messages")));
        assert!(t.move_focus(Dir::Down));
        assert_eq!(t.focus_key(), Some(key("Phone", "alerts")));
        assert!(t.move_focus(Dir::Left));
        assert_eq!(t.focus_key(), Some(key("Phone", "calllog")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn typing_collapses_the_groups_into_results_and_focuses_the_first() {
        let _l = test_lock();
        let dir = tmp("t9");
        let mut cx = cx_at(&dir);
        update(&dir, false, &mut |c| c.launched("calendar"));
        let mut d = Drawer::new();
        d.reload(&cx);
        let mut vx = Vx::default();
        for k in [2, 2, 5] {
            d.key(Ev::Press(Key::Digit(k)), &mut vx, &mut cx);
        }
        let t = laid(&d, &cx);
        let names: Vec<&str> = t.texts().into_iter().filter(|s| *s == "Calculator" || *s == "Calendar").collect();
        assert_eq!(names, ["Calendar", "Calculator"], "the one opened last first");
        let groups: Vec<String> = t
            .nodes
            .iter()
            .filter_map(|n| match &n.d.comp {
                Some(Comp::Label(l)) => Some(l.to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(groups, ["Results"]);
        assert_eq!(t.focus_key(), Some(tile_key("results", "calendar")));
        // 0 clears; the right soft key deletes one key, then goes back
        d.key(Ev::Press(Key::Digit(0)), &mut vx, &mut cx);
        assert!(d.q.is_empty());
        d.key(Ev::Press(Key::Digit(2)), &mut vx, &mut cx);
        assert!(matches!(d.key(Ev::Press(Key::SoftR), &mut vx, &mut cx), Some(Nav::Stay)));
        assert!(matches!(d.key(Ev::Press(Key::SoftR), &mut vx, &mut cx), Some(Nav::Pop)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn card_apps_are_greyed_without_the_card() {
        let _l = test_lock();
        let dir = tmp("nocard");
        let cx = cx_at(&dir);
        let d = Drawer { all: registry::builtins(), card: false, ..Drawer::new() };
        let calc = d.all.iter().find(|e| e.id == "calc").unwrap();
        assert_eq!(d.blocked(calc, &cx), Some("needs the memory card"));
        let phone = d.all.iter().find(|e| e.id == "phone").unwrap();
        assert_eq!(d.blocked(phone, &cx), None, "core screens open without it");
        let t = laid(&d, &cx);
        assert!(t.texts().contains(&"No memory card: card apps are off"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
