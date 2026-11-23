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
//! | `GET /log` | the last 8 KB of wtui's log (app errors land here) |//! | `POST /home` | back to the home screen |
//! | `POST /notify` | call the owner (`<data>/owner.number`) and show the body text on the call screen; the text is spoken into the call (docs/calls-and-sms.md) |
//! | `PUT /say` | the speech for the next `/notify` (raw 8 kHz mono S16LE, rendered on the computer); without it the phone renders the text itself |
//! | `GET /log?app=NAME&lines=N` | the log, only lines that mention NAME, last N lines |
//! | phone services | `/device`, `/battery`, `/net`, `/call`, `/sms`, `/contacts`, `/calllog`, `/notifications`, `/audio`, `/torch`, `/lights`, `/vibrate`, `/clock`, `/alarm`, `/timer`, `/files`, `/settings`, `/shell`: JSON, see devsvc.rs and os/tools/capabilities.json |
//!
//! It runs as a service of the core: `wtui-apps devlink KEYS` ([`service`]),
//! started by the core while Settings > Developer > Agent link is on, and
//! connected to the core's socket (ipc::SOCK, /run/wtui.sock). The server
//! threads do the I/O; anything that needs the phone's context goes to the
//! service's main loop as a [`Dev`] request, and what only the core can do
//! (the screen, a call, Home, opening an app, the in-call controls) goes on
//! to the core as ipc `Dev` and comes back as `DevAnswer`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::time::Duration;

pub const PORT: u16 = 4760;
const MAX_BODY: usize = 8 << 20;
const MAX_CONNS: usize = 8;
const MAX_LINE: usize = 4096;
const MAX_HEADERS: usize = 64;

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
    /// something only the core can do; the answer is "CODE JSON" (devreq.rs)
    Core(crate::ipc::DevReq, Sender<Vec<u8>>),
}

/// The way to the service's main loop: a channel, and a pipe that wakes its
/// poll (the loop sleeps until the core or a request has something).
#[derive(Clone)]
pub struct Main {
    tx: Sender<Dev>,
    wake: Arc<OwnedFd>,
}

impl Main {
    pub fn send(&self, d: Dev) -> Result<(), ()> {
        self.tx.send(d).map_err(drop)?;
        self.poke();
        Ok(())
    }
    fn poke(&self) {
        unsafe { libc::write(self.wake.as_raw_fd(), b"!".as_ptr() as *const _, 1) };
    }
}

/// Requests being served: while any is, the main loop also wakes every
/// 50 ms (a request may be waiting on the modem through the proxy).
/// Capped at [`MAX_CONNS`] so a connection flood cannot exhaust threads/RAM.
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

struct InFlightGuard;

impl InFlightGuard {
    fn try_acquire() -> Option<InFlightGuard> {
        let mut cur = IN_FLIGHT.load(Ordering::Relaxed);
        loop {
            if cur >= MAX_CONNS {
                return None;
            }
            match IN_FLIGHT.compare_exchange_weak(cur, cur + 1, Ordering::SeqCst, Ordering::Relaxed) {
                Ok(_) => return Some(InFlightGuard),
                Err(n) => cur = n,
            }
        }
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

pub struct Link {
    pub rx: Receiver<Dev>,
    pub token: String,
    /// the read end of the wake pipe
    pub wake: OwnedFd,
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
    // $WTUI_DEVLINK_PORT: another port (tests on a PC)
    let port = std::env::var("WTUI_DEVLINK_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(PORT);
    let l = match TcpListener::bind(("0.0.0.0", port)) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("devlink: port {port}: {e}");
            return None;
        }
    };
    let (tx, rx) = mpsc::channel();
    let mut p = [0; 2];
    if unsafe { libc::pipe2(p.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        eprintln!("devlink: pipe: {}", std::io::Error::last_os_error());
        return None;
    }
    let (wake_rd, wake_wr) = unsafe { (OwnedFd::from_raw_fd(p[0]), OwnedFd::from_raw_fd(p[1])) };
    let tx = Main { tx, wake: Arc::new(wake_wr) };
    let tok = token.clone();
    let svc = std::sync::Arc::new(crate::devsvc::Ctx { data: data.to_path_buf(), modem, host, main: tx.clone() });
    let _ = std::thread::Builder::new().name("devlink".into()).spawn(move || {
        for mut s in l.incoming().flatten() {
            let Some(guard) = InFlightGuard::try_acquire() else {
                let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                let _ = text(&mut s, 503, "busy: too many concurrent connections");
                continue;
            };
            let _ = s.set_read_timeout(Some(Duration::from_secs(30)));
            let _ = s.set_write_timeout(Some(Duration::from_secs(60)));
            // one thread per request (up to MAX_CONNS): an SMS send or a shell
            // command waits for minutes and must not hold up screenshots or keys
            let (tok, apps, keys, log, owner_file, tx, svc) = (tok.clone(), apps.clone(), keys.clone(), log.clone(), owner_file.clone(), tx.clone(), svc.clone());
            tx.poke();
            let _ = std::thread::Builder::new().name("devlink-req".into()).spawn(move || {
                let _guard = guard;
                if let Err(e) = serve(s, &tok, &apps, &keys, &log, &owner_file, &tx, &svc) {
                    eprintln!("devlink: {e}");
                }
            });
        }
    });
    Some(Link { rx, token, wake: wake_rd })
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
        503 => "Service Unavailable",
        _ => "Error",
    };
    write!(s, "HTTP/1.0 {code} {why}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len())?;
    s.write_all(body)
}
fn text(s: &mut TcpStream, code: u16, t: &str) -> std::io::Result<()> {
    reply(s, code, "text/plain; charset=utf-8", format!("{t}\n").as_bytes())
}

/// Read at most the last `max` bytes of `path` by seeking from the end, so a
/// large log file never allocates more than `max` bytes in RAM.
pub fn read_tail(path: impl AsRef<Path>, max: usize) -> Vec<u8> {
    use std::io::Seek;
    let Ok(mut f) = std::fs::File::open(path.as_ref()) else { return Vec::new() };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let off = len.saturating_sub(max as u64);
    let _ = f.seek(std::io::SeekFrom::Start(off));
    let mut b = Vec::with_capacity((len - off).min(max as u64) as usize);
    let _ = f.take(max as u64).read_to_end(&mut b);
    b
}

/// Read one `\n`-terminated line capped at `max` bytes. Returns `Ok(Err(()))`
/// when the line exceeds `max` bytes without a newline.
fn read_line_capped<R: BufRead>(r: &mut R, max: usize) -> std::io::Result<Result<String, ()>> {
    let mut buf = Vec::new();
    r.take((max + 1) as u64).read_until(b'\n', &mut buf)?;
    if buf.len() > max {
        return Ok(Err(()));
    }
    Ok(Ok(String::from_utf8_lossy(&buf).into_owned()))
}

/// Maximum request body size for a known route, or `None` if the route does
/// not exist (validated before allocating any body buffer).
fn route_max_body(method: &str, segs: &[&str], path: &str) -> Option<usize> {
    match (method, segs) {
        ("GET", ["apps" | "screen" | "log"]) => Some(0),
        ("DELETE", ["apps", _]) => Some(0),
        ("POST", ["run", _]) | ("POST", ["home"]) => Some(64 << 10),
        ("POST", ["keys" | "notify"]) => Some(64 << 10),
        ("PUT", ["apps" | "run", _]) => Some(MAX_BODY),
        ("PUT", ["say"]) => Some(2 << 20),
        _ => crate::devsvc::max_body(method, path),
    }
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
fn serve(mut s: TcpStream, tok: &str, apps: &Path, keys: &str, log: &str, owner: &Path, tx: &Main, svc: &crate::devsvc::Ctx) -> std::io::Result<()> {
    let mut r = BufReader::new(s.try_clone()?);
    let line = match read_line_capped(&mut r, MAX_LINE)? {
        Ok(l) => l,
        Err(()) => return text(&mut s, 400, "request line too long"),
    };
    let mut it = line.split_whitespace();
    let (method, target) = (it.next().unwrap_or("").to_string(), it.next().unwrap_or("/").to_string());
    let (path, query) = target.split_once('?').map_or((target.clone(), String::new()), |(a, b)| (a.to_string(), b.to_string()));
    let mut len = 0usize;
    let mut auth = false;
    let mut nheaders = 0usize;
    loop {
        let h = match read_line_capped(&mut r, MAX_LINE)? {
            Ok(h) => h,
            Err(()) => return text(&mut s, 400, "header line too long"),
        };
        if h.is_empty() || h.trim().is_empty() {
            break;
        }
        nheaders += 1;
        if nheaders > MAX_HEADERS {
            return text(&mut s, 400, "too many headers");
        }
        if let Some((k, v)) = h.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            if k == "content-length" {
                let Ok(parsed) = v.parse::<usize>() else {
                    return text(&mut s, 400, "invalid Content-Length");
                };
                len = parsed;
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
    let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
    let Some(max_len) = route_max_body(&method, &segs, &path) else {
        return text(&mut s, 404, "see GET / and the list in os/linux/tui/src/devlink.rs");
    };
    if matches!((method.as_str(), segs.as_slice()), ("PUT", ["apps" | "run", n]) if app_name(n).is_none()) {
        return text(&mut s, 400, "name: letters, digits, - and _ only");
    }
    if len > max_len {
        return text(&mut s, 413, if max_len == MAX_BODY { "body over 8 MB" } else { "request body too large" });
    }
    let mut body = Vec::with_capacity(len.min(64 << 10));
    (&mut r).take(len as u64).read_to_end(&mut body)?;
    if body.len() != len {
        return text(&mut s, 400, "incomplete request body");
    }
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
        ("GET", ["log"]) => {
            let a = crate::devsvc::args(&query, b"");
            let app = a.get("app").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let n: usize = a.get("lines").and_then(|v| v.as_str()).and_then(|v| v.parse().ok()).unwrap_or(0);
            if app.is_empty() && n == 0 {
                let b = read_tail(log, 8192);
                return reply(&mut s, 200, "text/plain; charset=utf-8", &b);
            }
            // bounded tail of the log (at most 512 KB read from disk), filtered, then the last N
            let b = read_tail(log, 512 << 10);
            let t = String::from_utf8_lossy(&b).into_owned();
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

// ------------------------------------------------------------ the service

/// What waits for a `DevAnswer`.
enum Waiter {
    Shot(Sender<Vec<u16>>),
    Text(Sender<Vec<u8>>),
}

/// Connect to the core's socket (it may still be starting: 5 s).
fn connect(path: &Path) -> std::io::Result<OwnedFd> {
    use std::os::unix::ffi::OsStrExt;
    let mut sa: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    sa.sun_family = libc::AF_UNIX as _;
    let b = path.as_os_str().as_bytes();
    if b.len() >= sa.sun_path.len() {
        return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "socket path too long"));
    }
    for (d, s) in sa.sun_path.iter_mut().zip(b) {
        *d = *s as _;
    }
    let mut last = std::io::Error::from(std::io::ErrorKind::NotFound);
    for _ in 0..50 {
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        if unsafe { libc::connect(fd.as_raw_fd(), &sa as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_un>() as u32) } == 0 {
            return Ok(fd);
        }
        last = std::io::Error::last_os_error();
        std::thread::sleep(Duration::from_millis(100));
    }
    Err(last)
}

/// `wtui-apps devlink KEYS`: the HTTP server as a service of the core
/// (`KEYS` is the core's key FIFO). Ends when the core closes the socket or
/// says `Quit`. Returns the exit code.
pub fn service(keys: &str) -> i32 {
    use crate::ipc::{DevReq, FromApp, Recv, ToApp};
    let path = crate::ipc::sock_path();
    let sock = match connect(&path) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("devlink: {}: {e}", path.display());
            return 1;
        }
    };
    let fd: RawFd = sock.as_raw_fd();
    let mut buf = Vec::new();
    let (_, _, host, data) = match crate::apphost::hello(fd, &mut buf) {
        Ok(h) => h,
        Err(e) => {
            eprintln!("devlink: {e}");
            return 1;
        }
    };
    let (modem, reqs) = crate::modem::Modem::proxy();
    let mut cx = crate::app::Cx::new(data.into(), host, modem.clone(), crate::notif::Store::memory());
    cx.remote = true;
    cx.apply_tz();
    crate::incall::init(&cx.modem, &cx.data);
    crate::devsvc::sync(&cx);
    let apps = crate::apps::agent::apps_dir(&cx);
    let Some(link) = start(&cx.data, apps, keys.into(), "/tmp/wtui.log".into(), Some(modem), host) else { return 1 };
    let send = |m: &FromApp| {
        if let Err(e) = crate::ipc::send(fd, &m.encode(), true) {
            eprintln!("devlink: send: {e}");
        }
    };
    let mut waiting: std::collections::HashMap<u32, Waiter> = Default::default();
    let mut next = 0u32;
    let mut clock = cx.clock.snap();
    let mut in_call = false;
    loop {
        let wait = if IN_FLIGHT.load(Ordering::SeqCst) > 0 { 50 } else { -1 };
        let mut pfd = [libc::pollfd { fd, events: libc::POLLIN, revents: 0 }, libc::pollfd { fd: link.wake.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
        unsafe { libc::poll(pfd.as_mut_ptr(), 2, wait) };
        let mut junk = [0u8; 64];
        while unsafe { libc::read(link.wake.as_raw_fd(), junk.as_mut_ptr() as *mut _, junk.len()) } > 0 {}
        // from the core
        loop {
            match crate::ipc::recv(fd, &mut buf, false) {
                Ok(Recv::Msg) => {}
                Ok(Recv::Empty) => break,
                Ok(Recv::Eof) | Err(_) => return 0,
            }
            match ToApp::decode(&buf) {
                Ok(ToApp::Status(s)) => {
                    cx.modem.mirror(s.st.clone(), s.st2.clone(), s.calls.clone());
                    cx.st = s.st;
                    cx.st2 = s.st2;
                    cx.calls = s.calls;
                    cx.batt = s.batt;
                    cx.clock.apply(&s.clock, true);
                    clock = cx.clock.snap();
                    // nothing of this process may hold the speaker in a call
                    // (devlink's /audio/play): pause it, close the PCM
                    if in_call != !cx.calls.is_empty() {
                        in_call = !in_call;
                        crate::media::call_pause(in_call);
                        crate::audio::call_audio(in_call);
                    }
                }
                Ok(ToApp::ModemEvent(e)) => crate::devsvc::on_event(&e),
                Ok(ToApp::PrefsChanged) => cx.reload_prefs(),
                Ok(ToApp::LookChanged) => cx.reload_look(),
                Ok(ToApp::DevAnswer { id, body }) => match waiting.remove(&id) {
                    Some(Waiter::Shot(tx)) => {
                        let _ = tx.send(body.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect());
                    }
                    Some(Waiter::Text(tx)) => {
                        let _ = tx.send(body);
                    }
                    None => {}
                },
                Ok(ToApp::Quit) => return 0,
                Ok(_) => {}
                Err(e) => {
                    eprintln!("devlink: {e}");
                    return 1;
                }
            }
        }
        // from the request threads
        while let Ok(d) = link.rx.try_recv() {
            let mut ask = |req: DevReq, w: Option<Waiter>| {
                next = next.wrapping_add(1);
                if let Some(w) = w {
                    waiting.insert(next, w);
                }
                send(&FromApp::Dev { id: next, req });
            };
            match d {
                Dev::Run(p) => ask(DevReq::Run(p.to_string_lossy().into_owned()), None),
                Dev::Home => ask(DevReq::Home, None),
                Dev::Notify(num, text) => ask(DevReq::CallMe { num, text }, None),
                Dev::Shot(tx) => ask(DevReq::Shot, Some(Waiter::Shot(tx))),
                Dev::Core(req, tx) => ask(req, Some(Waiter::Text(tx))),
                Dev::Svc(route, args, tx) => {
                    let (answer, _) = crate::devsvc::main_req(&mut cx, &route, &args);
                    let _ = tx.send(answer);
                }
            }
        }
        crate::devsvc::sync(&cx);
        crate::apphost::flush(fd, &reqs, &mut cx, &mut clock);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_and_route_and_log_bounds() {
        let mut ok_cur = std::io::Cursor::new(b"GET / HTTP/1.0\r\n");
        assert_eq!(read_line_capped(&mut ok_cur, 64).unwrap().unwrap(), "GET / HTTP/1.0\r\n");

        let huge = vec![b'A'; MAX_LINE + 100];
        let mut bad_cur = std::io::Cursor::new(huge);
        assert!(read_line_capped(&mut bad_cur, MAX_LINE).unwrap().is_err());

        // Unknown route returns None so serve() rejects 404 before allocating body
        assert_eq!(route_max_body("POST", &["nonexistent"], "/nonexistent"), None);
        assert_eq!(route_max_body("GET", &["log"], "/log"), Some(0));
        assert_eq!(route_max_body("PUT", &["apps", "demo.wasm"], "/apps/demo.wasm"), Some(MAX_BODY));

        // read_tail reads only the last `max` bytes
        let p = std::env::temp_dir().join(format!("wtui-log-tail-{}.log", std::process::id()));
        let mut content = vec![b'x'; 20_000];
        content.extend_from_slice(b"TAIL_MARKER\n");
        std::fs::write(&p, &content).unwrap();
        let tail = read_tail(&p, 8192);
        assert_eq!(tail.len(), 8192);
        assert!(tail.ends_with(b"TAIL_MARKER\n"));
        let _ = std::fs::remove_file(&p);
    }
}
