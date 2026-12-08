//! The Agent's chats and the one worker thread that moves them along: send
//! (with the voice upload), retry with backoff while the network is out,
//! follow the agent's reply branch, fetch the app, and close the GitHub
//! issue of a chat the owner deleted.
//!
//! The store lives for the whole run of wtui, not for one visit to the
//! screen: a request sent just before Back still lands, a reply still
//! arrives (as a notification) and nothing is marked failed because the
//! screen went away. A request stays on the card (<data>/agent/requests.tsv)
//! in state `sending` until GitHub confirms it; a retry first asks GitHub
//! whether an earlier try got through, so a lost answer never makes a
//! second issue.

use super::fail::{self, Fail};
use super::remote::{self, Conf};
use super::voice;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

/// A request from the Terminal for one shell command (not an app) starts
/// with this; the agent answers with status `command` (PROMPT.md, "Shell
/// command requests") and its message is the command.
pub const COMMAND: &str = "Shell command:";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum St {
    /// not confirmed by GitHub yet (sending now, or waiting to try again)
    Sending,
    /// sent; nothing from the agent yet
    Sent,
    Working,
    Done,
    /// the phone could not send it or install the app
    Failed,
    /// the agent answered that it can't build it
    Declined,
}

impl St {
    /// The word on the card (requests.tsv).
    pub fn word(self) -> &'static str {
        match self {
            St::Sending => "sending",
            St::Sent => "sent",
            St::Working => "working",
            St::Done => "ready",
            St::Failed => "failed",
            St::Declined => "declined",
        }
    }
    fn of(s: &str) -> St {
        match s {
            "sending" => St::Sending,
            "sent" => St::Sent,
            "working" => St::Working,
            "ready" | "done" => St::Done,
            "declined" => St::Declined,
            _ => St::Failed,
        }
    }
    /// The status chip's word.
    pub fn chip(self) -> &'static str {
        match self {
            St::Sending => "sending",
            St::Sent => "waiting",
            St::Working => "building",
            St::Done => "done",
            St::Failed => "failed",
            St::Declined => "declined",
        }
    }
    /// The agent may still answer.
    pub fn open(self) -> bool {
        matches!(self, St::Sent | St::Working)
    }
}

#[derive(Clone, Debug)]
pub struct Req {
    pub id: String,
    pub st: St,
    /// what was typed (with a voice request: the note, often empty)
    pub text: String,
    /// seconds of voice; 0 for a typed request
    pub voice: f64,
    /// the agent's words (status.json message)
    pub msg: String,
    /// the delivered app's file name (no .wasm)
    pub app: String,
    /// session or issue link
    pub link: String,
    /// a voice request: what the agent understood, in English and Arabic
    pub heard: String,
    pub heard_ar: String,
    /// the phone's side: what it is doing, or why it failed, in words
    pub why: String,
    /// what the network or GitHub last said
    pub raw: String,
    /// unix seconds of the last change
    pub upd: u64,
    // not saved
    tries: u32,
    /// an earlier try may have reached GitHub
    maybe_sent: bool,
    next: Option<Instant>,
    inflight: bool,
    polled: Option<Instant>,
    /// reply checks failed this many times in a row
    check_fails: u32,
    /// the reply checks keep failing (the request itself is fine)
    pub check_err: String,
}

impl Req {
    fn new(id: String, text: String, voice: f64) -> Req {
        Req {
            id,
            st: St::Sending,
            text,
            voice,
            msg: String::new(),
            app: String::new(),
            link: String::new(),
            heard: String::new(),
            heard_ar: String::new(),
            why: String::new(),
            raw: String::new(),
            upd: now(),
            tries: 0,
            maybe_sent: false,
            next: None,
            inflight: false,
            polled: None,
            check_fails: 0,
            check_err: String::new(),
        }
    }
    /// A reply check's outcome. One failed check on GPRS is routine (a lost
    /// DNS answer, a slow handshake, phoned setting the link up again): it is
    /// shown only from the second in a row, so the chat does not say "reply
    /// check failed" for a blip the next check gets through.
    fn checked(&mut self, f: Option<Fail>) {
        match f {
            None => {
                self.check_fails = 0;
                self.check_err.clear();
            }
            Some(f) => {
                self.check_fails += 1;
                if self.check_fails >= 2 {
                    self.check_err = f.why;
                }
            }
        }
    }
    /// The chat's title: what the agent understood, else what was typed.
    pub fn title(&self) -> String {
        let s = if !self.heard.is_empty() {
            self.heard.clone()
        } else if !self.text.is_empty() {
            self.text.clone()
        } else if self.voice > 0.0 {
            format!("Voice request \u{b7} {:.0} s", self.voice)
        } else {
            "(empty)".into()
        };
        s.replace('\n', " ")
    }
    /// One line on where the chat is, for the list and devlink.
    pub fn line(&self) -> String {
        match self.st {
            St::Sending if self.inflight => if self.why.is_empty() { "Sending\u{2026}".into() } else { self.why.clone() },
            St::Sending => match (self.next, self.why.is_empty()) {
                (Some(t), false) => {
                    let s = t.saturating_duration_since(Instant::now()).as_secs();
                    if s == 0 { format!("{} \u{b7} trying again", self.why) } else { format!("{} \u{b7} again in {}", self.why, secs(s)) }
                }
                _ => "Waiting to send".into(),
            },
            St::Sent if self.msg.is_empty() => if self.check_err.is_empty() { "Sent \u{b7} waiting for the agent".into() } else { format!("Sent \u{b7} reply check failed: {}", self.check_err.to_lowercase()) },
            St::Failed => if self.why.is_empty() { self.msg.clone() } else { self.why.clone() },
            _ if !self.why.is_empty() && self.st == St::Working => self.why.clone(),
            _ => self.msg.clone(),
        }
        .replace('\n', " ")
    }
    /// The agent's command, once it answered a shell command request.
    pub fn command(&self) -> Option<&str> {
        (self.text.starts_with(COMMAND) && self.st == St::Done).then_some(self.msg.as_str())
    }
    /// Waiting for the network before the next try.
    pub fn waiting(&self) -> bool {
        self.st == St::Sending && !self.inflight && self.next.is_some()
    }
    /// The Retry key's word: a waiting send goes now.
    pub fn retry_word(&self) -> &'static str {
        if self.waiting() { "Try now" } else { "Retry" }
    }
    #[cfg(test)]
    pub fn for_test(id: &str) -> Req {
        Req::new(id.into(), String::new(), 0.0)
    }
    /// Retry makes sense: a send that failed for good, a send waiting for
    /// its next try (Retry = now), or an app that did not install.
    pub fn can_retry(&self) -> bool {
        match self.st {
            St::Failed => true,
            St::Sending => !self.inflight,
            _ => false,
        }
    }
    /// unix seconds the request was made (from its id, local time).
    pub fn made(&self) -> Option<(u32, u32, u32, u32, u32)> {
        let d = self.id.get(0..8)?;
        let t = self.id.get(9..15)?;
        let n = |s: &str| s.parse::<u32>().ok();
        Some((n(&d[0..4])?, n(&d[4..6])?, n(&d[6..8])?, n(&t[0..2])?, n(&t[2..4])?))
    }
}

fn secs(s: u64) -> String {
    if s < 60 { format!("{s} s") } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What happened, for the mascot, a toast or a notification.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Sent,
    Ready(String),
    /// a shell command for the Terminal
    Command(String),
    Failed(String),
    Declined(String),
}

struct Close {
    n: u64,
    done: bool,
    tries: u32,
    next: Instant,
}

struct Svc {
    data: PathBuf,
    apps: PathBuf,
    conf: Result<Conf, String>,
    reqs: Vec<Req>,
    closes: Vec<Close>,
    /// deleted while their send was in flight: close the issue it makes
    gone: Vec<(String, bool)>,
    gen: u64,
    /// false when requests.tsv could not be read nor set aside: never
    /// written over this run (apps::read_state_file)
    save_ok: bool,
    events: Vec<Event>,
    fg: Option<Instant>,
    worker: bool,
    started: Instant,
}

static SVC: OnceLock<(Mutex<Svc>, Condvar)> = OnceLock::new();

fn lock() -> Option<MutexGuard<'static, Svc>> {
    SVC.get().map(|(m, _)| m.lock().unwrap_or_else(|e| e.into_inner()))
}
fn wake() {
    if let Some((_, c)) = SVC.get() {
        c.notify_all();
    }
}

/// Load the chats (once) and start the worker when agent.conf is good.
/// Cheap after the first call.
pub fn init(data: &Path, apps: &Path) {
    let (m, _) = SVC.get_or_init(|| {
        let reqs = load(data);
        let closes = load_closes(data);
        let save_ok = reqs.is_some() || !data.join("agent/requests.tsv").exists();
        if let Some(reqs) = &reqs {
            sweep(data, reqs); // not by a list that could not be read
        }
        let reqs = reqs.unwrap_or_default();
        let s = Svc { data: data.into(), apps: apps.into(), conf: Conf::load(data), reqs, closes, gone: Vec::new(), gen: 1, save_ok, events: Vec::new(), fg: None, worker: false, started: Instant::now() };
        (Mutex::new(s), Condvar::new())
    });
    let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
    if !s.worker && s.conf.is_ok() {
        s.worker = true;
        let ok = std::thread::Builder::new().name("agent".into()).stack_size(256 << 10).spawn(worker).is_ok();
        s.worker = ok;
    }
}

/// Read agent.conf again (the Agent screen does on every visit).
pub fn reload_conf(data: &Path, apps: &Path) {
    init(data, apps);
    if let Some(mut s) = lock() {
        s.conf = Conf::load(data);
    }
    init(data, apps);
}

pub fn conf() -> Result<Conf, String> {
    lock().map_or(Err(String::new()), |s| s.conf.clone())
}

/// The chats, newest first, and a number that changes whenever they do.
pub fn snapshot() -> (u64, Vec<Req>) {
    lock().map_or((0, Vec::new()), |s| (s.gen, s.reqs.clone()))
}

pub fn generation() -> u64 {
    lock().map_or(0, |s| s.gen)
}

/// The Agent screen is open: check for replies every poll_s.
pub fn foreground() {
    let first = lock().map(|mut s| s.fg.replace(Instant::now()).is_none_or(|t| t.elapsed() > Duration::from_secs(5)));
    if first == Some(true) {
        wake();
    }
}

/// Something is being sent.
/// Requests still with the cloud agent (sending, sent, being built).
pub fn active() -> bool {
    lock().is_some_and(|s| s.reqs.iter().any(|r| matches!(r.st, St::Sending | St::Sent | St::Working)))
}

pub fn busy() -> bool {
    lock().is_some_and(|s| s.reqs.iter().any(|r| r.st == St::Sending))
}

pub fn events() -> Vec<Event> {
    lock().map_or(Vec::new(), |mut s| std::mem::take(&mut s.events))
}

/// Data came back: try waiting sends now, and check again for replies
/// whose last check failed.
pub fn nudge() {
    if let Some(mut s) = lock() {
        for r in s.reqs.iter_mut().filter(|r| r.st == St::Sending && !r.inflight) {
            r.next = None;
        }
        for r in s.reqs.iter_mut().filter(|r| r.st.open() && !r.inflight && r.check_fails > 0) {
            r.polled = None;
        }
        for c in s.closes.iter_mut() {
            c.next = Instant::now();
        }
        s.gen += 1;
    }
    wake();
}

fn new_id() -> String {
    let mut b = [0u8; 2];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = std::io::Read::read_exact(&mut f, &mut b);
    }
    format!("{}-{:02x}{:02x}", crate::clock_str("%Y%m%d-%H%M%S"), b[0], b[1])
}

/// Where a voice request's take waits (PCM) until the worker packs it.
fn take_of(data: &Path, id: &str) -> PathBuf {
    data.join(format!("agent/take-{id}.wav"))
}
/// The packed take (IMA ADPCM), kept with the chat for a retry.
pub fn voice_of(data: &Path, id: &str) -> PathBuf {
    data.join(format!("agent/voice-{id}.wav"))
}

/// Queue a request: typed text, or a voice take (PCM WAV, moved into the
/// store) with an optional typed note. Returns its id.
pub fn submit(text: &str, take: Option<(&Path, f64)>) -> Result<String, String> {
    let mut s = lock().ok_or("Agent not started")?;
    s.conf.as_ref().map_err(|e| if e.is_empty() { "Agent not set up (agent.conf)".to_string() } else { e.clone() })?;
    let id = new_id();
    let mut secs = 0.0;
    if let Some((p, n)) = take {
        let dst = take_of(&s.data, &id);
        let _ = std::fs::create_dir_all(dst.parent().unwrap_or(Path::new(".")));
        std::fs::rename(p, &dst).or_else(|_| std::fs::copy(p, &dst).map(|_| ())).map_err(|e| format!("take: {e}"))?;
        secs = n;
    }
    s.reqs.insert(0, Req::new(id.clone(), text.trim().to_string(), secs));
    s.changed();
    drop(s);
    wake();
    Ok(id)
}

/// Retry a chat: send again (same id, so no duplicate issue), try a
/// waiting send now, or fetch an app that did not install.
pub fn retry(id: &str) -> Result<(), String> {
    let mut s = lock().ok_or("Agent not started")?;
    let data = s.data.clone();
    let r = s.reqs.iter_mut().find(|r| r.id == id).ok_or("no such chat")?;
    if !r.can_retry() {
        return Err(format!("nothing to retry ({})", r.st.chip()));
    }
    if r.st == St::Failed && r.link.is_empty() {
        if r.voice > 0.0 && voice::packed_secs(&voice_of(&data, id)).is_none() && !take_of(&data, id).exists() {
            return Err("the recording is gone; speak again".into());
        }
        r.st = St::Sending;
    } else if r.st == St::Failed {
        // sent, but the app did not install: fetch it again
        r.st = St::Working;
        r.polled = None;
    }
    r.next = None;
    r.why.clear();
    r.upd = now();
    s.changed();
    drop(s);
    wake();
    Ok(())
}

/// The issue a delete closes, if any (issue mode, an issue of the
/// configured repo that this phone opened).
pub fn issue_to_close(r: &Req) -> Option<u64> {
    conf().ok()?.issue_of(&r.link)
}

/// Delete one chat (and its recording); its GitHub issue is closed in the
/// background. Returns the issue number being closed.
pub fn delete(id: &str) -> Result<Option<u64>, String> {
    let mut s = lock().ok_or("Agent not started")?;
    let i = s.reqs.iter().position(|r| r.id == id).ok_or("no such chat")?;
    let n = s.forget(i);
    s.changed();
    drop(s);
    wake();
    Ok(n)
}

/// Delete every chat; returns how many issues get closed.
pub fn clear() -> usize {
    let Some(mut s) = lock() else { return 0 };
    let mut n = 0;
    while !s.reqs.is_empty() {
        n += s.forget(0).is_some() as usize;
    }
    s.changed();
    drop(s);
    wake();
    n
}

impl Svc {
    /// The chats changed: the files are made here and written by the saver
    /// thread, so the screen (which takes this lock every frame) never
    /// waits for the card.
    fn changed(&mut self) {
        self.gen += 1;
        if self.save_ok {
            let rows: String = self.reqs.iter().map(row).collect();
            let closes: String = self.closes.iter().map(|x| format!("{} {}\n", x.n, if x.done { "done" } else { "open" })).collect();
            persist(Files { data: self.data.clone(), rows, closes });
        }
    }
    fn forget(&mut self, i: usize) -> Option<u64> {
        let r = self.reqs.remove(i);
        let _ = std::fs::remove_file(voice_of(&self.data, &r.id));
        let _ = std::fs::remove_file(take_of(&self.data, &r.id));
        if r.inflight && r.st == St::Sending {
            self.gone.push((r.id.clone(), false));
        }
        let n = self.conf.as_ref().ok()?.issue_of(&r.link)?;
        self.closes.push(Close { n, done: r.st == St::Done, tries: 0, next: Instant::now() });
        Some(n)
    }
    fn find(&mut self, id: &str) -> Option<&mut Req> {
        self.reqs.iter_mut().find(|r| r.id == id)
    }
    fn next_job(&mut self) -> Option<Job> {
        let c = self.conf.clone().ok()?;
        let now = Instant::now();
        if let Some(r) = self.reqs.iter_mut().rev().find(|r| r.st == St::Sending && !r.inflight && r.next.is_none_or(|t| t <= now)) {
            r.inflight = true;
            r.why.clear();
            self.gen += 1;
            return Some(Job::Send(c, r.clone()));
        }
        if let Some(i) = self.closes.iter().position(|x| x.next <= now) {
            let x = self.closes.remove(i);
            return Some(Job::Close(c, x));
        }
        // replies: every poll_s on screen; in the background every 90 s for
        // three hours after the last change, and not in the first minute
        // after start (the modem is busiest then)
        let fg = self.fg.is_some_and(|t| t.elapsed() < Duration::from_secs(3));
        let every = Duration::from_secs(if fg { c.poll_s } else { c.poll_s.max(90) });
        if !fg && self.started.elapsed() < Duration::from_secs(60) {
            return None;
        }
        let fresh = now_minus(3 * 3600);
        if let Some(r) = self.reqs.iter_mut().find(|r| r.st.open() && !r.inflight && (fg || r.upd >= fresh) && r.polled.is_none_or(|t| t.elapsed() >= every)) {
            r.inflight = true;
            r.polled = Some(now);
            return Some(Job::Poll(c, r.clone()));
        }
        None
    }
}

fn now_minus(s: u64) -> u64 {
    now().saturating_sub(s)
}

enum Job {
    Send(Conf, Req),
    Close(Conf, Close),
    Poll(Conf, Req),
}

fn worker() {
    let (m, cv) = SVC.get().expect("agent store");
    loop {
        let (job, data, apps) = {
            let mut s = m.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if let Some(j) = s.next_job() {
                    break (j, s.data.clone(), s.apps.clone());
                }
                // a second while sends wait (the countdown on screen), else idle
                let tick = if s.reqs.iter().any(|r| r.st == St::Sending) { 1 } else { 5 };
                s = cv.wait_timeout(s, Duration::from_secs(tick)).unwrap_or_else(|e| e.into_inner()).0;
                s.gen += s.reqs.iter().any(|r| r.st == St::Sending) as u64;
            }
        };
        match job {
            Job::Send(c, r) => {
                let res = send(&c, &r, &data);
                if let Err(f) = &res {
                    eprintln!("agent: send {}: {} ({})", r.id, f.why, f.raw);
                }
                sent(&r.id, res);
            }
            Job::Close(c, mut x) => {
                let res = remote::close(&c, x.n, x.done);
                let Some(mut s) = lock() else { continue };
                match res {
                    Ok(()) => eprintln!("agent: closed issue #{}", x.n),
                    Err(f) if f.again && x.tries < 20 => {
                        x.tries += 1;
                        x.next = Instant::now() + Duration::from_secs(fail::backoff(x.tries, &f));
                        s.closes.push(x);
                    }
                    Err(f) => eprintln!("agent: issue #{} not closed: {}", x.n, f.raw),
                }
                s.changed(); // written off the lock
            }
            Job::Poll(c, r) => {
                let out = poll(&c, &r, &apps);
                polled(&r.id, out);
            }
        }
    }
}

/// Set the in-flight request's progress line.
fn progress(id: &str, why: String) {
    if let Some(mut s) = lock() {
        if let Some(r) = s.find(id) {
            r.why = why;
        }
        s.gen += 1;
    }
}

fn send(c: &Conf, r: &Req, data: &Path) -> Result<String, Fail> {
    let voice = if r.voice > 0.0 {
        let packed = voice_of(data, &r.id);
        let wav = match voice::packed(&packed) {
            Some(w) => w,
            // the take is already packed (and levelled) by the recorder
            None if voice::packed(&take_of(data, &r.id)).is_some() => {
                let take = take_of(data, &r.id);
                let w = voice::packed(&take).unwrap_or_default();
                let _ = std::fs::rename(&take, &packed);
                w
            }
            // a PCM take from an older build
            None => {
                let take = take_of(data, &r.id);
                let mut pcm = voice::read_pcm(&take).map_err(|e| Fail { raw: e, ..Fail::local("The recording is gone; speak again") })?;
                voice::normalize(&mut pcm);
                let w = voice::adpcm_wav(&pcm, voice::RATE);
                let tmp = packed.with_extension("part");
                if std::fs::write(&tmp, &w).and_then(|_| std::fs::rename(&tmp, &packed)).is_ok() {
                    let _ = std::fs::remove_file(&take);
                }
                w
            }
        };
        let kb = wav.len().div_ceil(1024);
        if !(r.tries > 0 && remote::voice_there(c, &r.id)?) {
            progress(&r.id, format!("Uploading voice \u{b7} {kb} KB"));
            let t0 = Instant::now();
            voice::upload(c, &r.id, &wav)?;
            eprintln!("agent: voice {}: {kb} KB up in {:.1} s", r.id, t0.elapsed().as_secs_f32());
        }
        Some((voice::branch(&r.id), r.voice))
    } else {
        None
    };
    if r.maybe_sent {
        progress(&r.id, "Checking an earlier try".into());
        if let Some(link) = remote::find_sent(c, &r.id)? {
            return Ok(link);
        }
    }
    progress(&r.id, "Asking the agent".into());
    remote::send(c, &r.id, &r.text, voice.as_ref())
}

fn sent(id: &str, res: Result<String, Fail>) {
    let Some(mut s) = lock() else { return };
    if let Some(i) = s.gone.iter().position(|g| g.0 == id) {
        // deleted while sending: close what it opened
        s.gone.remove(i);
        if let (Ok(link), Ok(c)) = (&res, &s.conf) {
            if let Some(n) = c.issue_of(link) {
                s.closes.push(Close { n, done: false, tries: 0, next: Instant::now() });
            }
        }
        s.changed();
        return;
    }
    let Some(r) = s.find(id) else { return };
    r.inflight = false;
    r.upd = now();
    let ev = match res {
        Ok(link) => {
            r.st = St::Sent;
            r.link = link;
            r.why.clear();
            r.raw.clear();
            r.tries = 0;
            r.polled = Some(Instant::now());
            Some(Event::Sent)
        }
        Err(f) => {
            r.tries += 1;
            r.raw = f.raw.clone();
            r.why = f.why.clone();
            r.maybe_sent |= !f.before;
            if f.again {
                r.next = Some(Instant::now() + Duration::from_secs(fail::backoff(r.tries, &f)));
                None
            } else {
                r.st = St::Failed;
                Some(Event::Failed(f.why))
            }
        }
    };
    s.events.extend(ev);
    s.changed();
}

enum Polled {
    Nothing,
    Err(Fail),
    Got(remote::Status, Option<Result<String, Fail>>),
}

fn poll(c: &Conf, r: &Req, apps: &Path) -> Polled {
    match remote::status(c, &r.id) {
        Ok(None) => Polled::Nothing,
        Err(f) => Polled::Err(f),
        Ok(Some(st)) => {
            let got = (st.state == "done").then(|| remote::deliver(c, &r.id, &st.file, apps));
            Polled::Got(st, got)
        }
    }
}

fn polled(id: &str, out: Polled) {
    let Some(mut s) = lock() else { return };
    let Some(r) = s.find(id) else { return };
    r.inflight = false;
    let before = (r.st, r.msg.clone(), r.why.clone(), r.check_err.clone());
    let mut ev = None;
    match out {
        Polled::Nothing => r.checked(None),
        // the request is fine; only this check failed
        Polled::Err(f) => r.checked(Some(f)),
        Polled::Got(st, got) => {
            r.checked(None);
            if !st.en.is_empty() {
                r.heard = st.en;
            }
            if !st.ar.is_empty() {
                r.heard_ar = st.ar;
            }
            if !st.message.is_empty() {
                r.msg = st.message;
            }
            match (st.state.as_str(), got) {
                ("failed", _) => {
                    r.st = St::Declined;
                    ev = Some(Event::Declined(r.msg.clone()));
                }
                ("command", _) if r.msg.is_empty() => {
                    r.st = St::Declined;
                    r.msg = "The agent sent no command".into();
                    ev = Some(Event::Declined(r.msg.clone()));
                }
                ("command", _) => {
                    r.st = St::Done;
                    r.why.clear();
                    ev = Some(Event::Command(r.msg.clone()));
                }
                (_, Some(Ok(name))) => {
                    r.st = St::Done;
                    r.app = name.clone();
                    r.why.clear();
                    ev = Some(Event::Ready(name));
                }
                // the download broke: keep following, fetch it next time
                (_, Some(Err(f))) if f.again => {
                    r.st = St::Working;
                    r.why = format!("App built \u{b7} {}", f.why.to_lowercase());
                    r.raw = f.raw;
                }
                (_, Some(Err(f))) => {
                    r.st = St::Failed;
                    r.why = f.why.clone();
                    r.raw = f.raw;
                    ev = Some(Event::Failed(f.why));
                }
                _ => r.st = St::Working,
            }
        }
    }
    if (r.st, &r.msg, &r.why) != (before.0, &before.1, &before.2) {
        r.upd = now();
    }
    let changed = (r.st, &r.msg, &r.why, &r.check_err) != (before.0, &before.1, &before.2, &before.3);
    s.events.extend(ev);
    if changed {
        s.changed();
    }
}

// ---------------------------------------------------------------- the card

fn clean(s: &str) -> String {
    s.replace('\t', " ").replace('\n', "\\n")
}
fn unclean(s: &str) -> String {
    s.replace("\\n", "\n")
}

/// requests.tsv: id state app link text msg heard heard_ar voice why raw upd.
/// Rows from before 2026-11-18 have the first eight, with a voice request's
/// length in its text ("voice · 13 s · note") and the phone's error in msg.
fn parse_row(l: &str) -> Option<Req> {
    let f: Vec<&str> = l.split('\t').collect();
    if f.len() < 6 || f[0].is_empty() {
        return None;
    }
    let g = |i: usize| f.get(i).map(|s| unclean(s)).unwrap_or_default();
    let mut r = Req::new(f[0].into(), g(4), 0.0);
    r.st = St::of(f[1]);
    r.app = g(2);
    r.link = g(3);
    r.msg = g(5);
    r.heard = g(6);
    r.heard_ar = g(7);
    if f.len() >= 12 {
        r.voice = f[8].parse().unwrap_or(0.0);
        r.why = g(9);
        r.raw = g(10);
        r.upd = f[11].parse().unwrap_or(0);
    } else {
        // an older row
        if let Some(rest) = r.text.strip_prefix("voice \u{b7} ") {
            let (n, note) = rest.split_once(" s").unwrap_or((rest, ""));
            r.voice = n.trim().parse().unwrap_or(1.0);
            r.text = note.trim_start_matches(" \u{b7} ").trim().to_string();
        }
        r.upd = 0;
        if r.msg.starts_with("sent; waiting") || r.msg.starts_with("voice up") || r.msg.starts_with("(check failed") {
            // the phone's own progress words, not the agent's
            r.msg.clear();
        }
        if r.st == St::Failed {
            let m = std::mem::take(&mut r.msg);
            if let Some(d) = m.strip_prefix("delivery: ") {
                r.why = "The app did not install".into();
                r.raw = d.into();
            } else if r.link.is_empty() {
                r.why = if m.is_empty() || m.starts_with("not sent") {
                    "Not sent (interrupted)".into()
                } else {
                    // "issue: HTTP 401 Bad credentials" or a transport error
                    match m.split("HTTP ").nth(1).and_then(|s| s.get(0..3)?.parse::<u16>().ok()) {
                        Some(code) => fail::http("", code, "").why,
                        None => fail::net(&m).why,
                    }
                };
                r.raw = m;
            } else {
                // sent, and the agent answered it can't
                r.st = St::Declined;
                r.msg = m;
            }
        }
    }
    if r.st == St::Sending {
        // cut off mid-send: it may have reached GitHub
        r.maybe_sent = true;
        r.tries = 1;
    }
    Some(r)
}

/// The chats; None when the file is there but could not be read.
fn load(data: &Path) -> Option<Vec<Req>> {
    Some(super::super::read_state_file(&data.join("agent/requests.tsv"))?.lines().filter_map(parse_row).collect())
}

fn row(r: &Req) -> String {
    format!(
        "{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
        r.id,
        r.st.word(),
        clean(&r.app),
        clean(&r.link),
        clean(&r.text),
        clean(&r.msg),
        clean(&r.heard),
        clean(&r.heard_ar),
        r.voice,
        clean(&r.why),
        clean(&r.raw),
        r.upd
    )
}

/// What [`Svc::changed`] writes.
struct Files {
    data: PathBuf,
    rows: String,
    closes: String,
}

/// Hand the files to the saver thread (started on first use); the newest
/// of several waiting is the one written. Written here if no thread starts.
fn persist(f: Files) {
    use std::sync::mpsc::{channel, Sender};
    static SAVER: OnceLock<Option<Mutex<Sender<Files>>>> = OnceLock::new();
    let tx = SAVER.get_or_init(|| {
        let (tx, rx) = channel::<Files>();
        let t = std::thread::Builder::new().name("agent-save".into()).stack_size(64 << 10).spawn(move || {
            while let Ok(mut f) = rx.recv() {
                while let Ok(n) = rx.try_recv() {
                    f = n;
                }
                write_files(&f);
            }
        });
        t.ok().map(|_| Mutex::new(tx))
    });
    match tx {
        Some(tx) => {
            if let Err(e) = tx.lock().unwrap_or_else(|e| e.into_inner()).send(f) {
                write_files(&e.0);
            }
        }
        None => write_files(&f),
    }
}

fn write_files(f: &Files) {
    let d = f.data.join("agent");
    let _ = std::fs::create_dir_all(&d);
    let tmp = d.join("requests.tsv.part");
    if std::fs::write(&tmp, &f.rows).is_ok() {
        let _ = std::fs::rename(tmp, d.join("requests.tsv"));
    }
    let p = d.join("closes.txt");
    if f.closes.is_empty() {
        let _ = std::fs::remove_file(p);
    } else {
        let _ = std::fs::write(p, &f.closes);
    }
}

fn load_closes(data: &Path) -> Vec<Close> {
    super::super::read_state_file(&data.join("agent/closes.txt"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (n, d) = l.split_once(' ')?;
            Some(Close { n: n.parse().ok()?, done: d == "done", tries: 0, next: Instant::now() })
        })
        .collect()
}

/// Remove recordings no chat refers to (older builds made a new copy on
/// every Retry).
fn sweep(data: &Path, reqs: &[Req]) {
    let Ok(rd) = std::fs::read_dir(data.join("agent")) else { return };
    for e in rd.flatten() {
        let n = e.file_name().to_string_lossy().into_owned();
        let id = n.strip_prefix("voice-").or_else(|| n.strip_prefix("take-")).and_then(|x| x.strip_suffix(".wav"));
        if let Some(id) = id {
            if id != "take" && !reqs.iter().any(|r| r.id == id) {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unreadable_chats_are_kept_and_not_swept() {
        let d = std::env::temp_dir().join(format!("wtui-agent-bad-{}", std::process::id()));
        std::fs::create_dir_all(d.join("agent/requests.tsv")).unwrap(); // a directory: read fails
        assert!(load(&d).is_none());
        assert!(d.join("agent/requests.tsv.bad").is_dir());
        // a missing file is no chats, and bytes that are not UTF-8 still read
        assert_eq!(load(&d).map(|v| v.len()), Some(0));
        std::fs::write(d.join("agent/requests.tsv"), b"20261116-1\tdone\t\t\thi \xff\t\t\t\t0\t\t\t0\n").unwrap();
        assert_eq!(load(&d).map(|v| v.len()), Some(1));
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn old_rows_read_honestly() {
        let r = parse_row("20261116-233803-669d\tfailed\t\t\tvoice \u{b7} 13 s\tapi.github.com: failed to lookup address information: Temporary failure in name resolution\t\t").unwrap();
        assert_eq!((r.st, r.voice, r.text.as_str()), (St::Failed, 13.0, ""));
        assert!(r.why.contains("DNS") && r.raw.contains("lookup"), "{r:?}");
        assert!(r.can_retry());
        let r = parse_row("20261115-204633-0789\tfailed\t\thttps://github.com/o/r/issues/58\tvoice \u{b7} 9 s \u{b7} a note\tApps here can't decode video.\tMake the video player\t").unwrap();
        assert_eq!((r.st, r.text.as_str(), r.msg.as_str()), (St::Declined, "a note", "Apps here can't decode video."));
        assert!(!r.can_retry());
        let r = parse_row("20261115-211110-00c1\tready\taudiobook\thttps://github.com/o/r/issues/59\tplay books\tAudiobook player\t\t").unwrap();
        assert_eq!((r.st, r.voice, r.app.as_str()), (St::Done, 0.0, "audiobook"));
        // cut off while sending: sent again, after checking GitHub first
        let r = parse_row("20261118-101010-abcd\tsending\t\t\thello\t\t\t").unwrap();
        assert!(r.st == St::Sending && r.maybe_sent);
    }

    #[test]
    fn rows_round_trip() {
        let mut r = Req::new("20261118-101010-abcd".into(), "two\nlines\twith tab".into(), 12.0);
        r.st = St::Working;
        r.heard_ar = "\u{0627}\u{0639}\u{0645}\u{0644}".into();
        r.why = "App built".into();
        let back = parse_row(row(&r).trim_end_matches('\n')).unwrap();
        assert_eq!((back.st, back.voice, back.text.as_str(), back.heard_ar.as_str(), back.why.as_str()), (St::Working, 12.0, "two\nlines with tab", r.heard_ar.as_str(), "App built"));
        assert_eq!(back.made(), Some((2026, 11, 18, 10, 10)));
    }

    #[test]
    fn lines_say_where_it_is() {
        let mut r = Req::new("x".into(), "t".into(), 0.0);
        r.why = "No data connection".into();
        r.next = Some(Instant::now() + Duration::from_secs(75));
        assert!(r.line().starts_with("No data connection \u{b7} again in 1:1"), "{}", r.line());
        r.st = St::Sent;
        assert_eq!(r.line(), "Sent \u{b7} waiting for the agent");
        r.check_err = "Can't look up GitHub (DNS)".into();
        assert!(r.line().contains("(dns)"), "{}", r.line());
    }

    #[test]
    fn one_failed_reply_check_is_not_shown() {
        let mut r = Req::new("x".into(), "t".into(), 0.0);
        r.st = St::Sent;
        r.checked(Some(Fail::no_data()));
        assert_eq!(r.line(), "Sent \u{b7} waiting for the agent");
        r.checked(Some(Fail::no_data()));
        assert!(r.line().contains("reply check failed: no data connection"), "{}", r.line());
        // one good check clears it, and the count starts again
        r.checked(None);
        r.checked(Some(Fail::no_data()));
        assert_eq!(r.line(), "Sent \u{b7} waiting for the agent");
    }

    #[test]
    fn a_command_answer_is_only_a_command_when_done() {
        let mut r = Req::new("x".into(), format!("{COMMAND} biggest files"), 0.0);
        r.msg = "du -a /sdcard | sort -n | tail".into();
        r.st = St::Working;
        assert_eq!(r.command(), None);
        r.st = St::Done;
        assert_eq!(r.command(), Some("du -a /sdcard | sort -n | tail"));
        // an app request's message is never taken as a command
        let mut a = Req::new("y".into(), "a stopwatch".into(), 0.0);
        a.st = St::Done;
        a.msg = "Stopwatch: OK starts".into();
        assert_eq!(a.command(), None);
    }
}
