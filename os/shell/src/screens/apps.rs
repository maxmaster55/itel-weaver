//! Apps written in Weave (`script`): the list of installed apps and the
//! screen that runs one.
//!
//! An app is a `.wapp` text file. Built-in apps are compiled into the
//! shell; installed apps live in [`Platform::apps_dir`] on the SD card
//! (`/sdcard/apps` on the phone). Installing is copying one file there: no
//! reflash. Each app's saved data is `<apps dir>/.data/<app>.json`.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::platform::{Key, Platform, WallTime};
use crate::script::{self, Host, Value, Vm, HOST_FNS};
use crate::sound::{Sound, SoundKind};
use crate::ui::{self, Ctx, InputMode, TextInput};
use crate::{Nav, Screen, Sys};

/// Apps that ship with WeaverOS (also good examples for the agent).
pub const BUILTIN: [(&str, &str); 6] = [
    ("tip", include_str!("../../../../apps/weave/tip.wapp")),
    ("snake", include_str!("../../../../apps/weave/snake.wapp")),
    ("notes", include_str!("../../../../apps/weave/notes.wapp")),
    ("stopwatch", include_str!("../../../../apps/weave/stopwatch.wapp")),
    ("dice", include_str!("../../../../apps/weave/dice.wapp")),
    ("units", include_str!("../../../../apps/weave/units.wapp")),
];

/// Steps allowed for the app's setup, and for each key, tick or frame.
const SETUP_STEPS: u32 = 2_000_000;
const CALL_STEPS: u32 = 400_000;
/// Saved data is written at most this often (and when leaving the app).
const SAVE_EVERY_MS: u32 = 2000;
/// Largest app file read from the card.
const MAX_APP: usize = 64 * 1024;

#[derive(Clone)]
enum Source {
    Builtin(&'static str),
    File(String),
}

#[derive(Clone)]
struct Entry {
    name: String,
    /// File stem: names the data file.
    id: String,
    source: Source,
}

fn app_name(src: &str, id: &str) -> String {
    script::header(src, "name").unwrap_or_else(|| {
        let mut s = String::from(id);
        if let Some(c) = s.get_mut(0..1) {
            c.make_ascii_uppercase();
        }
        s.replace(['-', '_'], " ")
    })
}

fn load_source(e: &Entry, p: &mut dyn Platform) -> Result<String, String> {
    match &e.source {
        Source::Builtin(s) => Ok(String::from(*s)),
        Source::File(path) => match p.read_file_prefix(path, MAX_APP + 1) {
            Some(b) if b.len() > MAX_APP => Err(String::from("The app file is bigger than 64 KB.")),
            Some(b) => String::from_utf8(b).map_err(|_| String::from("The app file is not UTF-8 text.")),
            None => Err(String::from("Could not read the app from the card.")),
        },
    }
}

/// Installed apps, then the built-in ones: (id, name, built in).
pub fn installed(p: &mut dyn Platform) -> Vec<(String, String, bool)> {
    let mut l = AppList::new();
    l.scan(p);
    l.entries.into_iter().map(|e| { let b = matches!(e.source, Source::Builtin(_)); (e.id, e.name, b) }).collect()
}

/// The running screen of app `id` (file stem or built-in name), if it exists.
pub fn open_id(id: &str, p: &mut dyn Platform, now: u32) -> Option<AppRun> {
    let mut l = AppList::new();
    l.scan(p);
    let e = l.entries.into_iter().find(|e| e.id == id)?;
    let src = load_source(&e, p);
    Some(AppRun::open(&e.name, &e.id, src, p, now))
}

// ---------------------------------------------------------------- list

pub struct AppList {
    list: ui::List,
    entries: Vec<Entry>,
    scanned: bool,
    note: Option<String>,
}

impl Default for AppList {
    fn default() -> Self {
        Self::new()
    }
}

impl AppList {
    pub fn new() -> Self {
        AppList { list: ui::List::new(30), entries: Vec::new(), scanned: false, note: None }
    }

    fn scan(&mut self, p: &mut dyn Platform) {
        let mut out: Vec<Entry> = Vec::new();
        let dir = p.apps_dir();
        let mut files: Vec<_> = p
            .list_dir(dir)
            .into_iter()
            .filter(|e| !e.dir && e.name.to_ascii_lowercase().ends_with(".wapp"))
            .collect();
        files.sort_by(|a, b| a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase()));
        for f in files {
            let id = String::from(&f.name[..f.name.len() - 5]);
            let path = format!("{dir}/{}", f.name);
            let src = p.read_file_prefix(&path, 2048).unwrap_or_default();
            let name = app_name(&String::from_utf8_lossy(&src), &id);
            out.push(Entry { name, id, source: Source::File(path) });
        }
        self.note = if out.is_empty() { p.storage_error(dir).map(|e| format!("Card: {e}")) } else { None };
        for (id, src) in BUILTIN {
            // An installed app with the same file name replaces the built-in.
            if out.iter().any(|e| e.id == id) {
                continue;
            }
            out.push(Entry { name: app_name(src, id), id: String::from(id), source: Source::Builtin(src) });
        }
        self.entries = out;
        self.scanned = true;
    }
}

impl Screen for AppList {
    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if !self.scanned {
            self.scan(p);
        }
    }

    fn key(&mut self, k: Key, _sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        let n = self.entries.len() + 1;
        if self.list.key(k, n) {
            return Nav::Stay;
        }
        match k {
            Key::Ok | Key::SoftL => {
                let Some(e) = self.entries.get(self.list.sel).cloned() else {
                    return Nav::Push(Box::new(GetApps::new(p.apps_dir())));
                };
                let src = load_source(&e, p);
                Nav::Push(Box::new(AppRun::open(&e.name, &e.id, src, p, now)))
            }
            Key::Star => {
                self.scanned = false;
                Nav::Stay
            }
            Key::SoftR => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Open", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let y0 = ui::BODY_Y + 4;
        ui::title(fb, y0, "Apps", P::INK);
        let mut subs: Vec<String> = Vec::new();
        for e in &self.entries {
            subs.push(match &e.source {
                Source::Builtin(_) => String::from("built in"),
                Source::File(_) => String::from("on the card"),
            });
        }
        let mut rows: Vec<ui::Row> = self
            .entries
            .iter()
            .zip(subs.iter())
            .map(|(e, s)| ui::Row { title: &e.name, sub: s, accent: P::accent(), right: "" })
            .collect();
        rows.push(ui::Row { title: "Get more apps", sub: "ask the agent to build one", accent: P::agent(), right: "" });
        let top = y0 + 26;
        let note_h = if self.note.is_some() { text::line() + 6 } else { 0 };
        let h = ui::BODY_Y + ui::BODY_H - top - note_h - 2;
        let moving = self.list.draw(fb, cx, top, h, &rows);
        if let Some(n) = &self.note {
            text::draw(fb, 10, top + h + 3, &text::fit(n, W as i32 - 20), P::DIM);
        }
        moving || !self.scanned
    }
}

// ---------------------------------------------------------------- how to get apps

pub struct GetApps {
    dir: &'static str,
    scroll: usize,
}

impl GetApps {
    pub fn new(dir: &'static str) -> Self {
        GetApps { dir, scroll: 0 }
    }

    fn body(&self) -> String {
        format!(
            "Say or type the app you want on the itel hub: open itel-hub.onrender.com/build on any phone or \
             computer, press Speak, and describe it (\"a tip calculator\", \"a snake game\"). The agent writes \
             the app and checks that it runs.\n\nThen copy the .wapp file into the {} folder on the SD card \
             and press * in Apps to refresh. When this build has internet, the Agent screen will install \
             apps by itself.",
            self.dir
        )
    }
}

impl Screen for GetApps {
    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Down => self.scroll += 1,
            Key::Up => self.scroll = self.scroll.saturating_sub(1),
            Key::SoftR | Key::Ok => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn draw(&mut self, fb: &mut Framebuffer, _cx: &Ctx, _sys: &Sys) -> bool {
        let y0 = ui::BODY_Y + 4;
        ui::title(fb, y0, "Get apps", P::agent());
        let body = self.body();
        let lines = text::wrap(None, 12, 0, 40, &body, 0, usize::MAX, P::INK);
        let max = ((ui::BODY_H - 34) / text::line()).max(1) as usize;
        self.scroll = self.scroll.min(lines.saturating_sub(max));
        text::wrap(Some(fb), 12, y0 + 28, 40, &body, self.scroll, max, P::INK);
        false
    }
}

// ---------------------------------------------------------------- running an app

/// What the app asked for during a call; the screen acts on it with the
/// platform afterwards.
struct Io {
    soft: [String; 3],
    toast: Option<String>,
    beeps: Vec<(SoundKind, u8)>,
    exit: bool,
    prompt: Option<(String, Value, String)>,
    data: Value,
    dirty: bool,
    start: u32,
    now: u32,
    wall: WallTime,
    /// Pixels drawn in this frame (see `MAX_PIXELS`).
    pixels: u32,
}

impl Io {
    fn new(data: Value, now: u32, wall: WallTime) -> Self {
        Io {
            soft: [String::new(), String::new(), String::from("Back")],
            toast: None,
            beeps: Vec::new(),
            exit: false,
            prompt: None,
            data,
            dirty: false,
            start: now,
            now,
            wall,
            pixels: 0,
        }
    }
}

struct Cx<'a> {
    io: &'a mut Io,
    fb: Option<&'a mut Framebuffer>,
}

/// The app's drawing area: below the status bar, above the softkeys.
const AREA_Y: i32 = ui::BODY_Y;
const AREA_H: i32 = ui::BODY_H;

pub fn colour(v: &Value) -> Result<[u8; 3], String> {
    match v {
        Value::Num(n) => {
            let c = *n as i64;
            if !n.is_finite() || !(0..=0xFF_FFFF).contains(&c) {
                return Err(String::from("colour numbers go from 0x000000 to 0xFFFFFF"));
            }
            Ok([(c >> 16) as u8, (c >> 8) as u8, c as u8])
        }
        Value::Str(s) => named_colour(s).ok_or_else(|| format!("unknown colour \"{s}\" (see the list in the docs)")),
        Value::Nil => Ok(P::INK),
        v => Err(format!("a colour is a name or 0xRRGGBB, not {}", v.type_name())),
    }
}

/// The colour names apps may use. They follow the user's theme.
pub const COLOUR_NAMES: [&str; 18] = [
    "accent", "hot", "deep", "ink", "dim", "bg", "surface", "raised", "stone", "ok", "danger", "agent", "decide",
    "cold", "ember", "paper", "black", "white",
];

fn named_colour(s: &str) -> Option<[u8; 3]> {
    Some(match s {
        "accent" => P::accent(),
        "hot" => P::accent_hot(),
        "deep" => P::accent_deep(),
        "ink" => P::INK,
        "dim" => P::DIM,
        "bg" => P::BG,
        "surface" => P::SURFACE,
        "raised" => P::RAISED,
        "stone" => P::STONE,
        "ok" => P::ok(),
        "danger" => P::DANGER,
        "agent" => P::agent(),
        "decide" => P::decide(),
        "cold" => P::cold(),
        "ember" => P::ember(),
        "paper" => P::paper(),
        "black" => [0, 0, 0],
        "white" => [255, 255, 255],
        _ => return None,
    })
}

/// Sound names for `beep`: a key click and the five message tones.
pub const BEEPS: [&str; 6] = ["click", "spark", "ping", "orbit", "pixel", "chime"];

fn n(v: &Value, what: &str) -> Result<i32, String> {
    match v {
        Value::Num(x) if x.is_finite() => Ok(x.clamp(-100_000.0, 100_000.0) as i32),
        v => Err(format!("{what} needs a number, not {}", v.type_name())),
    }
}

/// Pixels one frame may draw (about 40 full screens). Bounds the time a
/// frame can take however the app's loops are arranged.
pub const MAX_PIXELS: u32 = 3_000_000;

/// The part of a rectangle inside the app area, in app coordinates.
fn clip(x: i32, y: i32, w: i32, h: i32) -> Option<(i32, i32, i32, i32)> {
    let (x0, y0) = (x.max(0), y.max(0));
    let (x1, y1) = ((x.saturating_add(w)).min(W as i32), (y.saturating_add(h)).min(AREA_H));
    (x1 > x0 && y1 > y0).then_some((x0, y0, x1 - x0, y1 - y0))
}

fn area(x: i32, y: i32, w: i32, h: i32) -> u32 {
    clip(x, y, w, h).map(|(_, _, w, h)| (w * h) as u32).unwrap_or(0)
}

/// A filled rectangle clipped to the app area.
fn rect_in(fb: &mut Framebuffer, x: i32, y: i32, w: i32, h: i32, c: [u8; 3]) {
    if let Some((x, y, w, h)) = clip(x, y, w, h) {
        fb.rect(x, y + AREA_Y, w, h, c);
    }
}

impl Cx<'_> {
    fn spend(&mut self, n: u32) -> Result<(), String> {
        self.io.pixels = self.io.pixels.saturating_add(n);
        if self.io.pixels > MAX_PIXELS {
            return Err(String::from("draws too much in one frame"));
        }
        Ok(())
    }

    fn fb(&mut self, f: &str) -> Result<&mut Framebuffer, String> {
        self.fb.as_deref_mut().ok_or_else(|| format!("{f}() draws, so call it from draw()"))
    }
}

impl Host for Cx<'_> {
    fn call(&mut self, id: usize, a: &[Value]) -> Result<Value, String> {
        let f = HOST_FNS[id].0;
        let col = |i: usize| -> Result<[u8; 3], String> { a.get(i).map(colour).unwrap_or(Ok(P::INK)) };
        let txt = |i: usize| -> String { a.get(i).map(|v| v.to_text()).unwrap_or_default() };
        Ok(match f {
            "clear" => {
                let c = a.first().map(colour).unwrap_or(Ok(P::BG))?;
                self.fb(f)?;
                self.spend(area(0, 0, W as i32, AREA_H))?;
                let fb = self.fb(f)?;
                fb.rect(0, AREA_Y, W as i32, AREA_H, c);
                Value::Nil
            }
            "rect" | "frame" => {
                let (x, y, w, h) = (n(&a[0], f)?, n(&a[1], f)?, n(&a[2], f)?, n(&a[3], f)?);
                let c = col(4)?;
                self.fb(f)?;
                self.spend(if f == "rect" {
                    area(x, y, w, h)
                } else {
                    area(x, y, w, 1) + area(x, y + h - 1, w, 1) + area(x, y, 1, h) + area(x + w - 1, y, 1, h)
                })?;
                let fb = self.fb(f)?;
                if f == "rect" {
                    rect_in(fb, x, y, w, h, c);
                } else {
                    rect_in(fb, x, y, w, 1, c);
                    rect_in(fb, x, y + h - 1, w, 1, c);
                    rect_in(fb, x, y, 1, h, c);
                    rect_in(fb, x + w - 1, y, 1, h, c);
                }
                Value::Nil
            }
            "circle" => {
                let (cx, cy, r) = (n(&a[0], f)?, n(&a[1], f)?, n(&a[2], f)?.clamp(0, 400));
                let c = col(3)?;
                self.fb(f)?;
                let half = |dy: i32| libm::sqrt((r * r - dy * dy) as f64) as i32;
                self.spend((-r..=r).map(|dy| area(cx - half(dy), cy + dy, 2 * half(dy) + 1, 1)).sum())?;
                let fb = self.fb(f)?;
                for dy in -r..=r {
                    let dx = half(dy);
                    rect_in(fb, cx - dx, cy + dy, 2 * dx + 1, 1, c);
                }
                Value::Nil
            }
            "pixel" => {
                let (x, y) = (n(&a[0], f)?, n(&a[1], f)?);
                let c = col(2)?;
                self.fb(f)?;
                self.spend(1)?;
                rect_in(self.fb(f)?, x, y, 1, 1, c);
                Value::Nil
            }
            "line" => {
                let (mut x0, mut y0, x1, y1) = (n(&a[0], f)?, n(&a[1], f)?, n(&a[2], f)?, n(&a[3], f)?);
                let c = col(4)?;
                self.fb(f)?;
                let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
                self.spend(dx.max(-dy) as u32 + 1)?;
                let fb = self.fb(f)?;
                let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
                let mut err = dx + dy;
                loop {
                    rect_in(fb, x0, y0, 1, 1, c);
                    if x0 == x1 && y0 == y1 {
                        break;
                    }
                    let e2 = 2 * err;
                    if e2 >= dy {
                        err += dy;
                        x0 += sx;
                    }
                    if e2 <= dx {
                        err += dx;
                        y0 += sy;
                    }
                }
                Value::Nil
            }
            "text" | "label" | "mono" | "big" => {
                let (x, y) = (n(&a[0], f)?, n(&a[1], f)?);
                let s = txt(2);
                let c = col(3)?;
                let fb = self.fb(f)?;
                let y = y + AREA_Y;
                let end = match f {
                    "text" => text::draw(fb, x, y, &s, c),
                    "label" => text::label(fb, x, y, &s.to_uppercase(), c),
                    "mono" => text::draw_face(fb, text::Face::Code, x, y, &s, c),
                    _ => text::draw_face(fb, text::Face::CodeBig, x, y, &s, c),
                };
                Value::Num((end - x) as f64)
            }
            "ctext" => {
                let y = n(&a[0], f)?;
                let s = txt(1);
                let c = col(2)?;
                text::centred(self.fb(f)?, W as i32 / 2, y + AREA_Y, &s, c);
                Value::Nil
            }
            "wrap" => {
                let (x, y, w) = (n(&a[0], f)?, n(&a[1], f)?, n(&a[2], f)?);
                let s = txt(3);
                let c = col(4)?;
                let cols = (w / text::adv().max(1)).max(1) as usize;
                let lines = text::wrap(Some(self.fb(f)?), x, y + AREA_Y, cols, &s, 0, 40, c);
                Value::Num(lines as f64)
            }
            "text_width" => Value::Num(text::width(&txt(0)) as f64),
            "line_height" => Value::Num(text::line() as f64),
            "title" => {
                let s = txt(0);
                ui::title(self.fb(f)?, AREA_Y + 4, &s, P::INK);
                Value::Nil
            }
            "panel" => {
                let (x, y, w, h) = (n(&a[0], f)?, n(&a[1], f)?, n(&a[2], f)?, n(&a[3], f)?);
                let c = a.get(4).map(colour).unwrap_or(Ok(ui::SURFACE))?;
                self.fb(f)?;
                self.spend(2 * area(x, y, w, h))?;
                ui::panel(self.fb(f)?, x, y + AREA_Y, w, h, c, 2);
                Value::Nil
            }
            "glow" => {
                let (x, y, w, h) = (n(&a[0], f)?, n(&a[1], f)?, n(&a[2], f)?, n(&a[3], f)?);
                let c = a.get(4).map(colour).unwrap_or_else(|| Ok(P::accent()))?;
                let k = match a.get(5) {
                    Some(v) => n(v, f)?.clamp(0, 255) as u32,
                    None => 40,
                };
                self.fb(f)?;
                self.spend(area(x, y, w, h))?;
                if let Some((x, y, w, h)) = clip(x, y, w, h) {
                    self.fb(f)?.add(x, y + AREA_Y, w, h, c, k);
                }
                Value::Nil
            }
            "menu" => {
                let y = n(&a[0], f)?;
                let items: Vec<String> = match &a[1] {
                    Value::List(l) => l.borrow().iter().map(|v| v.to_text()).collect(),
                    v => return Err(format!("menu needs a list of items, not {}", v.type_name())),
                };
                let sel = n(&a[2], f)?;
                draw_menu(self.fb(f)?, y, &items, sel);
                Value::Nil
            }
            "softkeys" => {
                for i in 0..3 {
                    self.io.soft[i] = match a.get(i) {
                        Some(Value::Nil) | None => String::new(),
                        Some(v) => v.to_text().chars().take(12).collect(),
                    };
                }
                Value::Nil
            }
            "toast" => {
                self.io.toast = Some(txt(0).chars().take(80).collect());
                Value::Nil
            }
            "beep" => {
                let name = if a.is_empty() { String::from("click") } else { txt(0) };
                let i = BEEPS.iter().position(|b| *b == name).ok_or_else(|| {
                    format!("unknown sound \"{name}\" (use one of: {})", BEEPS.join(", "))
                })?;
                if self.io.beeps.len() < 4 {
                    self.io.beeps.push(if i == 0 { (SoundKind::Keypad, 0) } else { (SoundKind::Message, i as u8 - 1) });
                }
                Value::Nil
            }
            "exit" => {
                self.io.exit = true;
                Value::Nil
            }
            "prompt" => {
                let init: String = if a.len() > 2 { txt(2).chars().take(500).collect() } else { String::new() };
                self.io.prompt = Some((txt(0), a[1].clone(), init));
                Value::Nil
            }
            "time" => Value::Num(self.io.now.wrapping_sub(self.io.start) as f64),
            "now" => {
                let w = self.io.wall;
                let k = |s: &str| alloc::rc::Rc::<str>::from(s);
                Value::map(alloc::vec![
                    (k("year"), Value::Num(w.year as f64)),
                    (k("month"), Value::Num(w.month as f64)),
                    (k("day"), Value::Num(w.day as f64)),
                    (k("hour"), Value::Num(w.hour as f64)),
                    (k("minute"), Value::Num(w.minute as f64)),
                    (k("second"), Value::Num(w.second as f64)),
                    (k("weekday"), Value::Num(w.weekday as f64)),
                ])
            }
            "save" => {
                if script::to_json(&a[1]).is_none() {
                    return Err(String::from("saved data is too big (200 KB at most)"));
                }
                let key = txt(0);
                if let Value::Map(m) = &self.io.data {
                    if m.borrow().len() >= 500 && !m.borrow().iter().any(|(k, _)| **k == *key) {
                        return Err(String::from("too many saved keys (500 at most)"));
                    }
                    script::map_set(m, &key, a[1].clone());
                }
                self.io.dirty = true;
                Value::Nil
            }
            "load" => {
                let key = txt(0);
                let v = match &self.io.data {
                    Value::Map(m) => m.borrow().iter().find(|(k, _)| **k == *key).map(|(_, v)| v.clone()),
                    _ => None,
                };
                v.unwrap_or_else(|| a.get(1).cloned().unwrap_or(Value::Nil))
            }
            _ => return Err(format!("{f} is not available on this phone")),
        })
    }
}

fn draw_menu(fb: &mut Framebuffer, y: i32, items: &[String], sel: i32) {
    let lh = text::line();
    let rh = lh + 8;
    let visible = ((AREA_H - y) / rh).max(1) as usize;
    let sel = sel.clamp(-1, items.len() as i32 - 1);
    let top = if sel >= visible as i32 { sel as usize + 1 - visible } else { 0 };
    for (i, it) in items.iter().enumerate().skip(top).take(visible) {
        let ry = y + (i - top) as i32 * rh + AREA_Y;
        let on = i as i32 == sel;
        if on {
            ui::panel(fb, 4, ry, W as i32 - 10, rh - 2, ui::RAISED, 2);
            ui::marker(fb, 8, ry + (rh - 4) / 2 - 1, P::accent());
        }
        let c = if on { P::INK } else { P::mix(P::INK, P::DIM, 0.45) };
        text::draw(fb, 18, ry + 3, &text::fit(it, W as i32 - 30), c);
    }
}

pub struct AppRun {
    name: String,
    data_path: String,
    vm: Option<Vm>,
    error: Option<String>,
    unlogged: Option<String>,
    io: Io,
    input: Option<TextInput>,
    last_tick: u32,
    last_save: u32,
    has_tick: bool,
}

fn key_name(k: Key) -> Option<&'static str> {
    Some(match k {
        Key::Up => "up",
        Key::Down => "down",
        Key::Left => "left",
        Key::Right => "right",
        Key::Ok => "ok",
        Key::SoftL => "menu",
        Key::SoftR => "back",
        Key::Call => "call",
        Key::Star => "*",
        Key::Hash => "#",
        Key::Digit(d) => ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9"][d as usize % 10],
        Key::End => return None,
    })
}

impl AppRun {
    /// Compile the app and run its setup. Errors become the error screen.
    pub fn open(name: &str, id: &str, src: Result<String, String>, p: &mut dyn Platform, now: u32) -> Self {
        let data_path = format!("{}/.data/{}.json", p.apps_dir(), id);
        let data = p
            .read_file_prefix(&data_path, 256 * 1024)
            .and_then(|b| String::from_utf8(b).ok())
            .and_then(|s| script::from_json(&s))
            .filter(|v| matches!(v, Value::Map(_)))
            .unwrap_or_else(|| Value::map(Vec::new()));
        let mut r = AppRun {
            name: String::from(name),
            data_path,
            vm: None,
            error: None,
            unlogged: None,
            io: Io::new(data, now, p.wall()),
            input: None,
            last_tick: now,
            last_save: now,
            has_tick: false,
        };
        let src = match src {
            Ok(s) => s,
            Err(e) => {
                r.error = Some(e);
                return r;
            }
        };
        match script::compile(&src) {
            Ok(prog) => {
                let mut vm = Vm::new(prog, now ^ 0x5eed_1234);
                r.has_tick = vm.has("tick");
                let res = vm.run_top(&mut Cx { io: &mut r.io, fb: None }, SETUP_STEPS);
                r.vm = Some(vm);
                if let Err(e) = res {
                    r.fail(e);
                }
            }
            Err(e) => r.fail(e),
        }
        r
    }

    /// The app has stopped with an error. The error is shown, and logged.
    fn fail(&mut self, e: script::Error) {
        self.error = Some(e.to_string());
        self.unlogged = self.error.clone();
        self.vm = None;
        self.input = None;
    }

    fn call(&mut self, f: &str, args: &[Value]) -> Option<Value> {
        let vm = self.vm.as_mut()?;
        if !vm.has(f) {
            return None;
        }
        match vm.call(&mut Cx { io: &mut self.io, fb: None }, f, args, CALL_STEPS) {
            Ok(v) => Some(v),
            Err(e) => {
                self.fail(e);
                None
            }
        }
    }

    /// Act on what the app asked for: sounds, messages, text entry, saving.
    fn effects(&mut self, sys: &mut Sys, p: &mut dyn Platform, now: u32, force_save: bool) -> Nav {
        self.effects_keep_exit(sys, p, now, force_save);
        if self.io.exit {
            self.io.exit = false;
            return Nav::Pop;
        }
        Nav::Stay
    }

    /// Like `effects`, but an exit request stays pending (for `tick`, which
    /// cannot close the screen; the shell asks `wants_close` instead).
    fn effects_keep_exit(&mut self, sys: &mut Sys, p: &mut dyn Platform, now: u32, force_save: bool) {
        for (kind, tone) in core::mem::take(&mut self.io.beeps) {
            if let Some(s) = Sound::for_prefs(kind, tone, &sys.prefs) {
                p.play_sound(s);
            }
        }
        if let Some(t) = self.io.toast.take() {
            sys.say(&t);
        }
        if let Some((_, _, init)) = &self.io.prompt {
            if self.input.is_none() {
                self.input = Some(TextInput::with(init, InputMode::Sentence));
            }
        }
        if self.io.dirty && (force_save || now.wrapping_sub(self.last_save) >= SAVE_EVERY_MS || self.io.exit) {
            self.save(p, now);
        }
        if let Some(e) = self.unlogged.take() {
            p.log(&format!("app {}: {}", self.name, e));
        }
    }

    fn save(&mut self, p: &mut dyn Platform, now: u32) {
        self.io.dirty = false;
        self.last_save = now;
        let Some(json) = script::to_json(&self.io.data) else {
            self.io.toast = Some(String::from("App data too big to save (200 KB at most)"));
            return;
        };
        let dir = p.apps_dir();
        let _ = p.create_dir(dir);
        let _ = p.create_dir(&format!("{dir}/.data"));
        if p.write_file(&self.data_path, json.as_bytes(), true).is_err() {
            p.log("app data could not be saved");
        }
    }

    fn prompt_key(&mut self, k: Key, now: u32) {
        let Some(inp) = self.input.as_mut() else { return };
        if inp.key(k, now) {
            return;
        }
        match k {
            Key::Ok | Key::SoftL => {
                let text = inp.text.clone();
                let id = self.io.prompt.take().map(|p| p.1).unwrap_or(Value::Nil);
                self.input = None;
                self.call("on_text", &[id, Value::string(text)]);
            }
            Key::SoftR => {
                if !inp.backspace() {
                    self.input = None;
                    self.io.prompt = None;
                }
            }
            _ => {}
        }
    }
}

impl Screen for AppRun {
    fn tick(&mut self, sys: &mut Sys, p: &mut dyn Platform, now: u32) {
        self.io.now = now;
        self.io.wall = p.wall();
        if self.has_tick && self.input.is_none() && self.error.is_none() {
            let dt = now.wrapping_sub(self.last_tick).min(250);
            self.call("tick", &[Value::Num(dt as f64)]);
        }
        self.last_tick = now;
        // An exit from tick closes the app on the next frame (wants_close).
        self.effects_keep_exit(sys, p, now, false);
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        self.io.now = now;
        if self.error.is_some() {
            return if matches!(k, Key::SoftR | Key::Ok) { Nav::Pop } else { Nav::Stay };
        }
        if self.input.is_some() {
            self.prompt_key(k, now);
            return self.effects(sys, p, now, false);
        }
        if self.io.exit {
            return Nav::Pop;
        }
        let Some(name) = key_name(k) else { return Nav::Stay };
        let handled = self.call("key", &[Value::str(name)]).map(|v| v.truthy()).unwrap_or(false);
        let nav = self.effects(sys, p, now, false);
        if !matches!(nav, Nav::Stay) {
            return nav;
        }
        if k == Key::SoftR && !handled && self.input.is_none() && self.error.is_none() {
            return Nav::Pop;
        }
        Nav::Stay
    }

    fn wants_close(&self) -> bool {
        self.io.exit
    }

    fn long(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        if let Some(inp) = self.input.as_mut() {
            inp.long(k);
        }
        Nav::Stay
    }

    fn leave(&mut self, p: &mut dyn Platform) {
        if self.io.dirty {
            let now = self.io.now;
            self.save(p, now);
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        if self.error.is_some() {
            return ("", "", "Back");
        }
        if let Some(inp) = &self.input {
            return ("Done", "", if inp.text.is_empty() { "Cancel" } else { "Del" });
        }
        (&self.io.soft[0], &self.io.soft[1], &self.io.soft[2])
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        self.io.now = cx.now;
        self.io.pixels = 0;
        if self.error.is_none() {
            if let Some(vm) = self.vm.as_mut() {
                if vm.has("draw") {
                    let r = vm.call(&mut Cx { io: &mut self.io, fb: Some(fb) }, "draw", &[], CALL_STEPS);
                    if let Err(e) = r {
                        self.fail(e);
                    }
                } else {
                    ui::title(fb, AREA_Y + 4, &self.name, P::INK);
                }
            }
        }
        if let Some(e) = &self.error {
            fb.rect(0, AREA_Y, W as i32, AREA_H, P::BG);
            ui::title(fb, AREA_Y + 4, "App stopped", P::DANGER);
            text::draw(fb, 12, AREA_Y + 32, &text::fit(&self.name, W as i32 - 24), P::INK);
            text::wrap(Some(fb), 12, AREA_Y + 32 + text::line() + 6, 36, e, 0, 12, P::DIM);
            return false;
        }
        if let (Some(inp), Some((title, _, _))) = (&self.input, &self.io.prompt) {
            let h = 2 * text::line() + 34;
            let y = AREA_Y + AREA_H - h - 4;
            ui::panel(fb, 6, y, W as i32 - 12, h, ui::RAISED, 2);
            text::draw(fb, 14, y + 6, &text::fit(title, W as i32 - 70), P::INK);
            ui::field(fb, 12, y + 14 + text::line(), W as i32 - 24, inp, cx.now, P::accent());
            return true;
        }
        self.has_tick
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;

    /// The same test run as `check()` in apps/itel-hub/weave.py.
    fn check(src: &str) -> Option<String> {
        let prog = match script::compile(src) {
            Ok(p) => p,
            Err(e) => return Some(e.to_string()),
        };
        let mut vm = Vm::new(prog, 12345);
        if !vm.has("draw") {
            return Some(String::from("the app has no draw() function, so it would show an empty screen"));
        }
        let mut io = Io::new(Value::map(Vec::new()), 0, WallTime::default());
        let mut fb = Framebuffer::new();
        let r: Result<(), script::Error> = (|| {
            vm.run_top(&mut Cx { io: &mut io, fb: None }, SETUP_STEPS)?;
            vm.call(&mut Cx { io: &mut io, fb: Some(&mut fb) }, "draw", &[], CALL_STEPS)?;
            let keys = ["ok", "down", "up", "right", "left", "5", "1", "2", "*", "#", "menu", "ok", "down", "down", "ok", "3", "back"];
            for k in keys {
                if io.exit {
                    break;
                }
                if let Some((_, id, _)) = io.prompt.take() {
                    vm.call(&mut Cx { io: &mut io, fb: None }, "on_text", &[id, Value::str("Test 12")], CALL_STEPS)?;
                } else {
                    vm.call(&mut Cx { io: &mut io, fb: None }, "key", &[Value::str(k)], CALL_STEPS)?;
                }
                vm.call(&mut Cx { io: &mut io, fb: Some(&mut fb) }, "draw", &[], CALL_STEPS)?;
                if vm.has("tick") {
                    for _ in 0..15 {
                        io.now += 33;
                        vm.call(&mut Cx { io: &mut io, fb: None }, "tick", &[Value::Num(33.0)], CALL_STEPS)?;
                    }
                    vm.call(&mut Cx { io: &mut io, fb: Some(&mut fb) }, "draw", &[], CALL_STEPS)?;
                }
                io.now += 400;
            }
            Ok(())
        })();
        r.err().map(|e| e.to_string())
    }

    #[test]
    fn builtin_apps_pass() {
        for (id, src) in BUILTIN {
            assert_eq!(check(src), None, "{id}");
        }
    }

    #[test]
    fn shared_error_cases() {
        let text = include_str!("../../../../apps/weave/tests/errors.txt");
        let mut cases: Vec<(String, String)> = vec![];
        for line in text.split_inclusive('\n') {
            if let Some(h) = line.strip_prefix("=== ") {
                cases.push((String::from(h.trim()), String::new()));
            } else if let Some(c) = cases.last_mut() {
                c.1.push_str(line);
            }
        }
        assert!(cases.len() >= 20);
        for (want, src) in cases {
            assert_eq!(check(&src).as_deref(), Some(want.as_str()), "{src}");
        }
    }
}
