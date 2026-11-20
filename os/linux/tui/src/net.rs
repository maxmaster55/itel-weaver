//! A small blocking HTTP(S)/1.1 client for the Agent screen: one request per
//! connection (Connection: close), chunked bodies, a few redirects. TLS is
//! rustls on ring with webpki-roots (certificates checked; the phone's clock
//! must be roughly right, which `net` sets from the network at boot). Run it
//! on a worker thread: a GPRS round trip takes seconds.

use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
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
    let (tls, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return Err(format!("not an http(s) URL: {url}"));
    };
    let (hp, path) = rest.split_once('/').map_or((rest, "/".to_string()), |(a, b)| (a, format!("/{b}")));
    let (host, port) = match hp.rsplit_once(':') {
        Some((h, p)) if p.chars().all(|c| c.is_ascii_digit()) => (h.to_string(), p.parse().map_err(|_| "bad port")?),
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
    let mut req = format!("{method} {} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\nUser-Agent: WeaverOS-phone/1\r\n", u.path);
    for (k, v) in headers {
        req += &format!("{k}: {v}\r\n");
    }
    if !body.is_empty() || matches!(method, "POST" | "PUT" | "PATCH") {
        req += &format!("Content-Length: {}\r\n", body.len());
    }
    req += "\r\n";
    req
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
