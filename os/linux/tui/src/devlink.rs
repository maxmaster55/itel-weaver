//! devlink: build phone apps on the fly from a computer or an agent.
//!
//! A small HTTP/1.0 server on TCP port 4760, reachable over the USB link
//! (192.168.7.2) and the tailnet. Every request except `GET /` needs the
//! header `X-Token: <token>` (or `Authorization: Bearer <token>`); the token is in `<data>/devlink.token` (made on
//! first start) and on Settings > About.
//!
//! | Request | Does |
//! | --- | --- |
//! | `GET /` | `{"devlink":1,...}`: screen and wasm host facts, no token |
//! | `GET /apps` | the installed apps (bundled and card) |
//! | `PUT /apps/NAME.wasm` | store an app on the card (body = the module) |
//! | `POST /run/NAME` | open that app now (the file name without .wasm) |
//! | `PUT /run/NAME.wasm` | store and open in one step |
//! | `DELETE /apps/NAME.wasm` | remove a card app |
//! | `POST /keys` | press keys: body in the test letters (0-9 * # o u d l r [ ] g e, capitals = long, `_` = 1 s pause) |
//! | `GET /screen` | PNG of the screen (240x320, the logical canvas; `?half` = 120x160) |
//! | `GET /log` | the last 8 KB of wtui's log (app errors land here) |
//! | `GET /headset` | `{"plugged":..,"button":..,"presses":N,"headphone":..}` (docs/63) |
//! | `POST /home` | back to the home screen |
//! | `POST /notify` | call the owner (`<data>/owner.number`) and show the body text on the call screen; the text is spoken into the call (docs/59) |
//! | `PUT /say` | the speech for the next `/notify` (raw 8 kHz mono S16LE, rendered on the computer); without it the phone renders the text itself |
//! | `GET /log?app=NAME&lines=N` | the log, only lines that mention NAME, last N lines |
//! | phone services | `/device`, `/battery`, `/net`, `/call`, `/sms`, `/contacts`, `/calllog`, `/notifications`, `/audio`, `/torch`, `/lights`, `/vibrate`, `/clock`, `/alarm`, `/timer`, `/files`, `/settings`, `/shell`: JSON, see devsvc.rs and os/tools/capabilities.json |
//!
//! The server thread does the I/O; anything that touches the screen goes to
//! the main loop as a [`Dev`] request.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

pub const PORT: u16 = 4760;
const MAX_BODY: usize = 8 << 20;

pub enum Dev {
    /// open the app stored at this path
    Run(PathBuf),
    Home,
    /// call the owner (number in <data>/owner.number) and show this text
    Notify(String, String),
    /// the next frame's pixels (RGB565, W x H)
    Shot(Sender<Vec<u16>>),
    /// a phone service that needs wtui's context (devsvc::main_req)
    Svc(String, serde_json::Map<String, serde_json::Value>, Sender<crate::devsvc::Answer>),
}

pub struct Link {
    pub rx: Receiver<Dev>,
    pub token: String,
}

pub fn token(data: &Path) -> String {
    let p = data.join("devlink.token");
    if let Ok(t) = std::fs::read_to_string(&p) {
        let t = t.trim().to_string();
        if t.len() >= 8 {
            return t;
        }
    }
    let mut b = [0u8; 8];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = f.read_exact(&mut b);
    }
    let t: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let _ = std::fs::write(&p, &t);
    t
}

/// Start the server. `apps` = where card apps go, `keys` = wtui's key FIFO,
/// `log` = wtui's log file.
pub fn start(data: &Path, apps: PathBuf, keys: String, log: String, modem: Option<crate::modem::Modem>, host: bool) -> Option<Link> {
    let token = token(data);
    let owner_file = data.join("owner.number");
    let l = match TcpListener::bind(("0.0.0.0", PORT)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("devlink: port {PORT}: {e}");
            return None;
        }
    };
    let (tx, rx) = mpsc::channel();
    let tok = token.clone();
    let svc = std::sync::Arc::new(crate::devsvc::Ctx { data: data.to_path_buf(), modem, host, main: tx.clone() });
    let _ = std::thread::Builder::new().name("devlink".into()).spawn(move || {
        for s in l.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(60)));
            // one thread per request: an SMS send or a shell command waits
            // for minutes and must not hold up screenshots or keys
            let (tok, apps, keys, log, owner_file, tx, svc) = (tok.clone(), apps.clone(), keys.clone(), log.clone(), owner_file.clone(), tx.clone(), svc.clone());
            let _ = std::thread::Builder::new().name("devlink-req".into()).spawn(move || {
                if let Err(e) = serve(s, &tok, &apps, &keys, &log, &owner_file, &tx, &svc) {
                    eprintln!("devlink: {e}");
                }
            });
        }
    });
    Some(Link { rx, token })
}

fn reply(s: &mut TcpStream, code: u16, ctype: &str, body: &[u8]) -> std::io::Result<()> {
    let why = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Too Large",
        429 => "Too Many Requests",
        _ => "Error",
    };
    write!(s, "HTTP/1.0 {code} {why}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
    s.write_all(body)
}
fn text(s: &mut TcpStream, code: u16, t: &str) -> std::io::Result<()> {
    reply(s, code, "text/plain; charset=utf-8", format!("{t}\n").as_bytes())
}

fn esc(s: &str) -> String {
    s.chars().flat_map(|c| match c {
        '"' => vec!['\\', '"'],
        '\\' => vec!['\\', '\\'],
        c if (c as u32) < 32 => vec![' '],
        c => vec![c],
    }).collect()
}

fn app_name(seg: &str) -> Option<String> {
    let n = seg.strip_suffix(".wasm").unwrap_or(seg);
    (!n.is_empty() && n.len() <= 48 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')).then(|| n.to_string())
}

#[allow(clippy::too_many_arguments)]
fn serve(mut s: TcpStream, tok: &str, apps: &Path, keys: &str, log: &str, owner: &Path, tx: &Sender<Dev>, svc: &crate::devsvc::Ctx) -> std::io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let mut it = line.split_whitespace();
    let (method, target) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("/").to_string());
    let (path, query) = target.split_once('?').map_or((target.clone(), String::new()), |(a, b)| (a.to_string(), b.to_string()));
    let mut len = 0usize;
    let mut auth = false;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            if k == "content-length" {
                len = v.parse().unwrap_or(0);
            }
            // X-Token, or Authorization: Bearer (what proxies that inject
            // secrets, such as cloud network secrets, send)
            if (k == "x-token" && v == tok) || (k == "authorization" && v.strip_prefix("Bearer ").is_some_and(|b| b.trim() == tok)) {
                auth = true;
            }
        }
    }
    if path == "/" && method == "GET" {
        let b = format!(
            "{{\"devlink\":1,\"name\":\"WeaverOS phone\",\"screen\":[{},{}],\"app_cells\":[{},{}],\"app_cell_px\":[{},{}],\"apps_dir\":\"{}\",\"abi\":\"weaver-sdk wasm32-unknown-unknown, imports module \\\"loom\\\"\"}}\n",
            crate::gfx::W, crate::gfx::H, crate::wasm::COLS, crate::wasm::ROWS, crate::wasm::CELL_W, crate::wasm::CELL_H, esc(&apps.to_string_lossy())
        );
        return reply(&mut s, 200, "application/json", b.as_bytes());
    }
    if !auth {
        return text(&mut s, 401, "X-Token header missing or wrong (devlink.token on the phone, Settings > About)");
    }
    if len > MAX_BODY {
        return text(&mut s, 413, "body over 8 MB");
    }
    let mut body = vec![0u8; len];
    r.read_exact(&mut body)?;
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    match (method.as_str(), segs.as_slice()) {
        ("GET", ["apps"]) => {
            let mut out = Vec::new();
            for d in [Path::new(crate::apps::wapps::DIRS[0]), apps] {
                if let Ok(rd) = std::fs::read_dir(d) {
                    for e in rd.flatten() {
                        let p = e.path();
                        if p.extension().is_some_and(|x| x == "wasm") {
                            let size = e.metadata().map(|m| m.len()).unwrap_or(0);
                            out.push(format!("{{\"file\":\"{}\",\"size\":{size}}}", esc(&p.to_string_lossy())));
                        }
                    }
                }
            }
            reply(&mut s, 200, "application/json", format!("[{}]\n", out.join(",")).as_bytes())
        }
        ("PUT", ["apps", n]) | ("PUT", ["run", n]) => {
            let Some(name) = app_name(n) else { return text(&mut s, 400, "name: letters, digits, - and _ only") };
            if body.len() < 8 || &body[..4] != b"\0asm" {
                return text(&mut s, 400, "not a wasm module (no \\0asm header)");
            }
            if let Err(e) = wasmi::Module::new(&crate::wasm::engine(), &body[..]) {
                return text(&mut s, 400, &format!("wasm does not compile: {e}"));
            }
            let _ = std::fs::create_dir_all(apps);
            let p = apps.join(format!("{name}.wasm"));
            let tmp = apps.join(format!(".{name}.wasm.part"));
            std::fs::write(&tmp, &body).and_then(|_| std::fs::rename(&tmp, &p))?;
            if segs[0] == "run" {
                let _ = tx.send(Dev::Run(p.clone()));
            }
            text(&mut s, 200, &format!("stored {} ({} bytes){}", p.display(), body.len(), if segs[0] == "run" { ", opening" } else { "" }))
        }
        ("POST", ["run", n]) => {
            let Some(name) = app_name(n) else { return text(&mut s, 400, "bad name") };
            let p = [apps.to_path_buf(), PathBuf::from(crate::apps::wapps::DIRS[0])]
                .into_iter()
                .map(|d| d.join(format!("{name}.wasm")))
                .find(|p| p.exists());
            match p {
                Some(p) => {
                    let _ = tx.send(Dev::Run(p));
                    text(&mut s, 200, "opening")
                }
                None => text(&mut s, 404, "no such app"),
            }
        }
        ("DELETE", ["apps", n]) => {
            let Some(name) = app_name(n) else { return text(&mut s, 400, "bad name") };
            match std::fs::remove_file(apps.join(format!("{name}.wasm"))) {
                Ok(()) => text(&mut s, 200, "removed"),
                Err(e) => text(&mut s, 404, &e.to_string()),
            }
        }
        ("POST", ["keys"]) => {
            let k = String::from_utf8_lossy(&body).to_string();
            let mut f = std::fs::OpenOptions::new().write(true).open(keys)?;
            for c in k.chars() {
                if c == '_' {
                    std::thread::sleep(Duration::from_secs(1));
                } else if crate::input::key_of_letter(c).is_some() {
                    write!(f, "{c}")?;
                    f.flush()?;
                    std::thread::sleep(Duration::from_millis(if c.is_ascii_uppercase() { 900 } else { 140 }));
                }
            }
            text(&mut s, 200, "ok")
        }
        ("POST", ["notify"]) => {
            let num = std::fs::read_to_string(owner).unwrap_or_default().trim().to_string();
            if num.len() < 3 || !num.chars().all(|c| c.is_ascii_digit() || c == '+') {
                return text(&mut s, 400, &format!("no owner number in {}", owner.display()));
            }
            let t = String::from_utf8_lossy(&body).trim().chars().take(400).collect::<String>();
            let _ = tx.send(Dev::Notify(num, if t.is_empty() { "A task is done.".into() } else { t }));
            text(&mut s, 200, "calling the owner")
        }
        ("PUT", ["say"]) => {
            if body.len() < 1600 || body.len() > 2 << 20 {
                return text(&mut s, 400, "want 0.1 to 130 s of raw 8 kHz mono S16LE");
            }
            std::fs::write(crate::speech::PC_PCM, &body)?;
            text(&mut s, 200, &format!("stored {} ms of speech for the next /notify", body.len() / 16))
        }
        ("POST", ["home"]) => {
            let _ = tx.send(Dev::Home);
            text(&mut s, 200, "ok")
        }
        ("GET", ["screen"]) => {
            let (stx, srx) = mpsc::channel();
            let _ = tx.send(Dev::Shot(stx));
            let Ok(px) = srx.recv_timeout(Duration::from_secs(5)) else { return text(&mut s, 500, "no frame (screen asleep?)") };
            let half = query.contains("half");
            reply(&mut s, 200, "image/png", &png(&px, half))
        }
        ("GET", ["headset"]) => {
            let b = match crate::headset::read() {
                Some((p, b, n)) => format!(
                    "{{\"plugged\":{p},\"button\":{b},\"presses\":{n},\"headphone\":{}}}\n",
                    crate::headset::routed_to_headphone() == Some(true)
                ),
                None => "{\"plugged\":null}\n".to_string(),
            };
            reply(&mut s, 200, "application/json", b.as_bytes())
        }
        ("GET", ["log"]) => {
            let a = crate::devsvc::args(&query, b"");
            let app = a.get("app").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let n: usize = a.get("lines").and_then(|v| v.as_str()).and_then(|v| v.parse().ok()).unwrap_or(0);
            if app.is_empty() && n == 0 {
                let b = std::fs::read(log).unwrap_or_default();
                let from = b.len().saturating_sub(8192);
                return reply(&mut s, 200, "text/plain; charset=utf-8", &b[from..]);
            }
            // the whole log (wtui's log is small), filtered, then the last N
            let b = std::fs::read(log).unwrap_or_default();
            let t = String::from_utf8_lossy(&b[b.len().saturating_sub(512 << 10)..]).into_owned();
            let lines: Vec<&str> = t.lines().filter(|l| app.is_empty() || l.contains(app.as_str())).collect();
            let n = if n == 0 { 100 } else { n.min(2000) };
            let out = lines[lines.len().saturating_sub(n)..].join("\n");
            reply(&mut s, 200, "text/plain; charset=utf-8", format!("{out}\n").as_bytes())
        }
        _ => match crate::devsvc::handle(svc, &method, &path, &query, &body) {
            Some((code, v)) => reply(&mut s, code, "application/json", format!("{v}\n").as_bytes()),
            None => text(&mut s, 404, "see GET / and the list in os/linux/tui/src/devlink.rs"),
        },
    }
}

/// RGB565 frame -> PNG (zlib via miniz_oxide).
fn png(px: &[u16], half: bool) -> Vec<u8> {
    let (w, h) = (crate::gfx::W as usize, crate::gfx::H as usize);
    let (ow, oh, step) = if half { (w / 2, h / 2, 2) } else { (w, h, 1) };
    let mut raw = Vec::with_capacity(oh * (ow * 3 + 1));
    for y in 0..oh {
        raw.push(0);
        for x in 0..ow {
            let p = px[(y * step) * w + x * step];
            let (r, g, b) = ((p >> 11) & 31, (p >> 5) & 63, p & 31);
            raw.extend_from_slice(&[(r << 3 | r >> 2) as u8, (g << 2 | g >> 4) as u8, (b << 3 | b >> 2) as u8]);
        }
    }
    let z = miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6);
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let chunk = |out: &mut Vec<u8>, ty: &[u8], d: &[u8]| {
        out.extend_from_slice(&(d.len() as u32).to_be_bytes());
        let start = out.len();
        out.extend_from_slice(ty);
        out.extend_from_slice(d);
        let c = crc32(&out[start..]);
        out.extend_from_slice(&c.to_be_bytes());
    };
    let mut ihdr = Vec::new();
    ihdr.extend_from_slice(&(ow as u32).to_be_bytes());
    ihdr.extend_from_slice(&(oh as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    chunk(&mut out, b"IDAT", &z);
    chunk(&mut out, b"IEND", &[]);
    out
}

fn crc32(d: &[u8]) -> u32 {
    let mut c = 0xffff_ffffu32;
    for &b in d {
        c ^= b as u32;
        for _ in 0..8 {
            c = if c & 1 != 0 { 0xedb8_8320 ^ (c >> 1) } else { c >> 1 };
        }
    }
    !c
}
