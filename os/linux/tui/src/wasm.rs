//! The wasm app host: runs WeaverOS wasm apps (wapps, built with
//! weaver-sdk for `wasm32-unknown-unknown`) with wasmi, loaded by weaver-rt.
//!
//! An app exports `memory`, `loom_manifest_ptr/len` (JSON: id, name, ...),
//! `loom_render(t_ms)` and `loom_on_key(code) -> handled`, and optionally
//! `loom_init`. It draws through imports from the `loom` module onto two
//! layers, drawn in this order every frame:
//!
//! - a 40x26 cell grid (`put`, `text`, `bar`): one cell is 6x11 px here,
//!   the 6x10 font, so 40 columns fill the 240 px screen;
//! - a 480x480 pixel canvas (`px_*`), drawn at half scale.
//!
//! Colours are ink channels (weaver-sdk `ink::*`) mapped to the theme.
//! Imports this phone has no service for (Wi-Fi, Bluetooth, the agent, VPN,
//! media...) are linked as stubs that return 0, so every app opens; the app
//! sees "nothing there". Each call into the app gets a fuel budget, so an
//! endless loop stops the app with an error instead of freezing the phone.

use crate::gfx::{mix, Canvas, Rgb};
use crate::theme::Theme;
use std::collections::HashMap;
use wasmi::{Caller, Config, Engine, Extern, Instance, Linker, Module, Store, Val};

pub const COLS: usize = 40;
pub const ROWS: usize = 26;
pub const CELL_W: i32 = 6;
pub const CELL_H: i32 = 11;
/// Instructions per call (render, key, init).
const FUEL: u64 = 10_000_000;

pub fn engine() -> Engine {
    let mut c = Config::default();
    c.consume_fuel(true);
    Engine::new(&c)
}

#[derive(Clone)]
enum Op {
    Rect(i32, i32, i32, i32, i32),
    Frame(i32, i32, i32, i32, i32, i32),
    Line(i32, i32, i32, i32, i32),
    Circle(i32, i32, i32, i32, bool),
    Text(i32, i32, String, i32, i32),
}

/// Multi-tap text entry for `text_*` (digits cycle through letters).
#[derive(Default)]
pub struct TextIn {
    pub s: String,
    max: usize,
    last: Option<(char, usize, std::time::Instant)>,
    secret: bool,
    upper: bool,
    /// the Arabic keypad (t9::ARABIC); # cycles abc, ABC, Arabic
    pub arabic: bool,
}

const TAPS: [&str; 10] = [" 0", ".,?!-'@1", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9"];

impl TextIn {
    /// 0 abc, 1 ABC, 2 Arabic
    pub fn mode(&self) -> i32 {
        if self.arabic {
            2
        } else {
            self.upper as i32
        }
    }
    fn key_digit(&mut self, d: char) -> bool {
        let Some(n) = d.to_digit(10) else { return false };
        let taps = if self.arabic { crate::t9::ARABIC[n as usize] } else { TAPS[n as usize] };
        let set: Vec<char> = taps.chars().collect();
        let now = std::time::Instant::now();
        let fix = |c: char, up: bool| if up { c.to_ascii_uppercase() } else { c };
        if let Some((k, i, t)) = self.last {
            if k == d && t.elapsed().as_millis() < 900 {
                let ni = (i + 1) % set.len();
                self.s.pop();
                self.s.push(fix(set[ni], self.upper));
                self.last = Some((d, ni, now));
                return true;
            }
        }
        if self.s.chars().count() >= self.max {
            return false;
        }
        self.s.push(fix(set[0], self.upper));
        self.last = Some((d, 0, now));
        true
    }
    fn display(&self) -> String {
        if self.secret {
            "*".repeat(self.s.chars().count())
        } else {
            self.s.clone()
        }
    }
}

#[derive(Default)]
pub struct HostState {
    pub cells: Vec<(char, u8)>,
    ops: Vec<Op>,
    pub soft: (String, String, String),
    pub text: TextIn,
    pub prefs: HashMap<String, String>,
    pub prefs_dirty: bool,
    pub toast: Option<String>,
    pub app_id: String,
    pub data_dir: String,
    /// From wtui's modem status each frame: signal 0..100 (-1 none),
    /// operator, registration words.
    pub signal: i32,
    pub oper: String,
    pub modem: String,
    /// phone services and hardware for the app (crate::devapi)
    pub dev: crate::devapi::Dev,
}

fn sys(p: &str) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}
fn sys_i(p: &str) -> Option<i64> {
    sys(p)?.parse().ok()
}
const BAT: &str = "/sys/class/power_supply/battery";
/// /proc/meminfo field in MB.
fn mem_mb(key: &str) -> Option<i32> {
    let m = std::fs::read_to_string("/proc/meminfo").ok()?;
    let l = m.lines().find(|l| l.starts_with(key))?;
    Some((l.split_whitespace().nth(1)?.parse::<i64>().ok()? / 1024) as i32)
}

/// The services weaver-sdk's `svc_i32` asks for (numbers as in the SDK).
fn svc_i32(st: &HostState, which: i32) -> i32 {
    let o = |v: Option<i32>| v.unwrap_or(-1);
    match which {
        1 => o(sys_i(&format!("{BAT}/capacity")).map(|v| v as i32)),
        // current_now is uA, positive while discharging on this PMIC driver
        2 => o(sys_i(&format!("{BAT}/current_now")).map(|v| (v / 1000).abs() as i32)),
        3 => st.signal,
        4 => i32::from(sys("/run/usbmode").is_some_and(|m| m != "charge")),
        5 => i32::from(matches!(sys("/run/usbmode").as_deref(), Some("keyboard" | "mouse"))),
        6 => o(sys("/proc/uptime").and_then(|u| u.split('.').next()?.parse().ok())),
        11 => o(mem_mb("MemTotal:")),
        12 => o(mem_mb("MemTotal:").zip(mem_mb("MemAvailable:")).map(|(t, a)| t - a)),
        13 => o(mem_mb("SwapTotal:")),
        14 => o(mem_mb("SwapTotal:").zip(mem_mb("SwapFree:")).map(|(t, f)| t - f)),
        15 | 17 | 22..=24 | 27 => 0,
        16 => -1,
        25 => o(sys_i("/sys/devices/system/cpu/cpu0/cpufreq/scaling_cur_freq").map(|k| (k / 1000) as i32)),
        26 => match sys(&format!("{BAT}/status")).as_deref() {
            Some("Charging" | "Full") => 1,
            Some(_) => 0,
            None => -1,
        },
        _ => -1,
    }
}

fn svc_str(st: &HostState, which: i32) -> Option<String> {
    match which {
        1 => Some(if st.oper.is_empty() { "no network".into() } else { st.oper.clone() }),
        2 => Some(st.modem.clone()),
        3 => sys("/run/usbmode").or(Some("net".into())),
        4 => sys("/proc/sys/kernel/osrelease").map(|r| format!("Linux {r}")),
        10 => sys("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor"),
        11 => sys(&format!("{BAT}/status")),
        16 => sys("/run/usbmode").filter(|m| m != "charge").map(|m| format!("USB {m}")),
        _ => None,
    }
}

fn mem_of(c: &mut Caller<HostState>) -> Option<wasmi::Memory> {
    c.get_export("memory").and_then(Extern::into_memory)
}
pub(crate) fn read_str(c: &mut Caller<HostState>, ptr: i32, len: i32) -> Option<String> {
    if !(0..=4096).contains(&len) || ptr < 0 {
        return None;
    }
    let mem = mem_of(c)?;
    let mut buf = vec![0u8; len as usize];
    mem.read(&*c, ptr as usize, &mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}
pub(crate) fn write_bytes(c: &mut Caller<HostState>, out: i32, cap: i32, b: &[u8]) -> i32 {
    let Some(mem) = mem_of(c) else { return 0 };
    let n = b.len().min(cap.max(0) as usize);
    if out < 0 || mem.write(&mut *c, out as usize, &b[..n]).is_err() {
        return 0;
    }
    n as i32
}

fn put_cell(st: &mut HostState, x: i32, y: i32, ch: char, ink: i32) {
    if (0..COLS as i32).contains(&x) && (0..ROWS as i32).contains(&y) {
        st.cells[y as usize * COLS + x as usize] = (ch, ink.clamp(0, 15) as u8);
    }
}

/// px text sizes: 0 small, 1 tiny, 2 body, 3 row, 4 glyph, 5 clock.
/// Widths and heights are in the 480 px space the app sees.
fn big(size: i32) -> bool {
    size >= 2
}
/// The width `px_text` draws `s` at (shaped Arabic too), in the 480 space.
pub fn text_w(s: &str, size: i32) -> i32 {
    2 * crate::gfx::tw(if big(size) { &crate::gfx::assets::SB16 } else { &crate::gfx::assets::R11 }, s)
}
fn text_h(size: i32) -> i32 {
    if big(size) { 32 } else { 22 }
}

fn wall(which: i32) -> i32 {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    match which {
        1 => tm.tm_hour,
        2 => tm.tm_min,
        3 => tm.tm_sec,
        4 => tm.tm_mday,
        5 => tm.tm_mon + 1,
        6 => tm.tm_year + 1900,
        7 => tm.tm_wday,
        8 => t as i32,
        _ => -1,
    }
}

fn linker(engine: &Engine, module: &Module) -> Result<Linker<HostState>, String> {
    let mut l: Linker<HostState> = Linker::new(engine);
    macro_rules! def {
        ($n:literal, $f:expr) => {
            l.func_wrap("loom", $n, $f).map_err(|e| format!("link {}: {e}", $n))?;
        };
    }
    def!("put", |mut c: Caller<HostState>, x: i32, y: i32, ch: i32, i: i32| {
        put_cell(c.data_mut(), x, y, char::from_u32(ch as u32).unwrap_or(' '), i);
    });
    def!("text", |mut c: Caller<HostState>, x: i32, y: i32, p: i32, n: i32, i: i32| {
        if let Some(s) = read_str(&mut c, p, n) {
            // Arabic: shaped and in visual order, one letter per cell
            let s = crate::arabic::visual(&s).into_owned();
            for (k, ch) in s.chars().enumerate() {
                put_cell(c.data_mut(), x + k as i32, y, ch, i);
            }
        }
    });
    def!("bar", |mut c: Caller<HostState>, x: i32, y: i32, w: i32, pm: i32, i: i32| {
        let full = (w.max(0) * pm.clamp(0, 1000) + 500) / 1000;
        for k in 0..w.max(0) {
            put_cell(c.data_mut(), x + k, y, if k < full { '\u{2588}' } else { '\u{2591}' }, i);
        }
    });
    def!("px_rect", |mut c: Caller<HostState>, x: i32, y: i32, w: i32, h: i32, i: i32| {
        c.data_mut().ops.push(Op::Rect(x, y, w, h, i));
    });
    def!("px_frame", |mut c: Caller<HostState>, x: i32, y: i32, w: i32, h: i32, t: i32, i: i32| {
        c.data_mut().ops.push(Op::Frame(x, y, w, h, t, i));
    });
    def!("px_chamfer", |mut c: Caller<HostState>, x: i32, y: i32, w: i32, h: i32, _cut: i32, i: i32| {
        c.data_mut().ops.push(Op::Rect(x, y, w, h, i));
    });
    def!("px_chamfer_frame", |mut c: Caller<HostState>, x: i32, y: i32, w: i32, h: i32, _cut: i32, t: i32, i: i32| {
        c.data_mut().ops.push(Op::Frame(x, y, w, h, t, i));
    });
    def!("px_line", |mut c: Caller<HostState>, x0: i32, y0: i32, x1: i32, y1: i32, i: i32| {
        c.data_mut().ops.push(Op::Line(x0, y0, x1, y1, i));
    });
    def!("px_circle", |mut c: Caller<HostState>, x: i32, y: i32, r: i32, i: i32| {
        c.data_mut().ops.push(Op::Circle(x, y, r, i, true));
    });
    def!("px_ring", |mut c: Caller<HostState>, x: i32, y: i32, r: i32, i: i32| {
        c.data_mut().ops.push(Op::Circle(x, y, r, i, false));
    });
    def!("px_text", |mut c: Caller<HostState>, x: i32, y: i32, p: i32, n: i32, size: i32, i: i32| {
        if let Some(s) = read_str(&mut c, p, n) {
            c.data_mut().ops.push(Op::Text(x, y, s, size, i));
        }
    });
    def!("px_text_w", |mut c: Caller<HostState>, p: i32, n: i32, size: i32| -> i32 {
        read_str(&mut c, p, n).map_or(0, |s| text_w(&s, size))
    });
    def!("px_text_h", |_c: Caller<HostState>, size: i32| -> i32 { text_h(size) });
    def!("px_component_begin", |_c: Caller<HostState>, _a: i32, _b: i32, _x: i32, _y: i32, _w: i32, _h: i32| {});
    def!("px_component_end", |_c: Caller<HostState>| {});
    def!("px_clear", |mut c: Caller<HostState>, i: i32| {
        c.data_mut().ops.push(Op::Rect(0, 0, 480, 480, i));
    });
    def!("softkeys", |mut c: Caller<HostState>, lp: i32, ll: i32, cp: i32, cl: i32, rp: i32, rl: i32| {
        let l = read_str(&mut c, lp, ll).unwrap_or_default();
        let m = read_str(&mut c, cp, cl).unwrap_or_default();
        let r = read_str(&mut c, rp, rl).unwrap_or_default();
        c.data_mut().soft = (l, m, r);
    });
    // 0 full motion, 1 reduced, 2 off: the phone draws at 30 fps, full is fine
    def!("screen_motion_policy", |_c: Caller<HostState>| -> i32 { 0 });
    def!("clock_i32", |_c: Caller<HostState>, which: i32| -> i32 { wall(which) });
    def!("prefs_get", |mut c: Caller<HostState>, kp: i32, kl: i32, out: i32, cap: i32| -> i32 {
        let key = read_str(&mut c, kp, kl).unwrap_or_default();
        match c.data().prefs.get(&key).cloned() {
            Some(v) => write_bytes(&mut c, out, cap, v.as_bytes()),
            None => 0,
        }
    });
    def!("prefs_set_str", |mut c: Caller<HostState>, kp: i32, kl: i32, vp: i32, vl: i32| -> i32 {
        let (Some(k), Some(v)) = (read_str(&mut c, kp, kl), read_str(&mut c, vp, vl)) else { return -1 };
        let st = c.data_mut();
        st.prefs.insert(k, v);
        st.prefs_dirty = true;
        0
    });
    def!("prefs_set_i64", |mut c: Caller<HostState>, kp: i32, kl: i32, v: i64| -> i32 {
        let Some(k) = read_str(&mut c, kp, kl) else { return -1 };
        let st = c.data_mut();
        st.prefs.insert(k, v.to_string());
        st.prefs_dirty = true;
        0
    });
    def!("text_begin", |mut c: Caller<HostState>, max: i32| -> i32 {
        c.data_mut().text = TextIn { max: max.max(1) as usize, ..Default::default() };
        0
    });
    def!("text_key", |mut c: Caller<HostState>, ch: i32| -> i32 {
        char::from_u32(ch as u32).map_or(0, |d| i32::from(c.data_mut().text.key_digit(d)))
    });
    def!("text_insert", |mut c: Caller<HostState>, ch: i32| -> i32 {
        let t = &mut c.data_mut().text;
        match char::from_u32(ch as u32) {
            Some(ch) if t.s.chars().count() < t.max => {
                t.s.push(ch);
                t.last = None;
                1
            }
            _ => 0,
        }
    });
    def!("text_edit", |mut c: Caller<HostState>, op: i32| -> i32 {
        let t = &mut c.data_mut().text;
        match op {
            1 => {
                t.last = None;
                i32::from(t.s.pop().is_some())
            }
            2 => {
                t.last = None;
                1
            }
            3 => {
                // abc -> ABC -> Arabic -> abc
                (t.upper, t.arabic) = match t.mode() {
                    0 => (true, false),
                    1 => (false, true),
                    _ => (false, false),
                };
                t.last = None;
                1
            }
            4 => {
                t.s.clear();
                t.last = None;
                1
            }
            5 | 6 => {
                t.secret = op == 5;
                1
            }
            _ => -1,
        }
    });
    def!("text_get", |mut c: Caller<HostState>, out: i32, cap: i32| -> i32 {
        let d = c.data().text.display();
        write_bytes(&mut c, out, cap, d.as_bytes())
    });
    def!("text_i32", |c: Caller<HostState>, which: i32| -> i32 {
        let n = c.data().text.s.chars().count() as i32;
        match which {
            1 | 2 => n,
            3 => c.data().text.mode(),
            _ => -1,
        }
    });
    def!("notify_str", |mut c: Caller<HostState>, _which: i32, _idx: i32, _out: i32, _cap: i32| -> i32 {
        let _ = &mut c;
        0
    });
    // the app's own files, in <data>/wapps/<id>/
    def!("fs_read", |mut c: Caller<HostState>, pp: i32, pl: i32, out: i32, cap: i32| -> i32 {
        let Some(p) = read_str(&mut c, pp, pl) else { return -1 };
        let Some(path) = sandbox(c.data(), &p) else { return -1 };
        match std::fs::read(path) {
            Ok(b) => write_bytes(&mut c, out, cap, &b),
            Err(_) => -1,
        }
    });
    def!("fs_write", |mut c: Caller<HostState>, pp: i32, pl: i32, dp: i32, dl: i32| -> i32 {
        let Some(p) = read_str(&mut c, pp, pl) else { return -1 };
        if !(0..=1 << 20).contains(&dl) || dp < 0 {
            return -1;
        }
        let Some(mem) = mem_of(&mut c) else { return -1 };
        let mut buf = vec![0u8; dl as usize];
        if mem.read(&c, dp as usize, &mut buf).is_err() {
            return -1;
        }
        let Some(path) = sandbox(c.data(), &p) else { return -1 };
        if let Some(d) = std::path::Path::new(&path).parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if std::fs::write(&path, &buf).is_ok() { dl } else { -1 }
    });
    def!("svc_i32", |c: Caller<HostState>, which: i32| -> i32 { svc_i32(c.data(), which) });
    def!("svc_str", |mut c: Caller<HostState>, which: i32, out: i32, cap: i32| -> i32 {
        match svc_str(c.data(), which) {
            Some(v) => write_bytes(&mut c, out, cap, v.as_bytes()),
            None => 0,
        }
    });
    // capability state: 0 unsupported, 2 ready. Ready here: display, keypad,
    // storage (the card), USB gadget (usbmode); the rest has no driver yet.
    // display, keypad, storage, USB gadget; the device ones from devapi
    def!("platform_i32", |_c: Caller<HostState>, cap: i32| -> i32 {
        match cap {
            1 | 2 | 6 | 12 => 2,
            _ => crate::devapi::platform(cap),
        }
    });
    def!("platform_str", |mut c: Caller<HostState>, which: i32, out: i32, cap: i32| -> i32 {
        if which != 1 {
            return 0;
        }
        write_bytes(&mut c, out, cap, b"itel IT9220")
    });
    def!("notify_post", |mut c: Caller<HostState>, tp: i32, tl: i32, bp: i32, bl: i32, _urg: i32| -> i32 {
        let t = read_str(&mut c, tp, tl).unwrap_or_default();
        let b = read_str(&mut c, bp, bl).unwrap_or_default();
        c.data_mut().toast = Some(if b.is_empty() { t } else { format!("{t}: {b}") });
        1
    });
    // the phone's services and hardware (dev_*, http_*)
    crate::devapi::link(&mut l)?;
    // everything else the module imports: a stub answering 0
    for imp in module.imports() {
        if imp.module() != "loom" {
            continue;
        }
        if let wasmi::ExternType::Func(ft) = imp.ty() {
            let rt: Vec<wasmi::core::ValType> = ft.results().to_vec();
            // already defined above: the error is the answer, keep that one
            let _ = l.func_new("loom", imp.name(), ft.clone(), move |_c, _args, results| {
                for (r, ty) in results.iter_mut().zip(rt.iter()) {
                    *r = Val::default(*ty);
                }
                Ok(())
            });
        }
    }
    Ok(l)
}

fn sandbox(st: &HostState, p: &str) -> Option<String> {
    if p.split('/').any(|c| c == "..") {
        return None;
    }
    Some(format!("{}/{}/{}", st.data_dir, st.app_id, p.trim_start_matches('/')))
}

pub struct App {
    store: Store<HostState>,
    inst: Instance,
    pub name: String,
    pub id: String,
    prefs_path: String,
}

/// The manifest's "name" and "id" (a tiny JSON field reader).
fn field(json: &str, key: &str) -> Option<String> {
    let k = format!("\"{key}\"");
    let at = json.find(&k)? + k.len();
    let rest = json[at..].trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

impl App {
    /// Instantiate a compiled module (weaver-rt `Prepared::module`).
    pub fn new(engine: &Engine, module: &Module, data_dir: &str, init: bool) -> Result<App, String> {
        let l = linker(engine, module)?;
        let st = HostState { cells: vec![(' ', 0); COLS * ROWS], data_dir: data_dir.into(), ..Default::default() };
        let mut store = Store::new(engine, st);
        let _ = store.set_fuel(FUEL);
        let inst = l.instantiate(&mut store, module).map_err(|e| format!("instantiate: {e}"))?.start(&mut store).map_err(|e| format!("start: {e}"))?;
        let call0 = |store: &mut Store<HostState>, f: &str| -> Result<i32, String> {
            inst.get_typed_func::<(), i32>(&*store, f).map_err(|_| format!("no {f}"))?.call(store, ()).map_err(|e| e.to_string())
        };
        let ptr = call0(&mut store, "loom_manifest_ptr")?;
        let len = call0(&mut store, "loom_manifest_len")?.clamp(0, 4096);
        let mem = inst.get_memory(&store, "memory").ok_or("no memory")?;
        let mut buf = vec![0u8; len as usize];
        mem.read(&store, ptr.max(0) as usize, &mut buf).map_err(|e| e.to_string())?;
        let man = String::from_utf8_lossy(&buf).into_owned();
        let id = field(&man, "id").unwrap_or_else(|| "app".into());
        let name = field(&man, "name").unwrap_or_else(|| id.clone());
        let prefs_path = format!("{data_dir}/{id}/prefs.txt");
        let mut app = App { store, inst, name, id: id.clone(), prefs_path };
        app.store.data_mut().app_id = id.clone();
        app.store.data_mut().dev.setup(&id, data_dir, &man);
        if let Ok(s) = std::fs::read_to_string(&app.prefs_path) {
            for l in s.lines() {
                if let Some((k, v)) = l.split_once('=') {
                    app.store.data_mut().prefs.insert(k.into(), v.into());
                }
            }
        }
        if init && app.inst.get_export(&app.store, "loom_init").is_some() {
            let _ = app.store.set_fuel(FUEL);
            app.inst.get_typed_func::<(), ()>(&app.store, "loom_init").map_err(|e| e.to_string())?.call(&mut app.store, ()).map_err(|e| format!("init: {e}"))?;
        }
        Ok(app)
    }

    pub fn state_ref(&self) -> &HostState {
        self.store.data()
    }
    pub fn state(&mut self) -> &mut HostState {
        self.store.data_mut()
    }

    /// Run `loom_render(t_ms)`: the grid and the canvas are rebuilt.
    pub fn render(&mut self, t_ms: i32) -> Result<(), String> {
        let st = self.store.data_mut();
        st.cells.iter_mut().for_each(|c| *c = (' ', 0));
        st.ops.clear();
        let _ = self.store.set_fuel(FUEL);
        let f = self.inst.get_typed_func::<i32, ()>(&self.store, "loom_render").map_err(|e| e.to_string())?;
        f.call(&mut self.store, t_ms).map_err(|e| e.to_string())
    }

    /// `loom_on_key(code)`: true when the app used the key.
    pub fn key(&mut self, code: i32) -> Result<bool, String> {
        let _ = self.store.set_fuel(FUEL);
        let f = self.inst.get_typed_func::<i32, i32>(&self.store, "loom_on_key").map_err(|e| e.to_string())?;
        f.call(&mut self.store, code).map(|v| v == 1).map_err(|e| e.to_string())
    }

    pub fn save_prefs(&mut self) {
        let st = self.store.data_mut();
        if !st.prefs_dirty {
            return;
        }
        st.prefs_dirty = false;
        let mut s = String::new();
        for (k, v) in &st.prefs {
            if !k.contains('\n') && !v.contains('\n') {
                s += &format!("{k}={v}\n");
            }
        }
        if let Some(d) = std::path::Path::new(&self.prefs_path).parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&self.prefs_path, s);
    }

    /// Draw the last rendered frame into the body (0,0 = its top left).
    pub fn draw(&self, g: &mut Canvas, t: &Theme) {
        let st = self.store.data();
        // the pixel canvas first (480 px drawn at half size), then the cells
        for op in &st.ops {
            match op {
                Op::Rect(x, y, w, h, i) => g.fill(x / 2, y / 2, (w + 1) / 2, (h + 1) / 2, ink(t, *i)),
                Op::Frame(x, y, w, h, th, i) => {
                    let (x, y, w, h, k) = (x / 2, y / 2, (w + 1) / 2, (h + 1) / 2, ((th + 1) / 2).max(1));
                    let c = ink(t, *i);
                    g.fill(x, y, w, k, c);
                    g.fill(x, y + h - k, w, k, c);
                    g.fill(x, y, k, h, c);
                    g.fill(x + w - k, y, k, h, c);
                }
                Op::Line(x0, y0, x1, y1, i) => line(g, x0 / 2, y0 / 2, x1 / 2, y1 / 2, ink(t, *i)),
                Op::Circle(cx, cy, r, i, fill) => {
                    let (cx, cy, r) = (cx / 2, cy / 2, (r / 2).max(1));
                    let c = ink(t, *i);
                    for dy in -r..=r {
                        let dx = ((r * r - dy * dy) as f64).sqrt() as i32;
                        if *fill {
                            g.fill(cx - dx, cy + dy, 2 * dx + 1, 1, c);
                        } else {
                            g.pixel(cx - dx, cy + dy, c);
                            g.pixel(cx + dx, cy + dy, c);
                        }
                    }
                }
                Op::Text(x, y, s, size, i) => {
                    if big(*size) {
                        g.text_big(x / 2, y / 2, s, ink(t, *i));
                    } else {
                        g.text(x / 2, y / 2, s, ink(t, *i));
                    }
                }
            }
        }
        for (k, &(ch, i)) in st.cells.iter().enumerate() {
            if ch == ' ' && i != 7 && i != 8 {
                continue;
            }
            let x = (k % COLS) as i32 * CELL_W;
            let y = (k / COLS) as i32 * CELL_H;
            match i {
                7 | 8 => {
                    g.fill(x, y, CELL_W, CELL_H, if i == 7 { t.accent } else { t.danger });
                    g.text(x, y + 1, &ch.to_string(), t.on_accent);
                }
                _ => {
                    g.text(x, y + 1, &ch.to_string(), ink(t, i as i32));
                }
            }
        }
    }
}

fn line(g: &mut Canvas, mut x0: i32, mut y0: i32, x1: i32, y1: i32, c: Rgb) {
    let (dx, dy) = ((x1 - x0).abs(), -(y1 - y0).abs());
    let (sx, sy) = (if x0 < x1 { 1 } else { -1 }, if y0 < y1 { 1 } else { -1 });
    let mut err = dx + dy;
    for _ in 0..2000 {
        g.pixel(x0, y0, c);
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
}

/// weaver-sdk ink channels in the theme's colours.
pub fn ink(t: &Theme, i: i32) -> Rgb {
    match i {
        0 => t.ink,
        1 => mix(t.ink, t.dim, 128),
        2 => t.dim,
        3 => t.faint,
        4 => t.frost,
        5 => t.danger,
        6 => t.ok,
        7 => t.accent,
        8 => t.danger,
        9 => t.panel,
        10 => t.sel,
        11 => mix(t.line, t.ink, 90),
        12 => t.accent,
        13 => 0x9a7cf0,
        14 => t.warn,
        15 => t.ground,
        _ => t.ink,
    }
}

/// wtui keys as weaver-sdk key codes.
pub fn code(k: crate::input::Key) -> i32 {
    use crate::input::Key::*;
    match k {
        Up => 1,
        Down => 2,
        Left => 3,
        Right => 4,
        Ok => 5,
        End => 6,
        Call => 7,
        SoftL => 8,
        SoftR => 9,
        Star => 10,
        Hash => 11,
        Digit(d) => 16 + d as i32,
    }
}
