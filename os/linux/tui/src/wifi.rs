//! Wi-Fi through `wcnd` (os/linux/rootfs/src/wcnd.c, docs/connectivity.md): a client of
//! its control socket, a cheap status read for the status bar, and the
//! saved "Wi-Fi on" choice. SSIDs and passwords travel in hex.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub const SOCK: &str = "/run/wcnd.sock";
pub const STATE: &str = "/run/wcnd.state";
pub const WCND: &str = "/bin/wcnd";
/// present = Wi-Fi was left on (wtui starts wcnd at launch)
pub const ON_FLAG: &str = "/sdcard/.weaveros/wcn/on";

pub fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

pub fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

/// One request line, the whole answer. Errors when wcnd does not run.
pub fn request(line: &str, timeout_ms: u64) -> Result<String, String> {
    let mut s = UnixStream::connect(SOCK).map_err(|_| "Wi-Fi is off".to_string())?;
    let t = Some(Duration::from_millis(timeout_ms));
    let _ = s.set_read_timeout(t);
    let _ = s.set_write_timeout(t);
    s.write_all(format!("{line}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut out = String::new();
    s.read_to_string(&mut out).map_err(|e| e.to_string())?;
    if let Some(e) = out.lines().find_map(|l| l.strip_prefix("error ")) {
        return Err(e.to_string());
    }
    Ok(out)
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub running: bool,
    /// off idle scanning connecting handshake dhcp connected
    pub state: String,
    pub ssid: String,
    pub bssid: String,
    pub channel: u32,
    pub rssi: i32,
    pub ip: String,
    pub gateway: String,
    pub mac: String,
    pub error: String,
}

impl Status {
    pub fn connected(&self) -> bool {
        self.running && self.state == "connected"
    }
    /// 0..4 bars from dBm
    pub fn bars(&self) -> u8 {
        bars(self.rssi)
    }
}

pub fn bars(rssi: i32) -> u8 {
    match rssi {
        r if r >= -55 => 4,
        r if r >= -67 => 3,
        r if r >= -75 => 2,
        r if r >= -85 => 1,
        _ => 0,
    }
}

pub fn parse_status(text: &str, running: bool) -> Status {
    let mut s = Status { running, ..Default::default() };
    for l in text.lines() {
        let (k, v) = l.split_once(' ').unwrap_or((l, ""));
        match k {
            "state" => s.state = v.into(),
            "ssid" => s.ssid = String::from_utf8_lossy(&unhex(v)).into_owned(),
            "bssid" => s.bssid = v.into(),
            "channel" => s.channel = v.parse().unwrap_or(0),
            "rssi" => s.rssi = v.parse().unwrap_or(0),
            "ip" => s.ip = v.into(),
            "gateway" => s.gateway = v.into(),
            "mac" => s.mac = v.into(),
            "error" => s.error = v.into(),
            _ => {}
        }
    }
    if !running {
        s.state = "off".into();
    }
    s
}

pub fn running() -> bool {
    std::path::Path::new(SOCK).exists() && UnixStream::connect(SOCK).is_ok()
}

/// Fresh status from the daemon (falls back to "off").
pub fn status() -> Status {
    match request("status", 1500) {
        Ok(t) => parse_status(&t, true),
        Err(_) => parse_status("", false),
    }
}

thread_local! {
    static BAR: std::cell::RefCell<(Option<Instant>, Status)> = std::cell::RefCell::new((None, Status::default()));
}

/// For the status bar: the state file, read at most every 2 s, no socket.
pub fn bar_status() -> Status {
    BAR.with(|b| {
        let mut b = b.borrow_mut();
        if b.0.map_or(true, |t| t.elapsed() > Duration::from_secs(2)) {
            let sock = std::path::Path::new(SOCK).exists();
            let text = if sock { std::fs::read_to_string(STATE).unwrap_or_default() } else { String::new() };
            b.1 = parse_status(&text, sock);
            b.0 = Some(Instant::now());
        }
        b.1.clone()
    })
}

#[derive(Clone, Debug)]
pub struct Net {
    pub bssid: String,
    pub channel: u32,
    pub rssi: i32,
    /// open wpa2 wpa wep other
    pub sec: String,
    pub ssid: String,
    pub saved: bool,
}

impl Net {
    pub fn supported(&self) -> bool {
        self.sec == "open" || self.sec == "wpa2"
    }
}

/// The last scan, strongest first, one entry per SSID. (done, list)
pub fn results() -> Result<(bool, Vec<Net>), String> {
    let t = request("results", 2000)?;
    let mut done = false;
    let mut v: Vec<Net> = Vec::new();
    for l in t.lines() {
        let f: Vec<&str> = l.split_whitespace().collect();
        if f.first() == Some(&"done") {
            done = f.get(1) == Some(&"1");
        } else if f.len() >= 6 && f[0] == "bss" {
            let n = Net {
                bssid: f[1].into(),
                channel: f[2].parse().unwrap_or(0),
                rssi: f[3].parse().unwrap_or(-100),
                sec: f[4].into(),
                ssid: String::from_utf8_lossy(&unhex(f[5])).into_owned(),
                saved: f.get(6) == Some(&"saved"),
            };
            if !v.iter().any(|x| x.ssid == n.ssid) {
                v.push(n);
            }
        }
    }
    Ok((done, v))
}

pub fn scan() -> Result<(), String> {
    request("scan", 5000).map(|_| ())
}

pub fn connect(ssid: &str, pass: Option<&str>) -> Result<(), String> {
    let mut l = format!("connect {}", hex(ssid.as_bytes()));
    if let Some(p) = pass.filter(|p| !p.is_empty()) {
        l.push(' ');
        l.push_str(&hex(p.as_bytes()));
    }
    request(&l, 8000).map(|_| ())
}

pub fn disconnect() -> Result<(), String> {
    request("disconnect", 4000).map(|_| ())
}

pub fn forget(ssid: &str) -> Result<(), String> {
    request(&format!("forget {}", hex(ssid.as_bytes())), 4000).map(|_| ())
}

/// Saved network names (only the key is stored, never the password).
pub fn saved() -> Vec<String> {
    if let Ok(t) = request("saved", 2000) {
        return t.lines().filter_map(|l| l.strip_prefix("saved ")).map(|r| String::from_utf8_lossy(&unhex(r.split(' ').next().unwrap_or(""))).into_owned()).collect();
    }
    // daemon off: read the file directly
    std::fs::read_to_string("/sdcard/.weaveros/wcn/networks")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split(' ').next())
        .map(|h| String::from_utf8_lossy(&unhex(h)).into_owned())
        .collect()
}

/// Turn Wi-Fi on (starts wcnd: chip up takes ~12 s) or off; remembered.
pub fn set_on(on: bool) {
    if on {
        let _ = std::fs::create_dir_all("/sdcard/.weaveros/wcn");
        let _ = crate::cardq::put(ON_FLAG, "1\n", crate::cardq::When::Now);
        if !running() {
            crate::apps::spawn(&format!("{WCND} daemon"));
        }
    } else {
        let _ = crate::cardq::remove(ON_FLAG, crate::cardq::When::Now);
        let _ = request("down", 6000);
    }
}

pub fn want_on() -> bool {
    std::path::Path::new(ON_FLAG).exists()
}

/// At launch: start wcnd when the owner left Wi-Fi on.
pub fn boot() {
    if want_on() && std::path::Path::new(WCND).exists() && !running() {
        crate::apps::spawn(&format!("{WCND} daemon"));
    }
}

/// Run `f` on a thread; poll the cell for its answer.
pub fn bg<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> std::sync::Arc<std::sync::Mutex<Option<T>>> {
    let cell = std::sync::Arc::new(std::sync::Mutex::new(None));
    let c = cell.clone();
    std::thread::spawn(move || {
        let v = f();
        *c.lock().unwrap() = Some(v);
    });
    cell
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn status_parse() {
        let s = parse_status("state connected\nssid 486f6d65\nrssi -60\nip 192.168.1.5\n", true);
        assert!(s.connected());
        assert_eq!(s.ssid, "Home");
        assert_eq!(s.bars(), 3);
        assert_eq!(unhex(&hex(b"a b")), b"a b");
    }
}
