//! The one request thread of the Claude app and the state the screen polls.
//! Same shape as `agent/store.rs`: a worker with a small stack, a mutex and a
//! generation counter that changes whenever something the screen shows does.
//!
//! Flaky GPRS (design 4.5): wait for a default route (`net::data_route`, up
//! to 2 min), retry by itself only what cannot have cost a reply (a failure
//! before any response head, 429/5xx), never after a reply started: the API
//! cannot resume, a retry would pay for the prompt and the answer twice.

use super::api::{self, Ev, Sse, Stop};
use super::conf::Conf;
use super::store::{self, Line, Store};
use crate::apps::agent::fail::{self, Fail};
use crate::net::{self, Head};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub enum Phase {
    Idle,
    /// no default route yet
    Waiting,
    /// the request is going out (or waiting to go again); `try_n` 0 is the first
    Sending { kb: u32, try_n: u8 },
    Thinking,
    Writing,
    Done,
    /// the connection dropped after the reply began: Retry or Keep
    Interrupted,
    Failed(Fail),
}

impl Phase {
    /// A request is in flight.
    pub fn busy(&self) -> bool {
        matches!(self, Phase::Waiting | Phase::Sending { .. } | Phase::Thinking | Phase::Writing)
    }
}

#[derive(Clone, Debug)]
pub struct Live {
    /// the conversation id (set by `send`, also for a new one)
    pub conv: String,
    pub phase: Phase,
    /// the reply as far as it came (empty after a refusal)
    pub text: String,
    /// the model that answers (differs from claude.conf when a fallback ran)
    pub model: String,
    /// changes whenever anything here does
    pub gen: u64,
    /// why a Done reply ended: end_turn, max_tokens ("cut short"), refusal, cut (Stop pressed), ...
    pub stop: String,
    /// while an automatic retry waits: why the last try failed, and when the next one goes
    pub again: Option<(String, Instant)>,
}

impl Live {
    fn idle(gen: u64) -> Live {
        Live { conv: String::new(), phase: Phase::Idle, text: String::new(), model: String::new(), gen, stop: String::new(), again: None }
    }
}

/// Waits; tests shorten them.
#[derive(Clone)]
pub struct Timing {
    /// before the n-th automatic retry of a 429 / 5xx (the retry-after header wins when longer)
    pub http: [Duration; 3],
    /// before the n-th retry of a failure before any response
    pub net: [Duration; 3],
    pub route_wait: Duration,
    pub check_route: bool,
}

impl Default for Timing {
    fn default() -> Timing {
        let s = Duration::from_secs;
        Timing { http: [s(5), s(15), s(45)], net: [s(3), s(10), s(30)], route_wait: s(120), check_route: true }
    }
}

/// A retry-after longer than this is left to the user's Retry.
const MAX_AUTO_WAIT: u64 = 120;

struct State {
    live: Live,
    /// a job waits for the thread
    job: bool,
    /// `begin` is preparing one (the card is touched outside the lock)
    claimed: bool,
}

struct Shared {
    m: Mutex<State>,
    cv: Condvar,
    stop: AtomicBool,
    data: PathBuf,
    timing: Timing,
    waker: Mutex<Option<Box<dyn Fn() + Send>>>,
}

#[derive(Clone)]
pub struct Worker(Arc<Shared>);

impl Shared {
    fn st(&self) -> MutexGuard<'_, State> {
        self.m.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn upd(&self, f: impl FnOnce(&mut Live)) {
        let mut s = self.st();
        f(&mut s.live);
        s.live.gen += 1;
    }
    fn wake(&self) {
        if let Some(w) = self.waker.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            w();
        }
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    /// Sleep `d` in slices; false when Stop was pressed meanwhile.
    fn nap(&self, d: Duration) -> bool {
        let end = Instant::now() + d;
        while Instant::now() < end {
            if self.stopped() {
                return false;
            }
            std::thread::sleep(end.saturating_duration_since(Instant::now()).min(Duration::from_millis(100)));
        }
        !self.stopped()
    }
}

fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Worker {
    pub fn new(data: &Path, timing: Timing) -> Worker {
        let live = Live::idle(1);
        let sh = Arc::new(Shared { m: Mutex::new(State { live, job: false, claimed: false }), cv: Condvar::new(), stop: AtomicBool::new(false), data: data.into(), timing, waker: Mutex::new(None) });
        let t = sh.clone();
        if std::thread::Builder::new().name("claude".into()).stack_size(256 << 10).spawn(move || thread(t)).is_err() {
            eprintln!("claude: no worker thread");
        }
        Worker(sh)
    }

    /// Called (from the worker thread) when the screen should redraw: new
    /// text at most five times a second, and at every phase change. Unused
    /// while the app runs in the core: the chat polls the generation on the
    /// 4 Hz tick instead.
    #[allow(dead_code)]
    pub fn set_waker(&self, f: impl Fn() + Send + 'static) {
        *self.0.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(Box::new(f));
    }

    pub fn snapshot(&self) -> Live {
        self.0.st().live.clone()
    }

    pub fn generation(&self) -> u64 {
        self.0.st().live.gen
    }

    /// Send a user turn. `conv` empty starts a new conversation. Returns the
    /// conversation id. Err (in words): no or bad claude.conf, a reply in
    /// flight, nothing typed, the card.
    pub fn send(&self, conv: &str, text: &str) -> Result<String, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("Nothing to send".into());
        }
        Conf::load(&self.0.data)?;
        self.begin(conv, |store, id| store.append(id, &Line::user(text, now())))
    }

    /// Ask again from the conversation's last user turn (after a failure or an
    /// interruption; the user line is already stored).
    pub fn retry(&self) -> Result<(), String> {
        let conv = self.0.st().live.conv.clone();
        self.retry_in(&conv)
    }

    /// `retry` for conversation `conv` (a chat opened again later).
    pub fn retry_in(&self, conv: &str) -> Result<(), String> {
        Conf::load(&self.0.data)?;
        self.begin(conv, |store, id| if store.load(id).last().is_some_and(|l| l.r == "u") { Ok(()) } else { Err("Nothing to retry".into()) }).map(|_| ())
    }

    fn begin(&self, conv: &str, prep: impl FnOnce(&Store, &str) -> Result<(), String>) -> Result<String, String> {
        let sh = &self.0;
        {
            let mut s = sh.st();
            if s.live.phase.busy() || s.job || s.claimed {
                return Err("Claude is still answering".into());
            }
            s.claimed = true;
        }
        let store = Store::open(&sh.data);
        let id = if conv.is_empty() { store.create(now()) } else { Ok(conv.to_string()) };
        let res = id.and_then(|id| prep(&store, &id).map(|_| id));
        let mut s = sh.st();
        match res {
            Ok(id) => {
                sh.stop.store(false, Ordering::Relaxed);
                s.claimed = false;
                s.job = true;
                s.live = Live { conv: id.clone(), phase: Phase::Sending { kb: 0, try_n: 0 }, ..Live::idle(s.live.gen + 1) };
                drop(s);
                sh.cv.notify_all();
                sh.wake();
                Ok(id)
            }
            Err(e) => {
                s.claimed = false;
                Err(e)
            }
        }
    }

    /// Stop pressed: what arrived is kept as a cut-short answer.
    pub fn stop(&self) {
        if self.0.st().live.phase.busy() {
            self.0.stop.store(true, Ordering::Relaxed);
        }
    }

    /// After "Connection lost": store the part that came as the answer.
    pub fn keep(&self) {
        let s = self.snapshot();
        if s.phase != Phase::Interrupted || s.text.is_empty() {
            return;
        }
        let _ = Store::open(&self.0.data).append(&s.conv, &Line::assistant(&s.text, now(), "interrupted", &s.model));
        self.0.upd(|l| {
            l.phase = Phase::Done;
            l.stop = "interrupted".into();
        });
        self.0.wake();
    }
}

// ---- the thread ---------------------------------------------------------

fn thread(sh: Arc<Shared>) {
    loop {
        let conv = {
            let mut s = sh.st();
            while !s.job {
                s = sh.cv.wait(s).unwrap_or_else(|e| e.into_inner());
            }
            s.job = false; // the phase says "busy" from here to the end
            s.live.conv.clone()
        };
        run(&sh, &conv);
        sh.wake();
    }
}

/// How one attempt ended.
enum Out {
    Complete(Stop),
    /// Stop pressed
    Stopped,
    /// the reply began and the stream broke
    Cut(String),
    NoRoute,
    /// an error status (or an in-stream error before any text)
    Http(Fail, u16),
    /// failed before any response head
    Net(Fail),
}

fn run(sh: &Shared, conv: &str) {
    let conf = match Conf::load(&sh.data) {
        Ok(c) => c,
        Err(e) => return failed(sh, "", Fail::local(&e)),
    };
    let store = Store::open(&sh.data);
    let lines = store.load(conv);
    let mut budget = conf.history_kb * 1024;
    let (mut http_tries, mut net_tries, mut halved) = (0usize, 0usize, false);
    loop {
        let body = match api::body(&conf, &store::history(&lines, budget)) {
            Ok(b) => b,
            Err(e) => return failed(sh, &conf.api_key, Fail::local(&e)),
        };
        let try_n = (http_tries + net_tries) as u8;
        let out = attempt(sh, &conf, body.as_bytes(), try_n);
        let (f, delay) = match out {
            Out::Complete(stop) => return finish(sh, &store, conv, stop),
            Out::Stopped => return finish_cut(sh, &store, conv),
            Out::Cut(why) => {
                eprintln!("claude: connection lost mid-reply: {}", redact(&why, &conf.api_key));
                return sh.upd(|l| l.phase = if l.text.is_empty() { Phase::Failed(Fail { why: "Connection lost".into(), raw: redact(&why, &conf.api_key), again: true, wait: 0, before: false }) } else { Phase::Interrupted });
            }
            Out::NoRoute => return failed(sh, &conf.api_key, Fail::no_data()),
            Out::Http(_, 413) if !halved => {
                halved = true;
                budget /= 2;
                continue;
            }
            Out::Http(f, _) => {
                let d = (f.again && http_tries < 3 && f.wait <= MAX_AUTO_WAIT).then(|| sh.timing.http[http_tries].max(Duration::from_secs(f.wait)));
                http_tries += 1;
                (f, d)
            }
            Out::Net(f) => {
                let d = (f.again && net_tries < 3).then(|| sh.timing.net[net_tries]);
                net_tries += 1;
                (f, d)
            }
        };
        let Some(delay) = delay else { return failed(sh, &conf.api_key, f) };
        eprintln!("claude: {} ({}), again in {} s", f.why, redact(&f.raw, &conf.api_key), delay.as_secs());
        sh.upd(|l| {
            l.phase = Phase::Sending { kb: (body.len() / 1024).max(1) as u32, try_n: try_n + 1 };
            l.again = Some((f.why.clone(), Instant::now() + delay));
        });
        sh.wake();
        if !sh.nap(delay) {
            return finish_cut(sh, &store, conv);
        }
    }
}

fn attempt(sh: &Shared, conf: &Conf, body: &[u8], try_n: u8) -> Out {
    if sh.timing.check_route && !net::data_route() {
        sh.upd(|l| {
            l.phase = Phase::Waiting;
            l.again = None;
        });
        sh.wake();
        let end = Instant::now() + sh.timing.route_wait;
        while !net::data_route() {
            if Instant::now() >= end {
                return Out::NoRoute;
            }
            if !sh.nap(Duration::from_secs(1)) {
                return Out::Stopped;
            }
        }
    }
    sh.upd(|l| {
        l.phase = Phase::Sending { kb: (body.len() / 1024).max(1) as u32, try_n };
        l.text.clear();
        l.again = None;
    });
    sh.wake();

    let mut sse = Sse::default();
    let mut text = String::new();
    let (mut stop, mut ended, mut err_ev): (Option<Stop>, bool, Option<(String, String)>) = (None, false, None);
    let mut errbody: Vec<u8> = Vec::new();
    let mut last_wake: Option<Instant> = None;
    let res = net::stream("POST", &api::url(conf), &api::headers(conf), body, &mut |h: &Head, d: &[u8]| {
        if sh.stopped() {
            return false;
        }
        if !(200..300).contains(&h.code) {
            errbody.extend_from_slice(d);
            return true;
        }
        for ev in sse.feed(d) {
            match ev {
                Ev::Start { model } => sh.upd(|l| l.model = model),
                Ev::Block { .. } | Ev::Thinking => {
                    if text.is_empty() {
                        sh.upd(|l| l.phase = Phase::Thinking);
                        sh.wake();
                    }
                }
                Ev::Text(t) => {
                    text.push_str(&t);
                    let t = text.clone();
                    sh.upd(|l| {
                        l.phase = Phase::Writing;
                        l.text = t;
                    });
                    if last_wake.is_none_or(|t| t.elapsed() >= Duration::from_millis(200)) {
                        last_wake = Some(Instant::now());
                        sh.wake();
                    }
                }
                Ev::Stop { reason, .. } => stop = Some(reason),
                Ev::End => ended = true,
                Ev::Error { kind, message } => err_ev = Some((kind, message)),
            }
        }
        true
    });
    let errtext = || String::from_utf8_lossy(&errbody).into_owned();
    match res {
        _ if sh.stopped() => Out::Stopped,
        Ok(h) if !(200..300).contains(&h.code) => Out::Http(api::http_fail(h.code, &errtext(), h.retry_after), h.code),
        Ok(_) => match (err_ev, stop, ended) {
            (Some((kind, msg)), _, _) if text.is_empty() => Out::Http(api::event_fail(&kind, &msg), 0),
            (Some((kind, msg)), _, _) => Out::Cut(format!("{kind}: {msg}")),
            (None, Some(s), true) => Out::Complete(s),
            // a stop reason without message_stop is still an answer
            (None, Some(s), false) if !matches!(s, Stop::Refusal) && !text.is_empty() => Out::Complete(s),
            _ => Out::Cut("the reply ended early".into()),
        },
        Err(e) => match e.head {
            Some(h) if !(200..300).contains(&h.code) => Out::Http(api::http_fail(h.code, &errtext(), h.retry_after), h.code),
            Some(_) => Out::Cut(e.msg),
            None => Out::Net(words(fail::net(&e.msg))),
        },
    }
}

/// `fail::net` words are the Agent's ("GitHub"); this is Claude's.
fn words(mut f: Fail) -> Fail {
    f.why = f.why.replace("GitHub's answer", "Claude's answer").replace("GitHub", "Claude");
    f
}

/// The key never leaves this module in a message.
fn redact(s: &str, key: &str) -> String {
    if key.is_empty() {
        s.to_string()
    } else {
        s.replace(key, "***")
    }
}

fn failed(sh: &Shared, key: &str, mut f: Fail) {
    f.why = redact(&f.why, key);
    f.raw = redact(&f.raw, key);
    eprintln!("claude: failed: {} ({})", f.why, f.raw);
    sh.upd(|l| l.phase = Phase::Failed(f));
}

fn finish(sh: &Shared, store: &Store, conv: &str, stop: Stop) {
    let s = sh.st().live.clone();
    let save = |line: Line| {
        if let Err(e) = store.append(conv, &line) {
            eprintln!("claude: {e}");
        }
    };
    match stop {
        // no partial text as an answer; the exchange stays out of later requests
        Stop::Refusal => {
            save(Line::note("Claude declined to answer that.", now(), Some("refusal")));
            sh.upd(|l| {
                l.text.clear();
                l.phase = Phase::Done;
                l.stop = "refusal".into();
            });
        }
        _ if s.text.trim().is_empty() => failed(sh, "", Fail { why: "Claude sent an empty reply".into(), raw: format!("stop_reason {}", stop.as_str()), again: true, wait: 0, before: false }),
        stop => {
            save(Line::assistant(&s.text, now(), stop.as_str(), &s.model));
            sh.upd(|l| {
                l.phase = Phase::Done;
                l.stop = stop.as_str().into();
            });
        }
    }
}

/// Stop pressed: the part that came is kept as a cut-short answer.
fn finish_cut(sh: &Shared, store: &Store, conv: &str) {
    let s = sh.st().live.clone();
    if s.text.trim().is_empty() {
        return sh.upd(|l| l.phase = Phase::Idle);
    }
    if let Err(e) = store.append(conv, &Line::assistant(&s.text, now(), "cut", &s.model)) {
        eprintln!("claude: {e}");
    }
    sh.upd(|l| {
        l.phase = Phase::Done;
        l.stop = "cut".into();
    });
}

// ---- the one worker of the process --------------------------------------

static W: OnceLock<Worker> = OnceLock::new();

/// The process's worker (started on first call).
pub fn init(data: &Path) -> &'static Worker {
    W.get_or_init(|| Worker::new(data, Timing::default()))
}

pub fn snapshot() -> Live {
    W.get().map_or(Live::idle(0), Worker::snapshot)
}
pub fn generation() -> u64 {
    W.get().map_or(0, Worker::generation)
}
pub fn send(conv: &str, text: &str) -> Result<String, String> {
    W.get().ok_or("Claude is not started")?.send(conv, text)
}
/// Retry the conversation of the last reply (the chat uses `retry_conv`).
#[allow(dead_code)]
pub fn retry() -> Result<(), String> {
    W.get().ok_or("Claude is not started")?.retry()
}
pub fn retry_conv(conv: &str) -> Result<(), String> {
    W.get().ok_or("Claude is not started")?.retry_in(conv)
}
pub fn stop() {
    if let Some(w) = W.get() {
        w.stop();
    }
}
pub fn keep() {
    if let Some(w) = W.get() {
        w.keep();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::process::{Child, Command, Stdio};

    #[test]
    fn the_key_never_shows() {
        assert_eq!(redact("bad key sk-abc in text", "sk-abc"), "bad key *** in text");
        assert_eq!(redact("x", ""), "x");
        assert_eq!(words(fail::net("api.anthropic.com: no DNS answer")).why, "Can't look up Claude (DNS)");
    }

    // ---- against scripts/claude-mock.py ----

    struct Mock(Child, u16);
    impl Drop for Mock {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    impl Mock {
        fn start() -> Option<Mock> {
            let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../scripts/claude-mock.py");
            let mut c = Command::new("python3").arg(script).args(["--port", "0"]).stdout(Stdio::piped()).spawn().ok()?;
            let mut line = String::new();
            BufReader::new(c.stdout.take()?).read_line(&mut line).ok()?;
            let port = line.trim().strip_prefix("listening ")?.parse().ok()?;
            Some(Mock(c, port))
        }
        fn get(&self, path: &str) -> String {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", self.1)).unwrap();
            write!(s, "GET {path} HTTP/1.0\r\n\r\n").unwrap();
            let mut r = String::new();
            s.read_to_string(&mut r).unwrap();
            r.split("\r\n\r\n").nth(1).unwrap_or("").to_string()
        }
        /// How many requests the mock saw whose last user turn starts with `name`.
        fn count(&self, name: &str) -> u64 {
            let v: serde_json::Value = serde_json::from_str(&self.get("/stats")).unwrap();
            v["by"][name].as_u64().unwrap_or(0)
        }
    }

    fn fast() -> Timing {
        let ms = Duration::from_millis(20);
        Timing { http: [ms; 3], net: [ms; 3], route_wait: ms, check_route: false }
    }

    fn setup(m: &Mock, key: &str, tag: &str) -> (Worker, PathBuf) {
        let d = std::env::temp_dir().join(format!("claude-w-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("claude.conf"), format!("api_key={key}\napi_url=http://127.0.0.1:{}\n", m.1)).unwrap();
        (Worker::new(&d, fast()), d)
    }

    fn wait_done(w: &Worker) -> Live {
        let end = Instant::now() + Duration::from_secs(20);
        loop {
            let s = w.snapshot();
            if !s.phase.busy() && s.phase != Phase::Idle || Instant::now() > end {
                return s;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn ask(w: &Worker, text: &str) -> Live {
        w.send("", text).unwrap();
        wait_done(w)
    }

    #[test]
    fn against_the_mock() {
        let Some(m) = Mock::start() else { return eprintln!("no python3: mock test skipped") };
        let (w, d) = setup(&m, "test-key", "all");

        // normal: thinking is not shown, text is, and it is stored
        let s = ask(&w, "mock:normal hello");
        assert_eq!((s.phase.clone(), s.stop.as_str(), s.text.as_str()), (Phase::Done, "end_turn", "Hello from the mock, in three parts."));
        assert_eq!(s.model, "claude-opus-5-5");
        let lines = Store::open(&d).load(&s.conv);
        assert_eq!((lines.len(), lines[1].r.as_str(), lines[1].stop.as_deref()), (2, "a", Some("end_turn")));
        // the request had every header and field the API wants (the mock checks them)
        assert_eq!(m.count("mock:normal"), 1);

        // a second turn in the same conversation
        w.send(&s.conv, "mock:normal again").unwrap();
        assert_eq!(wait_done(&w).phase, Phase::Done);
        assert_eq!(Store::open(&d).load(&s.conv).len(), 4);

        // max_tokens: kept, marked
        let s = ask(&w, "mock:maxtokens");
        assert_eq!((s.phase, s.stop.as_str()), (Phase::Done, "max_tokens"));
        assert!(!s.text.is_empty());

        // refusal: no text as an answer, a note stored, the exchange left out later
        let s = ask(&w, "mock:refusal");
        assert_eq!((s.phase.clone(), s.stop.as_str(), s.text.as_str()), (Phase::Done, "refusal", ""));
        let lines = Store::open(&d).load(&s.conv);
        assert_eq!(lines.iter().map(|l| l.r.as_str()).collect::<Vec<_>>(), ["u", "n"]);
        assert!(store::history(&lines, 1000).is_empty());

        // 429 with retry-after: waits it out, then answers
        let t = Instant::now();
        let s = ask(&w, "mock:429");
        assert_eq!(s.phase, Phase::Done);
        assert!(t.elapsed() >= Duration::from_secs(1), "retry-after honoured");
        assert_eq!(m.count("mock:429"), 2);

        // 529 then ok
        let s = ask(&w, "mock:529");
        assert_eq!(s.phase, Phase::Done);
        assert_eq!(m.count("mock:529"), 2);

        // overloaded_error event before any text: retried too
        let s = ask(&w, "mock:errorevent");
        assert_eq!(s.phase, Phase::Done);
        assert_eq!(m.count("mock:errorevent"), 2);

        // 529 forever: three retries, then Failed with a hand Retry
        let s = ask(&w, "mock:529always");
        assert!(matches!(&s.phase, Phase::Failed(f) if f.again && f.why.contains("busy")), "{:?}", s.phase);
        assert_eq!(m.count("mock:529always"), 4);

        // dropped mid-stream: Interrupted, the part kept, no second request
        let s = ask(&w, "mock:drop");
        assert_eq!(s.phase, Phase::Interrupted);
        assert!(s.text.starts_with("Part one"));
        assert_eq!(m.count("mock:drop"), 1);
        w.keep();
        assert_eq!(w.snapshot().phase, Phase::Done);
        let lines = Store::open(&d).load(&s.conv);
        assert_eq!(lines.last().unwrap().stop.as_deref(), Some("interrupted"));
        assert_eq!(m.count("mock:drop"), 1);

        // Stop during a slow reply keeps the part as cut short
        w.send("", "mock:slow").unwrap();
        while w.snapshot().text.is_empty() {
            std::thread::sleep(Duration::from_millis(20));
        }
        w.stop();
        let s = wait_done(&w);
        assert_eq!((s.phase, s.stop.as_str()), (Phase::Done, "cut"));
        assert!(!s.text.is_empty());

        // a busy worker refuses a second send
        w.send("", "mock:slow").unwrap();
        assert!(w.send("", "again").is_err());
        w.stop();
        wait_done(&w);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_bad_key_is_said_in_words_and_never_shown() {
        let Some(m) = Mock::start() else { return };
        let (w, d) = setup(&m, "wrong-key-123", "key");
        let s = ask(&w, "mock:normal hi");
        let Phase::Failed(f) = &s.phase else { panic!("{:?}", s.phase) };
        assert!(!f.again && f.why.contains("claude.conf"));
        for t in [&f.why, &f.raw] {
            assert!(!t.contains("wrong-key-123"));
        }
        assert_eq!(m.count("mock:normal"), 1, "no retry");
        // and a missing conf is a plain Err
        let _ = std::fs::remove_file(d.join("claude.conf"));
        assert_eq!(w.send("", "x").unwrap_err(), "no claude.conf");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn retry_asks_again_from_the_last_user_turn() {
        let Some(m) = Mock::start() else { return };
        let (w, d) = setup(&m, "test-key", "retry");
        let s = ask(&w, "mock:drop");
        assert_eq!(s.phase, Phase::Interrupted);
        w.retry().unwrap();
        assert_eq!(wait_done(&w).phase, Phase::Interrupted);
        assert_eq!(m.count("mock:drop"), 2);
        assert_eq!(Store::open(&d).load(&s.conv).len(), 1, "still one user turn");
        let _ = std::fs::remove_dir_all(&d);
    }
}
