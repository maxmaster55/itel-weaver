//! Agent: ask a Claude cloud agent for a new phone app. The request is typed
//! in multi-tap and sent over the phone's own data connection, either to a
//! Claude Code routine's API trigger or as a GitHub issue in the owner's repo
//! (which starts the agent there). The agent builds the app from the template
//! (os/linux/wapps/src/template) and pushes it with a short status to the
//! branch `claude/phone-agent-<id>`; this screen polls that branch, fetches
//! the .wasm into the apps folder and lists it to open.
//!
//! Setup lives in <data>/agent.conf (never in the image); see
//! docs/57-phone-agent.md. Requests are kept in <data>/agent/requests.tsv.

use super::{arrow, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::net::{self, json_q, json_str};
use crate::t9::Mode;
use crate::ui::{self, List, BODY_H};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

const MAX: usize = 400;

/// <data>/agent.conf, KEY=value lines.
#[derive(Clone, Default)]
pub struct Conf {
    /// "routine" (Claude Code routine API trigger) or "issue" (GitHub issue)
    pub mode: String,
    pub routine_url: String,
    pub routine_token: String,
    /// owner/name of the GitHub repo the agent delivers to
    pub repo: String,
    pub github_token: String,
    pub github_api: String,
    pub branch_prefix: String,
    pub poll_s: u64,
}

impl Conf {
    pub fn load(data: &Path) -> Result<Conf, String> {
        let s = std::fs::read_to_string(data.join("agent.conf")).map_err(|_| "no agent.conf".to_string())?;
        let mut c = Conf { github_api: "https://api.github.com".into(), branch_prefix: "claude/phone-agent-".into(), poll_s: 20, ..Default::default() };
        for l in s.lines() {
            let l = l.trim();
            if l.starts_with('#') {
                continue;
            }
            let Some((k, v)) = l.split_once('=') else { continue };
            let v = v.trim().trim_matches('"').to_string();
            match k.trim() {
                "mode" => c.mode = v,
                "routine_url" => c.routine_url = v,
                "routine_token" => c.routine_token = v,
                "repo" => c.repo = v,
                "github_token" => c.github_token = v,
                "github_api" => c.github_api = v.trim_end_matches('/').into(),
                "branch_prefix" => c.branch_prefix = v,
                "poll_s" => c.poll_s = v.parse().unwrap_or(20).max(5),
                _ => {}
            }
        }
        if c.mode.is_empty() {
            c.mode = if c.routine_url.is_empty() { "issue".into() } else { "routine".into() };
        }
        if c.repo.is_empty() || c.github_token.is_empty() {
            return Err("agent.conf: repo and github_token are needed".into());
        }
        match c.mode.as_str() {
            "routine" if c.routine_url.is_empty() || c.routine_token.is_empty() => Err("agent.conf: routine_url and routine_token are needed".into()),
            "routine" | "issue" => Ok(c),
            m => Err(format!("agent.conf: mode {m}? (routine or issue)")),
        }
    }
    fn gh(&self) -> Vec<(&'static str, String)> {
        vec![
            ("Authorization", format!("Bearer {}", self.github_token)),
            ("X-GitHub-Api-Version", "2022-11-28".into()),
        ]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum St {
    Sending,
    /// sent; nothing from the agent yet
    Sent,
    Working,
    Done,
    Failed,
}

impl St {
    fn word(self) -> &'static str {
        match self {
            St::Sending => "sending",
            St::Sent => "sent",
            St::Working => "working",
            St::Done => "ready",
            St::Failed => "failed",
        }
    }
    fn of(s: &str) -> St {
        match s {
            "sending" => St::Sending,
            "sent" => St::Sent,
            "working" => St::Working,
            "ready" | "done" => St::Done,
            _ => St::Failed,
        }
    }
    fn open(self) -> bool {
        matches!(self, St::Sent | St::Working)
    }
}

#[derive(Clone)]
struct Req {
    id: String,
    st: St,
    text: String,
    msg: String,
    /// the delivered app's file name (no .wasm)
    app: String,
    /// session or issue link
    link: String,
}

fn clean(s: &str) -> String {
    s.replace('\t', " ").replace('\n', "\\n")
}
fn unclean(s: &str) -> String {
    s.replace("\\n", "\n")
}

fn load(data: &Path) -> Vec<Req> {
    let s = std::fs::read_to_string(data.join("agent/requests.tsv")).unwrap_or_default();
    s.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split('\t').collect();
            (f.len() >= 6).then(|| Req { id: f[0].into(), st: St::of(f[1]), app: f[2].into(), link: f[3].into(), text: unclean(f[4]), msg: unclean(f[5]) })
        })
        .collect()
}

fn save(data: &Path, reqs: &[Req]) {
    let d = data.join("agent");
    let _ = std::fs::create_dir_all(&d);
    let s: String = reqs.iter().map(|r| format!("{}\t{}\t{}\t{}\t{}\t{}\n", r.id, r.st.word(), r.app, r.link, clean(&r.text), clean(&r.msg))).collect();
    let tmp = d.join("requests.tsv.part");
    if std::fs::write(&tmp, s).is_ok() {
        let _ = std::fs::rename(tmp, d.join("requests.tsv"));
    }
}

fn new_id() -> String {
    let mut b = [0u8; 2];
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        let _ = std::io::Read::read_exact(&mut f, &mut b);
    }
    format!("{}-{:02x}{:02x}", crate::clock_str("%Y%m%d-%H%M%S"), b[0], b[1])
}

/// Where delivered apps go: the card's apps folder (the Apps screen and
/// devlink use it too).
pub fn apps_dir(cx: &Cx) -> PathBuf {
    if cx.host {
        cx.data.join("apps")
    } else {
        PathBuf::from(super::wapps::DIRS[1])
    }
}

/// What the agent reads: the request, plus where to answer.
fn payload(id: &str, branch: &str, text: &str) -> String {
    format!(
        "WeaverOS phone request\nrequest-id: {id}\nreply-branch: {branch}\nInstructions: os/tools/phone-agent/PROMPT.md in the repo.\n\n{text}\n"
    )
}

// ---------------------------------------------------------------- worker

enum Msg {
    Sent(String, Result<String, String>),
    /// None keeps the state (a failed check)
    Status(String, Option<St>, String),
    Got(String, Result<String, String>),
    Idle,
}

fn send(c: &Conf, id: &str, text: &str) -> Result<String, String> {
    let branch = format!("{}{id}", c.branch_prefix);
    let body = payload(id, &branch, text);
    if c.mode == "routine" {
        let h = [
            ("Authorization", format!("Bearer {}", c.routine_token)),
            ("anthropic-version", "2023-06-01".into()),
            ("anthropic-beta", "experimental-cc-routine-2026-04-01".into()),
            ("Content-Type", "application/json".into()),
        ];
        let r = net::request("POST", &c.routine_url, &h, format!("{{\"text\":{}}}", json_q(&body)).as_bytes())?;
        if r.code != 200 {
            return Err(format!("routine: HTTP {} {}", r.code, json_str(&r.text(), "message").unwrap_or_default()));
        }
        Ok(json_str(&r.text(), "claude_code_session_url").unwrap_or_default())
    } else {
        let title: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
        let mut h = c.gh();
        h.push(("Content-Type", "application/json".into()));
        h.push(("Accept", "application/vnd.github+json".into()));
        let j = format!("{{\"title\":{},\"body\":{},\"labels\":[\"phone-agent\"]}}", json_q(&format!("Phone: {title}")), json_q(&body));
        let r = net::request("POST", &format!("{}/repos/{}/issues", c.github_api, c.repo), &h, j.as_bytes())?;
        if r.code != 201 {
            return Err(format!("issue: HTTP {} {}", r.code, json_str(&r.text(), "message").unwrap_or_default()));
        }
        Ok(json_str(&r.text(), "html_url").unwrap_or_default())
    }
}

/// A file from the reply branch: Ok(None) while it is not there yet.
fn fetch(c: &Conf, id: &str, path: &str) -> Result<Option<Vec<u8>>, String> {
    let mut h = c.gh();
    h.push(("Accept", "application/vnd.github.raw".into()));
    let url = format!("{}/repos/{}/contents/{path}?ref={}{id}", c.github_api, c.repo, c.branch_prefix);
    let r = net::request("GET", &url, &h, &[])?;
    match r.code {
        200 => Ok(Some(r.body)),
        404 => Ok(None),
        n => Err(format!("GitHub: HTTP {n} {}", json_str(&r.text(), "message").unwrap_or_default())),
    }
}

fn poll(c: &Conf, id: &str, apps: &Path, tx: &Sender<Msg>) {
    let s = match fetch(c, id, &format!("phone-agent/{id}/status.json")) {
        Ok(Some(b)) => String::from_utf8_lossy(&b).into_owned(),
        Ok(None) => return,
        Err(e) => {
            let _ = tx.send(Msg::Status(id.into(), None, format!("(check failed: {e})")));
            return;
        }
    };
    let st = St::of(&json_str(&s, "state").unwrap_or_default());
    let msg = json_str(&s, "message").unwrap_or_default();
    let app = json_str(&s, "app").unwrap_or_default();
    let _ = tx.send(Msg::Status(id.into(), Some(if st == St::Done { St::Working } else { st }), msg));
    if st != St::Done {
        return;
    }
    let file = json_str(&s, "file").unwrap_or_else(|| format!("phone-agent/{id}/{app}.wasm"));
    let res = (|| {
        let name = Path::new(&file).file_stem().and_then(|n| n.to_str()).unwrap_or("").to_string();
        if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err(format!("bad app file name {file}"));
        }
        let b = fetch(c, id, &file)?.ok_or_else(|| format!("{file} is not on the branch"))?;
        if b.len() < 8 || &b[..4] != b"\0asm" {
            return Err("not a wasm module".into());
        }
        wasmi::Module::new(&crate::wasm::engine(), &b[..]).map_err(|e| format!("does not compile: {e}"))?;
        let _ = std::fs::create_dir_all(apps);
        let p = apps.join(format!("{name}.wasm"));
        std::fs::write(&p, &b).map_err(|e| e.to_string())?;
        Ok(name)
    })();
    let _ = tx.send(Msg::Got(id.into(), res));
}

// ---------------------------------------------------------------- screen

pub struct Agent {
    field: Field,
    reqs: Vec<Req>,
    list: List,
    conf: Result<Conf, String>,
    rx: Receiver<Msg>,
    tx: Sender<Msg>,
    busy: bool,
    last_poll: Option<Instant>,
}

impl Agent {
    pub fn new() -> Self {
        let (tx, rx) = mpsc::channel();
        Agent { field: Field::new(Mode::Lower, MAX), reqs: Vec::new(), list: List::new(), conf: Err(String::new()), rx, tx, busy: false, last_poll: None }
    }
    fn job(&mut self, f: impl FnOnce(&Sender<Msg>) + Send + 'static) {
        self.busy = true;
        let tx = self.tx.clone();
        let _ = std::thread::Builder::new().name("agent".into()).stack_size(256 << 10).spawn(move || {
            f(&tx);
            let _ = tx.send(Msg::Idle);
        });
    }
    fn check(&mut self, cx: &Cx) {
        let Ok(c) = self.conf.clone() else { return };
        let ids: Vec<String> = self.reqs.iter().filter(|r| r.st.open()).map(|r| r.id.clone()).collect();
        if self.busy || ids.is_empty() {
            return;
        }
        self.last_poll = Some(Instant::now());
        let apps = apps_dir(cx);
        self.job(move |tx| {
            for id in ids {
                poll(&c, &id, &apps, tx);
            }
        });
    }
    fn submit(&mut self, cx: &mut Cx) {
        let text = self.field.s.trim().to_string();
        let c = match &self.conf {
            Ok(c) => c.clone(),
            Err(e) => {
                cx.say(if e.is_empty() { "Agent not set up".to_string() } else { e.clone() });
                return;
            }
        };
        if self.busy {
            cx.say("Busy, one moment");
            return;
        }
        let id = new_id();
        self.reqs.insert(0, Req { id: id.clone(), st: St::Sending, text: text.clone(), msg: String::new(), app: String::new(), link: String::new() });
        self.field.s.clear();
        self.list.n = self.reqs.len();
        self.list.set(0);
        save(&cx.data, &self.reqs);
        self.job(move |tx| {
            let r = send(&c, &id, &text);
            let _ = tx.send(Msg::Sent(id, r));
        });
        cx.say("Sending to the agent");
    }
    fn take(&mut self, cx: &mut Cx) -> bool {
        let mut changed = false;
        while let Ok(m) = self.rx.try_recv() {
            changed = true;
            match m {
                Msg::Idle => self.busy = false,
                Msg::Sent(id, r) => {
                    if let Some(q) = self.reqs.iter_mut().find(|q| q.id == id) {
                        match r {
                            Ok(link) => {
                                q.st = St::Sent;
                                cx.mascot.react(crate::mascot::Ev::AgentSent);
                                q.msg = "sent; waiting for the agent".into();
                                q.link = link;
                                cx.say("Sent");
                            }
                            Err(e) => {
                                q.st = St::Failed;
                                cx.mascot.react(crate::mascot::Ev::AgentFailed);
                                q.msg = e;
                            }
                        }
                    }
                }
                Msg::Status(id, st, msg) => {
                    if let Some(q) = self.reqs.iter_mut().find(|q| q.id == id) {
                        if let Some(st) = st {
                            q.st = st;
                        }
                        if !msg.is_empty() {
                            q.msg = msg;
                        }
                    }
                }
                Msg::Got(id, r) => {
                    if let Some(q) = self.reqs.iter_mut().find(|q| q.id == id) {
                        match r {
                            Ok(name) => {
                                q.st = St::Done;
                                cx.mascot.react(crate::mascot::Ev::AgentReady);
                                q.app = name;
                                cx.say(format!("App ready: {}", q.app));
                            }
                            Err(e) => {
                                q.st = St::Failed;
                                cx.mascot.react(crate::mascot::Ev::AgentFailed);
                                q.msg = format!("delivery: {e}");
                            }
                        }
                    }
                }
            }
        }
        if changed {
            save(&cx.data, &self.reqs);
        }
        changed
    }
}

impl Screen for Agent {
    fn title(&self) -> String {
        "Agent".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if !self.field.s.is_empty() {
            return ("Send".into(), self.field.tap.label().into(), "Del".into());
        }
        let mid = match self.reqs.get(self.list.sel) {
            Some(r) if r.st == St::Done && !r.app.is_empty() => "Open",
            Some(_) => "View",
            None => "",
        };
        ("Check".into(), mid.into(), "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.conf = Conf::load(&cx.data);
        if self.reqs.is_empty() {
            self.reqs = load(&cx.data);
            // a request cut off while sending did not go out
            for r in self.reqs.iter_mut().filter(|r| r.st == St::Sending) {
                r.st = St::Failed;
                r.msg = "not sent (interrupted)".into();
            }
            self.list.n = self.reqs.len();
        }
        self.check(cx);
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        self.take(cx);
        cx.mascot.agent_busy = self.busy || self.reqs.iter().any(|r| r.st == St::Sending);
        let every = self.conf.as_ref().map_or(20, |c| c.poll_s);
        if self.last_poll.is_none_or(|t| t.elapsed() >= Duration::from_secs(every)) {
            self.check(cx);
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        let typing = !self.field.s.is_empty();
        match e {
            Ev::Press(Key::SoftR) if !typing => return Nav::Pop,
            Ev::Press(Key::SoftL) | Ev::Press(Key::Call) if typing => {
                self.submit(cx);
                return Nav::Stay;
            }
            Ev::Press(Key::SoftL) if !typing => {
                if self.conf.is_err() {
                    cx.say("Agent not set up (agent.conf)");
                } else if self.busy {
                    cx.say("Checking...");
                } else if self.reqs.iter().any(|r| r.st.open()) {
                    self.check(cx);
                    cx.say("Checking");
                } else {
                    cx.say("Nothing waiting");
                }
                return Nav::Stay;
            }
            Ev::Press(Key::Ok) if typing => {
                let _ = self.field.key(Ev::Press(Key::Hash));
                return Nav::Stay;
            }
            Ev::Press(Key::Ok) => {
                let Some(r) = self.reqs.get(self.list.sel).cloned() else { return Nav::Stay };
                if r.st == St::Done && !r.app.is_empty() {
                    let p = apps_dir(cx).join(format!("{}.wasm", r.app));
                    return match super::wapps::open_file(&p, cx) {
                        Ok(s) => Nav::Push(s),
                        Err(e) => {
                            cx.say(e);
                            Nav::Stay
                        }
                    };
                }
                return Nav::Push(Box::new(View { r }));
            }
            _ => {}
        }
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        self.field.key(e);
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt) | self.busy
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        // the request being typed: three wrapped lines, the last ones shown
        let cols = 37;
        ui::panel(g, t, 2, 6, W - 4, 48, "ask the agent");
        tag_right(g, t, 6, &format!("{}/{MAX}", self.field.s.chars().count()), t.faint);
        if self.field.s.is_empty() {
            g.text(10, 16, "type the app you want", t.dim);
            g.text(10, 28, "e.g. a stopwatch with laps", t.faint);
            if super::blink() {
                g.fill(10, 40, 5, 10, t.accent);
            }
        } else {
            let lines = super::msgs::wrap(&self.field.s, cols);
            let skip = lines.len().saturating_sub(3);
            let mut end = (10, 16);
            for (i, l) in lines.iter().skip(skip).enumerate() {
                let y = 16 + 12 * i as i32;
                let w = g.text(10, y, l, t.ink);
                end = (10 + w, y);
            }
            if super::blink() {
                g.fill(end.0, end.1, 5, 10, t.accent);
            }
            if let Some((set, idx)) = self.field.tap.pending() {
                let (x, y) = (10, 56);
                g.fill(x - 2, y, 6 * set.len() as i32 + 4, 12, t.bar);
                for (i, c) in set.iter().enumerate() {
                    let cx_ = x + 6 * i as i32;
                    if i == idx {
                        g.fill(cx_, y, 6, 12, t.accent);
                        g.text(cx_, y + 1, &c.to_string(), t.on_accent);
                    } else {
                        g.text(cx_, y + 1, &c.to_string(), t.dim);
                    }
                }
            }
        }

        // requests and the apps they delivered
        let top = 74;
        ui::panel(g, t, 2, top, W - 4, BODY_H - top - 2, &format!("requests {}", self.reqs.len()));
        if self.busy {
            let s = (crate::clock_str("%S").parse::<u32>().unwrap_or(0) % 4) as usize;
            tag_right(g, t, top, ["\u{2219}  ", "\u{2219}\u{2219} ", "\u{2219}\u{2219}\u{2219}", " \u{2219}\u{2219}"][s], t.accent);
        }
        if let Err(e) = &self.conf {
            g.text(10, top + 10, "not set up yet:", t.warn);
            g.text_fit(10, top + 22, if e.is_empty() { "agent.conf missing" } else { e }, 36, t.dim);
            g.text(10, top + 34, "put agent.conf in /sdcard/.weaveros", t.dim);
            g.text(10, top + 46, "(docs/57-phone-agent.md)", t.faint);
            if self.reqs.is_empty() {
                return;
            }
        } else if self.reqs.is_empty() {
            g.text(10, top + 10, "no requests yet", t.dim);
            g.text(10, top + 24, "apps the agent builds land here", t.faint);
            return;
        }
        let y0 = if self.conf.is_err() { top + 60 } else { top + 6 };
        let reqs = &self.reqs;
        self.list.draw(g, t, 4, y0, W - 10, BODY_H - y0 - 6, 28, |g, i, y, sel| {
            let r = &reqs[i];
            let c = match r.st {
                St::Done => t.ok,
                St::Failed => t.danger,
                St::Sending | St::Sent => t.dim,
                St::Working => t.accent,
            };
            ui::dot(g, 8, y + 5, c);
            let head = if r.st == St::Done && !r.app.is_empty() { format!("{} \u{2192} {}", r.app, r.text) } else { r.text.clone() };
            g.text_fit(18, y + 3, &head.replace('\n', " "), 28, if sel { t.ink } else { mix_dim(t, r.st) });
            g.text_right(W - 12, y + 3, r.st.word(), c);
            g.text_fit(18, y + 15, &r.msg.replace('\n', " "), 34, t.faint);
        });
    }
}

/// A label cut into a panel's top edge on the right (like the title).
fn tag_right(g: &mut Canvas, t: &crate::theme::Theme, y: i32, s: &str, c: crate::gfx::Rgb) {
    let w = 6 * s.chars().count() as i32;
    g.fill(W - 14 - w, y, w + 6, 1, t.ground);
    g.text_right(W - 11, y - 4, s, c);
}

fn mix_dim(t: &crate::theme::Theme, st: St) -> crate::gfx::Rgb {
    if st == St::Failed {
        t.dim
    } else {
        t.ink
    }
}

// ---------------------------------------------------------------- detail

struct View {
    r: Req,
}

impl Screen for View {
    fn title(&self) -> String {
        "Request".into()
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        match e {
            Ev::Press(Key::SoftR) | Ev::Press(Key::Ok) => Nav::Pop,
            _ => Nav::Stay,
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let r = &self.r;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("{} {}", r.st.word(), r.id));
        let mut y = 16;
        for l in super::msgs::wrap(&r.text, 37).iter().take(8) {
            g.text(10, y, l, t.ink);
            y += 11;
        }
        ui::divider(g, t, 2, W - 4, y + 4, "agent");
        y += 12;
        let msg = if r.msg.is_empty() { "(nothing yet)" } else { &r.msg };
        for l in super::msgs::wrap(msg, 37).iter().take(9) {
            g.text(10, y, l, t.dim);
            y += 11;
        }
        if !r.link.is_empty() {
            y += 4;
            for l in super::msgs::wrap(&r.link, 37).iter().take(3) {
                g.text(10, y, l, t.faint);
                y += 11;
            }
        }
    }
}
