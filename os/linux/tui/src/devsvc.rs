//! devlink services: the phone's features for an agent on a computer.
//!
//! devlink (devlink.rs) hands every request it does not know itself to
//! [`handle`]. Routes are written as `"METHOD /path"` literals so the
//! capability check (os/tools/check_capabilities.py) can find them; the
//! list of features and their names on every surface is
//! os/tools/capabilities.json.
//!
//! Arguments come from the query string and/or a JSON object body; answers
//! are JSON. Things that need wtui's context (the call screen, settings,
//! notifications, the clock, the speaker) go to the main loop as
//! [`crate::devlink::Dev::Svc`] and come back through a channel; the rest
//! (sysfs, files, the modem handle, the shell) run on the devlink thread.
//!
//! Scope: the token is the owner's, so reads are open. Three things the
//! owner switches in Settings > Developer: calls and SMS ("Agent: calls &
//! SMS", on by default), writing files ("Agent: files", on), and the Linux
//! shell ("Agent: Linux shell", off; a `$` in the status bar while it is
//! on, every command logged to <data>/devlink-shell.log). Every action that
//! changes something is logged to <data>/devlink.log.

use crate::app::{Cx, Nav};
use crate::modem::{Event, Modem, Req, Sms};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Scopes the owner set (Settings > Developer), copied each loop by [`sync`].
pub static SHELL: AtomicBool = AtomicBool::new(false);
pub static COMMS: AtomicBool = AtomicBool::new(true);
pub static FILES: AtomicBool = AtomicBool::new(true);
/// unix time of the last shell command (the status bar marks it brighter)
pub static SHELL_LAST: AtomicU64 = AtomicU64::new(0);

const READ_MAX: u64 = 1 << 20;
const WRITE_MAX: usize = 4 << 20;
const SHELL_OUT_MAX: usize = 64 << 10;
const TORCH: &str = "/sys/class/leds/white:flash/brightness";
const BACKLIGHT: &str = "/sys/class/backlight/ums9117-bl";
const KEYLIGHT: &str = "/sys/class/leds/white:kbd_backlight/brightness";

pub type Answer = (u16, Value);

/// What the devlink thread has.
pub struct Ctx {
    pub data: PathBuf,
    pub modem: Option<Modem>,
    pub host: bool,
    pub main: Sender<crate::devlink::Dev>,
}

/// Copy the owner's scopes for the devlink thread (every loop; cheap).
pub fn sync(cx: &Cx) {
    SHELL.store(cx.prefs.dev_shell, Ordering::Relaxed);
    COMMS.store(cx.prefs.dev_comms, Ordering::Relaxed);
    FILES.store(cx.prefs.dev_files, Ordering::Relaxed);
}

// ------------------------------------------------------------ modem events

#[derive(Default)]
struct Seen {
    sms_gen: u64,
    sms: Vec<Sms>,
    sent_gen: u64,
    sent: Option<(bool, String)>,
}
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
static SEEN_CV: Condvar = Condvar::new();

/// Modem events, from the main loop: keeps the last SMS list and send result.
pub fn on_event(e: &Event) {
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(Seen::default);
    match e {
        Event::Sms(l) => {
            s.sms = l.clone();
            s.sms_gen += 1;
        }
        Event::SmsSent(ok, t) => {
            s.sent = Some((*ok, t.clone()));
            s.sent_gen += 1;
        }
        _ => return,
    }
    SEEN_CV.notify_all();
}

/// Wait until `f` says the state moved on (or the time is up).
fn wait_seen<T>(secs: u64, mut f: impl FnMut(&Seen) -> Option<T>) -> Option<T> {
    let end = Instant::now() + Duration::from_secs(secs);
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    loop {
        if let Some(v) = f(g.get_or_insert_with(Seen::default)) {
            return Some(v);
        }
        let left = end.checked_duration_since(Instant::now())?;
        g = SEEN_CV.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
    }
}
fn seen_gen() -> (u64, u64) {
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    let s = g.get_or_insert_with(Seen::default);
    (s.sms_gen, s.sent_gen)
}

// ------------------------------------------------------------ helpers

fn ok(v: Value) -> Answer {
    (200, v)
}
fn err(code: u16, msg: impl Into<String>) -> Answer {
    (code, json!({ "error": msg.into() }))
}
fn now() -> i64 {
    unsafe { libc::time(std::ptr::null_mut()) as i64 }
}

/// Query string + JSON object body, as one map of arguments.
pub fn args(query: &str, body: &[u8]) -> Map<String, Value> {
    let mut m = Map::new();
    for kv in query.split('&').filter(|s| !s.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, "1"));
        m.insert(urldec(k), Value::String(urldec(v)));
    }
    if body.first() == Some(&b'{') {
        if let Ok(Value::Object(o)) = serde_json::from_slice::<Value>(body) {
            m.extend(o);
        }
    }
    m
}
fn urldec(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let h = std::str::from_utf8(&b[i + 1..i + 3]).ok().and_then(|h| u8::from_str_radix(h, 16).ok());
                match h {
                    Some(v) => {
                        out.push(v);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn a_str(a: &Map<String, Value>, k: &str) -> Option<String> {
    match a.get(k)? {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        v => Some(v.to_string()),
    }
}
fn a_i64(a: &Map<String, Value>, k: &str) -> Option<i64> {
    match a.get(k)? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(*b as i64),
        _ => None,
    }
}
fn a_bool(a: &Map<String, Value>, k: &str) -> Option<bool> {
    match a.get(k)? {
        Value::Bool(b) => Some(*b),
        Value::Number(n) => Some(n.as_i64() != Some(0)),
        Value::String(s) => Some(matches!(s.trim(), "1" | "true" | "on" | "yes")),
        _ => None,
    }
}

/// Append a line to <data>/devlink.log (kept under 64 KB).
pub fn audit(data: &Path, line: &str) {
    let p = data.join("devlink.log");
    if std::fs::metadata(&p).map(|m| m.len() > 64 << 10).unwrap_or(false) {
        let old = std::fs::read(&p).unwrap_or_default();
        let _ = std::fs::write(&p, &old[old.len() / 2..]);
    }
    let t = crate::clock_str("%Y-%m-%d %H:%M:%S");
    let one: String = line.chars().map(|c| if c == '\n' { ' ' } else { c }).take(300).collect();
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{t} {one}");
    }
}

/// Simple rate limits (keyed by what).
static RECENT: Mutex<Option<HashMap<&'static str, Vec<Instant>>>> = Mutex::new(None);
fn rate_ok(key: &'static str, n: usize, window: Duration) -> bool {
    let mut g = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    let v = g.get_or_insert_with(HashMap::new).entry(key).or_default();
    v.retain(|t| t.elapsed() < window);
    if v.len() >= n {
        return false;
    }
    v.push(Instant::now());
    true
}

fn clean_num(s: &str, extra: &[char]) -> String {
    s.chars().filter(|c| c.is_ascii_digit() || *c == '+' || extra.contains(c)).collect()
}

fn sysr(p: &str) -> Option<String> {
    std::fs::read_to_string(p).ok().map(|s| s.trim().to_string())
}
fn sysi(p: &str) -> Option<i64> {
    sysr(p)?.parse().ok()
}

/// The SD card root (on a PC test: <data>/sdcard).
fn card(ctx: &Ctx) -> PathBuf {
    if ctx.host { ctx.data.join("sdcard") } else { PathBuf::from("/sdcard") }
}

/// A path inside the card: no `..`, absolute or relative to the card.
fn card_path(ctx: &Ctx, p: &str) -> Result<PathBuf, Answer> {
    let root = card(ctx);
    if p.split('/').any(|c| c == "..") {
        return Err(err(400, "no .. in paths"));
    }
    let rel = p.strip_prefix("/sdcard").unwrap_or(p).trim_start_matches('/');
    if p.starts_with('/') && !p.starts_with("/sdcard") {
        return Err(err(403, "only paths under /sdcard"));
    }
    Ok(if rel.is_empty() { root } else { root.join(rel) })
}
fn shown(ctx: &Ctx, p: &Path) -> String {
    let root = card(ctx);
    match p.strip_prefix(&root) {
        Ok(r) => format!("/sdcard/{}", r.to_string_lossy()).trim_end_matches('/').to_string(),
        Err(_) => p.to_string_lossy().into_owned(),
    }
}

/// Ask the main loop (it has wtui's context); 10 s at most.
fn on_main(ctx: &Ctx, route: &str, a: Map<String, Value>) -> Answer {
    let (tx, rx) = mpsc::channel();
    if ctx.main.send(crate::devlink::Dev::Svc(route.to_string(), a, tx)).is_err() {
        return err(500, "wtui main loop gone");
    }
    rx.recv_timeout(Duration::from_secs(10)).unwrap_or_else(|_| err(504, "wtui did not answer in 10 s"))
}

// ------------------------------------------------------------ devlink thread

/// A service route, or None when `path` is not one.
pub fn handle(ctx: &Ctx, method: &str, path: &str, query: &str, body: &[u8]) -> Option<Answer> {
    let route = format!("{method} {}", path.trim_end_matches('/'));
    // a file write takes the body as the file
    let a = if route == "PUT /files" { args(query, b"") } else { args(query, body) };
    let r = match route.as_str() {
        "GET /device" => device(ctx),
        "GET /battery" => ok(battery(ctx)),
        // the headset jack (docs/64); read only
        "GET /headset" => ok(match crate::headset::read() {
            Some((p, b, n)) => json!({ "plugged": p, "button": b, "presses": n, "headphone": crate::headset::routed_to_headphone() == Some(true) }),
            None => json!({ "plugged": null, "driver": false }),
        }),
        "GET /net" => ok(net(ctx)),
        "POST /net/data" => {
            let Some(on) = a_bool(&a, "on") else { return Some(err(400, "on=true|false")) };
            audit(&ctx.data, &format!("data {}", if on { "on" } else { "off" }));
            on_main(ctx, &route, a)
        }
        "GET /call" => ok(call_state(ctx)),
        "POST /call/dial" => dial(ctx, &route, a),
        "POST /call/answer" | "POST /call/hangup" => {
            let Some(m) = &ctx.modem else { return Some(err(503, "no modem")) };
            if !COMMS.load(Ordering::Relaxed) {
                return Some(err(403, "Settings > Developer > Agent: calls & SMS is off"));
            }
            audit(&ctx.data, &route);
            if route.ends_with("answer") {
                // a waiting call: the current one goes on hold (crate::incall)
                crate::incall::answer_call();
            } else {
                m.send(Req::Hangup);
            }
            ok(json!({ "ok": true }))
        }
        // in-call controls (crate::incall, docs/65)
        "POST /call/speaker" | "POST /call/mute" | "POST /call/volume" | "POST /call/hold" | "POST /call/merge" | "POST /call/end" | "POST /call/reject" => call_ctl(ctx, &route, &a),
        "GET /sms" => sms_list(ctx, &a),
        "GET /sms/read" => sms_read(ctx, &a),
        "POST /sms/send" => sms_send(ctx, &a),
        "GET /contacts" => ok(contacts(ctx, a_str(&a, "q").unwrap_or_default())),
        "POST /contacts" => contact_add(ctx, &a),
        "GET /calllog" => ok(calllog(ctx, a_i64(&a, "limit").unwrap_or(30))),
        "GET /notifications" | "POST /notifications" => {
            if route.starts_with("POST") {
                audit(&ctx.data, &format!("notify {}", a_str(&a, "title").unwrap_or_default()));
            }
            on_main(ctx, &route, a)
        }
        "GET /audio" => ok(audio_status()),
        "POST /audio/play" => audio_play(ctx, &a),
        "POST /audio/stop" => {
            crate::media::stop();
            ok(json!({ "ok": true }))
        }
        "POST /audio/volume" => {
            let Some(v) = a_i64(&a, "level") else { return Some(err(400, "level=0..10")) };
            crate::media::set_volume(v.clamp(0, 10) as u32);
            ok(json!({ "volume": crate::media::status().volume }))
        }
        "POST /audio/tone" | "POST /vibrate" | "GET /clock" | "POST /clock" | "POST /alarm" | "POST /timer" | "GET /settings" | "POST /settings" => {
            if route.starts_with("POST") && route != "POST /audio/tone" && route != "POST /vibrate" {
                audit(&ctx.data, &format!("{route} {}", Value::Object(a.clone())));
            }
            on_main(ctx, &route, a)
        }
        "POST /torch" => {
            let on = a_bool(&a, "on").unwrap_or(true);
            if !ctx.host && !Path::new(TORCH).exists() {
                return Some(err(404, "no torch LED"));
            }
            if !ctx.host {
                let _ = std::fs::write(TORCH, if on { "1" } else { "0" });
            }
            ok(json!({ "torch": on }))
        }
        "POST /lights" => lights(ctx, &a),
        "GET /files" => files_list(ctx, &a),
        "GET /files/read" => file_read(ctx, &a),
        "PUT /files" => file_write(ctx, &a, body),
        "POST /shell" => shell(ctx, &a, body),
        // the Agent's chats (apps/agent/link.rs)
        "GET /agent" | "POST /agent/ask" | "POST /agent/retry" | "POST /agent/delete" => {
            if route.starts_with("POST") {
                audit(&ctx.data, &format!("{route} {}", Value::Object(a.clone())));
            }
            match crate::apps::agent::link::route(&ctx.data, ctx.host, &route, &a) {
                Ok(v) => ok(v),
                Err((code, e)) => err(code, e),
            }
        }
        _ => return None,
    };
    Some(r)
}

fn device(ctx: &Ctx) -> Answer {
    let up = sysr("/proc/uptime").and_then(|s| s.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or(0.0);
    let mem: HashMap<String, i64> = sysr("/proc/meminfo")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.to_string(), v.split_whitespace().next()?.parse().ok()?))
        })
        .collect();
    let card = card(ctx);
    let mut sv: libc::statvfs = unsafe { std::mem::zeroed() };
    let cpath = std::ffi::CString::new(card.to_string_lossy().as_bytes()).unwrap_or_default();
    let storage = if unsafe { libc::statvfs(cpath.as_ptr(), &mut sv) } == 0 {
        let bs = sv.f_frsize as u64;
        json!({ "total_mb": sv.f_blocks as u64 * bs >> 20, "free_mb": sv.f_bavail as u64 * bs >> 20 })
    } else {
        Value::Null
    };
    let ifaces: Vec<Value> = std::fs::read_dir("/sys/class/net")
        .map(|rd| {
            rd.flatten()
                .map(|e| {
                    let n = e.file_name().to_string_lossy().into_owned();
                    json!({ "name": n, "state": sysr(&format!("/sys/class/net/{n}/operstate")).unwrap_or_default() })
                })
                .collect()
        })
        .unwrap_or_default();
    ok(json!({
        "name": "WeaverOS phone",
        "model": "itel IT9220 (Unisoc UMS9117)",
        "wtui": env!("CARGO_PKG_VERSION"),
        "kernel": sysr("/proc/sys/kernel/osrelease").unwrap_or_default(),
        "uptime_s": up as u64,
        "time": crate::clock_str("%Y-%m-%d %H:%M:%S %z"),
        "mem_kb": { "total": mem.get("MemTotal"), "available": mem.get("MemAvailable"), "swap_free": mem.get("SwapFree") },
        "storage": storage,
        "screen": [crate::gfx::W, crate::gfx::H],
        "interfaces": ifaces,
        "battery": battery(ctx),
        "net": net(ctx),
        "scopes": { "calls_sms": COMMS.load(Ordering::Relaxed), "files": FILES.load(Ordering::Relaxed), "shell": SHELL.load(Ordering::Relaxed) },
    }))
}

fn battery(ctx: &Ctx) -> Value {
    if ctx.host {
        return json!({ "percent": 64, "status": "Discharging", "charging": false, "voltage_v": 3.86, "fake": true });
    }
    let b = "/sys/class/power_supply/battery";
    let st = sysr(&format!("{b}/status")).unwrap_or_default();
    let usb = sysi("/sys/class/power_supply/usb/online").or_else(|| sysi("/sys/class/power_supply/ac/online"));
    json!({
        "percent": sysi(&format!("{b}/capacity")),
        "status": st,
        "charging": st.starts_with("Charging") || st.starts_with("Full"),
        "voltage_v": sysi(&format!("{b}/voltage_now")).map(|v| v as f64 / 1e6),
        "current_ma": sysi(&format!("{b}/current_now")).map(|v| v / 1000),
        "temp_c": sysi(&format!("{b}/temp")).map(|v| v as f64 / 10.0),
        "charger_online": usb.map(|v| v != 0),
    })
}

fn net(ctx: &Ctx) -> Value {
    let Some(m) = &ctx.modem else { return json!({ "modem": false }) };
    let s = m.status();
    json!({
        "modem_up": s.up,
        "registered": s.registered(),
        "registration": crate::modem::reg_name(s.creg),
        "roaming": s.creg == Some(5),
        "operator": s.oper,
        "radio": s.radio(),
        "csq": s.csq,
        "signal_pct": s.csq.filter(|&q| q <= 31).map(|q| q as u32 * 100 / 31),
        "dbm": s.dbm(),
        "sim_ready": s.sim,
        "gprs_attached": s.cgatt,
        "apn": s.apn,
    })
}

fn call_state(ctx: &Ctx) -> Value {
    let Some(m) = &ctx.modem else { return json!({ "state": "no modem", "calls": [] }) };
    let calls: Vec<Value> = m
        .calls()
        .iter()
        .map(|c| {
            let st = ["active", "held", "dialling", "ringing out", "incoming", "waiting"].get(c.stat as usize).copied().unwrap_or("?");
            let name = crate::apps::contacts::name_in(&ctx.data, &c.num);
            json!({ "idx": c.idx, "number": c.num, "name": name, "state": st, "incoming": c.incoming })
        })
        .collect();
    let state = calls.first().and_then(|c| c["state"].as_str()).unwrap_or("idle").to_string();
    let s = crate::incall::state();
    json!({ "state": state, "calls": calls, "speaker": s.speaker, "muted": s.muted, "volume": s.vol })
}

/// `POST /call/speaker|mute|volume|hold|merge|end|reject` (crate::incall).
fn call_ctl(ctx: &Ctx, route: &str, a: &Map<String, Value>) -> Answer {
    use crate::incall::{self, Op};
    if !COMMS.load(Ordering::Relaxed) {
        return err(403, "Settings > Developer > Agent: calls & SMS is off");
    }
    let calls = incall::calls();
    let what = route.trim_start_matches("POST /call/");
    if calls.is_empty() && what != "volume" {
        return err(409, "no call");
    }
    audit(&ctx.data, &format!("{route} {}", Value::Object(a.clone())));
    match what {
        "speaker" | "mute" => {
            let Some(on) = a_bool(a, "on") else { return err(400, "on=true|false") };
            if what == "speaker" {
                incall::set_speaker(on);
            } else {
                incall::set_mute(on);
            }
            ok(json!({ what: on }))
        }
        "volume" => {
            let v = match (a_i64(a, "value"), a_i64(a, "step")) {
                (Some(v), _) => incall::set_volume(v as i32),
                (None, Some(d)) => incall::volume_step(d.clamp(-7, 7) as i32),
                _ => return err(400, "value=0..7 or step=+1/-1"),
            };
            ok(json!({ "volume": v }))
        }
        // hold / resume / swap between two calls / answer a waiting one
        "hold" => {
            incall::chld(Op::Swap);
            ok(json!({ "sent": "AT+CHLD=2" }))
        }
        "merge" => {
            incall::chld(Op::Merge);
            ok(json!({ "sent": "AT+CHLD=3" }))
        }
        // which=active (default: end it, take the other), held (end held /
        // turn a waiting call away), or idx=N (that call)
        "end" => {
            if let Some(i) = a_i64(a, "idx") {
                if !calls.iter().any(|c| c.idx as i64 == i) {
                    return err(404, "no such call idx (GET /call)");
                }
                incall::chld(Op::EndOne(i as u8));
                return ok(json!({ "sent": format!("AT+CHLD=1{i}") }));
            }
            let held = a_str(a, "which").is_some_and(|w| w == "held" || w == "waiting");
            incall::chld(if held { Op::EndHeld } else { Op::EndActive });
            ok(json!({ "sent": if held { "AT+CHLD=0" } else { "AT+CHLD=1" } }))
        }
        "reject" => match incall::reject_with(a_i64(a, "reply").unwrap_or(0).clamp(0, 3) as usize) {
            Ok(()) => ok(json!({ "rejected": true, "reply": incall::replies()[a_i64(a, "reply").unwrap_or(0).clamp(0, 3) as usize] })),
            Err(e) => err(409, e),
        },
        _ => err(404, "unknown call control"),
    }
}

fn dial(ctx: &Ctx, route: &str, a: Map<String, Value>) -> Answer {
    if !COMMS.load(Ordering::Relaxed) {
        return err(403, "Settings > Developer > Agent: calls & SMS is off");
    }
    let num = clean_num(&a_str(&a, "number").unwrap_or_default(), &['*', '#']);
    if !(2..=20).contains(&num.len()) {
        return err(400, "number: 2-20 digits, + * #");
    }
    if ctx.modem.as_ref().is_some_and(|m| !m.calls().is_empty()) {
        return err(409, "a call is in progress");
    }
    if !rate_ok("dial", 3, Duration::from_secs(600)) {
        return err(429, "at most 3 dials per 10 minutes");
    }
    audit(&ctx.data, &format!("dial {num}"));
    let mut a = a;
    a.insert("number".into(), Value::String(num));
    on_main(ctx, route, a)
}

fn sms_refresh(ctx: &Ctx, wait: u64) -> Option<Vec<Sms>> {
    let m = ctx.modem.as_ref()?;
    let (g0, _) = seen_gen();
    m.send(Req::SmsList);
    wait_seen(wait, |s| (s.sms_gen > g0).then(|| s.sms.clone())).or_else(|| {
        // the modem did not answer in time: the last list, if any
        let g = SEEN.lock().ok()?;
        g.as_ref().filter(|s| s.sms_gen > 0).map(|s| s.sms.clone())
    })
}

fn sms_json(i: usize, s: &Sms, full: bool) -> Value {
    let text: String = if full { s.text.clone() } else { s.text.chars().take(160).collect() };
    json!({ "i": i, "mine": s.mine, "number": s.num, "date": s.date, "text": text, "cut": !full && s.text.chars().count() > 160 })
}

/// Newest first; `i` is the place in this list (for /sms/read).
fn sms_sorted(mut v: Vec<Sms>) -> Vec<Sms> {
    // dates are "yy/mm/dd,hh:mm[:ss]": text order is time order
    v.sort_by(|a, b| b.date.cmp(&a.date).then(b.idx.cmp(&a.idx)));
    v
}

fn sms_list(ctx: &Ctx, a: &Map<String, Value>) -> Answer {
    let Some(v) = sms_refresh(ctx, 10) else { return err(503, "no modem answer (SMS list)") };
    let limit = a_i64(a, "limit").unwrap_or(20).clamp(1, 200) as usize;
    let want = a_str(a, "number").map(|n| clean_num(&n, &[]));
    let all = sms_sorted(v);
    let list: Vec<Value> = all
        .iter()
        .enumerate()
        .filter(|(_, s)| want.as_ref().is_none_or(|w| crate::apps::contacts::same(&s.num, w)))
        .take(limit)
        .map(|(i, s)| sms_json(i, s, false))
        .collect();
    ok(json!({ "total": all.len(), "messages": list }))
}

fn sms_read(ctx: &Ctx, a: &Map<String, Value>) -> Answer {
    let Some(i) = a_i64(a, "i") else { return err(400, "i = the message's place in GET /sms") };
    let cached = SEEN.lock().ok().and_then(|g| g.as_ref().filter(|s| s.sms_gen > 0).map(|s| s.sms.clone()));
    let Some(v) = cached.or_else(|| sms_refresh(ctx, 10)) else { return err(503, "no modem answer") };
    match sms_sorted(v).get(i.max(0) as usize) {
        Some(s) => ok(sms_json(i as usize, s, true)),
        None => err(404, "no such message"),
    }
}

fn sms_send(ctx: &Ctx, a: &Map<String, Value>) -> Answer {
    if !COMMS.load(Ordering::Relaxed) {
        return err(403, "Settings > Developer > Agent: calls & SMS is off");
    }
    let Some(m) = &ctx.modem else { return err(503, "no modem") };
    let to = clean_num(&a_str(a, "to").unwrap_or_default(), &[]);
    let text = a_str(a, "text").unwrap_or_default();
    if !(3..=20).contains(&to.len()) || text.trim().is_empty() || text.chars().count() > 640 {
        return err(400, "to: 3-20 digits; text: 1-640 characters");
    }
    if !rate_ok("sms", 5, Duration::from_secs(3600)) {
        return err(429, "at most 5 SMS per hour");
    }
    audit(&ctx.data, &format!("sms to {to}: {} chars", text.chars().count()));
    let (_, g0) = seen_gen();
    m.send(Req::SmsSend(to.clone(), text));
    match wait_seen(90, |s| (s.sent_gen > g0).then(|| s.sent.clone())) {
        Some(Some((true, info))) => ok(json!({ "sent": true, "to": to, "info": info })),
        Some(Some((false, info))) => (502, json!({ "sent": false, "to": to, "error": info })),
        _ => (504, json!({ "sent": null, "to": to, "error": "no answer from the modem in 90 s (it may still go out)" })),
    }
}

fn read_contacts(data: &Path) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for f in ["contacts.vcf", "sim.vcf"] {
        let s = std::fs::read_to_string(data.join(f)).unwrap_or_default();
        let mut name = String::new();
        for l in s.lines() {
            let l = l.trim_end();
            if l.starts_with("BEGIN:VCARD") {
                name.clear();
            } else if let Some(n) = l.strip_prefix("FN:") {
                name = n.to_string();
            } else if l.starts_with("TEL") {
                if let Some((_, num)) = l.split_once(':') {
                    if !out.iter().any(|(_, n)| crate::apps::contacts::same(n, num)) {
                        out.push((name.clone(), num.to_string()));
                    }
                }
            }
        }
    }
    out.sort_by_key(|c| c.0.to_lowercase());
    out
}

fn contacts(ctx: &Ctx, q: String) -> Value {
    let q = q.to_lowercase();
    let all = read_contacts(&ctx.data);
    let list: Vec<Value> = all
        .iter()
        .filter(|(n, num)| q.is_empty() || n.to_lowercase().contains(&q) || num.contains(&q))
        .take(500)
        .map(|(n, num)| json!({ "name": n, "number": num }))
        .collect();
    json!({ "total": all.len(), "contacts": list })
}

fn contact_add(ctx: &Ctx, a: &Map<String, Value>) -> Answer {
    let name: String = a_str(a, "name").unwrap_or_default().chars().filter(|c| !c.is_control()).take(60).collect();
    let num = clean_num(&a_str(a, "number").unwrap_or_default(), &[]);
    if name.trim().is_empty() || !(3..=20).contains(&num.len()) {
        return err(400, "name and number (3-20 digits) needed");
    }
    if read_contacts(&ctx.data).iter().any(|(_, n)| crate::apps::contacts::same(n, &num)) {
        return err(409, "a contact with this number exists");
    }
    if !rate_ok("contact", 20, Duration::from_secs(3600)) {
        return err(429, "at most 20 contacts per hour");
    }
    audit(&ctx.data, &format!("contact add {name} {num}"));
    let r = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(ctx.data.join("contacts.vcf"))
        .and_then(|mut f| write!(f, "BEGIN:VCARD\nVERSION:3.0\nFN:{name}\nTEL:{num}\nEND:VCARD\n"));
    match r {
        Ok(()) => ok(json!({ "added": { "name": name, "number": num } })),
        Err(e) => err(500, e.to_string()),
    }
}

fn calllog(ctx: &Ctx, limit: i64) -> Value {
    let s = std::fs::read_to_string(ctx.data.join("calls.txt")).unwrap_or_default();
    let names = read_contacts(&ctx.data);
    let mut v: Vec<Value> = s
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let kind = match f.first()?.chars().next()? {
                'i' | 'I' => "in",
                'o' | 'O' => "out",
                'm' | 'M' => "missed",
                c => return Some(json!({ "kind": c.to_string(), "number": f.get(1)?, "when": f.get(2)?.parse::<i64>().ok()?, "secs": f.get(3)?.parse::<u64>().ok()? })),
            };
            let num = f.get(1)?.to_string();
            let name = names.iter().find(|(_, n)| crate::apps::contacts::same(n, &num)).map(|c| c.0.clone());
            Some(json!({ "kind": kind, "number": num, "name": name, "when": f.get(2)?.parse::<i64>().ok()?, "secs": f.get(3)?.parse::<u64>().ok()? }))
        })
        .collect();
    v.reverse();
    v.truncate(limit.clamp(1, 500) as usize);
    json!({ "calls": v })
}

fn audio_status() -> Value {
    let s = crate::media::status();
    json!({ "active": s.active, "playing": s.playing, "title": s.title, "artist": s.artist, "pos_s": s.pos_s, "total_s": s.total_s, "volume": s.volume, "queue": s.count, "error": s.error })
}

fn audio_play(ctx: &Ctx, a: &Map<String, Value>) -> Answer {
    let p = match card_path(ctx, &a_str(a, "path").unwrap_or_default()) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if !p.is_file() || !crate::media::is_audio(&p) {
        return err(404, "not an audio file (mp3, wav, ogg) on the card");
    }
    crate::media::play_list(vec![p.clone()], 0, ctx.host);
    ok(json!({ "playing": shown(ctx, &p) }))
}

fn lights(ctx: &Ctx, a: &Map<String, Value>) -> Answer {
    let mut out = Map::new();
    if let Some(pct) = a_i64(a, "screen") {
        let m = sysi(&format!("{BACKLIGHT}/max_brightness")).unwrap_or(100).max(1);
        // never fully dark: the owner must still see the screen
        let v = ((pct.clamp(0, 100) * m + 50) / 100).max(m / 25).max(1);
        if !ctx.host {
            let _ = std::fs::write(format!("{BACKLIGHT}/brightness"), v.to_string());
        }
        out.insert("screen".into(), json!(v * 100 / m));
    }
    if let Some(on) = a_bool(a, "keypad") {
        if !ctx.host {
            let _ = std::fs::write(KEYLIGHT, if on { "15" } else { "0" });
        }
        out.insert("keypad".into(), json!(on));
    }
    if out.is_empty() {
        return err(400, "screen=0..100 and/or keypad=true|false");
    }
    out.insert("note".into(), json!("until the screen sleeps or Settings change it"));
    ok(Value::Object(out))
}

fn files_list(ctx: &Ctx, a: &Map<String, Value>) -> Answer {
    let p = match card_path(ctx, &a_str(a, "path").unwrap_or_else(|| "/sdcard".into())) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let rd = match std::fs::read_dir(&p) {
        Ok(r) => r,
        Err(e) => return err(404, format!("{}: {e}", shown(ctx, &p))),
    };
    let mut v: Vec<(bool, String, u64, i64)> = rd
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            let mt = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
            Some((m.is_dir(), e.file_name().to_string_lossy().into_owned(), m.len(), mt))
        })
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.to_lowercase().cmp(&b.1.to_lowercase())));
    let total = v.len();
    let list: Vec<Value> = v.into_iter().take(500).map(|(d, n, s, t)| json!({ "name": n, "dir": d, "size": s, "mtime": t })).collect();
    ok(json!({ "path": shown(ctx, &p), "total": total, "entries": list }))
}

fn file_read(ctx: &Ctx, a: &Map<String, Value>) -> Answer {
    let p = match card_path(ctx, &a_str(a, "path").unwrap_or_default()) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if p.file_name().is_some_and(|n| n == "devlink.token") {
        return err(403, "the token stays on the phone");
    }
    let off = a_i64(a, "offset").unwrap_or(0).max(0) as u64;
    let max = (a_i64(a, "max").unwrap_or(64 << 10).max(1) as u64).min(READ_MAX);
    let mut f = match std::fs::File::open(&p) {
        Ok(f) => f,
        Err(e) => return err(404, format!("{}: {e}", shown(ctx, &p))),
    };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut buf = Vec::new();
    use std::io::Seek;
    if f.seek(std::io::SeekFrom::Start(off)).and_then(|_| f.take(max).read_to_end(&mut buf)).is_err() {
        return err(500, "read failed");
    }
    let more = off + (buf.len() as u64) < size;
    match String::from_utf8(buf) {
        Ok(t) => ok(json!({ "path": shown(ctx, &p), "size": size, "offset": off, "more": more, "text": t })),
        Err(e) => ok(json!({ "path": shown(ctx, &p), "size": size, "offset": off, "more": more, "base64": b64(e.as_bytes()) })),
    }
}

fn file_write(ctx: &Ctx, a: &Map<String, Value>, body: &[u8]) -> Answer {
    if !FILES.load(Ordering::Relaxed) {
        return err(403, "Settings > Developer > Agent: files is off");
    }
    let p = match card_path(ctx, &a_str(a, "path").unwrap_or_default()) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let rel = shown(ctx, &p);
    if rel.starts_with("/sdcard/.weaveros") || rel == "/sdcard" {
        return err(403, "not into /sdcard/.weaveros (the system lives there)");
    }
    if body.len() > WRITE_MAX {
        return err(413, "at most 4 MB per write");
    }
    let append = a_bool(a, "append").unwrap_or(false);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let r = if append {
        std::fs::OpenOptions::new().create(true).append(true).open(&p).and_then(|mut f| f.write_all(body))
    } else {
        let tmp = p.with_extension("devlink-part");
        std::fs::write(&tmp, body).and_then(|_| std::fs::rename(&tmp, &p))
    };
    audit(&ctx.data, &format!("file {} {rel} ({} bytes)", if append { "append" } else { "write" }, body.len()));
    match r {
        Ok(()) => ok(json!({ "path": rel, "bytes": body.len(), "append": append })),
        Err(e) => err(500, e.to_string()),
    }
}

fn shell(ctx: &Ctx, a: &Map<String, Value>, body: &[u8]) -> Answer {
    if !SHELL.load(Ordering::Relaxed) {
        return err(403, "the Linux shell is off: the owner turns it on in Settings > Developer > Agent: Linux shell");
    }
    let cmd = a_str(a, "cmd").unwrap_or_else(|| String::from_utf8_lossy(body).into_owned());
    if cmd.trim().is_empty() {
        return err(400, "cmd");
    }
    let secs = a_i64(a, "timeout").unwrap_or(20).clamp(1, 120) as u64;
    SHELL_LAST.store(now() as u64, Ordering::Relaxed);
    let logf = ctx.data.join("devlink-shell.log");
    let t0 = Instant::now();
    let child = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(&cmd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        // its own process group: a timeout kills what it started too
        .process_group(0)
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return err(500, e.to_string()),
    };
    let (mut so, mut se) = (child.stdout.take(), child.stderr.take());
    let ro = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(s) = so.as_mut() {
            let _ = s.take(SHELL_OUT_MAX as u64).read_to_end(&mut b);
            let _ = std::io::copy(s, &mut std::io::sink());
        }
        b
    });
    let re = std::thread::spawn(move || {
        let mut b = Vec::new();
        if let Some(s) = se.as_mut() {
            let _ = s.take(SHELL_OUT_MAX as u64).read_to_end(&mut b);
            let _ = std::io::copy(s, &mut std::io::sink());
        }
        b
    });
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if t0.elapsed() > Duration::from_secs(secs) => {
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                let _ = child.kill();
                timed_out = true;
                break child.wait().ok().and_then(|s| s.code());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(_) => break None,
        }
    };
    let out = ro.join().unwrap_or_default();
    let er = re.join().unwrap_or_default();
    let ms = t0.elapsed().as_millis() as u64;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&logf) {
        let _ = writeln!(f, "{} exit={status:?} {ms}ms{} $ {}", crate::clock_str("%Y-%m-%d %H:%M:%S"), if timed_out { " TIMEOUT" } else { "" }, cmd.replace('\n', "; "));
    }
    audit(&ctx.data, &format!("shell exit={status:?}: {}", cmd.chars().take(120).collect::<String>()));
    ok(json!({
        "exit": status,
        "timed_out": timed_out,
        "ms": ms,
        "stdout": String::from_utf8_lossy(&out),
        "stderr": String::from_utf8_lossy(&er),
        "cut": out.len() >= SHELL_OUT_MAX || er.len() >= SHELL_OUT_MAX,
    }))
}

fn b64(d: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                s.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                s.push('=');
            }
        }
    }
    s
}

// ------------------------------------------------------------ main loop

/// Settings devlink may not change: the owner's scopes and the lock PIN.
const LOCKED: &[&str] = &["dev_shell", "dev_comms", "dev_files", "lock_pin"];

/// A request that needs wtui's context. Runs on the main loop.
pub fn main_req(cx: &mut Cx, route: &str, a: &Map<String, Value>) -> (Answer, Nav) {
    let mut nav = Nav::Stay;
    let r = match route {
        "POST /call/dial" => {
            let n = a_str(a, "number").unwrap_or_default();
            if !cx.calls.is_empty() {
                err(409, "a call is in progress")
            } else {
                if cx.asleep {
                    cx.last_key = Instant::now();
                }
                cx.locked = false;
                nav = Nav::Push(Box::new(crate::apps::call::CallScreen::new(Some(n.clone()))));
                ok(json!({ "dialling": n, "note": "the phone's call screen is open; GET /call for the state" }))
            }
        }
        "POST /net/data" => {
            let on = a_bool(a, "on").unwrap_or(true);
            cx.set_prefs(|p| p.data = on);
            crate::apps::settings::apply_key(cx, "data");
            ok(json!({ "data": on }))
        }
        "GET /notifications" => {
            let v: Vec<Value> = cx
                .notifs
                .list
                .iter()
                .take(a_i64(a, "limit").unwrap_or(30).clamp(1, 200) as usize)
                .map(|n| json!({ "kind": format!("{:?}", n.kind).to_lowercase(), "when": n.when, "read": n.read, "title": n.title, "body": n.body, "number": n.num }))
                .collect();
            ok(json!({ "unread": cx.notifs.unread(), "notifications": v }))
        }
        "POST /notifications" => {
            let t: String = a_str(a, "title").unwrap_or_else(|| "From your computer".into()).chars().take(80).collect();
            let b: String = a_str(a, "body").unwrap_or_default().chars().take(400).collect();
            if !rate_ok("notify", 20, Duration::from_secs(600)) {
                err(429, "at most 20 per 10 minutes")
            } else {
                cx.notifs.post(crate::notif::NKind::Info, t, b, "");
                ok(json!({ "posted": true }))
            }
        }
        "POST /audio/tone" => {
            let hz = a_i64(a, "hz").unwrap_or(880).clamp(20, 10_000) as u32;
            let ms = a_i64(a, "ms").unwrap_or(300).clamp(1, 5000) as u32;
            let played = !cx.host && cx.snd.buzz(hz, ms);
            ok(json!({ "hz": hz, "ms": ms, "played": played }))
        }
        "POST /vibrate" => {
            let ms = a_i64(a, "ms").unwrap_or(400).clamp(0, 5000) as u32;
            if !cx.host {
                cx.snd.buzz(crate::app::VIB_HZ, ms);
                let _ = std::fs::write("/sys/class/leds/vibrator/brightness", if ms > 0 { "1" } else { "0" });
                if ms > 0 {
                    // the PMIC output off again after the time
                    std::thread::spawn(move || {
                        std::thread::sleep(Duration::from_millis(ms as u64));
                        let _ = std::fs::write("/sys/class/leds/vibrator/brightness", "0");
                    });
                }
            }
            ok(json!({ "ms": ms }))
        }
        "GET /clock" => ok(clock(cx)),
        "POST /clock" => {
            if let Some(tz) = a_i64(a, "tz_min") {
                if !(-12 * 60..=14 * 60).contains(&tz) {
                    return (err(400, "tz_min: -720..840 (minutes east of UTC)"), nav);
                }
                cx.set_prefs(|p| p.tz_min = tz as i32);
                crate::apps::settings::apply_key(cx, "tz_min");
            }
            if let Some(b) = a_bool(a, "auto_time") {
                cx.set_prefs(|p| p.auto_time = b);
            }
            if let Some(b) = a_bool(a, "clock24") {
                cx.set_prefs(|p| p.clock24 = b);
            }
            if let Some(t) = a_i64(a, "unix") {
                if cx.prefs.auto_time {
                    return (err(409, "automatic time is on: send auto_time=false first"), nav);
                }
                if !cx.host && !crate::rtc::set_clock(t, true) {
                    return (err(500, "clock_settime failed"), nav);
                }
            }
            ok(clock(cx))
        }
        "POST /alarm" => {
            let on = a_bool(a, "on").unwrap_or(true);
            if on {
                let (Some(h), Some(m)) = (a_i64(a, "hour"), a_i64(a, "minute")) else {
                    return (err(400, "hour=0..23 minute=0..59 (or on=false)"), nav);
                };
                if !(0..24).contains(&h) || !(0..60).contains(&m) {
                    return (err(400, "hour=0..23 minute=0..59"), nav);
                }
                cx.clock.alarm = (h as u8, m as u8);
            }
            cx.clock.alarm_on = on;
            let c = &cx.clock;
            let _ = std::fs::write(cx.path("alarm.txt"), format!("{} {} {}\n", c.alarm_on as u8, c.alarm.0, c.alarm.1));
            ok(clock(cx))
        }
        "POST /timer" => {
            let s = a_i64(a, "secs").unwrap_or(0);
            if !(0..=24 * 3600).contains(&s) {
                return (err(400, "secs: 0 (stop) .. 86400"), nav);
            }
            if s == 0 {
                cx.clock.timer_end = None;
            } else {
                cx.clock.timer_set = s as u64;
                cx.clock.timer_left = s as u64;
                cx.clock.timer_end = Some(Instant::now() + Duration::from_secs(s as u64));
            }
            ok(clock(cx))
        }
        "GET /settings" => ok(settings(cx, a_str(a, "key"))),
        "POST /settings" => settings_set(cx, a),
        _ => err(404, "no such service"),
    };
    (r, nav)
}

fn clock(cx: &Cx) -> Value {
    let c = &cx.clock;
    let left = c.timer_end.map(|e| e.saturating_duration_since(Instant::now()).as_secs());
    json!({
        "time": crate::clock_str("%Y-%m-%d %H:%M:%S"),
        "unix": now(),
        "tz_min": cx.prefs.tz_min,
        "tz": format!("UTC{}{}:{:02}", if cx.prefs.tz_min < 0 { '-' } else { '+' }, cx.prefs.tz_min.abs() / 60, cx.prefs.tz_min.abs() % 60),
        "auto_time": cx.prefs.auto_time,
        "clock24": cx.prefs.clock24,
        "alarm": { "on": c.alarm_on, "hour": c.alarm.0, "minute": c.alarm.1 },
        "timer": { "running": left.is_some(), "left_s": left, "set_s": c.timer_set },
    })
}

fn settings(cx: &Cx, key: Option<String>) -> Value {
    let mut m = Map::new();
    for k in cx.cfg.keys() {
        if key.as_ref().is_some_and(|w| *w != k) {
            continue;
        }
        let v = if k == "lock_pin" { json!(if cx.prefs.lock_pin.is_empty() { "" } else { "(set)" }) } else { cx.cfg.value(&k).unwrap_or(Value::Null) };
        m.insert(k, v);
    }
    let look = &cx.look;
    let look = json!({
        "theme": look.base, "accent": look.accent, "mascot_follows_accent": look.mascot_follows,
        "mascot_finish": look.finish, "mascot_eyes": look.eyes,
        "themes": crate::theme::BASES.iter().map(|b| b.key).collect::<Vec<_>>(),
        "accents": std::iter::once("auto").chain(crate::theme::ACCENTS.iter().map(|a| a.0)).collect::<Vec<_>>(),
    });
    json!({ "settings": m, "look": look, "read_only": LOCKED })
}

fn settings_set(cx: &mut Cx, a: &Map<String, Value>) -> Answer {
    let Some(key) = a_str(a, "key") else { return err(400, "key and value") };
    let Some(val) = a.get("value").cloned() else { return err(400, "value") };
    let vs = match &val {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    // the look: theme.conf
    if let Some(k) = key.strip_prefix("look.").or(matches!(key.as_str(), "theme" | "accent").then_some(key.as_str())) {
        let ok_val = match k {
            "theme" => crate::theme::BASES.iter().any(|b| b.key == vs),
            "accent" => vs == "auto" || crate::theme::ACCENTS.iter().any(|a| a.0 == vs),
            "mascot_follows_accent" => true,
            _ => return err(404, "look keys: theme, accent, mascot_follows_accent"),
        };
        if !ok_val {
            return err(400, "unknown value: GET /settings lists themes and accents");
        }
        let k = k.to_string();
        cx.set_look(|l| match k.as_str() {
            "theme" => l.base = vs.clone(),
            "accent" => l.accent = vs.clone(),
            _ => l.mascot_follows = matches!(vs.as_str(), "1" | "true" | "on"),
        });
        crate::apps::settings::apply_key(cx, "theme");
        return ok(settings(cx, None)["look"].clone());
    }
    if LOCKED.contains(&key.as_str()) {
        return err(403, "only the owner changes this on the phone (Settings)");
    }
    let r = match val {
        Value::String(s) => cx.cfg.set(&key, s),
        v => cx.cfg.set(&key, v),
    };
    if let Err(e) = r {
        return err(400, e.to_string());
    }
    cx.prefs = (*cx.cfg.get()).clone();
    crate::apps::settings::apply_key(cx, &key);
    ok(json!({ key.clone(): cx.cfg.value(&key) }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_merge() {
        let a = args("to=%2B20%20100&n=3", br#"{"text":"hi"}"#);
        assert_eq!(a_str(&a, "to").as_deref(), Some("+20 100"));
        assert_eq!(a_i64(&a, "n"), Some(3));
        assert_eq!(a_str(&a, "text").as_deref(), Some("hi"));
        assert_eq!(urldec("a%2"), "a%2");
    }

    #[test]
    fn base64() {
        assert_eq!(b64(b"hello"), "aGVsbG8=");
        assert_eq!(b64(b"hi!"), "aGkh");
    }

    /// Every feature reaches apps, the SDK, PROMPT.md and the MCP server
    /// (os/tools/capabilities.json; the check is os/tools/check_capabilities.py).
    #[test]
    fn capabilities_consistent() {
        let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../..");
        let out = std::process::Command::new("python3")
            .arg(format!("{root}/os/tools/check_capabilities.py"))
            .output()
            .expect("python3 for os/tools/check_capabilities.py");
        assert!(out.status.success(), "{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    }
}
