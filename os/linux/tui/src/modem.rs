//! The modem, on its own thread: AT over TCP 127.0.0.1:4750 (mocord's AT
//! server, see os/linux/modem). The interface never waits for the modem: it
//! reads the latest snapshot and sends requests; answers come back as events.
//! `--fake` replaces the server with canned answers for PC tests.
//!
//! Dual SIM (docs/modem.md): mocord sends a client's commands to the
//! SIM it picked with `!sim:N` (0 = SIM 1, 1 = SIM 2). The worker keeps one
//! connection and switches it before each command whose SIM differs. SIM 1's
//! state is `Shared::status`, SIM 2's `Shared::status2` (polled only while
//! SIM 2 is on in Settings). Unsolicited lines (RING, +CMTI) carry no SIM, so
//! the call list and the messages are read from both SIMs.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn new_wake_fd() -> Option<Arc<OwnedFd>> {
    let fd = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
    if fd < 0 { None } else { Some(Arc::new(unsafe { OwnedFd::from_raw_fd(fd) })) }
}

#[derive(Clone, Debug, Default, PartialEq)]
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
    /// 0 = SIM 1, 1 = SIM 2
    pub sim: u8,
    pub idx: u8,
    pub incoming: bool,
    /// 0 active 1 held 2 dialling 3 alerting 4 incoming 5 waiting
    pub stat: u8,
    pub num: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sms {
    #[allow(dead_code)]
    pub idx: u32,
    pub mine: bool,
    pub num: String,
    pub date: String,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// The answer to a `Req::Raw` (id, ok, text).
    Done(u32, bool, String),
    Sms(Vec<Sms>),
    SmsSent(bool, String),
    /// the SIM phonebook: (name, number)
    SimBook(Result<Vec<(String, String)>, String>),
    NewSms,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Req {
    /// an AT command for SIM 1 (call control: for the SIM of the call)
    Raw(u32, String, u64),
    /// an AT command for SIM n (0 = SIM 1, 1 = SIM 2)
    RawOn(u8, u32, String, u64),
    /// read every SIM phonebook entry
    SimBook,
    /// dial on SIM n (the interface picks it: apps/simcards.rs)
    DialOn(u8, String),
    Answer,
    Hangup,
    SmsList,
    SmsSend(String, String),
    SmsSendOn(u8, String, String),
    /// poll the call list every second (during calls)
    Fast(bool),
}
/// AT commands that control a call (they go to the SIM of the call)
fn is_call_at(c: &str) -> bool {
    const CALL_AT: [&str; 5] = ["AT+CHLD", "AT+VTS", "AT+SSAM", "AT+CMUT", "AT+CLVL"];
    CALL_AT.iter().any(|p| c.starts_with(p))
}
impl Req {
    /// Call control: runs before anything else waiting (Worker::urgent).
    fn is_call(&self) -> bool {
        match self {
            Req::Answer | Req::Hangup | Req::DialOn(..) | Req::Fast(_) => true,
            Req::Raw(_, c, _) | Req::RawOn(_, _, c, _) => is_call_at(c),
            _ => false,
        }
    }
}

/// Which SIMs are used for what (Settings > SIM cards), set by the interface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SimUse {
    /// SIM 2 on: polled, its calls and messages read
    pub sim2: bool,
    /// default SIM for messages sent without one (devlink, quick replies):
    /// 0 SIM 1, 1 SIM 2, 2 ask each time (= SIM 1 here)
    pub sms: u8,
}
impl Default for SimUse {
    fn default() -> Self {
        SimUse { sim2: true, sms: 0 }
    }
}
impl SimUse {
    /// The SIM a request without one goes to: SIM 2 only when it is the
    /// default and ready ("ask" here means SIM 1: the interface asks first).
    pub fn pick(&self, pref: u8, s2: &Status) -> u8 {
        if pref == 1 && self.sim2 && s2.sim == Some(true) {
            1
        } else {
            0
        }
    }
}

#[derive(Default)]
pub struct Shared {
    pub status: Status,
    /// SIM 2 (default: never seen, `up` false)
    pub status2: Status,
    pub sims: SimUse,
    pub calls: Vec<Call>,
    pub events: Vec<Event>,
    /// screen is blanked: back off background AT polling (URCs still wake immediately)
    pub asleep: bool,
    /// eventfd signaled on new events / call changes so sleeping UI poll() wakes immediately
    wake: Option<Arc<OwnedFd>>,
}
impl Shared {
    fn signal(&self) {
        if let Some(fd) = &self.wake {
            let one = 1u64.to_ne_bytes();
            let _ = unsafe { libc::write(fd.as_raw_fd(), one.as_ptr().cast(), one.len()) };
        }
    }
}

#[derive(Clone)]
pub struct Modem {
    pub sh: Arc<Mutex<Shared>>,
    tx: Sender<Req>,
}

impl Modem {
    pub fn start(fake: bool, data: std::path::PathBuf) -> Modem {
        let mut init = Shared::default();
        init.wake = new_wake_fd();
        let sh = Arc::new(Mutex::new(init));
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
    /// Pollable fd signaled whenever the worker posts an event or call-list change.
    pub fn wake_fd(&self) -> Option<i32> {
        self.sh.lock().unwrap().wake.as_ref().map(|f| f.as_raw_fd())
    }
    /// Drain pending wakeups after `poll()` returns.
    pub fn drain_wake(&self) {
        if let Some(fd) = self.wake_fd() {
            let mut buf = [0u8; 8];
            let _ = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        }
    }
    /// A modem without a worker, for a card app (apphost): its requests come
    /// out of the receiver (they go to the core, which owns mocord's one AT
    /// client slot) and its snapshot is what the core last sent (`mirror`).
    pub fn proxy() -> (Modem, Receiver<Req>) {
        let (tx, rx) = channel();
        (Modem { sh: Arc::new(Mutex::new(Shared::default())), tx }, rx)
    }
    /// Set the snapshot of a proxy (apphost, from ipc::ToApp::Status).
    pub fn mirror(&self, status: Status, status2: Status, calls: Vec<Call>) {
        let mut s = self.sh.lock().unwrap();
        s.status = status;
        s.status2 = status2;
        s.calls = calls;
    }
    pub fn send(&self, r: Req) {
        let _ = self.tx.send(r);
    }
    pub fn status(&self) -> Status {
        self.sh.lock().unwrap().status.clone()
    }
    /// SIM 2's state; `sim == Some(true)` when a card is there and ready.
    pub fn status2(&self) -> Status {
        self.sh.lock().unwrap().status2.clone()
    }
    /// Settings > SIM cards changed (or at start)
    pub fn set_sims(&self, u: SimUse) {
        self.sh.lock().unwrap().sims = u;
    }
    /// Screen sleep state: back off background AT polling while blanked.
    pub fn set_asleep(&self, asleep: bool) {
        self.sh.lock().unwrap().asleep = asleep;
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
            Some(Call { sim: 0, idx: f.first()?.parse().ok()?, incoming: f.get(1)? == &"1", stat: f.get(2)?.parse().ok()?, num })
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
    /// the SIM this connection sends to now (mocord: !sim:N), and the one
    /// the command being run is for
    cur: u8,
    want: u8,
    last_status2: Instant,
    /// AT+COPS=3,0 (operator as a name) was sent on this connection
    cops_fmt: bool,
}

/// The phone's message store: one message per line, oldest first,
/// "in|out <TAB> number <TAB> date <TAB> text" (text with \\, \n, \t escaped).
fn store_load(p: &std::path::Path) -> Vec<Sms> {
    let txt = crate::cardq::read_to_string(p).unwrap_or_default();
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
/// Append messages to the store through cardq (fsynced). Ok only when they
/// are on the card, so a SIM copy can be deleted after; while a call holds
/// the queue they are in RAM only (and in `store_load`): `WouldBlock`, the
/// SIM keeps its copy and a later poll, after the call, finds them stored.
fn store_add(p: &std::path::Path, have: &[Sms], add: &[Sms]) -> std::io::Result<()> {
    let mut out = String::new();
    for m in add {
        if have.iter().any(|h| h.mine == m.mine && h.num == m.num && h.date == m.date && h.text == m.text) {
            continue; // already moved (a delete that did not happen)
        }
        out += &format!("{}\t{}\t{}\t{}\n", if m.mine { "out" } else { "in" }, esc(&m.num), esc(&m.date), esc(&m.text));
    }
    if !out.is_empty() {
        crate::cardq::append(p, out, crate::cardq::When::Now)?;
    }
    if crate::cardq::pending(p) {
        return Err(std::io::ErrorKind::WouldBlock.into());
    }
    Ok(())
}

const FINAL: [&str; 6] = ["OK", "ERROR", "NO CARRIER", "BUSY", "NO ANSWER", "NO DIALTONE"];
/// mocord stops waiting for an answer after 60 s (serve_entry)
const STALE_FORGET: Duration = Duration::from_secs(70);
/// Cap unread bytes without a newline in `Worker::buf` so a runaway/corrupted
/// stream cannot grow memory without bound.
const MAX_BUF: usize = 64 * 1024;

impl Worker {
    fn new(sh: Arc<Mutex<Shared>>, rx: Receiver<Req>, addr: String, store: std::path::PathBuf) -> Worker {
        let long_ago = Instant::now() - Duration::from_secs(60);
        Worker { sh, rx, addr, conn: None, buf: Vec::new(), pending: Default::default(), stale: 0, stale_at: long_ago, nested: false, last_calls: long_ago, fast: false, mref: 0, store, cur: 0, want: 0, last_status2: long_ago, cops_fmt: false }
    }
    fn connect(&mut self) -> bool {
        if self.conn.is_none() {
            let a = self.addr.parse().ok();
            if let Some(Ok(c)) = a.map(|a| TcpStream::connect_timeout(&a, Duration::from_millis(500))) {
                let _ = c.set_nodelay(true);
                self.conn = Some(c);
                self.buf.clear();
                // a new connection owes us nothing, and starts on SIM 1
                self.stale = 0;
                self.cur = 0;
                self.cops_fmt = false;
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
                if self.buf.len() + n > MAX_BUF {
                    self.buf.clear();
                    self.conn = None;
                    return false;
                }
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
            let mut s = self.sh.lock().unwrap();
            s.events.push(Event::NewSms);
            s.signal();
        }
        if l.starts_with("RING") || l.starts_with("+CRING") || l.starts_with("+CLIP") || l == "NO CARRIER" {
            self.fast = true;
            self.sh.lock().unwrap().signal();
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
        Self::call_result_ends(cmd) && FINAL.contains(&l)
    }
    /// Commands after which stock's audio stack takes the codec: dial, answer.
    fn opens_voice(cmd: &str) -> bool {
        cmd.starts_with("ATD") || cmd.starts_with("ATA")
    }
    /// Commands a call result (NO CARRIER, BUSY ...) ends: dial, answer, hold/swap.
    fn call_result_ends(cmd: &str) -> bool {
        cmd.starts_with("ATD") || cmd.starts_with("ATA") || cmd.starts_with("AT+CHLD")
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
        let want = self.want;
        // one call-list poll per turn: while the modem does not answer, a
        // poll that times out must not starve the request that called us
        let mut polled = false;
        loop {
            self.pull();
            if let Some(i) = self.pending.iter().position(Req::is_call) {
                let r = self.pending.remove(i).unwrap();
                self.handle(r);
                continue;
            }
            if !polled && self.fast && self.last_calls.elapsed() >= Duration::from_millis(900) {
                polled = true;
                self.poll_calls();
                continue;
            }
            break;
        }
        self.want = want;
        self.nested = false;
    }
    /// Point the connection at `sim` (mocord's `!sim:N`, answered at once
    /// with "! sim: N"). Lines that come meanwhile are unsolicited or late.
    fn select(&mut self, sim: u8) -> bool {
        if self.cur == sim {
            return true;
        }
        let ok = self.conn.as_mut().map(|c| c.write_all(format!("!sim:{sim}\r\n").as_bytes()).is_ok()).unwrap_or(false);
        if !ok {
            self.conn = None;
            return false;
        }
        let want = format!("! sim: {sim}");
        let end = Instant::now() + Duration::from_millis(2000);
        loop {
            while let Some(l) = self.line() {
                if l == want {
                    self.cur = sim;
                    return true;
                }
                if l.starts_with("! ") {
                    return false; // an older mocord: "! bad command"
                }
                if self.stale > 0 && Self::is_final("", &l) {
                    self.stale -= 1;
                } else if !l.is_empty() {
                    self.urc(&l);
                }
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                // mocord may still apply the switch later, and SIM 1's
                // commands would then go to SIM 2: start a new connection
                // (it starts on SIM 1)
                self.conn = None;
                return false;
            }
            if self.conn.is_none() {
                return false;
            }
            self.fill(left);
        }
    }
    /// Run `f` with its commands going to `sim`.
    fn on<T>(&mut self, sim: u8, f: impl FnOnce(&mut Self) -> T) -> T {
        let was = std::mem::replace(&mut self.want, sim);
        let r = f(self);
        self.want = was;
        r
    }
    fn sim2_ready(&self) -> bool {
        let s = self.sh.lock().unwrap();
        s.sims.sim2 && s.status2.sim == Some(true)
    }
    /// The SIM that call control (answer, hold, DTMF) is for: the ringing
    /// call's when `ringing`, else the active one's, else the held one's, else SIM 1.
    fn call_sim(&self, ringing: bool) -> u8 {
        let s = self.sh.lock().unwrap();
        let pick = |st: &[u8]| s.calls.iter().find(|c| st.contains(&c.stat)).map(|c| c.sim);
        if ringing { pick(&[4, 5]) } else { None }.or_else(|| pick(&[0, 2, 3])).or_else(|| pick(&[1])).unwrap_or(0)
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
        let sim = self.want;
        self.urgent();
        if !self.connect() {
            return Err("modem not running".into());
        }
        self.drain_idle();
        if !self.select(sim) {
            return Err(if self.conn.is_some() { "this modem has one SIM channel".into() } else { "modem closed".into() });
        }
        if Self::opens_voice(cmd) {
            // stock opens its voice path on this: our sounds let go of the codec first
            crate::audio::call_audio(true);
        }
        let ok = self.conn.as_mut().map(|c| c.write_all(format!("{cmd}\r\n").as_bytes()).is_ok()).unwrap_or(false);
        if !ok {
            self.conn = None;
            return Err("modem closed".into());
        }
        let end = Instant::now() + Duration::from_millis(timeout_ms);
        let mut out = Vec::new();
        let mut sent_text = false;
        let mut ate_stale = false;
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
                        ate_stale = true;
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
                // The count of late answers is only right while each one
                // still comes. It is wrong when this command timed out while
                // one was still owed or after taking a final for one (mocord
                // gave up after 60 s and never sent it: we just took our own
                // answer for it), and a call command's late result (NO
                // CARRIER, BUSY ...) looks like a hang-up. Then every later
                // command would drop its own answer and time out. A new
                // connection owes nothing; mocord drops the old answers.
                if self.stale > 0 || ate_stale || Self::call_result_ends(cmd) || prompt_text.is_some() {
                    self.conn = None;
                    self.stale = 0;
                    return Err("timeout".into());
                }
                self.stale_at = Instant::now();
                self.stale = 1;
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

    /// SIM 2's state: whether a card answers, then its network. Every 12 s,
    /// only while SIM 2 is on in Settings; every 2 minutes while slot 2 is
    /// empty (a card put in shows up within 2 minutes).
    fn refresh2(&mut self) {
        if !self.sh.lock().unwrap().sims.sim2 {
            self.sh.lock().unwrap().status2 = Status::default();
            return;
        }
        let every = if self.sh.lock().unwrap().status2.sim == Some(false) { 120 } else { 12 };
        if self.last_status2.elapsed() < Duration::from_secs(every) {
            return;
        }
        self.last_status2 = Instant::now();
        let s = self.on(1, |w| {
            let mut s = Status { up: w.connect(), ..Default::default() };
            if !s.up {
                return s;
            }
            // no card: "+CME ERROR: 10" (not inserted) or 14 (the slot never answered)
            s.sim = match w.at("AT+CPIN?", 3000, None) {
                Ok(l) => Some(l.iter().any(|l| l.contains("READY"))),
                Err(e) if e.starts_with("+CME ERROR") => Some(false),
                Err(_) => None,
            };
            if s.sim == Some(true) {
                s.csq = w.first("AT+CSQ", "+CSQ:").and_then(|v| v.split(',').next()?.trim().parse().ok());
                if let Some(v) = w.first("AT+COPS?", "+COPS:") {
                    s.oper = quoted(&v, 0).unwrap_or("").to_string();
                    s.act = v.rsplit(',').next().filter(|t| !t.contains('"')).and_then(|t| t.trim().parse().ok());
                }
                s.creg = w.first("AT+CREG?", "+CREG:").and_then(|v| v.split(',').nth(1)?.trim().parse().ok());
            }
            s.up = w.conn.is_some();
            s
        });
        self.sh.lock().unwrap().status2 = s;
    }

    fn refresh(&mut self) {
        let mut s = Status { up: self.connect(), ..Default::default() };
        if s.up {
            s.csq = self.first("AT+CSQ", "+CSQ:").and_then(|v| v.split(',').next()?.trim().parse().ok());
            if let Some(v) = self.first("AT+COPS?", "+COPS:") {
                let name = quoted(&v, 0).unwrap_or("").to_string();
                // AT+COPS= is the network-selection command: sent once per
                // connection, not on every poll. While stock kept answering
                // the number ("60202"), the old code sent it every 6 s for
                // good; if stock's ATC takes it as a new selection, that
                // is a registration (and data) drop every 6 s.
                let numeric = name.chars().next().is_some_and(|c| c.is_ascii_digit());
                if numeric && !std::mem::replace(&mut self.cops_fmt, true) && self.at("AT+COPS=3,0", 2000, None).is_ok() {
                    s.oper = self.first("AT+COPS?", "+COPS:").and_then(|v| quoted(&v, 0).map(String::from)).unwrap_or(name);
                } else {
                    s.oper = name;
                }
                s.act = v.rsplit(',').next().filter(|t| !t.contains('"')).and_then(|t| t.trim().parse().ok());
            }
            s.creg = self.first("AT+CREG?", "+CREG:").and_then(|v| v.split(',').nth(1)?.trim().parse().ok());
            s.cgreg = self.first("AT+CGREG?", "+CGREG:").and_then(|v| v.split(',').nth(1)?.trim().parse().ok());
            if s.act == Some(7) || !matches!(s.cgreg, Some(1) | Some(5)) {
                if let Some(cereg) = self.first("AT+CEREG?", "+CEREG:").and_then(|v| v.split(',').nth(1)?.trim().parse().ok()) {
                    if s.act == Some(7) || matches!(cereg, 1 | 5) {
                        s.cgreg = Some(cereg);
                    }
                }
            }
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
                    Self::gate_audio(&[]);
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
        Self::gate_audio(&calls);
        let mut s = self.sh.lock().unwrap();
        if s.calls != calls {
            s.calls = calls;
            s.signal();
        }
    }
    /// Stock owns the codec while a call is dialled, up or held, and it is
    /// ours again once every call has ended (crate::audio::call_audio). A
    /// call that only rings changes nothing: it rings through our sound,
    /// and from an ATA on it is stock's until the answer gives up.
    fn gate_audio(calls: &[Call]) {
        if calls.iter().any(|c| c.stat <= 3) {
            crate::audio::call_audio(true);
        } else if calls.is_empty() {
            crate::audio::call_audio(false);
        }
    }
    /// The calls of both SIMs (SIM 2 only when it is ready).
    fn clcc(&mut self) -> Result<Vec<Call>, String> {
        let mut all = self.clcc_on(0)?;
        if self.sim2_ready() {
            // SIM 2 failing must not hide SIM 1's calls
            if let Ok(c) = self.clcc_on(1) {
                all.extend(c);
            }
        }
        Ok(all)
    }
    fn clcc_on(&mut self, sim: u8) -> Result<Vec<Call>, String> {
        let lines = self.on(sim, |w| w.at("AT+CLCC", 3000, None))?;
        let mut c = parse_clcc(&lines).ok_or_else(|| "not a call list".to_string())?;
        c.iter_mut().for_each(|c| c.sim = sim);
        Ok(c)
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
                crate::sort::by_key(&mut parts, |p| p.0);
                sim.push((Vec::new(), Sms { idx, mine, num, date, text: parts.into_iter().map(|p| p.1).collect() }));
                continue;
            }
            crate::sort::by_key(&mut parts, |p| p.0);
            let idx = ids[0];
            sim.push((ids, Sms { idx, mine, num, date, text: parts.into_iter().map(|p| p.1).collect() }));
        }
        crate::sort::by_key(&mut sim, |m| m.1.idx);
        let have = store_load(&self.store);
        let moving: Vec<Sms> = sim.iter().filter(|m| !m.0.is_empty()).map(|m| m.1.clone()).collect();
        let stored = if moving.is_empty() { Ok(()) } else { store_add(&self.store, &have, &moving) };
        let saved = stored.is_ok();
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
        // (held for a call: they are in the store's list already) else the
        // store could not be written: show the SIM's copies
        if stored.as_ref().is_err_and(|e| e.kind() != std::io::ErrorKind::WouldBlock) {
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
        let mut s = self.sh.lock().unwrap();
        s.events.push(e);
        s.signal();
    }

    fn run(mut self) {
        let mut last_status = Instant::now() - Duration::from_secs(60);
        let mut was_asleep = false;
        loop {
            // call control and the call list first, then what the person
            // asked for, then polling
            self.urgent();
            if let Some(r) = self.pending.pop_front() {
                self.handle(r);
                continue;
            }
            let (asleep, up) = {
                let s = self.sh.lock().unwrap();
                (s.asleep, s.status.up)
            };
            // On wake from sleep, refresh immediately so bars/operator are fresh
            if was_asleep && !asleep {
                last_status = Instant::now() - Duration::from_secs(60);
                self.last_calls = Instant::now() - Duration::from_secs(60);
            }
            was_asleep = asleep;
            // incoming calls also without a RING we saw (it may go to another client).
            // While asleep with no active call, RING/+CRING/+CLIP URCs wake `self.fast`
            // immediately via fill(), so periodic CLCC can back off from 2 s to 10 s.
            let calls_every = if self.fast {
                1
            } else if asleep {
                10
            } else {
                2
            };
            if self.last_calls.elapsed() >= Duration::from_secs(calls_every) {
                self.poll_calls();
            }
            let every = if !up {
                if asleep { 10 } else { 3 }
            } else if asleep {
                60
            } else {
                6
            };
            if last_status.elapsed() >= Duration::from_secs(every) {
                last_status = Instant::now();
                self.refresh();
                self.refresh2();
            }
            // unsolicited lines, and wait a little for requests.
            // While asleep and idle, wait longer in fill() (500 ms) + rx (500 ms)
            // instead of waking 12x/sec; RING/+CMTI arrive on TCP immediately.
            let wait_ms = if asleep && !self.fast { 500 } else { 60 };
            if self.conn.is_some() {
                self.fill(Duration::from_millis(wait_ms));
                self.drain_idle();
            }
            if let Ok(r) = self.rx.recv_timeout(Duration::from_millis(if asleep && !self.fast { 500 } else { 100 })) {
                self.pending.push_back(r);
            }
        }
    }

    /// Send one `!cmd` line to mocord's serve thread and read its `! ...` reply.
    fn bang(&mut self, cmd: &str, timeout_ms: u64) -> Option<String> {
        if !self.connect() {
            return None;
        }
        let ok = self.conn.as_mut().map(|c| c.write_all(format!("{cmd}\r\n").as_bytes()).is_ok()).unwrap_or(false);
        if !ok {
            self.conn = None;
            return None;
        }
        let end = Instant::now() + Duration::from_millis(timeout_ms);
        loop {
            while let Some(l) = self.line() {
                if l.starts_with("! ") {
                    return Some(l);
                }
                if self.stale > 0 && Self::is_final("", &l) {
                    self.stale -= 1;
                } else if !l.is_empty() {
                    self.urc(&l);
                }
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() || self.conn.is_none() {
                return None;
            }
            self.fill(left);
        }
    }

    /// Answer the ringing call. ATA once more when the first try failed
    /// and the call still rings; if stock's ATC still rejects ATA (e.g.
    /// +CME ERROR: 100), fall back to mocord's direct MN connect (`!answer:SIM`).
    fn answer(&mut self) {
        let mut why = String::new();
        for _ in 0..2 {
            let sim = self.call_sim(true);
            match self.on(sim, |w| w.at("ATA", 10000, None)) {
                Ok(_) => {
                    self.poll_calls();
                    let calls = self.sh.lock().unwrap().calls.clone();
                    if !calls.iter().any(|c| c.stat == 4 || c.stat == 5) || calls.iter().any(|c| c.stat == 0) {
                        return;
                    }
                    why = "still ringing".into();
                }
                Err(e) => why = e,
            }
            crate::audio::call_audio(true);
            if let Some(r) = self.bang(&format!("!answer:{sim}"), 2000) {
                if r.starts_with("! answer: sim ") {
                    self.poll_calls();
                    let calls = self.sh.lock().unwrap().calls.clone();
                    if !calls.iter().any(|c| c.stat == 4 || c.stat == 5) || calls.iter().any(|c| c.stat == 0) {
                        return;
                    }
                }
            }
            self.poll_calls();
            let calls = self.sh.lock().unwrap().calls.clone();
            if !calls.iter().any(|c| c.stat == 4 || c.stat == 5) || calls.iter().any(|c| c.stat == 0) {
                return; // answered after all, or gone
            }
        }
        // still ringing, not answered: the ring may sound again
        if !self.sh.lock().unwrap().calls.iter().any(|c| c.stat <= 3) {
            crate::audio::call_audio(false);
        }
        self.push(Event::Done(0, false, format!("Could not answer: {why}")));
    }

    fn handle(&mut self, r: Req) {
        match r {
            Req::Raw(id, cmd, ms) => {
                let sim = if is_call_at(&cmd) { self.call_sim(false) } else { 0 };
                self.handle(Req::RawOn(sim, id, cmd, ms));
            }
            Req::RawOn(sim, id, cmd, ms) => {
                let r = self.on(sim, |w| w.at(&cmd, ms, None));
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
            Req::DialOn(sim, n) => {
                self.fast = true;
                let r = self.on(sim, |w| w.at(&format!("ATD{n};"), 20000, None));
                if let Err(e) = r {
                    self.push(Event::Done(0, false, format!("dial: {e}")));
                }
                self.poll_calls();
                self.fast = true;
            }
            Req::Answer => self.answer(),
            Req::Hangup => {
                // ATH on every SIM with a call (one can ring while the other talks)
                let mut sims: Vec<u8> = self.sh.lock().unwrap().calls.iter().map(|c| c.sim).collect();
                crate::sort::small(&mut sims);
                sims.dedup();
                if sims.is_empty() {
                    sims.push(0);
                }
                for sim in sims {
                    let _ = self.on(sim, |w| w.at("ATH", 5000, None));
                }
                self.poll_calls();
            }
            Req::SmsList => {
                // one read serves every request queued meanwhile
                self.pending.retain(|r| !matches!(r, Req::SmsList));
                // SIM 2's messages move to the phone's store first; the list is the store
                if self.sim2_ready() {
                    let _ = self.on(1, |w| w.sms_list());
                }
                let l = self.on(0, |w| w.sms_list());
                self.push(Event::Sms(l.unwrap_or_default()));
            }
            Req::SmsSend(num, text) => {
                let sim = {
                    let s = self.sh.lock().unwrap();
                    s.sims.pick(s.sims.sms, &s.status2)
                };
                self.handle(Req::SmsSendOn(sim, num, text));
            }
            Req::SmsSendOn(sim, num, text) => {
                let r = self.on(sim, |w| w.sms_send(&num, &text));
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
            // WTUI_FAKE_SIM2=1: a second SIM, ready (PC tests of the dual-SIM screens)
            if std::env::var("WTUI_FAKE_SIM2").is_ok_and(|v| v == "1") {
                s.status2 = Status { up: true, csq: Some(14), oper: "Orange EG".into(), act: Some(0), creg: Some(1), sim: Some(true), ..Default::default() };
            }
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
                    Req::DialOn(_, n) if n == "0001" => {
                        self.call = Some((Call { sim: 0, idx: 1, incoming: false, stat: 0, num: "+201001234567".into() }, Instant::now()));
                        self.second = Some(Call { sim: 1, idx: 2, incoming: true, stat: 5, num: "0225551234".into() });
                    }
                    Req::SimBook => s.events.push(Event::SimBook(Ok(vec![("Sim Person".into(), "+201000000001".into()), ("Another".into(), "0100000002".into())]))),
                    // dialling 0000 fakes an incoming call (screenshots of the ringing screen)
                    Req::DialOn(_, n) if n == "0000" => self.call = Some((Call { sim: 0, idx: 1, incoming: true, stat: 4, num: "+201001234567".into() }, Instant::now())),
                    Req::DialOn(sim, n) => self.call = Some((Call { sim, idx: 1, incoming: false, stat: 2, num: n }, Instant::now())),
                    Req::RawOn(_, id, c, _) => s.events.push(Event::Done(id, true, format!("(fake) {c}"))),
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
                    Req::SmsSend(num, text) | Req::SmsSendOn(_, num, text) => {
                        self.sent.push(Sms { idx: 10 + self.sent.len() as u32, mine: true, num, date: crate::clock_str("%y/%m/%d,%H:%M:%S"), text });
                        s.events.push(Event::SmsSent(true, String::new()));
                    }
                    Req::Fast(_) => {}
                }
            }
            // `touch <data>/fake-ring`: a call comes in (PC tests: asleep, locked, in an app)
            if std::fs::remove_file(data.join("fake-ring")).is_ok() {
                self.call = Some((Call { sim: 0, idx: 1, incoming: true, stat: 4, num: "+201001234567".into() }, Instant::now()));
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

    /// A stand-in for mocord's AT server: commands answered in order, each
    /// after its delay. `script` maps a command prefix to (delay ms, answer);
    /// each entry is used once, unknown commands answer OK, an empty answer
    /// is never sent (mocord gave up). Each connection is served on its own;
    /// a closed one's answers are lost, as in mocord. Returns the address
    /// and the lines received (from every connection, `#N` marks the Nth
    /// new one after the first).
    fn server(script: Vec<(&'static str, u64, &'static str)>) -> (String, Arc<Mutex<Vec<String>>>) {
        use std::io::{BufRead, BufReader};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        let log = Arc::new(Mutex::new(Vec::new()));
        let log2 = log.clone();
        let used = Arc::new(Mutex::new(vec![false; script.len()]));
        let script = Arc::new(script);
        std::thread::spawn(move || {
            for (n, c) in l.incoming().enumerate() {
                let Ok(c) = c else { return };
                if n > 0 {
                    log2.lock().unwrap().push(format!("#{n}"));
                }
                let (log2, used, script) = (log2.clone(), used.clone(), script.clone());
                std::thread::spawn(move || {
                    let mut w = c.try_clone().unwrap();
                    let mut r = BufReader::new(c);
                    let mut line = String::new();
                    while r.read_line(&mut line).map(|n| n > 0).unwrap_or(false) {
                        let cmd = line.trim_end_matches(['\r', '\n']).to_string();
                        line.clear();
                        log2.lock().unwrap().push(cmd.clone());
                        let (ms, ans) = {
                            let mut used = used.lock().unwrap();
                            match script.iter().enumerate().position(|(i, s)| !used[i] && cmd.starts_with(s.0)) {
                                Some(i) => {
                                    used[i] = true;
                                    (script[i].1, script[i].2)
                                }
                                None => (0, "OK"),
                            }
                        };
                        std::thread::sleep(Duration::from_millis(ms));
                        if !ans.is_empty() {
                            let _ = w.write_all(format!("\r\n{}\r\n", ans.replace('\n', "\r\n")).as_bytes());
                        }
                    }
                });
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
    fn an_answer_that_never_comes_does_not_eat_every_later_one() {
        // AT+CSQ is never answered (mocord gave up after 60 s), so the next
        // command's own OK is taken for its late one and it times out too:
        // the connection starts over, and the call list comes through again
        let (a, log) = server(vec![("AT+CSQ", 0, ""), ("AT+COPS?", 0, "+COPS: 0,0,\"X\",3\nOK"), ("AT+CLCC", 0, RINGING)]);
        let (mut w, _tx) = worker(a);
        assert_eq!(w.at("AT+CSQ", 100, None), Err("timeout".into()));
        assert!(w.conn.is_some());
        assert_eq!(w.at("AT+COPS?", 200, None), Err("timeout".into()));
        assert!(w.conn.is_none());
        assert_eq!(w.stale, 0);
        assert_eq!(w.clcc().unwrap().len(), 1);
        assert_eq!(log.lock().unwrap().clone(), vec!["AT+CSQ", "AT+COPS?", "#1", "AT+CLCC"]);
    }

    #[test]
    fn a_late_call_result_does_not_eat_the_next_answer() {
        // ATA times out; its NO CARRIER comes late and is no OK
        let (a, _) = server(vec![("ATA", 300, "NO CARRIER"), ("AT+CLCC", 0, RINGING)]);
        let (mut w, _tx) = worker(a);
        assert_eq!(w.at("ATA", 100, None), Err("timeout".into()));
        assert!(w.conn.is_none());
        assert_eq!(w.clcc().unwrap().len(), 1);
    }

    #[test]
    fn a_sim_switch_that_timed_out_starts_over_on_sim_1() {
        let (a, log) = server(vec![("!sim:1", 2500, "! sim: 1"), ("AT+CLCC", 0, RINGING)]);
        let (mut w, _tx) = worker(a);
        assert!(w.on(1, |w| w.at("AT+CSQ", 1000, None)).is_err());
        assert!(w.conn.is_none());
        // SIM 1's command goes on a new connection, without a switch
        let c = w.clcc_on(0).unwrap();
        assert_eq!((c.len(), c[0].sim), (1, 0));
        assert_eq!(log.lock().unwrap().clone(), vec!["!sim:1", "#1", "AT+CLCC"]);
    }

    #[test]
    fn a_sim2_error_keeps_sim1_calls() {
        let (a, _) = server(vec![("AT+CLCC", 0, RINGING), ("!sim:1", 0, "! sim: 1"), ("AT+CLCC", 0, "ERROR")]);
        let (mut w, _tx) = worker(a);
        ready2(&w);
        let c = w.clcc().unwrap();
        assert_eq!((c.len(), c[0].sim), (1, 0));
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
        let ring = Call { sim: 0, idx: 1, incoming: true, stat: 4, num: "+201001234567".into() };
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
        w.sh.lock().unwrap().calls = vec![Call { sim: 0, idx: 1, incoming: true, stat: 4, num: String::new() }];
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

    fn ready2(w: &Worker) {
        let mut s = w.sh.lock().unwrap();
        s.sims = SimUse { sim2: true, sms: 1 };
        s.status2.sim = Some(true);
    }

    #[test]
    fn calls_of_both_sims_carry_their_sim() {
        let (a, log) = server(vec![("AT+CLCC", 0, "OK"), ("!sim:1", 0, "! sim: 1"), ("AT+CLCC", 0, RINGING)]);
        let (mut w, _tx) = worker(a);
        ready2(&w);
        let c = w.clcc().unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].sim, 1);
        assert_eq!(log.lock().unwrap().clone(), vec!["AT+CLCC", "!sim:1", "AT+CLCC"]);
        // answering goes to the ringing SIM, without switching again
        w.sh.lock().unwrap().calls = c;
        w.answer();
        assert_eq!(log.lock().unwrap()[3], "ATA");
    }

    #[test]
    fn default_sim_and_back() {
        let (a, log) = server(vec![("!sim:1", 0, "! sim: 1"), ("!sim:0", 0, "! sim: 0"), ("!sim:1", 0, "! sim: 1"), ("!sim:0", 0, "! sim: 0")]);
        let (mut w, _tx) = worker(a);
        ready2(&w);
        w.handle(Req::SmsSend("123".into(), "hi".into()));
        // a plain command goes to SIM 1 again
        w.handle(Req::Raw(1, "AT+CSQ".into(), 1000));
        let l = log.lock().unwrap().clone();
        // the SIM each command went to: the last !sim before it
        let sim_of = |cmd: &str| {
            let i = l.iter().position(|c| c == cmd).unwrap();
            l[..i].iter().rev().find(|c| c.starts_with("!sim:")).cloned().unwrap_or("!sim:0".into())
        };
        assert_eq!(sim_of("AT+CMGF=0"), "!sim:1", "{l:?}");
        assert_eq!(sim_of("AT+CSQ"), "!sim:0", "{l:?}");
    }

    #[test]
    fn an_old_mocord_does_not_get_sim2_commands() {
        let (a, log) = server(vec![("!sim:1", 0, "! bad command")]);
        let (mut w, _tx) = worker(a);
        assert!(w.on(1, |w| w.at("ATD123;", 1000, None)).is_err());
        assert!(!log.lock().unwrap().iter().any(|c| c.starts_with("ATD")));
    }

    #[test]
    fn sim2_off_is_never_asked() {
        let (a, log) = server(vec![]);
        let (mut w, _tx) = worker(a);
        w.sh.lock().unwrap().sims.sim2 = false;
        w.refresh2();
        w.handle(Req::SmsSend("1".into(), "x".into()));
        assert!(!log.lock().unwrap().iter().any(|c| c.starts_with('!')));
    }

    #[test]
    fn ucs2_numbers_in_the_call_list() {
        let c = parse_clcc(&["+CLCC: 1,1,4,0,0,\"002B00320030\",145".into()]).unwrap();
        assert_eq!(c[0].num, "+20");
        let c = parse_clcc(&["+CLCC: 1,1,4,0,0,\"0020102991499612\",129".into()]).unwrap();
        assert_eq!(c[0].num, "0020102991499612");
        assert!(parse_clcc(&["+CSQ: 1,0".into()]).is_none());
    }

    #[test]
    fn sms_prompt_timeout_reconnects_instead_of_leaving_stale() {
        // AT+CMGS times out waiting for `> `; connection must be dropped (not stale=1)
        // so a late `> ` prompt never eats the next AT command as SMS text.
        let (a, log) = server(vec![("AT+CMGS=", 400, "> "), ("AT+CLCC", 0, RINGING)]);
        let (mut w, _tx) = worker(a);
        assert_eq!(w.at("AT+CMGS=22", 100, Some("0011000C91")), Err("timeout".into()));
        assert!(w.conn.is_none());
        assert_eq!(w.stale, 0);
        assert_eq!(w.clcc().unwrap().len(), 1);
        assert_eq!(log.lock().unwrap().clone(), vec!["AT+CMGS=22", "#1", "AT+CLCC"]);
    }

    #[test]
    fn worker_buf_is_capped_against_non_newline_flood() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap().to_string();
        std::thread::spawn(move || {
            if let Ok((mut c, _)) = l.accept() {
                let chunk = [b'X'; 4096];
                for _ in 0..((MAX_BUF / chunk.len()) + 4) {
                    if c.write_all(&chunk).is_err() {
                        break;
                    }
                }
            }
        });
        let (mut w, _tx) = worker(addr);
        assert!(w.connect());
        while w.conn.is_some() {
            w.fill(Duration::from_millis(200));
            assert!(w.buf.len() <= MAX_BUF, "buf exceeded MAX_BUF: {}", w.buf.len());
        }
        assert!(w.buf.is_empty());
    }

    #[test]
    fn answer_falls_back_to_mocord_bang_answer_on_cme_error_100() {
        let (a, log) = server(vec![
            ("ATA", 0, "+CME ERROR: 100"),
            ("!answer:0", 0, "! answer: sim 0 call 0 -> 0"),
            ("AT+CLCC", 0, "+CLCC: 1,1,0,0,0,\"01080674182\",129\nOK"),
        ]);
        let (mut w, _tx) = worker(a);
        w.sh.lock().unwrap().calls = vec![Call { sim: 0, idx: 1, incoming: true, stat: 4, num: "01080674182".into() }];
        w.answer();
        let calls = w.sh.lock().unwrap().calls.clone();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].stat, 0);
        assert!(w.sh.lock().unwrap().events.is_empty());
        assert_eq!(log.lock().unwrap().clone(), vec!["ATA", "!answer:0", "AT+CLCC"]);
    }

    #[test]
    fn refresh_falls_back_to_cereg_on_lte() {
        let (a, _) = server(vec![
            ("AT+CSQ", 0, "+CSQ: 22,0\nOK"),
            ("AT+COPS?", 0, "+COPS: 0,0,\"Vodafone\",7\nOK"),
            ("AT+CREG?", 0, "+CREG: 2,0\nOK"),
            ("AT+CGREG?", 0, "+CGREG: 2,0\nOK"),
            ("AT+CEREG?", 0, "+CEREG: 2,1,\"3B10\",\"04D8B53E\",7\nOK"),
            ("AT+CGATT?", 0, "+CGATT: 1\nOK"),
            ("AT+CPIN?", 0, "+CPIN: READY\nOK"),
            ("AT+CGDCONT?", 0, "+CGDCONT: 1,\"IP\",\"internet.vodafone.net\"\nOK"),
        ]);
        let (mut w, _tx) = worker(a);
        w.refresh();
        let st = w.sh.lock().unwrap().status.clone();
        assert_eq!(st.act, Some(7));
        assert_eq!(st.cgreg, Some(1));
        assert_eq!(st.radio(), "LTE");
    }

    #[test]
    fn wake_fd_signals_on_urc_and_call_change() {
        let (a, _) = server(vec![("AT+CLCC", 0, RINGING)]);
        let (mut w, _tx) = worker(a);
        w.sh.lock().unwrap().wake = new_wake_fd();
        let fd = w.sh.lock().unwrap().wake.as_ref().unwrap().as_raw_fd();
        let readable = |fd: i32| {
            let mut p = libc::pollfd { fd, events: libc::POLLIN, revents: 0 };
            unsafe { libc::poll(&mut p, 1, 0) > 0 && (p.revents & libc::POLLIN) != 0 }
        };
        assert!(!readable(fd));
        w.urc("RING");
        assert!(readable(fd));
        let mut buf = [0u8; 8];
        let _ = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        assert!(!readable(fd));
        w.poll_calls();
        assert!(readable(fd));
    }
}
