//! Optional real network for the simulator: `WOS_SIM_NET=1` runs requests
//! through the host's `curl`, so screens that use the internet can be tried
//! on the desktop. Off by default, so scripted sessions stay deterministic
//! and the simulator says "not in this build" like a phone without a modem.
//! `WOS_SIM_HUB` swaps the itel hub's address for a local one.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::mpsc::{channel, Receiver, TryRecvError};

use wp_shell::{HttpAnswer, HttpRequest, HttpState, NetLink};

pub struct Net {
    enabled: bool,
    online: bool,
    job: Option<Receiver<HttpState>>,
}

impl Net {
    pub fn from_env() -> Self {
        Net { enabled: std::env::var("WOS_SIM_NET").is_ok_and(|v| v == "1"), online: false, job: None }
    }

    pub fn link(&self) -> NetLink {
        match (self.enabled, self.online) {
            (false, _) => NetLink::Unavailable,
            (true, true) => NetLink::Online,
            (true, false) => NetLink::Off,
        }
    }

    pub fn connect(&mut self) -> bool {
        self.online = self.enabled;
        self.enabled
    }

    pub fn disconnect(&mut self) {
        self.online = false;
        self.job = None;
    }

    pub fn start(&mut self, req: &HttpRequest) -> bool {
        if !self.online || self.job.is_some() {
            return false;
        }
        let (tx, rx) = channel();
        let mut url = req.url.to_string();
        // `WOS_SIM_HUB=http://127.0.0.1:8000` points the Agent at a local hub.
        if let Ok(hub) = std::env::var("WOS_SIM_HUB") {
            if let Some(rest) = url.strip_prefix(wp_shell::screens::agent::HUB) {
                url = format!("{}{rest}", hub.trim_end_matches('/'));
            }
        }
        let body = req.body.map(|(ct, b)| (ct.to_string(), b.to_vec()));
        let (trust, max) = (req.trust_any_cert, req.max_body as usize);
        std::thread::spawn(move || {
            let _ = tx.send(run(&url, body, trust, max));
        });
        self.job = Some(rx);
        true
    }

    pub fn poll(&mut self) -> HttpState {
        let Some(rx) = &self.job else { return HttpState::Idle };
        match rx.try_recv() {
            Ok(s) => {
                self.job = None;
                s
            }
            Err(TryRecvError::Empty) => HttpState::Busy(0),
            Err(TryRecvError::Disconnected) => {
                self.job = None;
                HttpState::Failed("The connection failed.".into())
            }
        }
    }

    pub fn cancel(&mut self) {
        self.job = None;
    }
}

fn run(url: &str, body: Option<(String, Vec<u8>)>, trust: bool, max: usize) -> HttpState {
    let mut cmd = Command::new("curl");
    cmd.args(["-sS", "--max-time", "90", "-A", "WeaverOS/1", "-w", "\n%{http_code}"]);
    if trust {
        cmd.arg("-k");
    }
    if let Some((ct, _)) = &body {
        cmd.args(["-H", &format!("Content-Type: {ct}"), "--data-binary", "@-"]);
    }
    cmd.arg("--").arg(url).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let Ok(mut child) = cmd.spawn() else {
        return HttpState::Failed("The simulator needs curl for the network.".into());
    };
    if let (Some((_, b)), Some(mut stdin)) = (&body, child.stdin.take()) {
        let _ = stdin.write_all(b);
    }
    drop(child.stdin.take());
    let Ok(out) = child.wait_with_output() else {
        return HttpState::Failed("The connection failed.".into());
    };
    if !out.status.success() {
        let cert = out.status.code() == Some(60);
        return HttpState::Failed(if cert {
            "The server's certificate is not trusted by this phone.".into()
        } else {
            format!("The connection failed. (code {})", out.status.code().unwrap_or(-1))
        });
    }
    // curl appended "\n<status>" after the body.
    let cut = out.stdout.iter().rposition(|&b| b == b'\n').unwrap_or(0);
    let status = std::str::from_utf8(&out.stdout[cut..]).ok().and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let mut body = out.stdout[..cut].to_vec();
    let truncated = body.len() > max;
    body.truncate(max);
    HttpState::Done(HttpAnswer { status, body, truncated, untrusted: trust })
}
