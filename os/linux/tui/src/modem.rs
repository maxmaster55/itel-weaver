//! The modem, on its own thread: AT over TCP 127.0.0.1:4750 (mocord's AT
//! server, see os/linux/modem). The interface never waits for the modem: it
//! reads the latest snapshot and sends requests; answers come back as events.
//! `--fake` replaces the server with canned answers for PC tests.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub up: bool,
    pub csq: Option<u8>,
    pub oper: String,
    pub act: Option<u8>,
    pub creg: Option<u8>,
    pub cgreg: Option<u8>,
    pub cgatt: Option<bool>,
    pub sim: Option<bool>,
    pub apn: String,
}
impl Status {
    pub fn bars(&self) -> u8 {
        match self.csq {
            Some(c) if c > 0 && c <= 31 => match c {
                1..=7 => 1,
                8..=13 => 2,
                14..=19 => 3,
                _ => 4,
            },
            _ => 0,
        }
    }
    pub fn dbm(&self) -> Option<i32> {
        self.csq.filter(|&c| c <= 31).map(|c| -113 + 2 * c as i32)
    }
    pub fn registered(&self) -> bool {
        matches!(self.creg, Some(1) | Some(5))
    }
    /// 27.007 <AcT>: 0 GSM, 1 GSM compact, 2 UTRAN, 3 GSM w/EGPRS, 4-6 HSPA, 7 E-UTRAN
    pub fn radio(&self) -> &'static str {
        match self.act {
            Some(0) | Some(1) => "GSM",
            Some(3) => "EDGE",
            Some(2) | Some(4..=6) => "3G",
            Some(7) => "LTE",
            _ => "",
        }
    }
}
pub fn reg_name(r: Option<u8>) -> &'static str {
    match r {
        Some(0) => "not registered",
        Some(1) => "registered",
        Some(2) => "searching",
        Some(3) => "denied",
        Some(5) => "roaming",
        _ => "unknown",
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub idx: u8,
    pub incoming: bool,
    /// 0 active 1 held 2 dialling 3 alerting 4 incoming 5 waiting
    pub stat: u8,
    pub num: String,
}

#[derive(Clone, Debug)]
pub struct Sms {
    #[allow(dead_code)]
    pub idx: u32,
    pub mine: bool,
    pub num: String,
    pub date: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub enum Event {
    /// The answer to a `Req::Raw` (id, ok, text).
    Done(u32, bool, String),
    Sms(Vec<Sms>),
    SmsSent(bool, String),
    /// the SIM phonebook: (name, number)
    SimBook(Result<Vec<(String, String)>, String>),
    NewSms,
}

pub enum Req {
    Raw(u32, String, u64),
    /// read every SIM phonebook entry
    SimBook,
    Dial(String),
    Answer,
    Hangup,
    SmsList,
    SmsSend(String, String),
    /// poll the call list every second (during calls)
    Fast(bool),
}
impl Req {
    /// Call control: runs before anything else waiting (Worker::urgent).
    fn is_call(&self) -> bool {
        const CALL_AT: [&str; 5] = ["AT+CHLD", "AT+VTS", "AT+SSAM", "AT+CMUT", "AT+CLVL"];
        match self {
            Req::Answer | Req::Hangup | Req::Dial(_) | Req::Fast(_) => true,
            Req::Raw(_, c, _) => CALL_AT.iter().any(|p| c.starts_with(p)),
            _ => false,
        }
    }
}

#[derive(Default)]
pub struct Shared {
    pub status: Status,
    pub calls: Vec<Call>,
    pub events: Vec<Event>,
}

#[derive(Clone)]
pub struct Modem {
    pub sh: Arc<Mutex<Shared>>,
    tx: Sender<Req>,
}

impl Modem {
    pub fn start(fake: bool, data: std::path::PathBuf) -> Modem {
        let sh = Arc::new(Mutex::new(Shared::default()));
        let (tx, rx) = channel();
        let s2 = sh.clone();
        std::thread::spawn(move || {
            if fake {
                Fake::default().run(s2, rx, data)
            } else {
                let addr = std::env::var("WTUI_AT").unwrap_or_else(|_| "127.0.0.1:4750".into());
                Worker::new(s2, rx, addr, data.join("sms.txt")).run()
            }
        });
        Modem { sh, tx }
    }
    pub fn send(&self, r: Req) {
        let _ = self.tx.send(r);
    }
    pub fn status(&self) -> Status {
        self.sh.lock().unwrap().status.clone()
    }
    pub fn calls(&self) -> Vec<Call> {
        self.sh.lock().unwrap().calls.clone()
    }
    pub fn events(&self) -> Vec<Event> {
        std::mem::take(&mut self.sh.lock().unwrap().events)
    }
}

/// A SIM alpha tag in UCS2 mode: "80" + UTF-16BE hex, or plain hex UCS-2.
fn sim_name(h: &str) -> String {
    let b: Option<Vec<u8>> = (0..h.len() / 2).map(|i| u8::from_str_radix(h.get(2 * i..2 * i + 2)?, 16).ok()).collect();
    let Some(b) = b.filter(|_| h.len() % 2 == 0) else { return h.to_string() };
    let u = if b.first() == Some(&0x80) { &b[1..] } else { &b[..] };
    let w: Vec<u16> = u.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).filter(|&c| c != 0xffff).collect();
    String::from_utf16_lossy(&w).trim().to_string()
}

fn quoted(s: &str, n: usize) -> Option<&str> {
    s.split('"').nth(2 * n + 1)
}

/// An AT+CLCC answer; None when a line is not a call (the answer belongs to
/// another command). A number in UCS-2 hex (AT+CSCS="UCS2" is on while the
/// SIM phonebook is read) is decoded.
fn parse_clcc(lines: &[String]) -> Option<Vec<Call>> {
    lines
        .iter()
        .map(|l| {
            let v = l.strip_prefix("+CLCC:")?;
            let f: Vec<&str> = v.split(',').map(|s| s.trim()).collect();
            let mut num = quoted(v, 0).unwrap_or("").to_string();
            let ucs2 = num.len() >= 8 && num.len() % 4 == 0 && num.bytes().all(|b| b.is_ascii_hexdigit()) && (0..num.len()).step_by(4).all(|i| &num[i..i + 2] == "00");
            if ucs2 {
                num = sim_name(&num);
            }
            Some(Call { idx: f.first()?.parse().ok()?, incoming: f.get(1)? == &"1", stat: f.get(2)?.parse().ok()?, num })
        })
        .collect()
}

struct Worker {
    sh: Arc<Mutex<Shared>>,
    rx: Receiver<Req>,
    /// the AT server (mocord's, 127.0.0.1:4750; WTUI_AT overrides for tests)
    addr: String,
    conn: Option<TcpStream>,
    buf: Vec<u8>,
    /// requests taken from `rx`, not run yet (call control jumps the queue)
    pending: std::collections::VecDeque<Req>,
    /// answers still owed for commands we stopped waiting for, and since when
    stale: u32,
    stale_at: Instant,
    /// inside a call-control request: no more jumping the queue
    nested: bool,
    last_calls: Instant,
    fast: bool,
    /// concatenated-SMS reference
    mref: u8,
    /// the phone's own message store (see sms_list)
    store: std::path::PathBuf,
}

/// The phone's message store: one message per line, oldest first,
/// "in|out <TAB> number <TAB> date <TAB> text" (text with \\, \n, \t escaped).
fn store_load(p: &std::path::Path) -> Vec<Sms> {
    let txt = std::fs::read_to_string(p).unwrap_or_default();
    txt.lines()
        .filter_map(|l| {
            let mut f = l.splitn(4, '\t');
            let dir = f.next()?;
            let (num, date, text) = (f.next()?, f.next()?, f.next()?);
            Some(Sms { idx: 0, mine: dir == "out", num: num.into(), date: date.into(), text: unesc(text) })
        })
        .enumerate()
        .map(|(i, mut m)| {
            m.idx = i as u32 + 1;
            m
        })
        .collect()
}
fn esc(s: &str) -> String {
    s.replace('\\', "\\\\").replace('\n', "\\n").replace('\t', "\\t")
}
fn unesc(s: &str) -> String {
    let mut o = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            o.push(c);
            continue;
        }
        match it.next() {
            Some('n') => o.push('\n'),
            Some('t') => o.push('\t'),
            Some(x) => o.push(x),
            None => {}
        }
    }
    o
}
/// Append messages to the store and flush them to the card. Ok only when
/// they are on the card, so a SIM copy can be deleted after.
fn store_add(p: &std::path::Path, have: &[Sms], add: &[Sms]) -> std::io::Result<()> {
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p)?;
    for m in add {
        if have.iter().any(|h| h.mine == m.mine && h.num == m.num && h.date == m.date && h.text == m.text) {
            continue; // already moved (a delete that did not happen)
        }
        writeln!(f, "{}\t{}\t{}\t{}", if m.mine { "out" } else { "in" }, esc(&m.num), esc(&m.date), esc(&m.text))?;
    }
    f.sync_all()
}

const FINAL: [&str; 6] = ["OK", "ERROR", "NO CARRIER", "BUSY", "NO ANSWER", "NO DIALTONE"];
/// mocord stops waiting for an answer after 60 s (serve_entry)
const STALE_FORGET: Duration = Duration::from_secs(70);

impl Worker {
    fn new(sh: Arc<Mutex<Shared>>, rx: Receiver<Req>, addr: String, store: std::path::PathBuf) -> Worker {
        let long_ago = Instant::now() - Duration::from_secs(60);
        Worker { sh, rx, addr, conn: None, buf: Vec::new(), pending: Default::default(), stale: 0, stale_at: long_ago, nested: false, last_calls: long_ago, fast: false, mref: 0, store }
    }
    fn connect(&mut self) -> bool {
        if self.conn.is_none() {
            let a = self.addr.parse().ok();
            if let Some(Ok(c)) = a.map(|a| TcpStream::connect_timeout(&a, Duration::from_millis(500))) {
                let _ = c.set_nodelay(true);
                self.conn = Some(c);
                self.buf.clear();
                // a new connection owes us nothing
                self.stale = 0;
            }
        }
        self.conn.is_some()
    }
    fn line(&mut self) -> Option<String> {
        if let Some(p) = self.buf.iter().position(|&b| b == b'\n') {
            let l: Vec<u8> = self.buf.drain(..=p).collect();
            return Some(String::from_utf8_lossy(&l).trim_end_matches(['\r', '\n']).to_string());
        }
        if self.buf.starts_with(b"> ") {
            self.buf.drain(..2);
            return Some("> ".into());
        }
        None
    }
    fn fill(&mut self, wait: Duration) -> bool {
        let Some(c) = &mut self.conn else { return false };
        let _ = c.set_read_timeout(Some(wait.max(Duration::from_millis(1))));
        let mut b = [0u8; 2048];
        match c.read(&mut b) {
            Ok(0) => {
                self.conn = None;
                false
            }
            Ok(n) => {
                self.buf.extend_from_slice(&b[..n]);
                true
            }
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => false,
            Err(_) => {
                self.conn = None;
                false
            }
        }
    }
    fn urc(&mut self, l: &str) {
        if l.starts_with("+CMTI") {
            self.sh.lock().unwrap().events.push(Event::NewSms);
        }
        if l.starts_with("RING") || l.starts_with("+CRING") || l.starts_with("+CLIP") || l == "NO CARRIER" {
            self.fast = true;
        }
    }
    /// A line that ends an answer. Call results (NO CARRIER, BUSY ...) end
    /// only a dial, an answer or a hold/swap: the modem also sends NO
    /// CARRIER on its own when the other side hangs up, and taking that for
    /// the end of, say, an AT+CLCC would hand its real answer to the next
    /// command.
    fn is_final(cmd: &str, l: &str) -> bool {
        if l == "OK" || l.starts_with("CONNECT") || l == "ERROR" || l.starts_with("+CME ERROR") || l.starts_with("+CMS ERROR") {
            return true;
        }
        let call = cmd.starts_with("ATD") || cmd.starts_with("ATA") || cmd.starts_with("AT+CHLD");
        call && FINAL.contains(&l)
    }
    /// Lines that came while no command of ours was waiting: unsolicited
    /// ones, or the late answers of commands we gave up on (dropped).
    fn drain_idle(&mut self) {
        if self.stale > 0 && self.stale_at.elapsed() > STALE_FORGET {
            // mocord gives up on a command after 60 s; nothing more comes
            self.stale = 0;
        }
        while let Some(l) = self.line() {
            if self.stale > 0 && Self::is_final("", &l) {
                self.stale -= 1;
                continue;
            }
            self.urc(&l);
        }
    }
    /// Call control first: an answer, a hang-up or a dial waiting in the
    /// queue runs before the next command of a long job (SMS list, SIM
    /// phonebook, status refresh), and the call list stays fresh while a
    /// call is on.
    fn urgent(&mut self) {
        if self.nested {
            return;
        }
        self.nested = true;
        loop {
            self.pull();
            if let Some(i) = self.pending.iter().position(Req::is_call) {
                let r = self.pending.remove(i).unwrap();
                self.handle(r);
                continue;
            }
            if self.fast && self.last_calls.elapsed() >= Duration::from_millis(900) {
                self.poll_calls();
                continue;
            }
            break;
        }
        self.nested = false;
    }
    fn pull(&mut self) {
        while let Ok(r) = self.rx.try_recv() {
            self.pending.push_back(r);
        }
    }
    /// One command; Ok(lines) on OK, Err(final line) otherwise.
    ///
    /// mocord runs one command at a time for all its clients and sends each
    /// answer to the client that asked, in order, so an answer that comes
    /// after we stopped waiting (timeout) would be taken for the next
    /// command's, and the one after for the one after. Those are counted
    /// (`stale`) and dropped.
    fn at(&mut self, cmd: &str, timeout_ms: u64, prompt_text: Option<&str>) -> Result<Vec<String>, String> {
        self.urgent();
        if !self.connect() {
            return Err("modem not running".into());
        }
        self.drain_idle();
        let ok = self.conn.as_mut().map(|c| c.write_all(format!("{cmd}\r\n").as_bytes()).is_ok()).unwrap_or(false);
        if !ok {
            self.conn = None;
            return Err("modem closed".into());
        }
        let end = Instant::now() + Duration::from_millis(timeout_ms);
        let mut out = Vec::new();
        let mut sent_text = false;
        loop {
            while let Some(l) = self.line() {
                if l.is_empty() || l == cmd {
                    continue;
                }
                if l == "> " {
                    if let (Some(t), false, 0) = (prompt_text, sent_text, self.stale) {
                        sent_text = true;
                        // the text ends with Ctrl-Z; mocord passes on whole lines only
                        if let Some(c) = self.conn.as_mut() {
                            let _ = c.write_all(format!("{t}\x1a\r\n").as_bytes());
                        }
                    }
                    continue;
                }
                if l.starts_with("RING") || l.starts_with("+CMTI") || l.starts_with("+CRING") || l.starts_with("+CLIP") {
                    self.urc(&l);
                    continue;
                }
                if Self::is_final(cmd, &l) {
                    if self.stale > 0 {
                        // the end of an answer we gave up on: what came so far was its
                        self.stale -= 1;
                        out.clear();
                        continue;
                    }
                    if l == "OK" || l.starts_with("CONNECT") {
                        return Ok(out);
                    }
                    return Err(l);
                }
                if FINAL.contains(&l.as_str()) {
                    self.urc(&l); // NO CARRIER and the like, on their own
                    continue;
                }
                out.push(l);
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                if self.stale == 0 {
                    self.stale_at = Instant::now();
                }
                self.stale += 1;
                return Err("timeout".into());
            }
            if self.conn.is_none() {
                return Err("modem closed".into());
            }
            self.fill(left);
        }
    }
    fn first(&mut self, cmd: &str, pfx: &str) -> Option<String> {
        self.at(cmd, 3000, None).ok()?.into_iter().find(|l| l.starts_with(pfx)).map(|l| l[pfx.len()..].trim().to_string())
    }

    fn refresh(&mut self) {
        let mut s = Status { up: self.connect(), ..Default::default() };
        if s.up {
            s.csq = self.first("AT+CSQ", "+CSQ:").and_then(|v| v.split(',').next()?.trim().parse().ok());
            if let Some(v) = self.first("AT+COPS?", "+COPS:") {
                let name = quoted(&v, 0).unwrap_or("").to_string();
                if name.chars().next().is_some_and(|c| c.is_ascii_digit()) && self.at("AT+COPS=3,0", 2000, None).is_ok() {
                    s.oper = self.first("AT+COPS?", "+COPS:").and_then(|v| quoted(&v, 0).map(String::from)).unwrap_or(name);
                } else {
                    s.oper = name;
                }
                s.act = v.rsplit(',').next().filter(|t| !t.contains('"')).and_then(|t| t.trim().parse().ok());
            }
            s.creg = self.first("AT+CREG?", "+CREG:").and_then(|v| v.split(',').nth(1)?.trim().parse().ok());
            s.cgreg = self.first("AT+CGREG?", "+CGREG:").and_then(|v| v.split(',').nth(1)?.trim().parse().ok());
            s.cgatt = self.first("AT+CGATT?", "+CGATT:").map(|v| v.trim() == "1");
            s.sim = self.first("AT+CPIN?", "+CPIN:").map(|v| v.contains("READY"));
            s.apn = self.first("AT+CGDCONT?", "+CGDCONT:").and_then(|v| quoted(&v, 1).map(String::from)).unwrap_or_default();
            s.up = self.conn.is_some();
            if s.registered() {
                self.network_time();
            }
        }
        self.sh.lock().unwrap().status = s;
    }
    /// Clock from the network: AT+CCLK? answers local time (TZ comes from
    /// the environment). At start the clock already comes from the RTC
    /// (rtc.rs); this fills it in if the RTC was empty and re-checks it every
    /// 6 hours, correcting drift of 20 s or more (and the RTC with it).
    fn network_time(&mut self) {
        use std::sync::atomic::{AtomicI64, Ordering};
        static LAST: AtomicI64 = AtomicI64::new(0);
        let now = crate::rtc::now();
        if now > crate::rtc::SANE && now - LAST.load(Ordering::Relaxed) < 6 * 3600 {
            return;
        }
        let Some(v) = self.first("AT+CCLK?", "+CCLK:") else { return };
        let v = v.trim_matches('"');
        let n: Vec<i32> = v.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
        if n.len() < 6 || n[0] < 24 {
            return;
        }
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_year = n[0] + 100;
        tm.tm_mon = n[1] - 1;
        tm.tm_mday = n[2];
        tm.tm_hour = n[3];
        tm.tm_min = n[4];
        tm.tm_sec = n[5];
        tm.tm_isdst = -1;
        let t = unsafe { libc::mktime(&mut tm) } as i64;
        if t > crate::rtc::SANE {
            LAST.store(t, Ordering::Relaxed);
            if (t - crate::rtc::now()).abs() >= 20 {
                crate::rtc::set_clock(t, true);
            }
        }
    }
    /// The call list (AT+CLCC). Kept as it was when the answer is not a
    /// call list (an answer meant for another command); cleared when the
    /// modem is gone (a restarted modem has no calls). A list that empties
    /// is asked again before it counts: a call screen must not close while
    /// the phone still rings.
    fn poll_calls(&mut self) {
        self.last_calls = Instant::now();
        let calls = match self.clcc() {
            Ok(c) => c,
            Err(e) => {
                if self.conn.is_none() && e != "timeout" {
                    self.fast = false;
                    self.sh.lock().unwrap().calls.clear();
                }
                return;
            }
        };
        let had = !self.sh.lock().unwrap().calls.is_empty();
        let calls = if calls.is_empty() && had {
            match self.clcc() {
                Ok(c) => c,
                Err(_) => return,
            }
        } else {
            calls
        };
        self.last_calls = Instant::now();
        self.fast = !calls.is_empty();
        self.sh.lock().unwrap().calls = calls;
    }
    fn clcc(&mut self) -> Result<Vec<Call>, String> {
        let lines = self.at("AT+CLCC", 3000, None)?;
        parse_clcc(&lines).ok_or_else(|| "not a call list".to_string())
    }
    /// All messages, oldest first. Messages on the SIM move to the phone's
    /// store (<data>/sms.txt) and are then deleted from the SIM, so the SIM
    /// (30 slots) never fills and refuses new ones. The newest received
    /// message is the received one with the highest idx (= line in the store).
    fn sms_list(&mut self) -> Option<Vec<Sms>> {
        // PDU mode: text-mode AT+CMGL is refused by this modem (+CMS ERROR: 302)
        self.at("AT+CMGF=0", 2000, None).ok()?;
        let lines = self.at("AT+CMGL=4", 15000, None).ok()?;
        let mut sim: Vec<(Vec<u32>, Sms)> = Vec::new();
        // split messages: (num, ref, total) -> parts
        let mut split: std::collections::BTreeMap<(String, u16, u8), (Vec<u32>, bool, String, Vec<(u8, String)>)> = Default::default();
        let mut it = lines.into_iter().peekable();
        while let Some(l) = it.next() {
            let Some(v) = l.strip_prefix("+CMGL:") else { continue };
            let mut f = v.trim().split(',');
            let idx: u32 = f.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            let stat: u8 = f.next().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
            let Some(pdu) = it.next() else { break };
            let Some(g) = crate::smspdu::decode(&pdu) else { continue };
            let mine = stat >= 2 || g.sent;
            match g.part {
                Some((r, n, k)) if n > 1 => {
                    let e = split.entry((g.num.clone(), r, n)).or_insert((Vec::new(), mine, g.date.clone(), Vec::new()));
                    e.0.push(idx);
                    e.3.push((k, g.text));
                }
                _ => sim.push((vec![idx], Sms { idx, mine, num: g.num, date: g.date, text: g.text })),
            }
        }
        for ((num, _, n), (ids, mine, date, mut parts)) in split {
            if parts.len() < n as usize {
                // parts still coming: leave them on the SIM, show what came
                let idx = ids[0];
                parts.sort_by_key(|p| p.0);
                sim.push((Vec::new(), Sms { idx, mine, num, date, text: parts.into_iter().map(|p| p.1).collect() }));
                continue;
            }
            parts.sort_by_key(|p| p.0);
            let idx = ids[0];
            sim.push((ids, Sms { idx, mine, num, date, text: parts.into_iter().map(|p| p.1).collect() }));
        }
        sim.sort_by_key(|m| m.1.idx);
        let have = store_load(&self.store);
        let moving: Vec<Sms> = sim.iter().filter(|m| !m.0.is_empty()).map(|m| m.1.clone()).collect();
        let saved = moving.is_empty() || store_add(&self.store, &have, &moving).is_ok();
        if !moving.is_empty() && saved {
            for (ids, _) in &sim {
                for i in ids {
                    // "AT+CMGD=1" fails here ("AT command type mismatch",
                    // +CME ERROR 65536014) while "AT+CMGD=01" works
                    let _ = self.at(&format!("AT+CMGD={i:02}"), 5000, None);
                }
            }
        }
        let mut out = store_load(&self.store);
        if !saved {
            // the store could not be written: show the SIM's copies
            out.extend(moving);
        }
        // incomplete split messages, after everything else
        let base = out.len() as u32;
        out.extend(sim.into_iter().filter(|m| m.0.is_empty()).enumerate().map(|(i, mut m)| {
            m.1.idx = base + 1 + i as u32;
            m.1
        }));
        Some(out)
    }
    /// The SIM's contacts. Names come as SIM UCS-2 (80 + UTF-16BE hex).
    fn sim_book(&mut self) -> Result<Vec<(String, String)>, String> {
        self.at("AT+CSCS=\"UCS2\"", 3000, None)?;
        self.at("AT+CPBS=\"SM\"", 3000, None)?;
        let size = self
            .at("AT+CPBR=?", 5000, None)?
            .iter()
            .find_map(|l| l.strip_prefix("+CPBR: (1-").and_then(|v| v.split(')').next()).and_then(|n| n.parse::<u32>().ok()))
            .unwrap_or(250);
        let mut out = Vec::new();
        // in slices: one long read can outlast the AT timeout
        let mut i = 1;
        while i <= size {
            let j = (i + 49).min(size);
            if let Ok(lines) = self.at(&format!("AT+CPBR={i},{j}"), 20000, None) {
                for l in lines {
                    let Some(v) = l.strip_prefix("+CPBR:") else { continue };
                    let num = quoted(v, 0).unwrap_or("").to_string();
                    let name = quoted(v, 1).map(sim_name).unwrap_or_default();
                    if !num.is_empty() {
                        out.push((name, num));
                    }
                }
            }
            i = j + 1;
        }
        let _ = self.at("AT+CSCS=\"GSM\"", 3000, None);
        Ok(out)
    }
    /// Send in PDU mode (7-bit or UCS-2, split when long). Err = the modem's answer.
    fn sms_send(&mut self, num: &str, text: &str) -> Result<(), String> {
        self.at("AT+CMGF=0", 2000, None).map_err(|e| format!("CMGF: {e}"))?;
        self.mref = self.mref.wrapping_add(1);
        for (len, pdu) in crate::smspdu::encode(num, text, self.mref) {
            self.at(&format!("AT+CMGS={len}"), 60000, Some(&pdu))?;
        }
        // sent messages are not kept on the SIM: keep them in the store
        let m = Sms { idx: 0, mine: true, num: num.into(), date: crate::clock_str("%y/%m/%d,%H:%M:%S"), text: text.into() };
        let _ = store_add(&self.store, &store_load(&self.store), &[m]);
        Ok(())
    }
    fn push(&self, e: Event) {
        self.sh.lock().unwrap().events.push(e);
    }

    fn run(mut self) {
        let mut last_status = Instant::now() - Duration::from_secs(60);
        loop {
            // call control and the call list first, then what the person
            // asked for, then polling
            self.urgent();
            if let Some(r) = self.pending.pop_front() {
                self.handle(r);
                continue;
            }
            // incoming calls also without a RING we saw (it may go to another client)
            if self.last_calls.elapsed() >= Duration::from_secs(2) {
                self.poll_calls();
            }
            let every = if self.sh.lock().unwrap().status.up { 6 } else { 3 };
            if last_status.elapsed() >= Duration::from_secs(every) {
                last_status = Instant::now();
                self.refresh();
            }
            // unsolicited lines, and wait a little for requests
            if self.conn.is_some() {
                self.fill(Duration::from_millis(60));
                self.drain_idle();
            }
            if let Ok(r) = self.rx.recv_timeout(Duration::from_millis(100)) {
                self.pending.push_back(r);
            }
        }
    }

    /// Answer the ringing call. ATA once more when the first try failed
    /// and the call still rings; the person is told when it did not work.
    fn answer(&mut self) {
        let mut why = String::new();
        for _ in 0..2 {
            match self.at("ATA", 10000, None) {
                Ok(_) => {
                    self.poll_calls();
                    return;
                }
                Err(e) => why = e,
            }
            self.poll_calls();
            let calls = self.sh.lock().unwrap().calls.clone();
            if !calls.iter().any(|c| c.stat == 4 || c.stat == 5) || calls.iter().any(|c| c.stat == 0) {
                return; // answered after all, or gone
            }
        }
        self.push(Event::Done(0, false, format!("Could not answer: {why}")));
    }

    fn handle(&mut self, r: Req) {
        match r {
            Req::Raw(id, cmd, ms) => {
                let r = self.at(&cmd, ms, None);
                let (ok, t) = match r {
                    Ok(l) => (true, l.join("\n")),
                    Err(e) => (false, e),
                };
                self.push(Event::Done(id, ok, t));
            }
            Req::SimBook => {
                let r = self.sim_book();
                self.push(Event::SimBook(r));
            }
            Req::Dial(n) => {
                self.fast = true;
                let r = self.at(&format!("ATD{n};"), 20000, None);
                if let Err(e) = r {
                    self.push(Event::Done(0, false, format!("dial: {e}")));
                }
                self.poll_calls();
                self.fast = true;
            }
            Req::Answer => self.answer(),
            Req::Hangup => {
                let _ = self.at("ATH", 5000, None);
                self.poll_calls();
            }
            Req::SmsList => {
                // one read serves every request queued meanwhile
                self.pending.retain(|r| !matches!(r, Req::SmsList));
                let l = self.sms_list();
                self.push(Event::Sms(l.unwrap_or_default()));
            }
            Req::SmsSend(num, text) => {
                let r = self.sms_send(&num, &text);
                self.push(Event::SmsSent(r.is_ok(), r.err().unwrap_or_default()));
            }
            Req::Fast(f) => self.fast = f,
        }
    }
}

/// Canned modem for PC tests.
#[derive(Default)]
struct Fake {
    call: Option<(Call, Instant)>,
    /// a second call: dialling 0001 gives an active call with one waiting
    second: Option<Call>,
    sent: Vec<Sms>,
}
impl Fake {
    fn run(mut self, sh: Arc<Mutex<Shared>>, rx: Receiver<Req>, data: std::path::PathBuf) {
        {
            let mut s = sh.lock().unwrap();
            s.status = Status { up: true, csq: Some(24), oper: "Vodafone EG".into(), act: Some(3), creg: Some(1), cgreg: Some(1), cgatt: Some(true), sim: Some(true), apn: "internet.vodafone.net".into() };
        }
        let inbox = vec![
            Sms { idx: 1, mine: false, num: "+201001234567".into(), date: "26/11/14,13:58".into(), text: "Are you coming tonight?".into() },
            Sms { idx: 2, mine: true, num: "+201001234567".into(), date: "26/11/14,14:01".into(), text: "Yes, around 8".into() },
            Sms { idx: 3, mine: false, num: "+201001234567".into(), date: "26/11/14,14:02".into(), text: "Great, see you then".into() },
            Sms { idx: 4, mine: false, num: "+20225551234".into(), date: "26/11/14,09:12".into(), text: "Your parcel arrives Sunday".into() },
            Sms { idx: 5, mine: false, num: "+201112223334".into(), date: "26/11/14,15:20".into(), text: "السلام عليكم، هتيجي النهارده الساعة 8؟".into() },
            Sms { idx: 6, mine: true, num: "+201112223334".into(), date: "26/11/14,15:22".into(), text: "أيوه إن شاء الله، هكلمك على WhatsApp".into() },
        ];
        loop {
            while let Ok(r) = rx.recv_timeout(Duration::from_millis(200)) {
                let mut s = sh.lock().unwrap();
                match r {
                    Req::Raw(id, c, _) if c.starts_with("AT+CHLD=") => {
                        // 2: swap (the waiting one answers), 1: end the active, 0: end held/waiting
                        let a = &c[8..];
                        let mut all: Vec<Call> = self.call.iter().map(|c| c.0.clone()).chain(self.second.clone()).collect();
                        match a {
                            "2" => all.iter_mut().for_each(|k| k.stat = if k.stat == 0 { 1 } else { 0 }),
                            "1" => {
                                all.retain(|k| k.stat != 0);
                                all.iter_mut().for_each(|k| k.stat = 0);
                            }
                            "0" => all.retain(|k| k.stat == 0),
                            "3" => all.iter_mut().for_each(|k| k.stat = 0),
                            _ => {}
                        }
                        self.call = all.first().cloned().map(|k| (k, Instant::now()));
                        self.second = all.get(1).cloned();
                        s.events.push(Event::Done(id, true, String::new()));
                    }
                    Req::Raw(id, c, _) if c == "AT+SSAM?" => s.events.push(Event::Done(id, true, "+SSAM: 0".into())),
                    Req::Raw(id, c, _) => s.events.push(Event::Done(id, true, format!("(fake) {c}"))),
                    Req::Dial(n) if n == "0001" => {
                        self.call = Some((Call { idx: 1, incoming: false, stat: 0, num: "+201001234567".into() }, Instant::now()));
                        self.second = Some(Call { idx: 2, incoming: true, stat: 5, num: "0225551234".into() });
                    }
                    Req::SimBook => s.events.push(Event::SimBook(Ok(vec![("Sim Person".into(), "+201000000001".into()), ("Another".into(), "0100000002".into())]))),
                    // dialling 0000 fakes an incoming call (screenshots of the ringing screen)
                    Req::Dial(n) if n == "0000" => self.call = Some((Call { idx: 1, incoming: true, stat: 4, num: "+201001234567".into() }, Instant::now())),
                    Req::Dial(n) => self.call = Some((Call { idx: 1, incoming: false, stat: 2, num: n }, Instant::now())),
                    Req::Answer => {
                        if let Some((c, _)) = &mut self.call {
                            c.stat = 0;
                        }
                    }
                    Req::Hangup => {
                        self.call = None;
                        self.second = None;
                    }
                    Req::SmsList => {
                        let mut l = inbox.clone();
                        l.extend(self.sent.iter().cloned());
                        s.events.push(Event::Sms(l));
                    }
                    Req::SmsSend(num, text) => {
                        self.sent.push(Sms { idx: 10 + self.sent.len() as u32, mine: true, num, date: crate::clock_str("%y/%m/%d,%H:%M:%S"), text });
                        s.events.push(Event::SmsSent(true, String::new()));
                    }
                    Req::Fast(_) => {}
                }
            }
            // `touch <data>/fake-ring`: a call comes in (PC tests: asleep, locked, in an app)
            if std::fs::remove_file(data.join("fake-ring")).is_ok() {
                self.call = Some((Call { idx: 1, incoming: true, stat: 4, num: "+201001234567".into() }, Instant::now()));
            }
            if let Some((c, at)) = &mut self.call {
                if c.stat == 2 && at.elapsed() > Duration::from_secs(2) {
                    c.stat = 0;
                }
            }
            sh.lock().unwrap().calls = self.call.iter().map(|c| c.0.clone()).chain(self.second.clone()).collect();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn store_roundtrip() {
        let p = std::env::temp_dir().join(format!("wtui-sms-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let a = Sms { idx: 0, mine: false, num: "+20100".into(), date: "26/11/15,01:00".into(), text: "two\nlines\twith \\ tab".into() };
        let b = Sms { idx: 0, mine: true, num: "+20100".into(), date: "26/11/15,01:01".into(), text: "ok".into() };
        store_add(&p, &[], &[a.clone(), b.clone()]).unwrap();
        // the same message again (a SIM delete that failed) is not added twice
        store_add(&p, &store_load(&p), &[a.clone()]).unwrap();
        let l = store_load(&p);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].text, a.text);
        assert!(!l[0].mine && l[1].mine);
        assert_eq!((l[0].idx, l[1].idx), (1, 2));
        let _ = std::fs::remove_file(&p);
    }

    /// A stand-in for mocord's AT server: one client, commands answered in
    /// order, each after its delay. `script` maps a command prefix to
    /// (delay ms, answer); each entry is used once, unknown commands answer
    /// OK. Returns the address and the lines received.
    fn server(script: Vec<(&'static str, u64, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let log = Arc::new(Mutex::new(Vec::new()));
        let log2 = log.clone();
        std::thread::spawn(move || {
            let Ok((c, _)) = l.accept() else { return };
            let mut w = c.try_clone().unwrap();
            let mut r = BufReader::new(c);
            let mut used = vec![false; script.len()];
            let mut line = String::new();
            while r.read_line(&mut line).map(|n| n > 0).unwrap_or(false) {
                let cmd = line.trim_end_matches(['\r', '\n']).to_string();
                line.clear();
                log2.lock().unwrap().push(cmd.clone());
                let k = script.iter().enumerate().position(|(i, s)| !used[i] && cmd.starts_with(s.0));
                let (ms, ans) = match k {
                    Some(i) => {
                        used[i] = true;
                        (script[i].1, script[i].2)
                    }
                    None => (0, "OK"),
                };
                std::thread::sleep(Duration::from_millis(ms));
                let _ = w.write_all(format!("\r\n{}\r\n", ans.replace('\n', "\r\n")).as_bytes());
            }
        });
        (addr, log)
    }
    fn worker(addr: String) -> (Worker, Sender<Req>) {
        let (tx, rx) = channel();
        let store = std::env::temp_dir().join(format!("wtui-test-{}-{}.txt", std::process::id(), addr.replace(':', "_")));
        (Worker::new(Arc::new(Mutex::new(Shared::default())), rx, addr, store), tx)
    }
    const RINGING: &str = "+CLCC: 1,1,4,0,0,\"+201001234567\",145\nOK";

    #[test]
    fn late_answer_is_not_taken_for_the_next_command() {
        let (a, _) = server(vec![("AT+CSQ", 400, "+CSQ: 20,0\nOK"), ("AT+COPS?", 0, "+COPS: 0,0,\"X\",3\nOK"), ("AT+CLCC", 0, RINGING)]);
        let (mut w, _tx) = worker(a);
        assert_eq!(w.at("AT+CSQ", 100, None), Err("timeout".into()));
        assert_eq!(w.at("AT+COPS?", 3000, None).unwrap(), vec!["+COPS: 0,0,\"X\",3".to_string()]);
        assert_eq!(w.clcc().unwrap().len(), 1);
        assert_eq!(w.stale, 0);
    }

    #[test]
    fn no_carrier_on_its_own_does_not_end_a_command() {
        let (a, _) = server(vec![("AT+CLCC", 50, "NO CARRIER\r\n\r\n+CLCC: 1,1,0,0,0,\"+2010\",145\nOK"), ("ATA", 0, "NO CARRIER")]);
        let (mut w, _tx) = worker(a);
        assert_eq!(w.clcc().unwrap()[0].stat, 0);
        assert!(w.fast);
        // for a dial or an answer it is the result
        assert_eq!(w.at("ATA", 1000, None), Err("NO CARRIER".into()));
    }

    #[test]
    fn answer_goes_before_a_long_job() {
        let (a, log) = server(vec![]);
        let (mut w, tx) = worker(a);
        tx.send(Req::SmsList).unwrap();
        tx.send(Req::Answer).unwrap();
        w.pull();
        let first = w.pending.pop_front().unwrap();
        w.handle(first); // the SMS read: the answer goes before its first command
        let l = log.lock().unwrap().clone();
        assert_eq!(l.first().map(String::as_str), Some("ATA"), "{l:?}");
        assert!(l.iter().any(|c| c == "AT+CMGF=0"), "{l:?}");
    }

    #[test]
    fn call_list_survives_a_wrong_or_empty_answer() {
        let (a, _) = server(vec![("AT+CLCC", 0, "+CSQ: 9,0\nOK"), ("AT+CLCC", 0, "OK"), ("AT+CLCC", 0, RINGING), ("AT+CLCC", 0, "OK"), ("AT+CLCC", 0, "OK")]);
        let (mut w, _tx) = worker(a);
        let ring = Call { idx: 1, incoming: true, stat: 4, num: "+201001234567".into() };
        w.sh.lock().unwrap().calls = vec![ring.clone()];
        w.poll_calls(); // an answer meant for AT+CSQ: kept
        assert_eq!(w.sh.lock().unwrap().calls, vec![ring.clone()]);
        w.poll_calls(); // empty, asked again: still ringing
        assert_eq!(w.sh.lock().unwrap().calls, vec![ring]);
        w.poll_calls(); // empty twice: gone
        assert!(w.sh.lock().unwrap().calls.is_empty());
    }

    #[test]
    fn no_modem_no_calls() {
        let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
        let (mut w, _tx) = worker(free);
        w.sh.lock().unwrap().calls = vec![Call { idx: 1, incoming: true, stat: 4, num: String::new() }];
        w.poll_calls();
        assert!(w.sh.lock().unwrap().calls.is_empty());
    }

    #[test]
    fn sms_text_goes_out_as_a_line() {
        let (a, log) = server(vec![("AT+CMGS=", 0, "> "), ("0011", 0, "+CMGS: 7\nOK")]);
        let (mut w, _tx) = worker(a);
        assert!(w.at("AT+CMGS=22", 2000, Some("0011000C91")).is_ok());
        assert_eq!(log.lock().unwrap().last().map(String::as_str), Some("0011000C91\x1a"));
    }

    #[test]
    fn ucs2_numbers_in_the_call_list() {
        let c = parse_clcc(&["+CLCC: 1,1,4,0,0,\"002B00320030\",145".into()]).unwrap();
        assert_eq!(c[0].num, "+20");
        let c = parse_clcc(&["+CLCC: 1,1,4,0,0,\"0020102991499612\",129".into()]).unwrap();
        assert_eq!(c[0].num, "0020102991499612");
        assert!(parse_clcc(&["+CSQ: 1,0".into()]).is_none());
    }
}
