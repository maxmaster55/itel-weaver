//! Apps: WeaverOS wasm apps (weaver-sdk, `.wasm`), run by the wasm host
//! (crate::wasm) in a card app: this list is `wtui-apps wapps`, one app from
//! a file `wtui-apps wasm FILE` (devlink, Files). The ones that come with the
//! image are in /usr/share/weaveros/apps; more go in /sdcard/apps (copy a
//! .wasm file there, then Reload). weaver-rt compiles them on a background
//! thread, so the list fills in while the screen keeps moving. Each scan
//! writes the index the core lists them from (wasmidx.rs).

use super::arrow;
use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};
use crate::wasm::{self, App};
use std::time::Instant;
use weaver_rt::{Loader, ScanEvent};
use wasmi::{Engine, Module};

pub const DIRS: [&str; 2] = ["/usr/share/weaveros/apps", "/sdcard/apps"];

struct Entry {
    name: String,
    module: Module,
    card: bool,
}

/// `wtui-apps wasm --index [DATA]`: compile every wasm app in the app
/// folders (`$WTUI_APPS` on a PC) and write the index (wasmidx.rs) to
/// DATA (default /sdcard/.weaveros). Returns the exit code.
pub fn index_cli(data: Option<&str>) -> i32 {
    let data = std::path::PathBuf::from(data.unwrap_or("/sdcard/.weaveros"));
    let host = std::env::var_os("WTUI_APPS").is_some();
    let engine = wasm::engine();
    let mut list = Vec::new();
    for d in dirs_for(host) {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "wasm") {
                continue;
            }
            let named = std::fs::read(&p)
                .map_err(|e| e.to_string())
                .and_then(|b| Module::new(&engine, &b[..]).map_err(|e| e.to_string()))
                .and_then(|m| App::new(&engine, &m, "/tmp", false));
            match named {
                Ok(a) => list.extend(super::wasmidx::stamp(&p).map(|(mtime, size)| super::wasmidx::Entry { path: p.clone(), mtime, size, id: a.id.clone(), name: a.name.clone() })),
                Err(e) => eprintln!("{}: {e}", p.display()),
            }
        }
    }
    match super::wasmidx::write(&data, &list) {
        Ok(()) => {
            println!("{} apps in {}", list.len(), super::wasmidx::file(&data).display());
            0
        }
        Err(e) => {
            eprintln!("{}: {e}", super::wasmidx::file(&data).display());
            1
        }
    }
}

fn dirs_for(host: bool) -> Vec<String> {
    if host {
        // PC test: WTUI_APPS=dir
        return vec![std::env::var("WTUI_APPS").unwrap_or_else(|_| "apps".into())];
    }
    DIRS.iter().map(|s| s.to_string()).collect()
}

pub struct Wapps {
    list: List,
    apps: Vec<Entry>,
    problems: Vec<String>,
    engine: Engine,
    loader: Option<Loader>,
    dir: usize,
    scanning: bool,
    /// this scan's apps, for the index
    index: Vec<super::wasmidx::Entry>,
}

impl Wapps {
    pub fn new() -> Self {
        let engine = wasm::engine();
        let loader = Loader::new(engine.clone()).ok();
        Wapps { list: List::new(), apps: Vec::new(), problems: Vec::new(), engine, loader, dir: 0, scanning: false, index: Vec::new() }
    }
    fn dirs(cx: &Cx) -> Vec<String> {
        dirs_for(cx.host)
    }
    fn rescan(&mut self, cx: &Cx) {
        self.apps.clear();
        self.index.clear();
        self.problems.clear();
        self.list.n = 0;
        self.dir = 0;
        self.scanning = false;
        self.next_dir(cx);
    }
    fn next_dir(&mut self, cx: &Cx) {
        let dirs = Self::dirs(cx);
        let Some(l) = &self.loader else { return };
        while self.dir < dirs.len() {
            let d = &dirs[self.dir];
            self.dir += 1;
            if std::path::Path::new(d).is_dir() && l.begin_scan(d).is_ok() {
                self.scanning = true;
                return;
            }
        }
        // every folder seen: the core lists them from the index
        if self.scanning || !self.index.is_empty() {
            if let Err(e) = super::wasmidx::write(&cx.data, &self.index) {
                eprintln!("wapps: index: {e}");
            }
        }
        self.scanning = false;
    }
    fn poll(&mut self, cx: &Cx) -> bool {
        let Some(l) = &self.loader else { return false };
        let mut changed = false;
        while let Some(ev) = l.poll_scan() {
            changed = true;
            match ev {
                ScanEvent::Module(path, Ok(p)) => {
                    // the manifest names it: instantiate once (no init)
                    match App::new(&self.engine, &p.module, "/tmp", false) {
                        Ok(a) => {
                            if let Some((mtime, size)) = super::wasmidx::stamp(std::path::Path::new(&path)) {
                                self.index.push(super::wasmidx::Entry { path: path.clone().into(), mtime, size, id: a.id.clone(), name: a.name.clone() });
                            }
                            if !self.apps.iter().any(|e| e.name == a.name) {
                                self.apps.push(Entry { name: a.name, module: p.module, card: path.starts_with("/sdcard") });
                            }
                        }
                        Err(e) => self.problems.push(format!("{}: {e}", short(&path))),
                    }
                }
                ScanEvent::Module(path, Err(e)) => self.problems.push(format!("{}: {e}", short(&path))),
                ScanEvent::Done(p) => {
                    self.problems.extend(p);
                    self.next_dir(cx);
                    break;
                }
            }
        }
        if changed {
            self.list.n = self.apps.len();
            self.list.set(self.list.sel.min(self.apps.len().saturating_sub(1)));
        }
        changed
    }
}

/// Files hands a .wasm here: compile it and run it as the Apps runner would.
pub fn open_file(path: &std::path::Path, cx: &Cx) -> Result<Box<dyn Screen>, String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() > 8 << 20 {
        return Err("app is bigger than 8 MB".into());
    }
    let engine = wasm::engine();
    let module = Module::new(&engine, &bytes[..]).map_err(|e| e.to_string())?;
    let data = cx.path("wapps").to_string_lossy().into_owned();
    let app = App::new(&engine, &module, &data, true)?;
    Ok(Box::new(Run::new(app)))
}

fn short(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).to_string()
}

impl Screen for Wapps {
    fn title(&self) -> String {
        "Apps".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Reload".into(), if self.apps.is_empty() { String::new() } else { "Open".into() }, "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.apps.is_empty() && !self.scanning {
            self.rescan(cx);
        }
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if self.scanning {
            self.poll(cx);
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::SoftL) => {
                self.rescan(cx);
                cx.say("Looking for apps");
                Nav::Stay
            }
            Ev::Press(Key::Ok) => {
                let Some(en) = self.apps.get(self.list.sel) else { return Nav::Stay };
                let data = cx.path("wapps").to_string_lossy().into_owned();
                match App::new(&self.engine, &en.module, &data, true) {
                    Ok(a) => Nav::Push(Box::new(Run::new(a))),
                    Err(e) => {
                        cx.say(format!("{}: {e}", en.name));
                        Nav::Stay
                    }
                }
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt) | self.scanning
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("apps {}", self.apps.len()));
        if self.apps.is_empty() {
            g.text(ui::CX0, 22, if self.scanning { "loading apps..." } else { "no apps found" }, t.dim);
            g.text(ui::CX0, 36, "put .wasm apps in /sdcard/apps", t.dim);
            for (i, p) in self.problems.iter().take(8).enumerate() {
                g.text_fit(ui::CX0, 56 + 12 * i as i32, p, 36, t.danger);
            }
            return;
        }
        let apps = &self.apps;
        self.list.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 20 - 4, ROW + 6, |g, i, y, sel| {
            let a = &apps[i];
            g.icon(12, y + 3, &ICON_GRID, if sel { t.accent } else { t.dim });
            g.text_fit(32, y + 5, &a.name, 24, t.ink);
            g.text_right(W - ui::CX0, y + 5, if a.card { "card" } else { "" }, t.dim);
        });
    }
}

// ---------------------------------------------------------------- running

pub struct Run {
    app: App,
    start: Instant,
    error: Option<String>,
}

impl Run {
    fn new(app: App) -> Self {
        Run { app, start: Instant::now(), error: None }
    }
    fn fail(&mut self, e: String) {
        if self.error.is_none() {
            eprintln!("wapp {}: {e}", self.app.id);
            self.error = Some(e);
        }
        // a stopped app leaves nothing on (torch, mic, sound, lights)
        self.app.state().dev.shutdown();
    }
}

impl Screen for Run {
    fn title(&self) -> String {
        self.app.name.clone()
    }
    fn kind(&self) -> Kind {
        Kind::Normal
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.error.is_some() {
            return (String::new(), String::new(), "Close".into());
        }
        if self.app.state_ref().dev.ask.is_some() {
            return ("Allow".into(), "Allow".into(), "Deny".into());
        }
        let s = &self.app.state_ref().soft;
        let r = if s.2.is_empty() { "Back".to_string() } else { s.2.clone() };
        (s.0.clone(), s.1.clone(), r)
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.error.is_some() {
            return if matches!(e, Ev::Press(_)) { Nav::Pop } else { Nav::Stay };
        }
        let (k, long) = match e {
            Ev::Press(k) | Ev::Repeat(k) => (k, false),
            Ev::Long(k) => (k, true),
            _ => return Nav::Stay,
        };
        // red key closes the app; holding the right soft key too
        if k == Key::End || (long && k == Key::SoftR) {
            self.app.save_prefs();
            return Nav::Pop;
        }
        if long {
            return Nav::Stay;
        }
        // the permission question takes the keys until it is answered
        if self.app.state_ref().dev.ask.is_some() {
            match k {
                Key::Ok | Key::SoftL => self.app.state().dev.answer(true),
                Key::SoftR => self.app.state().dev.answer(false),
                _ => {}
            }
            return Nav::Stay;
        }
        match self.app.key(wasm::code(k)) {
            Ok(used) => {
                if let Some(t) = self.app.state().toast.take() {
                    cx.say(t);
                }
                self.app.save_prefs();
                if !used && k == Key::SoftR {
                    return Nav::Pop;
                }
            }
            Err(e) => self.fail(e),
        }
        Nav::Stay
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if self.error.is_some() {
            return Nav::Stay;
        }
        self.app.state().dev.tick(cx)
    }
    fn event(&mut self, e: &crate::modem::Event, _cx: &mut Cx) {
        self.app.state().dev.event(e);
    }
    fn advance(&mut self, _dt: f64) -> bool {
        // apps animate on their own clock (loom_render's t_ms): keep frames coming
        self.error.is_none()
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if self.error.is_none() {
            let st = self.app.state();
            st.signal = if cx.st.registered() { cx.st.bars() as i32 * 25 } else { -1 };
            st.oper = cx.st.oper.clone();
            st.modem = format!("{} {}", if cx.st.registered() { "registered" } else { "searching" }, cx.st.radio());
            st.dev.frame(cx);
            let ms = self.start.elapsed().as_millis() as i32;
            if let Err(e) = self.app.render(ms) {
                self.fail(e);
            }
        }
        if let Some(e) = &self.error {
            ui::panel(g, t, 2, 6, W - 4, 100, "app stopped");
            g.text_fit(ui::CX0, 22, &self.app.name, 36, t.ink);
            for (i, l) in e.as_bytes().chunks(36).take(5).enumerate() {
                g.text(ui::CX0, 40 + 12 * i as i32, &String::from_utf8_lossy(l), t.danger);
            }
            return;
        }
        g.fill(0, 0, W, BODY_H, t.ground);
        self.app.draw(g, t);
        self.app.state_ref().dev.draw_prompt(g, t, &self.app.name);
    }
}
