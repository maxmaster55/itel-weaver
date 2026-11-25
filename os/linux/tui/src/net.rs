//! A small blocking HTTP(S)/1.1 client for the Agent screen: one request per
//! connection (Connection: close), chunked bodies, a few redirects. TLS is
//! rustls on ring with webpki-roots (certificates checked; the phone's clock
//! must be roughly right, which `net` sets from the network at boot). Run it
//! on a worker thread: a GPRS round trip takes seconds.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub struct Resp {
    pub code: u16,
    pub body: Vec<u8>,
}

impl Resp {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

const MAX_BODY: usize = 4 << 20;

fn tls() -> Arc<rustls::ClientConfig> {
    static CFG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CFG.get_or_init(|| {
        let roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let cfg = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .expect("tls versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    })
    .clone()
}

struct Url {
    tls: bool,
    host: String,
    port: u16,
    path: String,
}

fn parse(url: &str) -> Result<Url, String> {
    let url = url.split('#').next().unwrap_or(url).trim();
    let (tls, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("not an http(s) URL: {url}"));
    };
    let (hp, path) = match rest.find(['/', '?']) {
        Some(i) if rest.as_bytes()[i] == b'/' => (&rest[..i], rest[i..].to_string()),
        Some(i) => (&rest[..i], format!("/{}", &rest[i..])),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match hp.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (h.to_string(), p.parse().map_err(|_| "bad port")?),
        _ => (hp.to_string(), if tls { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err("no host".into());
    }
    Ok(Url { tls, host, port, path })
}

/// One request; follows up to three redirects (dropping Authorization when
/// the host changes).
pub fn request(method: &str, url: &str, headers: &[(&str, String)], body: &[u8]) -> Result<Resp, String> {
    let mut url = url.to_string();
    let mut hdrs: Vec<(&str, String)> = headers.to_vec();
    for _ in 0..4 {
        let u = parse(&url)?;
        let r = once(method, &u, &hdrs, body)?;
        if !(300..400).contains(&r.code) || method != "GET" {
            return Ok(Resp { code: r.code, body: r.body });
        }
        let Some(loc) = r.location else { return Ok(Resp { code: r.code, body: r.body }) };
        let next = if loc.starts_with('/') { format!("{}://{}:{}{loc}", if u.tls { "https" } else { "http" }, u.host, u.port) } else { loc };
        if parse(&next)?.host != u.host {
            hdrs.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
        }
        url = next;
    }
    Err("too many redirects".into())
}

struct Raw {
    code: u16,
    body: Vec<u8>,
    location: Option<String>,
}

fn once(method: &str, u: &Url, headers: &[(&str, String)], body: &[u8]) -> Result<Raw, String> {
    let tcp = connect(u)?;
    let req = request_head(method, u, headers, body);
    let mut raw = Vec::new();
    let res = if u.tls {
        let mut s = tls_stream(u, tcp)?;
        exchange(&mut s, req.as_bytes(), body, &mut raw)
    } else {
        let mut s = tcp;
        exchange(&mut s, req.as_bytes(), body, &mut raw)
    };
    // servers that close without close_notify: keep what arrived
    if let Err(e) = res {
        if raw.is_empty() {
            return Err(e);
        }
    }
    parse_resp(&raw)
}

/// Resolve and connect (20 s), with the 45 s socket timeouts of a whole-body request.
fn connect(u: &Url) -> Result<TcpStream, String> {
    let no_dns = || format!("{}: no DNS answer", u.host);
    let addr = match resolve_cached(&u.host) {
        Some(ip) => std::net::SocketAddr::new(ip, u.port),
        // glibc's resolver only on a PC: in the phone's static binary it
        // asks the same servers again with its own timeouts (seen: 20 s
        // more, then the same failure)
        None if cfg!(target_arch = "arm") => return Err(no_dns()),
        None => (u.host.as_str(), u.port).to_socket_addrs().map_err(|_| no_dns())?.next().ok_or_else(no_dns)?,
    };
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(20)).map_err(|e| format!("{}: {e}", u.host))?;
    let _ = tcp.set_read_timeout(Some(Duration::from_secs(45)));
    let _ = tcp.set_write_timeout(Some(Duration::from_secs(45)));
    Ok(tcp)
}

fn tls_stream(u: &Url, tcp: TcpStream) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    let name = rustls::pki_types::ServerName::try_from(u.host.clone()).map_err(|e| e.to_string())?;
    let conn = rustls::ClientConnection::new(tls(), name).map_err(|e| e.to_string())?;
    Ok(rustls::StreamOwned::new(conn, tcp))
}

/// The request line and headers (Connection: close), ending in the blank line.
fn request_head(method: &str, u: &Url, headers: &[(&str, String)], body: &[u8]) -> String {
    let host = if u.port == if u.tls { 443 } else { 80 } { u.host.clone() } else { format!("{}:{}", u.host, u.port) };
    let has_ua = headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("user-agent"));
    let mut req = format!("{method} {} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n", encode_target(&u.path));
    if !has_ua {
        req += "User-Agent: WeaverOS-phone/1\r\n";
    }
    for (k, v) in headers {
        req += &format!("{k}: {v}\r\n");
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
        req += &format!("Content-Length: {}\r\n", body.len());
    }
    req += "\r\n";
    req
}

/// Percent-encode what may not go raw into a request line: bytes outside
/// 0x21..=0x7E (space, controls, CR/LF from an HTML attribute, non-ASCII
/// UTF-8) and a `%` that does not start an escape. An existing `%XX` is
/// kept, so encoding twice changes nothing.
fn encode_target(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in b.iter().enumerate() {
        let escape = c == b'%' && b.len() > i + 2 && b[i + 1].is_ascii_hexdigit() && b[i + 2].is_ascii_hexdigit();
        if (0x21..=0x7e).contains(&c) && (c != b'%' || escape) {
            out.push(c as char);
        } else {
            out.push_str(&format!("%{c:02X}"));
        }
    }
    out
}

/// `resolve`, remembered for ten minutes. When a lookup fails (a lost UDP
/// answer on EDGE, the minute after a cell reselection) the last address
/// seen is used: GitHub's addresses change far less often than DNS drops.
fn resolve_cached(host: &str) -> Option<std::net::IpAddr> {
    use std::collections::HashMap;
    use std::sync::Mutex;
    use std::time::Instant;
    static CACHE: Mutex<Option<HashMap<String, (std::net::IpAddr, Instant)>>> = Mutex::new(None);
    let known = CACHE.lock().ok().and_then(|c| c.as_ref()?.get(host).copied());
    if let Some((ip, at)) = known {
        if at.elapsed() < Duration::from_secs(600) {
            return Some(ip);
        }
    }
    match resolve(host) {
        Some(ip) => {
            if let Ok(mut c) = CACHE.lock() {
                c.get_or_insert_with(HashMap::new).insert(host.to_string(), (ip, Instant::now()));
            }
            Some(ip)
        }
        None => known.map(|(ip, _)| ip),
    }
}

/// Is there a default route (mobile data, Wi-Fi or the USB link)? Without
/// one every request fails at once, so callers can say "no data" instead.
pub fn data_route() -> bool {
    let Ok(s) = std::fs::read_to_string("/proc/net/route") else { return true };
    default_dev(&s).is_some()
}

/// The interface of the default route in /proc/net/route's text.
fn default_dev(route: &str) -> Option<&str> {
    route.lines().skip(1).find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        // destination 0.0.0.0 with RTF_UP
        (f.len() > 3 && f[1] == "00000000" && u32::from_str_radix(f[3], 16).is_ok_and(|fl| fl & 1 != 0)).then_some(f[0])
    })
}

/// Where requests go out now: the default route's interface and the address
/// the kernel sends from ("mdm0 10.145.71.179"); None without a default
/// route. It changes whenever the link is set up again: phoned's reconnect
/// (a new address), a modem restart (mdm0 gone and back), Wi-Fi joining.
/// No packet is sent (connecting a UDP socket only picks the route).
pub fn link() -> Option<String> {
    let Ok(s) = std::fs::read_to_string("/proc/net/route") else { return Some(String::new()) };
    let dev = default_dev(&s)?;
    let src = std::net::UdpSocket::bind(("0.0.0.0", 0))
        .and_then(|u| u.connect(("8.8.8.8", 53)).and_then(|_| u.local_addr()))
        .map(|a| a.ip().to_string())
        .unwrap_or_default();
    Some(format!("{dev} {src}"))
}

/// The host's IPv4 address: an IP literal, /etc/hosts, or an A query to the
/// servers in /etc/resolv.conf. wtui is linked statically, and glibc's
/// getaddrinfo needs NSS libraries the phone image does not have.
fn resolve(host: &str) -> Option<std::net::IpAddr> {
    use std::net::{IpAddr, Ipv4Addr, UdpSocket};
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Some(ip);
    }
    if host == "localhost" {
        return Some(IpAddr::V4(Ipv4Addr::LOCALHOST));
    }
    let hosts = std::fs::read_to_string("/etc/hosts").unwrap_or_default();
    for l in hosts.lines() {
        let mut f = l.split('#').next().unwrap_or("").split_whitespace();
        if let Some(ip) = f.next().and_then(|a| a.parse::<IpAddr>().ok()) {
            if f.any(|n| n.eq_ignore_ascii_case(host)) {
                return Some(ip);
            }
        }
    }
    let conf = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    let servers: Vec<Ipv4Addr> = conf.lines().filter_map(|l| l.strip_prefix("nameserver")?.trim().parse().ok()).collect();
    let mut q = vec![0x57, 0x4f, 1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in host.trim_end_matches('.').split('.') {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        q.push(label.len() as u8);
        q.extend_from_slice(label.as_bytes());
    }
    q.extend_from_slice(&[0, 0, 1, 0, 1]);
    let sock = UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    let _ = sock.set_read_timeout(Some(Duration::from_secs(4)));
    // GPRS answers slowly: three rounds
    for _ in 0..3 {
        for s in &servers {
            if sock.send_to(&q, (*s, 53)).is_err() {
                continue;
            }
            let mut b = [0u8; 512];
            while let Ok((n, from)) = sock.recv_from(&mut b) {
                if from.ip() != IpAddr::V4(*s) || n < 12 || b[0..2] != q[0..2] {
                    continue;
                }
                if let Some(ip) = a_record(&b[..n]) {
                    return Some(IpAddr::V4(ip));
                }
                break;
            }
        }
    }
    None
}

/// The first A record in a DNS answer.
fn a_record(b: &[u8]) -> Option<std::net::Ipv4Addr> {
    let skip = |mut i: usize| -> Option<usize> {
        loop {
            let l = *b.get(i)? as usize;
            if l == 0 {
                return Some(i + 1);
            }
            if l & 0xc0 == 0xc0 {
                return Some(i + 2);
            }
            i += l + 1;
        }
    };
    let (qd, an) = (u16::from_be_bytes([b[4], b[5]]), u16::from_be_bytes([b[6], b[7]]));
    let mut i = 12;
    for _ in 0..qd {
        i = skip(i)? + 4;
    }
    for _ in 0..an {
        i = skip(i)?;
        let h = b.get(i..i + 10)?;
        let (ty, len) = (u16::from_be_bytes([h[0], h[1]]), u16::from_be_bytes([h[8], h[9]]) as usize);
        i += 10;
        if ty == 1 && len == 4 {
            let a = b.get(i..i + 4)?;
            return Some(std::net::Ipv4Addr::new(a[0], a[1], a[2], a[3]));
        }
        i += len;
    }
    None
}

fn exchange<S: Read + Write>(s: &mut S, head: &[u8], body: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
    s.write_all(head).and_then(|_| s.write_all(body)).and_then(|_| s.flush()).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 4096];
    loop {
        match s.read(&mut buf) {
            Ok(0) => return Ok(()),
            Ok(n) => {
                out.extend_from_slice(&buf[..n]);
                if out.len() > MAX_BODY {
                    return Err("response too large".into());
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e.to_string()),
        }
    }
}

fn parse_resp(raw: &[u8]) -> Result<Raw, String> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n").ok_or("no HTTP header")?;
    let head = String::from_utf8_lossy(&raw[..end]);
    let mut lines = head.split("\r\n");
    let code: u16 = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).ok_or("bad status line")?;
    let (mut chunked, mut location) = (false, None);
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            if k == "transfer-encoding" && v.to_ascii_lowercase().contains("chunked") {
                chunked = true;
            }
            if k == "location" {
                location = Some(v.to_string());
            }
        }
    }
    let rest = &raw[end + 4..];
    let body = if chunked { dechunk(rest) } else { rest.to_vec() };
    Ok(Raw { code, body, location })
}

fn dechunk(mut b: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(nl) = b.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(String::from_utf8_lossy(&b[..nl]).split(';').next().unwrap_or("").trim(), 16).unwrap_or(0);
        b = &b[nl + 2..];
        if size == 0 || size > b.len() {
            out.extend_from_slice(&b[..size.min(b.len())]);
            break;
        }
        out.extend_from_slice(&b[..size]);
        b = b.get(size + 2..).unwrap_or(&[]);
    }
    out
}

// ---- streaming ----------------------------------------------------------

/// What the server answered before the body.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub code: u16,
    /// `retry-after` in seconds (the delta form; an HTTP date is ignored)
    pub retry_after: Option<u64>,
}

/// A failed streamed request: what went wrong, the response head if one had
/// arrived (then the request reached the server), and how many body bytes
/// were delivered to the sink.
#[derive(Debug)]
pub struct StreamErr {
    pub msg: String,
    pub head: Option<Head>,
    pub got: usize,
}

/// No byte for this long ends the request (the Messages API pings every few
/// seconds, so a quiet minute means the link is dead).
const STREAM_IDLE: Duration = Duration::from_secs(60);
/// Socket read timeout while streaming: how often `sink` hears from us when
/// nothing arrives, so a cancel is seen.
const STREAM_TICK: Duration = Duration::from_secs(5);
/// A non-2xx body is an error message; no more than this is delivered.
const ERR_BODY: usize = 64 << 10;

/// One request whose body is delivered as it arrives (chunked encoding
/// undone incrementally); no redirects. `sink(head, bytes)` returns false to
/// stop (then Ok is returned). It is also called with an empty slice
/// whenever STREAM_TICK passes without data, once the head is known, so the
/// caller can notice a cancel. A non-2xx body is delivered the same way (at
/// most 64 KB). Err: before the head (`head` None) or the body ended early
/// (cut mid-chunk, idle for 60 s, a read error).
pub fn stream(method: &str, url: &str, headers: &[(&str, String)], body: &[u8], sink: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<Head, StreamErr> {
    let early = |msg: String| StreamErr { msg, head: None, got: 0 };
    let u = parse(url).map_err(early)?;
    let tcp = connect(&u).map_err(early)?;
    let _ = tcp.set_read_timeout(Some(STREAM_TICK));
    let req = request_head(method, &u, headers, body);
    if u.tls {
        let mut s = tls_stream(&u, tcp).map_err(early)?;
        stream_io(&mut s, req.as_bytes(), body, STREAM_IDLE, sink)
    } else {
        let mut s = tcp;
        stream_io(&mut s, req.as_bytes(), body, STREAM_IDLE, sink)
    }
}

#[derive(Default, PartialEq)]
enum ChunkSt {
    #[default]
    Size,
    Data,
    DataEnd,
    Trailer,
    Done,
}

/// Incremental chunked-transfer decoder.
#[derive(Default)]
struct Dechunk {
    st: ChunkSt,
    size: usize,
    line: Vec<u8>,
}

impl Dechunk {
    fn done(&self) -> bool {
        self.st == ChunkSt::Done
    }
    /// Decode `b`, appending payload to `out`. Err on a bad size line.
    fn feed(&mut self, mut b: &[u8], out: &mut Vec<u8>) -> Result<(), String> {
        while !b.is_empty() && !self.done() {
            match self.st {
                ChunkSt::Size | ChunkSt::Trailer => {
                    let Some(nl) = b.iter().position(|&c| c == b'\n') else {
                        self.line.extend_from_slice(b);
                        return if self.line.len() > 1024 { Err("bad chunk header".into()) } else { Ok(()) };
                    };
                    self.line.extend_from_slice(&b[..nl]);
                    b = &b[nl + 1..];
                    let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).trim().to_string();
                    if self.st == ChunkSt::Trailer {
                        // trailer lines until an empty one
                        if line.is_empty() {
                            self.st = ChunkSt::Done;
                        }
                    } else {
                        self.size = usize::from_str_radix(line.split(';').next().unwrap_or("").trim(), 16).map_err(|_| "bad chunk size".to_string())?;
                        self.st = if self.size == 0 { ChunkSt::Trailer } else { ChunkSt::Data };
                    }
                }
                ChunkSt::Data => {
                    let n = self.size.min(b.len());
                    out.extend_from_slice(&b[..n]);
                    self.size -= n;
                    b = &b[n..];
                    if self.size == 0 {
                        self.st = ChunkSt::DataEnd;
                    }
                }
                ChunkSt::DataEnd => {
                    // the CRLF after a chunk: its LF ends it
                    let nl = b.iter().position(|&c| c == b'\n');
                    b = &b[nl.map_or(b.len(), |i| i + 1)..];
                    if nl.is_some() {
                        self.st = ChunkSt::Size;
                    }
                }
                ChunkSt::Done => {}
            }
        }
        Ok(())
    }
}

struct Framed {
    head: Head,
    chunked: bool,
    len: Option<usize>,
}

/// Status, framing and retry-after of a response head (without the blank line).
fn parse_head(head: &str) -> Result<Framed, String> {
    let mut lines = head.split("\r\n");
    let code: u16 = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).ok_or("bad status line")?;
    let (mut chunked, mut retry_after, mut len) = (false, None, None);
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "transfer-encoding" if v.to_ascii_lowercase().contains("chunked") => chunked = true,
                "retry-after" => retry_after = v.parse().ok(),
                "content-length" => len = v.parse().ok(),
                _ => {}
            }
        }
    }
    Ok(Framed { head: Head { code, retry_after }, chunked, len })
}

fn stream_io<S: Read + Write>(s: &mut S, req: &[u8], body: &[u8], idle: Duration, sink: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<Head, StreamErr> {
    let fail = |msg: String, f: &Option<Framed>, got: usize| StreamErr { msg, head: f.as_ref().map(|f| f.head.clone()), got };
    s.write_all(req).and_then(|_| s.write_all(body)).and_then(|_| s.flush()).map_err(|e| fail(e.to_string(), &None, 0))?;
    let mut buf = [0u8; 4096];
    let mut raw: Vec<u8> = Vec::new();
    let mut fr: Option<Framed> = None;
    let (mut dc, mut got, mut last) = (Dechunk::default(), 0usize, std::time::Instant::now());
    let mut out = Vec::new();
    loop {
        let n = match s.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                if last.elapsed() >= idle {
                    return Err(fail("timed out: no data".into(), &fr, got));
                }
                if let Some(f) = &fr {
                    if !sink(&f.head, &[]) {
                        return Ok(f.head.clone());
                    }
                }
                continue;
            }
            // no close_notify at the end of an unframed body is its end
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && fr.as_ref().is_some_and(|f| !f.chunked && f.len.is_none()) => 0,
            Err(e) => return Err(fail(e.to_string(), &fr, got)),
        };
        last = std::time::Instant::now();
        let mut fresh = None; // body bytes that came with the head
        if fr.is_none() {
            if n == 0 {
                return Err(fail("connection closed before a response".into(), &None, 0));
            }
            raw.extend_from_slice(&buf[..n]);
            let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                if raw.len() > 16 << 10 {
                    return Err(fail("response header too large".into(), &None, 0));
                }
                continue;
            };
            fr = Some(parse_head(&String::from_utf8_lossy(&raw[..end])).map_err(|e| fail(e, &None, 0))?);
            fresh = Some(raw.split_off(end + 4));
        }
        let f = fr.as_ref().expect("head");
        let data: &[u8] = fresh.as_deref().unwrap_or(&buf[..n]);
        out.clear();
        if f.chunked {
            dc.feed(data, &mut out).map_err(|e| fail(e, &fr, got))?;
        } else {
            out.extend_from_slice(data);
        }
        let ok = (200..300).contains(&f.head.code);
        if !ok {
            out.truncate(ERR_BODY - got.min(ERR_BODY));
        }
        if !out.is_empty() {
            got += out.len();
            if !sink(&f.head, &out) {
                return Ok(f.head.clone());
            }
        }
        let complete = if f.chunked { dc.done() } else { f.len.is_some_and(|l| got >= l) };
        if complete || (!ok && got >= ERR_BODY) {
            return Ok(f.head.clone());
        }
        if n == 0 {
            // the server closed: the end of an unframed body, else a cut
            return if f.chunked || f.len.is_some() { Err(fail("connection closed mid-response".into(), &fr, got)) } else { Ok(f.head.clone()) };
        }
    }
}

// ---- full HTTP(S) client (Browser & YouTube): gzip, cookies, redirects, cancel

/// Response of `fetch_url`: status, effective URL after redirects, headers
/// the browser cares about, and decompressed body.
#[derive(Clone, Debug)]
pub struct HttpResp {
    pub code: u16,
    pub final_url: String,
    pub content_type: String,
    pub set_cookies: Vec<String>,
    pub body: Vec<u8>,
    pub truncated: bool,
}

/// Resolve a relative/root-relative/protocol-relative `href` against `base`
/// (RFC 3986 path normalization).
pub fn resolve_url(base: &str, href: &str) -> String {
    // as browsers do: tabs and newlines inside an attribute are dropped
    let href = href.replace(['\t', '\n', '\r'], "");
    let r = join_url(base, href.trim());
    // the path, query and fragment encoded (`encode_target`), the host as is
    let at = r.find("://").map_or(0, |i| i + 3);
    let at = r[at..].find(['/', '?', '#']).map_or(r.len(), |i| at + i);
    format!("{}{}", &r[..at], encode_target(&r[at..]))
}

fn join_url(base: &str, href: &str) -> String {
    if href.is_empty() {
        return base.split('#').next().unwrap_or(base).to_string();
    }
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    let base_no_frag = base.split('#').next().unwrap_or(base);
    let (scheme, rest) = base_no_frag.split_once("://").unwrap_or(("https", base_no_frag));
    if let Some(r) = href.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    let host_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let host = &rest[..host_end];
    if href.starts_with('#') {
        return format!("{base_no_frag}{href}");
    }
    let base_path_q = &rest[host_end..];
    let base_path = base_path_q.split('?').next().unwrap_or(base_path_q);
    if href.starts_with('?') {
        let p = if base_path.is_empty() { "/" } else { base_path };
        return format!("{scheme}://{host}{p}{href}");
    }
    let (hpath, htail) = match href.find(['?', '#']) {
        Some(i) => (&href[..i], &href[i..]),
        None => (href, ""),
    };
    let combined = if hpath.starts_with('/') {
        hpath.to_string()
    } else {
        let dir = match base_path.rfind('/') {
            Some(p) => &base_path[..=p],
            None => "/",
        };
        format!("{dir}{hpath}")
    };
    // Normalize `.` and `..` segments
    let trailing_slash = combined.ends_with('/') || combined.ends_with("/.") || combined.ends_with("/..");
    let mut segs: Vec<&str> = Vec::new();
    for seg in combined.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segs.pop();
            }
            s => segs.push(s),
        }
    }
    let mut norm = String::from("/");
    norm.push_str(&segs.join("/"));
    if trailing_slash && norm.len() > 1 {
        norm.push('/');
    }
    format!("{scheme}://{host}{norm}{htail}")
}

/// Percent-encode a string for URL query / `application/x-www-form-urlencoded`.
pub fn url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            b => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn cancelled(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

struct FullHead {
    code: u16,
    chunked: bool,
    len: Option<usize>,
    location: Option<String>,
    content_type: String,
    gzip: bool,
    set_cookies: Vec<String>,
}

fn parse_full_head(head: &str) -> Result<FullHead, String> {
    let mut lines = head.split("\r\n");
    let code: u16 = lines.next().and_then(|l| l.split_whitespace().nth(1)).and_then(|c| c.parse().ok()).ok_or("bad status line")?;
    let mut fh = FullHead { code, chunked: false, len: None, location: None, content_type: String::new(), gzip: false, set_cookies: Vec::new() };
    for l in lines {
        if let Some((k, v)) = l.split_once(':') {
            let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
            match k.as_str() {
                "transfer-encoding" if v.to_ascii_lowercase().contains("chunked") => fh.chunked = true,
                "content-length" => fh.len = v.parse().ok(),
                "location" => fh.location = Some(v.to_string()),
                "content-type" => fh.content_type = v.to_string(),
                "content-encoding" if v.to_ascii_lowercase().contains("gzip") => fh.gzip = true,
                "set-cookie" => fh.set_cookies.push(v.to_string()),
                _ => {}
            }
        }
    }
    Ok(fh)
}

/// A plain or TLS connection whose TCP socket can be reached (to change its
/// read timeout once the request is out).
trait Conn: Read + Write {
    fn tcp(&self) -> &TcpStream;
}

impl Conn for TcpStream {
    fn tcp(&self) -> &TcpStream {
        self
    }
}

impl Conn for rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    fn tcp(&self) -> &TcpStream {
        &self.sock
    }
}

/// Socket read timeout once a cancellable request is sent: how often the
/// read loop looks at `cancel`.
const CANCEL_TICK: Duration = Duration::from_secs(1);

/// Send the request, then switch to the short CANCEL_TICK read timeout. The
/// first write drives the whole TLS handshake (rustls finishes it before any
/// application data), and a read timeout inside the handshake fails it, so
/// until the request is out the socket keeps `connect`'s long timeouts: on
/// EDGE the ServerHello alone often takes more than a second.
fn send_req<S: Conn>(s: &mut S, req: &[u8], body: &[u8]) -> std::io::Result<()> {
    s.write_all(req)?;
    s.write_all(body)?;
    s.flush()?;
    s.tcp().set_read_timeout(Some(CANCEL_TICK))
}

fn exchange_cancel<S: Conn>(s: &mut S, req: &[u8], body: &[u8], max_bytes: usize, cancel: Option<&AtomicBool>) -> Result<(FullHead, Vec<u8>, bool), String> {
    send_req(s, req, body).map_err(|e| e.to_string())?;
    let mut buf = [0u8; 4096];
    let mut raw: Vec<u8> = Vec::new();
    let mut head: Option<FullHead> = None;
    let mut dc = Dechunk::default();
    let mut out: Vec<u8> = Vec::new();
    let mut truncated = false;
    let mut last = std::time::Instant::now();
    // Cap compressed/wire bytes slightly above max_bytes when gzipped
    let wire_cap = max_bytes.saturating_add(64 * 1024).min(MAX_BODY);
    loop {
        if cancelled(cancel) {
            return Err("Cancelled".into());
        }
        let n = match s.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                if last.elapsed() >= Duration::from_secs(35) {
                    if head.is_some() && !out.is_empty() {
                        truncated = true;
                        break;
                    }
                    return Err("timed out: no response".into());
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && head.is_some() => 0,
            Err(e) => {
                if head.is_some() && !out.is_empty() {
                    truncated = true;
                    break;
                }
                return Err(e.to_string());
            }
        };
        last = std::time::Instant::now();
        let mut fresh = None;
        if head.is_none() {
            if n == 0 {
                return Err("connection closed before a response".into());
            }
            raw.extend_from_slice(&buf[..n]);
            let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                if raw.len() > 32 << 10 {
                    return Err("response header too large".into());
                }
                continue;
            };
            head = Some(parse_full_head(&String::from_utf8_lossy(&raw[..end]))?);
            fresh = Some(raw.split_off(end + 4));
        }
        let fh = head.as_ref().expect("head");
        let data: &[u8] = fresh.as_deref().unwrap_or(&buf[..n]);
        if !data.is_empty() {
            if fh.chunked {
                dc.feed(data, &mut out)?;
            } else {
                out.extend_from_slice(data);
            }
        }
        let cap = if fh.gzip { wire_cap } else { max_bytes };
        if out.len() >= cap {
            out.truncate(cap);
            truncated = true;
            break;
        }
        let complete = if fh.chunked { dc.done() } else { fh.len.is_some_and(|l| out.len() >= l) };
        if complete || n == 0 {
            if let Some(l) = fh.len {
                if out.len() > l {
                    out.truncate(l);
                }
            }
            // closed before the framing's end (short of Content-Length, no
            // last chunk): a cut, not the whole body
            if !complete && (fh.chunked || fh.len.is_some()) {
                if out.is_empty() {
                    return Err("connection closed mid-response".into());
                }
                truncated = true;
            }
            break;
        }
    }
    let fh = head.ok_or("no HTTP header")?;
    if fh.gzip && !out.is_empty() {
        let mut gz = flate2::read::GzDecoder::new(&out[..]);
        let mut dec = Vec::new();
        let _ = (&mut gz).take((max_bytes + 1) as u64).read_to_end(&mut dec);
        if dec.len() > max_bytes {
            dec.truncate(max_bytes);
            truncated = true;
        }
        if !dec.is_empty() {
            out = dec;
        }
    }
    Ok((fh, out, truncated))
}

/// Full HTTP(S) request for the Browser & YouTube: supports `Accept-Encoding: gzip`,
/// up to 6 redirects (including 301/302/303 POST->GET), cookie collection,
/// response truncation cap, and responsive cancellation.
pub fn fetch_url(method: &str, url: &str, headers: &[(&str, String)], body: &[u8], max_bytes: usize, cancel: Option<&AtomicBool>) -> Result<HttpResp, String> {
    let mut cur_url = url.to_string();
    let mut cur_method = method.to_string();
    let mut cur_body = body.to_vec();
    let mut hdrs: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
    if !hdrs.iter().any(|(k, _)| k.eq_ignore_ascii_case("accept-encoding")) {
        hdrs.push(("Accept-Encoding".into(), "gzip".into()));
    }
    let mut all_cookies = Vec::new();
    for _ in 0..7 {
        if cancelled(cancel) {
            return Err("Cancelled".into());
        }
        let u = parse(&cur_url)?;
        let tcp = connect(&u)?;
        // the read timeout drops to CANCEL_TICK once the request is sent (send_req)
        let _ = tcp.set_write_timeout(Some(Duration::from_secs(15)));
        let hrefs: Vec<(&str, String)> = hdrs.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        let req = request_head(&cur_method, &u, &hrefs, &cur_body);
        let (fh, out, truncated) = if u.tls {
            let mut s = tls_stream(&u, tcp)?;
            exchange_cancel(&mut s, req.as_bytes(), &cur_body, max_bytes, cancel)?
        } else {
            let mut s = tcp;
            exchange_cancel(&mut s, req.as_bytes(), &cur_body, max_bytes, cancel)?
        };
        all_cookies.extend(fh.set_cookies);
        if matches!(fh.code, 301 | 302 | 303 | 307 | 308) {
            if let Some(loc) = fh.location {
                let next = resolve_url(&cur_url, &loc);
                if parse(&next).ok().map(|nu| nu.host) != Some(u.host) {
                    hdrs.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization") && !k.eq_ignore_ascii_case("cookie"));
                }
                if matches!(fh.code, 301 | 302 | 303) && cur_method == "POST" {
                    cur_method = "GET".into();
                    cur_body.clear();
                    hdrs.retain(|(k, _)| !k.eq_ignore_ascii_case("content-type"));
                }
                cur_url = next;
                continue;
            }
        }
        return Ok(HttpResp { code: fh.code, final_url: cur_url, content_type: fh.content_type, set_cookies: all_cookies, body: out, truncated });
    }
    Err("too many redirects".into())
}

/// How a `stream_get` that did not fail ended.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum StreamEnd {
    /// The framing said the body is whole (the last chunk, or Content-Length).
    Framed,
    /// The server closed a body with neither Content-Length nor chunking: its
    /// end, or a dropped link; the two cannot be told apart.
    Unframed,
    /// The sink returned false, or `cancel` was set.
    Stopped,
}

/// Streaming GET that follows up to 5 redirects and checks `cancel` frequently
/// (for YouTube live audio/video streams and offline downloads). A chunked
/// body cut before its last chunk, or one short of its Content-Length, is an
/// Err; only `StreamEnd::Framed` proves the whole body arrived.
pub fn stream_get(url: &str, headers: &[(&str, String)], cancel: Option<&AtomicBool>, sink: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<(Head, StreamEnd), StreamErr> {
    let early = |msg: String| StreamErr { msg, head: None, got: 0 };
    let mut cur = url.to_string();
    let mut hdrs: Vec<(&str, String)> = headers.to_vec();
    for _ in 0..6 {
        if cancelled(cancel) {
            return Err(early("Cancelled".into()));
        }
        let u = parse(&cur).map_err(early)?;
        // the read timeout drops to CANCEL_TICK once the request is sent (send_req)
        let tcp = connect(&u).map_err(early)?;
        let req = request_head("GET", &u, &hdrs, &[]);
        // Read response head first so redirects can be followed transparently
        let res = if u.tls {
            let mut s = tls_stream(&u, tcp).map_err(early)?;
            stream_get_io(&mut s, req.as_bytes(), cancel, sink)
        } else {
            let mut s = tcp;
            stream_get_io(&mut s, req.as_bytes(), cancel, sink)
        };
        match res {
            Ok(StreamStep::Done(h, end)) => return Ok((h, end)),
            Ok(StreamStep::Redirect(loc)) => {
                let next = resolve_url(&cur, &loc);
                if parse(&next).ok().map(|nu| nu.host) != Some(u.host) {
                    hdrs.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
                }
                cur = next;
            }
            Err(e) => return Err(e),
        }
    }
    Err(early("too many redirects".into()))
}

enum StreamStep {
    Done(Head, StreamEnd),
    Redirect(String),
}

fn stream_get_io<S: Conn>(s: &mut S, req: &[u8], cancel: Option<&AtomicBool>, sink: &mut dyn FnMut(&Head, &[u8]) -> bool) -> Result<StreamStep, StreamErr> {
    let fail = |msg: String, h: &Option<Head>, got: usize| StreamErr { msg, head: h.clone(), got };
    send_req(s, req, &[]).map_err(|e| fail(e.to_string(), &None, 0))?;
    let mut buf = [0u8; 4096];
    let mut raw = Vec::new();
    let mut fh: Option<FullHead> = None;
    let mut head_pub: Option<Head> = None;
    let (mut dc, mut got, mut last) = (Dechunk::default(), 0usize, std::time::Instant::now());
    let mut out = Vec::new();
    loop {
        if cancelled(cancel) {
            return match head_pub {
                Some(h) => Ok(StreamStep::Done(h, StreamEnd::Stopped)),
                None => Err(fail("Cancelled".into(), &None, 0)),
            };
        }
        let n = match s.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                if last.elapsed() >= STREAM_IDLE {
                    return Err(fail("timed out: no data".into(), &head_pub, got));
                }
                if let Some(h) = &head_pub {
                    if !sink(h, &[]) {
                        return Ok(StreamStep::Done(h.clone(), StreamEnd::Stopped));
                    }
                }
                continue;
            }
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof && fh.as_ref().is_some_and(|f| !f.chunked && f.len.is_none()) => 0,
            Err(e) => return Err(fail(e.to_string(), &head_pub, got)),
        };
        last = std::time::Instant::now();
        let mut fresh = None;
        if fh.is_none() {
            if n == 0 {
                return Err(fail("connection closed before a response".into(), &None, 0));
            }
            raw.extend_from_slice(&buf[..n]);
            let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") else {
                if raw.len() > 16 << 10 {
                    return Err(fail("response header too large".into(), &None, 0));
                }
                continue;
            };
            let parsed = parse_full_head(&String::from_utf8_lossy(&raw[..end])).map_err(|e| fail(e, &None, 0))?;
            if matches!(parsed.code, 301 | 302 | 303 | 307 | 308) {
                if let Some(loc) = parsed.location {
                    return Ok(StreamStep::Redirect(loc));
                }
            }
            head_pub = Some(Head { code: parsed.code, retry_after: None });
            fh = Some(parsed);
            fresh = Some(raw.split_off(end + 4));
        }
        let f = fh.as_ref().expect("head");
        let h = head_pub.as_ref().expect("head_pub");
        let data: &[u8] = fresh.as_deref().unwrap_or(&buf[..n]);
        out.clear();
        if f.chunked {
            dc.feed(data, &mut out).map_err(|e| fail(e, &head_pub, got))?;
        } else {
            out.extend_from_slice(data);
        }
        if !out.is_empty() {
            got += out.len();
            if !sink(h, &out) {
                return Ok(StreamStep::Done(h.clone(), StreamEnd::Stopped));
            }
        }
        let complete = if f.chunked { dc.done() } else { f.len.is_some_and(|l| got >= l) };
        if complete {
            return Ok(StreamStep::Done(h.clone(), StreamEnd::Framed));
        }
        if n == 0 {
            return if f.chunked || f.len.is_some() { Err(fail("connection closed mid-response".into(), &head_pub, got)) } else { Ok(StreamStep::Done(h.clone(), StreamEnd::Unframed)) };
        }
    }
}

/// A JSON string value by key (first match, any depth), with escapes undone.
/// Enough for the few fields the Agent screen reads.
pub fn json_str(json: &str, key: &str) -> Option<String> {
    let k = format!("\"{key}\"");
    let mut from = 0;
    while let Some(i) = json[from..].find(&k) {
        let at = from + i + k.len();
        from = at;
        let Some(rest) = json[at..].trim_start().strip_prefix(':') else { continue };
        let rest = rest.trim_start();
        let Some(rest) = rest.strip_prefix('"') else {
            // a number or bool
            let v: String = rest.chars().take_while(|c| !matches!(c, ',' | '}' | ']' | '\n')).collect();
            return Some(v.trim().to_string());
        };
        let mut out = String::new();
        let mut it = rest.chars();
        while let Some(c) = it.next() {
            match c {
                '"' => return Some(out),
                '\\' => match it.next()? {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    'r' => {}
                    'u' => {
                        let h: String = it.by_ref().take(4).collect();
                        out.push(u32::from_str_radix(&h, 16).ok().and_then(char::from_u32).unwrap_or('?'));
                    }
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
        return None;
    }
    None
}

/// Quote a string for JSON.
pub fn json_q(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            '\n' => o += "\\n",
            c if (c as u32) < 32 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o + "\""
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json() {
        let j = r#"{"state":"done","message":"Built \"Stop\"\nok","n":3,"app":"stop"}"#;
        assert_eq!(json_str(j, "state").as_deref(), Some("done"));
        assert_eq!(json_str(j, "message").as_deref(), Some("Built \"Stop\"\nok"));
        assert_eq!(json_str(j, "n").as_deref(), Some("3"));
        assert_eq!(json_q("a\"b\n"), "\"a\\\"b\\n\"");
    }
    #[test]
    fn chunks() {
        assert_eq!(dechunk(b"4\r\nWiki\r\n5\r\npedia\r\n0\r\n\r\n"), b"Wikipedia");
        let u = parse("https://api.github.com/repos/a/b").unwrap();
        assert!(u.tls && u.port == 443 && u.path == "/repos/a/b");
        let u = parse("http://127.0.0.1:8080").unwrap();
        assert!(!u.tls && u.port == 8080 && u.path == "/");
    }
    #[test]
    fn default_route() {
        let head = "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\t\tMTU\tWindow\tIRTT\n";
        // phoned's `ip route replace default dev mdm0` (no gateway)
        let mobile = format!("{head}mdm0\t00000000\t00000000\t0001\t0\t0\t0\t00000000\t0\t0\t0\n");
        assert_eq!(default_dev(&mobile), Some("mdm0"));
        // Wi-Fi's default via a gateway, after the link route
        let wifi = format!("{head}wlan0\t0001A8C0\t00000000\t0001\t0\t0\t0\t00FFFFFF\t0\t0\t0\nwlan0\t00000000\t0101A8C0\t0003\t0\t0\t0\t00000000\t0\t0\t0\n");
        assert_eq!(default_dev(&wifi), Some("wlan0"));
        // no default route, or one that is down
        assert_eq!(default_dev(head), None);
        assert_eq!(default_dev(&format!("{head}mdm0\t00000000\t00000000\t0000\t0\t0\t0\t00000000\t0\t0\t0\n")), None);
    }
    /// A socket that hands out its script one piece per read; a piece of
    /// `None` is a read timeout, and the end of the script is EOF.
    struct Script(std::collections::VecDeque<Option<Vec<u8>>>);
    impl Read for Script {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            match self.0.pop_front() {
                None => Ok(0),
                Some(None) => Err(std::io::ErrorKind::TimedOut.into()),
                Some(Some(v)) => {
                    b[..v.len()].copy_from_slice(&v);
                    Ok(v.len())
                }
            }
        }
    }
    impl Write for Script {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            Ok(b.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    fn run(pieces: Vec<Option<Vec<u8>>>, stop_after: usize) -> (Result<Head, StreamErr>, Vec<u8>, usize) {
        let mut s = Script(pieces.into());
        let (mut got, mut ticks) = (Vec::new(), 0);
        let r = stream_io(&mut s, b"GET / HTTP/1.1\r\n\r\n", b"", Duration::from_secs(60), &mut |_, d| {
            ticks += d.is_empty() as usize;
            got.extend_from_slice(d);
            got.len() < stop_after
        });
        (r, got, ticks)
    }
    const RESP: &[u8] = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nRetry-After: 7\r\n\r\n4\r\nWiki\r\n5;x=1\r\npedia\r\n0\r\n\r\n";

    #[test]
    fn stream_chunked_at_every_split() {
        for cut in 1..RESP.len() {
            let (r, got, _) = run(vec![Some(RESP[..cut].to_vec()), Some(RESP[cut..].to_vec())], usize::MAX);
            assert_eq!(r.unwrap(), Head { code: 200, retry_after: Some(7) }, "cut {cut}");
            assert_eq!(got, b"Wikipedia", "cut {cut}");
        }
        // one byte at a time
        let (r, got, _) = run(RESP.iter().map(|b| Some(vec![*b])).collect(), usize::MAX);
        assert!(r.is_ok());
        assert_eq!(got, b"Wikipedia");
    }
    #[test]
    fn stream_cut_mid_chunk_is_an_error_with_head() {
        let (r, got, _) = run(vec![Some(RESP[..RESP.len() - 12].to_vec())], usize::MAX);
        let e = r.unwrap_err();
        assert_eq!(e.head.map(|h| h.code), Some(200));
        assert_eq!((e.got, got.as_slice()), (4, &b"Wiki"[..]));
        // closed before any head
        let e = run(vec![], usize::MAX).0.unwrap_err();
        assert!(e.head.is_none());
    }
    #[test]
    fn stream_errors_unframed_and_stop() {
        let (r, got, _) = run(vec![Some(b"HTTP/1.1 429 Too Many\r\nretry-after: 12\r\n\r\n{\"error\":".to_vec()), Some(b"{}}".to_vec())], usize::MAX);
        assert_eq!(r.unwrap(), Head { code: 429, retry_after: Some(12) });
        assert_eq!(got, b"{\"error\":{}}");
        // the sink stops it
        let hl = RESP.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let (r, got, _) = run(vec![Some(RESP[..hl + 9].to_vec()), Some(RESP[hl + 9..].to_vec())], 1);
        assert_eq!(r.unwrap().code, 200);
        assert_eq!(got, b"Wiki");
    }
    #[test]
    fn stream_ticks_and_idle() {
        // a timeout after the head is a tick to the sink
        let hl = RESP.windows(4).position(|w| w == b"\r\n\r\n").unwrap() + 4;
        let (r, _, ticks) = run(vec![Some(RESP[..hl].to_vec()), None, None, Some(RESP[hl..].to_vec())], usize::MAX);
        assert!(r.is_ok());
        assert_eq!(ticks, 2);
        // idle too long: an error
        let mut s = Script(vec![Some(RESP[..hl].to_vec()), None].into());
        let e = stream_io(&mut s, b"", b"", Duration::ZERO, &mut |_, _| true).unwrap_err();
        assert!(e.msg.contains("timed out") && e.head.is_some());
    }
    #[test]
    fn url_resolution_and_encoding() {
        assert_eq!(resolve_url("https://a.com/x/y/z.html", "../w.html"), "https://a.com/x/w.html");
        assert_eq!(resolve_url("https://a.com/x/y/", "sub/p"), "https://a.com/x/y/sub/p");
        assert_eq!(resolve_url("https://a.com/x/y", "/root?k=1"), "https://a.com/root?k=1");
        assert_eq!(resolve_url("https://a.com/x/y", "//cdn.a.com/i.png"), "https://cdn.a.com/i.png");
        assert_eq!(resolve_url("https://a.com/x/y?old=1", "?new=2"), "https://a.com/x/y?new=2");
        assert_eq!(url_encode("hello world & café"), "hello+world+%26+caf%C3%A9");
        let u = parse("https://example.com?q=1#frag").unwrap();
        assert_eq!((u.host.as_str(), u.path.as_str()), ("example.com", "/?q=1"));
    }

    #[test]
    fn request_target_is_percent_encoded_once() {
        assert_eq!(encode_target("/a b/é?q=x y&r=%41%zz%"), "/a%20b/%C3%A9?q=x%20y&r=%41%25zz%25");
        assert_eq!(encode_target("/x\r\nHost: evil"), "/x%0D%0AHost:%20evil");
        // idempotent: an escape is never escaped again
        let once = encode_target("/a b/%2F%/é");
        assert_eq!(encode_target(&once), once);
        let u = Url { tls: false, host: "h".into(), port: 80, path: "/s?q=a b\r\nX: y".into() };
        let head = request_head("GET", &u, &[], &[]);
        assert!(head.starts_with("GET /s?q=a%20b%0D%0AX:%20y HTTP/1.1\r\nHost: h\r\n"), "{head}");
        // resolve_url: attribute newlines dropped, the rest encoded, host kept
        assert_eq!(resolve_url("https://a.com/x/y", "my\n file.html?q=a b#f g"), "https://a.com/x/my%20file.html?q=a%20b#f%20g");
        assert_eq!(resolve_url("https://a.com/", "https://b.com/ü?%41"), "https://b.com/%C3%BC?%41");
        assert_eq!(resolve_url("https://a.com/p%20q/", "r"), "https://a.com/p%20q/r");
    }

    // ---- against a local server

    use std::net::TcpListener;
    use std::time::Instant;

    /// Serve one connection on 127.0.0.1 with `f`; returns the port.
    fn serve(f: impl FnOnce(TcpStream) + Send + 'static) -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            if let Ok((s, _)) = l.accept() {
                f(s)
            }
        });
        port
    }

    /// Read the request head.
    fn read_req(s: &mut TcpStream) {
        let mut req = Vec::new();
        let mut b = [0u8; 1];
        while !req.ends_with(b"\r\n\r\n") && s.read(&mut b).unwrap_or(0) == 1 {
            req.push(b[0]);
        }
    }

    /// A response served in pieces, then a close.
    fn reply(pieces: &'static [&'static [u8]]) -> u16 {
        serve(move |mut s| {
            read_req(&mut s);
            for p in pieces {
                let _ = s.write_all(p);
            }
        })
    }

    /// What rustls does on the first write: send a hello and block reading
    /// the server's before any application data goes out.
    struct Handshake(TcpStream, bool);
    impl Read for Handshake {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            self.0.read(b)
        }
    }
    impl Write for Handshake {
        fn write(&mut self, b: &[u8]) -> std::io::Result<usize> {
            if !self.1 {
                self.0.write_all(b"H")?;
                self.0.read_exact(&mut [0u8])?;
                self.1 = true;
            }
            self.0.write(b)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.flush()
        }
    }
    impl Conn for Handshake {
        fn tcp(&self) -> &TcpStream {
            &self.0
        }
    }

    /// A server whose "ServerHello" takes 1.5 s (EDGE), then answers `resp`.
    fn slow_hello(resp: &'static [u8]) -> Handshake {
        let port = serve(move |mut s| {
            let _ = s.read_exact(&mut [0u8]);
            std::thread::sleep(Duration::from_millis(1500));
            let _ = s.write_all(b"S");
            read_req(&mut s);
            let _ = s.write_all(resp);
        });
        let u = parse(&format!("http://127.0.0.1:{port}/")).unwrap();
        Handshake(connect(&u).unwrap(), false)
    }

    #[test]
    fn slow_handshake_outlasts_the_cancel_tick() {
        const OK: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok";
        let mut s = slow_hello(OK);
        let (fh, body, truncated) = exchange_cancel(&mut s, b"GET / HTTP/1.1\r\n\r\n", b"", 1 << 20, None).unwrap();
        assert_eq!((fh.code, body.as_slice(), truncated), (200, &b"ok"[..], false));
        // once the request is out, reads tick (cancel is polled)
        assert_eq!(s.0.read_timeout().unwrap(), Some(CANCEL_TICK));
        let mut s = slow_hello(OK);
        let (h, end) = match stream_get_io(&mut s, b"GET / HTTP/1.1\r\n\r\n", None, &mut |_, _| true) {
            Ok(StreamStep::Done(h, end)) => (h, end),
            _ => panic!("stream_get_io"),
        };
        assert_eq!((h.code, end), (200, StreamEnd::Framed));
    }

    #[test]
    fn cancel_is_seen_soon_after_the_request() {
        for streamed in [false, true] {
            // a server that takes the request and never answers
            let port = serve(|mut s| {
                read_req(&mut s);
                std::thread::sleep(Duration::from_secs(8));
            });
            let cancel = Arc::new(AtomicBool::new(false));
            let c2 = cancel.clone();
            let at = Arc::new(OnceLock::new());
            let at2 = at.clone();
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                let _ = at2.set(Instant::now());
                c2.store(true, Ordering::Relaxed);
            });
            let url = format!("http://127.0.0.1:{port}/");
            let err = if streamed { stream_get(&url, &[], Some(&cancel), &mut |_, _| true).unwrap_err().msg } else { fetch_url("GET", &url, &[], &[], 1 << 20, Some(&cancel)).unwrap_err() };
            let waited = at.get().expect("cancel set").elapsed();
            assert_eq!(err, "Cancelled");
            assert!(waited < Duration::from_millis(1600), "cancel took {waited:?}");
        }
    }

    #[test]
    fn short_bodies_are_not_whole() {
        // short of Content-Length, then closed: trimmed, not complete
        let port = reply(&[b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n", b"hello"]);
        let r = fetch_url("GET", &format!("http://127.0.0.1:{port}/"), &[], &[], 1 << 20, None).unwrap();
        assert_eq!((r.body.as_slice(), r.truncated), (&b"hello"[..], true));
        // nothing of the body at all: an error
        let port = reply(&[b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\n"]);
        assert!(fetch_url("GET", &format!("http://127.0.0.1:{port}/"), &[], &[], 1 << 20, None).is_err());
        // a chunked body without its last chunk
        let port = reply(&[b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n"]);
        let r = fetch_url("GET", &format!("http://127.0.0.1:{port}/"), &[], &[], 1 << 20, None).unwrap();
        assert!(r.truncated);
        // whole bodies are not
        let port = reply(&[b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nhello"]);
        assert!(!fetch_url("GET", &format!("http://127.0.0.1:{port}/"), &[], &[], 1 << 20, None).unwrap().truncated);
        let port = reply(&[b"HTTP/1.1 200 OK\r\n\r\nhello"]);
        assert!(!fetch_url("GET", &format!("http://127.0.0.1:{port}/"), &[], &[], 1 << 20, None).unwrap().truncated);
    }

    #[test]
    fn stream_get_says_how_it_ended() {
        let get = |pieces: &'static [&'static [u8]]| {
            let port = reply(pieces);
            let mut got = Vec::new();
            let r = stream_get(&format!("http://127.0.0.1:{port}/"), &[], None, &mut |_, d| {
                got.extend_from_slice(d);
                true
            });
            (r.map(|(_, end)| end).map_err(|e| e.got), got)
        };
        // the relay's chunked stream with its end marker
        let (r, got) = get(&[b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n", b"0\r\n\r\n"]);
        assert_eq!((r, got.as_slice()), (Ok(StreamEnd::Framed), &b"hello"[..]));
        // cut before the last chunk (a dropped tunnel): an error
        assert_eq!(get(&[b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n"]).0, Err(5));
        assert_eq!(get(&[b"HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello"]).0, Err(5));
        // a legacy relay (no framing): the caller must judge the close
        assert_eq!(get(&[b"HTTP/1.1 200 OK\r\n\r\nhello"]).0, Ok(StreamEnd::Unframed));
    }

    /// Real network: DNS (our resolver) and a verified TLS handshake.
    /// cargo test --release net::tests::live -- --ignored
    #[test]
    #[ignore]
    fn live() {
        let ip = resolve("api.github.com");
        eprintln!("resolved {ip:?}");
        assert!(ip.is_some(), "dns");
        let r = request("GET", "https://api.github.com/zen", &[], &[]).unwrap();
        assert_eq!(r.code, 200, "{}", r.text());
        assert!(request("GET", "https://self-signed.badssl.com/", &[], &[]).is_err(), "bad cert accepted");
    }
}
