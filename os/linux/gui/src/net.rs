//! Internet for the interface on Linux: the USB cable to a PC that shares
//! its connection (docs/linux.md, scripts/usb-share-internet.sh).
//!
//! The link is `usb0` (g_cdc's network function). "Online" is never
//! assumed from the cable alone: `/bin/net probe` pings the PC and then an
//! internet address, on a thread, and the result is what `link` reports.
//! Requests run through busybox `wget`, also on a thread.
//!
//! https: busybox's TLS does not check certificates at all. So an https
//! request without `trust_any_cert` is refused with the same words the
//! other builds use, the interface asks the user, and a request that goes
//! on is marked `untrusted`.

use std::cell::RefCell;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;

use wp_shell::{HttpAnswer, HttpRequest, HttpState, NetLink};

const IFACE: &str = "usb0";
pub const CERT_WORDS: &str = "The server's certificate is not trusted by this phone.";

extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

struct Job {
    rx: Receiver<HttpState>,
    received: Arc<AtomicU32>,
    /// wget's process id while it runs (0 before and after), for cancel.
    pid: Arc<AtomicI32>,
}

struct Inner {
    state: NetLink,
    probe: Option<Receiver<NetLink>>,
    job: Option<Job>,
}

pub struct Net {
    sys: PathBuf,
    /// `/bin/net` (os/linux/rootfs/net).
    tool: PathBuf,
    wget: PathBuf,
    tmp: PathBuf,
    inner: RefCell<Inner>,
}

/// `net probe` prints "online" or "offline: <why>"; the shell wants static
/// words, so the known reasons are listed here.
fn probe_words(out: &str) -> NetLink {
    let line = out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    if line == "online" {
        return NetLink::Online;
    }
    NetLink::Failed(match line.strip_prefix("offline: ").unwrap_or("") {
        "no USB network" => "No USB network in this build.",
        "the cable is not in a PC" => "The USB cable is not in a PC.",
        "no gateway set" => "No gateway is set (net.conf).",
        "the PC does not answer" => "The PC does not answer. Run usb-share-internet.sh up on it.",
        "the PC is not sharing its internet" => "The PC answers but is not sharing its internet.",
        _ => "The network check failed.",
    })
}

/// The last status code in wget's `-S` output ("  HTTP/1.1 200 OK"), or in
/// its error line ("server returned error: HTTP/1.1 404 Not Found").
fn status_of(stderr: &str) -> u16 {
    let mut status = 0;
    for l in stderr.lines() {
        if let Some(at) = l.find("HTTP/") {
            if let Some(code) = l[at..].split_whitespace().nth(1).and_then(|c| c.parse().ok()) {
                status = code;
            }
        }
    }
    status
}

fn failure_words(stderr: &str) -> String {
    let s = stderr.to_ascii_lowercase();
    if s.contains("bad address") {
        "The name was not found (DNS).".into()
    } else if s.contains("timed out") {
        "The server did not answer in time.".into()
    } else if s.contains("unreachable") {
        "The network is unreachable.".into()
    } else if s.contains("tls") || s.contains("ssl") || s.contains("handshake") {
        "The secure connection failed (this phone's TLS is small).".into()
    } else {
        "The connection failed.".into()
    }
}

impl Net {
    pub fn new(sys: &Path, tool: &Path, wget: &Path, tmp: &Path) -> Self {
        Net {
            sys: sys.to_path_buf(),
            tool: tool.to_path_buf(),
            wget: wget.to_path_buf(),
            tmp: tmp.to_path_buf(),
            inner: RefCell::new(Inner { state: NetLink::Off, probe: None, job: None }),
        }
    }

    fn present(&self) -> bool {
        self.sys.join("class/net").join(IFACE).exists()
    }

    fn carrier(&self) -> bool {
        std::fs::read_to_string(self.sys.join("class/net").join(IFACE).join("carrier")).is_ok_and(|s| s.trim() == "1")
    }

    pub fn link(&self) -> NetLink {
        if !self.present() {
            return NetLink::Unavailable;
        }
        let mut i = self.inner.borrow_mut();
        if let Some(rx) = &i.probe {
            match rx.try_recv() {
                Ok(s) => {
                    i.state = s;
                    i.probe = None;
                }
                Err(TryRecvError::Empty) => return NetLink::Connecting,
                Err(TryRecvError::Disconnected) => {
                    i.state = NetLink::Failed("The network check failed.");
                    i.probe = None;
                }
            }
        }
        // the cable came out: an old "online" is no longer true
        if i.state == NetLink::Online && !self.carrier() {
            i.state = NetLink::Off;
        }
        i.state
    }

    /// Apply net.conf again and check that the internet answers. The
    /// result arrives through `link`.
    pub fn connect(&self) -> bool {
        if !self.present() {
            return false;
        }
        let mut i = self.inner.borrow_mut();
        if i.probe.is_some() {
            return true;
        }
        let (tx, rx) = channel();
        let tool = self.tool.clone();
        std::thread::spawn(move || {
            let _ = Command::new(&tool).arg("up").stdin(Stdio::null()).output();
            let s = match Command::new(&tool).arg("probe").stdin(Stdio::null()).output() {
                Ok(o) => probe_words(&String::from_utf8_lossy(&o.stdout)),
                Err(_) => NetLink::Failed("The network check could not run."),
            };
            let _ = tx.send(s);
        });
        i.probe = Some(rx);
        true
    }

    /// The interface's "off". The cable link itself stays up: the PC's
    /// shell and telnet need it.
    pub fn disconnect(&self) {
        self.cancel();
        let mut i = self.inner.borrow_mut();
        i.probe = None;
        i.state = NetLink::Off;
    }

    /// One line for device info. Starts a check when none has run yet, so
    /// the line is right the next time the page is opened.
    pub fn summary(&self) -> String {
        match self.link() {
            NetLink::Unavailable => "none in this build".into(),
            NetLink::Online => "online (USB cable)".into(),
            NetLink::Connecting => "checking...".into(),
            NetLink::Failed(_) => "offline (no internet from the PC)".into(),
            NetLink::Off => {
                if self.carrier() {
                    self.connect();
                    "checking...".into()
                } else {
                    "offline (cable out)".into()
                }
            }
        }
    }

    pub fn start(&self, req: &HttpRequest) -> bool {
        let mut i = self.inner.borrow_mut();
        if i.state != NetLink::Online || i.job.is_some() {
            return false;
        }
        let (tx, rx) = channel();
        let received = Arc::new(AtomicU32::new(0));
        let pid = Arc::new(AtomicI32::new(0));
        let https = req.url.starts_with("https://");
        if https && !req.trust_any_cert {
            // busybox cannot verify: refuse before anything is sent
            let _ = tx.send(HttpState::Failed(CERT_WORDS.into()));
            i.job = Some(Job { rx, received, pid });
            return true;
        }
        let url = req.url.to_string();
        let body = req.body.map(|(ct, b)| (ct.to_string(), b.to_vec()));
        let max = req.max_body as usize;
        let (wget, tmp) = (self.wget.clone(), self.tmp.clone());
        let (got, child_pid) = (received.clone(), pid.clone());
        std::thread::spawn(move || {
            let _ = tx.send(run(&wget, &tmp, &url, body, https, max, &got, &child_pid));
        });
        i.job = Some(Job { rx, received, pid });
        true
    }

    pub fn poll(&self) -> HttpState {
        let mut i = self.inner.borrow_mut();
        let Some(job) = &i.job else { return HttpState::Idle };
        match job.rx.try_recv() {
            Ok(s) => {
                i.job = None;
                s
            }
            Err(TryRecvError::Empty) => HttpState::Busy(job.received.load(Ordering::Relaxed)),
            Err(TryRecvError::Disconnected) => {
                i.job = None;
                HttpState::Failed("The connection failed.".into())
            }
        }
    }

    pub fn cancel(&self) {
        if let Some(job) = self.inner.borrow_mut().job.take() {
            let pid = job.pid.load(Ordering::Relaxed);
            if pid > 0 {
                // the thread sees end of file, reaps wget and ends
                unsafe { kill(pid, 9) };
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run(
    wget: &Path,
    tmp: &Path,
    url: &str,
    body: Option<(String, Vec<u8>)>,
    https: bool,
    max: usize,
    got: &AtomicU32,
    pid: &AtomicI32,
) -> HttpState {
    let mut cmd = Command::new(wget);
    cmd.args(["-q", "-S", "-T", "20", "-U", "WeaverOS/1", "-O", "-"]);
    if https {
        cmd.arg("--no-check-certificate");
    }
    // a POST body goes through a file: --post-data cannot carry every byte
    let post = tmp.join(format!("weaveros-post-{}", std::process::id()));
    if let Some((ct, b)) = &body {
        let ok = std::fs::File::create(&post).and_then(|mut f| f.write_all(b)).is_ok();
        if !ok {
            return HttpState::Failed("No room to hold the request.".into());
        }
        cmd.arg("--header").arg(format!("Content-Type: {ct}")).arg("--post-file").arg(&post);
    }
    cmd.arg(url).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let child = cmd.spawn();
    let Ok(mut child) = child else {
        let _ = std::fs::remove_file(&post);
        return HttpState::Failed("This build has no wget.".into());
    };
    pid.store(child.id() as i32, Ordering::Relaxed);
    // stderr holds only the header lines (-q): small enough for the pipe,
    // so it is read after stdout without a second thread
    let mut out = child.stdout.take().expect("piped");
    let mut data = Vec::new();
    let mut buf = [0u8; 2048];
    let mut truncated = false;
    loop {
        match out.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let room = max - data.len();
                if n > room {
                    data.extend_from_slice(&buf[..room]);
                    truncated = true;
                    let _ = child.kill(); // enough: stop the download
                    break;
                }
                data.extend_from_slice(&buf[..n]);
                got.store(data.len() as u32, Ordering::Relaxed);
            }
        }
    }
    drop(out);
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        let mut raw = Vec::new();
        let _ = e.read_to_end(&mut raw);
        err = String::from_utf8_lossy(&raw).into_owned();
    }
    let ok = child.wait().is_ok_and(|s| s.success());
    pid.store(0, Ordering::Relaxed);
    let _ = std::fs::remove_file(&post);
    let status = status_of(&err);
    if ok || truncated || status >= 300 {
        // wget prints no body for an error status; the code is the answer
        return HttpState::Done(HttpAnswer { status, body: data, truncated, untrusted: https });
    }
    HttpState::Failed(failure_words(&err))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wos-net-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn script(d: &Path, name: &str, text: &str) -> PathBuf {
        let p = d.join(name);
        std::fs::write(&p, format!("#!/bin/sh\n{text}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn cable(d: &Path, carrier: &str) {
        std::fs::create_dir_all(d.join("class/net/usb0")).unwrap();
        std::fs::write(d.join("class/net/usb0/carrier"), carrier).unwrap();
    }

    fn settle(n: &Net) -> NetLink {
        let t = Instant::now();
        loop {
            let l = n.link();
            if l != NetLink::Connecting || t.elapsed() > Duration::from_secs(10) {
                return l;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn finish(n: &Net) -> HttpState {
        let t = Instant::now();
        loop {
            match n.poll() {
                HttpState::Busy(_) if t.elapsed() < Duration::from_secs(10) => {
                    std::thread::sleep(Duration::from_millis(10))
                }
                s => return s,
            }
        }
    }

    fn online(d: &Path, wget: &str) -> Net {
        cable(d, "1\n");
        let tool = script(d, "net", "echo online");
        let wget = script(d, "wget", wget);
        let n = Net::new(d, &tool, &wget, d);
        assert!(n.connect());
        assert_eq!(settle(&n), NetLink::Online);
        n
    }

    #[test]
    fn no_interface_is_not_in_this_build() {
        let d = dir("none");
        let n = Net::new(&d, Path::new("/nonexistent"), Path::new("/nonexistent"), &d);
        assert_eq!(n.link(), NetLink::Unavailable);
        assert!(!n.connect());
        assert_eq!(n.summary(), "none in this build");
        assert!(!n.start(&HttpRequest::get("http://example.com/")));
    }

    #[test]
    fn the_cable_alone_is_not_online() {
        let d = dir("probe");
        cable(&d, "1\n");
        let tool = script(&d, "net", "[ \"$1\" = probe ] && echo 'offline: the PC is not sharing its internet' && exit 1; exit 0");
        let n = Net::new(&d, &tool, Path::new("/nonexistent"), &d);
        assert_eq!(n.link(), NetLink::Off);
        assert!(!n.start(&HttpRequest::get("http://example.com/")), "nothing is sent before the check");
        assert!(n.connect());
        assert_eq!(settle(&n), NetLink::Failed("The PC answers but is not sharing its internet."));
        assert_eq!(n.summary(), "offline (no internet from the PC)");
    }

    #[test]
    fn pulling_the_cable_ends_online() {
        let d = dir("pull");
        let n = online(&d, "exit 0");
        assert_eq!(n.summary(), "online (USB cable)");
        cable(&d, "0\n");
        assert_eq!(n.link(), NetLink::Off);
        assert_eq!(n.summary(), "offline (cable out)");
    }

    #[test]
    fn a_get_returns_status_and_body() {
        let d = dir("get");
        let n = online(&d, "echo '  HTTP/1.1 301 Moved' >&2; echo '  HTTP/1.1 200 OK' >&2; printf hello");
        assert!(n.start(&HttpRequest::get("http://example.com/")));
        assert!(!n.start(&HttpRequest::get("http://example.com/")), "one at a time");
        assert_eq!(
            finish(&n),
            HttpState::Done(HttpAnswer { status: 200, body: b"hello".to_vec(), truncated: false, untrusted: false })
        );
        assert_eq!(n.poll(), HttpState::Idle);
    }

    #[test]
    fn a_long_answer_is_cut() {
        let d = dir("cut");
        let n = online(&d, "echo '  HTTP/1.1 200 OK' >&2; i=0; while [ $i -lt 400 ]; do echo 0123456789; i=$((i+1)); done");
        let mut req = HttpRequest::get("http://example.com/");
        req.max_body = 100;
        assert!(n.start(&req));
        match finish(&n) {
            HttpState::Done(a) => {
                assert_eq!(a.body.len(), 100);
                assert!(a.truncated);
            }
            s => panic!("{s:?}"),
        }
    }

    #[test]
    fn an_error_status_is_an_answer_and_a_dead_name_is_a_failure() {
        let d = dir("err");
        let n = online(&d, "echo 'wget: server returned error: HTTP/1.1 404 Not Found' >&2; exit 1");
        assert!(n.start(&HttpRequest::get("http://example.com/x")));
        assert_eq!(
            finish(&n),
            HttpState::Done(HttpAnswer { status: 404, body: Vec::new(), truncated: false, untrusted: false })
        );
        script(&d, "wget", "echo \"wget: bad address 'nowhere.invalid'\" >&2; exit 1");
        assert!(n.start(&HttpRequest::get("http://nowhere.invalid/")));
        assert_eq!(finish(&n), HttpState::Failed("The name was not found (DNS).".into()));
    }

    #[test]
    fn https_is_refused_until_the_user_accepts_an_unchecked_certificate() {
        let d = dir("tls");
        // the fake wget fails unless it was told to skip the check
        let n = online(
            &d,
            "case \"$*\" in *--no-check-certificate*) echo '  HTTP/1.1 200 OK' >&2; printf ok;; *) echo ran > \"$0.ran\"; exit 1;; esac",
        );
        let mut req = HttpRequest::get("https://example.com/");
        assert!(n.start(&req));
        match finish(&n) {
            HttpState::Failed(why) => assert!(why.contains("certificate")),
            s => panic!("{s:?}"),
        }
        assert!(!d.join("wget.ran").exists(), "nothing was sent");
        req.trust_any_cert = true;
        assert!(n.start(&req));
        assert_eq!(
            finish(&n),
            HttpState::Done(HttpAnswer { status: 200, body: b"ok".to_vec(), truncated: false, untrusted: true })
        );
    }

    #[test]
    fn a_post_sends_the_body_from_a_file() {
        let d = dir("post");
        // print the posted file back: the argument after --post-file
        let n = online(
            &d,
            "echo '  HTTP/1.1 200 OK' >&2; while [ $# -gt 0 ]; do [ \"$1\" = --post-file ] && cat \"$2\"; [ \"$1\" = --header ] && printf '%s|' \"$2\"; shift; done",
        );
        assert!(n.start(&HttpRequest::post("http://example.com/", "application/json", b"{\"a\":1}")));
        match finish(&n) {
            HttpState::Done(a) => assert_eq!(a.body, b"Content-Type: application/json|{\"a\":1}"),
            s => panic!("{s:?}"),
        }
        assert!(std::fs::read_dir(&d).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().contains("post-")));
    }

    #[test]
    fn cancel_stops_the_request() {
        let d = dir("cancel");
        let n = online(&d, "exec sleep 30");
        assert!(n.start(&HttpRequest::get("http://example.com/")));
        std::thread::sleep(Duration::from_millis(200));
        n.cancel();
        assert_eq!(n.poll(), HttpState::Idle);
        assert!(n.start(&HttpRequest::get("http://example.com/")), "a new request can start");
        n.cancel();
    }
}
