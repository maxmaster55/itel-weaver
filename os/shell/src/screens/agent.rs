//! The agent. Violet is the agent's colour and only the agent's.
//!
//! A core of violet cells orbits while it works. Type what app you want;
//! the agent on the itel hub writes it (`/api/build`), the hub's checker
//! test-runs it, and this screen downloads it into the apps folder and
//! offers to open it. The hub's password is asked once and swapped for a
//! key kept in settings (`hub_key`). Builds without a data link say so and
//! point to the hub's web page and the SD card instead. `*` opens Apps.
//!
//! Voice: hold `#` and say the app. The microphone records to the card, the
//! hub turns the recording into words (`/api/dictate`) and they land in the
//! text field to check before Build.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;

use wp_living::cells::{cell_sized, COLS};
use wp_living::{palette as P, text, unit, Framebuffer, W};

use crate::motion::{Anim, Policy};
use crate::platform::{HttpAnswer, HttpRequest, HttpState, Key, NetLink, Platform};
use crate::script::{self, Value};
use crate::ui::{self, Ctx, InputMode, TextInput};
use crate::{Nav, Screen, Sys};

/// The itel hub (apps/itel-hub), where the builder runs.
pub const HUB: &str = "https://itel-hub.onrender.com";
/// Seconds between "is it ready?" questions.
const POLL_MS: u32 = 4000;
/// Give up waiting on one build after this long; it stays on the hub.
const BUILD_MAX_MS: u32 = 6 * 60 * 1000;
/// A built app is at most 64 KB; JSON escaping can nearly double that.
const ANSWER_MAX: u32 = 160 * 1024;
const FORM: &str = "application/x-www-form-urlencoded";
/// Where the spoken request is recorded.
const VOICE_FILE: &str = "/sdcard/dictate.amr";
/// Longest recording: AMR is about 1.6 KB a second and a POST carries 64 KB.
const VOICE_MAX_MS: u32 = 30_000;
const VOICE_MAX_BYTES: usize = 60 * 1024;
/// Most characters taken from the hub's transcript.
const VOICE_TEXT_MAX: usize = 300;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Login,
    Build,
    Poll(u32),
    /// Send the recording, get its words back.
    Dictate,
}

struct Job {
    step: Step,
    /// A request for `step` is in flight.
    running: bool,
    /// Do not start the next request before this time.
    wait_until: u32,
    started: u32,
    /// We asked for the link once already.
    connect_asked: bool,
    received: u32,
}

pub struct Agent {
    q: TextInput,
    /// Some while the hub's password is being typed.
    pw: Option<TextInput>,
    password: String,
    request: String,
    job: Option<Job>,
    link: NetLink,
    excite: Anim,
    answer: Option<String>,
    /// Installed: (name, id, code), opened with OK.
    installed: Option<(String, String, String)>,
    /// The last failure was the certificate: the next try may go on anyway.
    cert_retry: bool,
    trust: bool,
    /// Recording since this tick.
    rec: Option<u32>,
    /// A finished recording on its way to the hub.
    voice: Option<alloc::vec::Vec<u8>>,
}

impl Default for Agent {
    fn default() -> Self {
        Self::new()
    }
}

/// `application/x-www-form-urlencoded` for one value.
pub fn form_escape(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// The file name the hub gives an app (builder.slug).
pub fn slug(name: &str) -> String {
    let mut s = String::new();
    for c in name.chars().flat_map(|c| c.to_lowercase()) {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            s.push(c);
        } else if !s.ends_with('-') {
            s.push('-');
        }
    }
    let s: String = s.trim_matches('-').chars().take(24).collect();
    let s = String::from(s.trim_end_matches('-'));
    if s.is_empty() { String::from("app") } else { s }
}

fn field(v: &Value, key: &str) -> Value {
    match v {
        Value::Map(m) => script::map_get(m, key),
        _ => Value::Nil,
    }
}

fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::Str(s) => Some(String::from(&**s)),
        _ => None,
    }
}

impl Agent {
    pub fn new() -> Self {
        Agent {
            q: TextInput::new(InputMode::Sentence),
            pw: None,
            password: String::new(),
            request: String::new(),
            job: None,
            link: NetLink::Unavailable,
            excite: Anim::new(0.0, 0.6, 0.3),
            answer: None,
            installed: None,
            cert_retry: false,
            trust: false,
            rec: None,
            voice: None,
        }
    }

    fn begin(&mut self, step: Step, now: u32) {
        self.job = Some(Job { step, running: false, wait_until: now, started: now, connect_asked: false, received: 0 });
        self.answer = None;
        self.cert_retry = false;
    }

    fn fail(&mut self, why: &str) {
        self.job = None;
        self.answer = Some(String::from(why));
    }

    /// Start the request for the job's step. The link is up.
    fn send(&mut self, sys: &Sys, p: &mut dyn Platform) {
        let Some(job) = &mut self.job else { return };
        let (url, body) = match job.step {
            Step::Login => (format!("{HUB}/api/login"), Some(format!("p={}", form_escape(&self.password)))),
            Step::Build => (
                format!("{HUB}/api/build"),
                Some(format!("s={}&t={}", sys.prefs.hub_key, form_escape(&self.request))),
            ),
            Step::Poll(id) => (format!("{HUB}/api/app?id={id}&s={}", sys.prefs.hub_key), None),
            Step::Dictate => (format!("{HUB}/api/dictate?s={}", sys.prefs.hub_key), None),
        };
        let mut req = match (&body, job.step, &self.voice) {
            (_, Step::Dictate, Some(audio)) => HttpRequest::post(&url, "audio/amr", audio),
            (Some(b), _, _) => HttpRequest::post(&url, FORM, b.as_bytes()),
            _ => HttpRequest::get(&url),
        };
        req.trust_any_cert = self.trust;
        req.max_body = ANSWER_MAX;
        job.running = true;
        job.received = 0;
        // A failed start is reported by the next poll.
        let _ = p.http_start(&req);
    }

    fn answered(&mut self, a: HttpAnswer, sys: &mut Sys, p: &mut dyn Platform, now: u32) {
        let Some(step) = self.job.as_ref().map(|j| j.step) else { return };
        if a.truncated {
            return self.fail("The hub's answer was too big for the phone.");
        }
        let v = core::str::from_utf8(&a.body).ok().and_then(script::from_json).unwrap_or(Value::Nil);
        let error = text_of(&field(&v, "error"));
        if a.status == 401 && step != Step::Login {
            // The hub's password changed: ask again, then carry on.
            sys.prefs.hub_key.clear();
            sys.prefs_dirty = true;
            self.job = None;
            self.pw = Some(TextInput::new(InputMode::Lower));
            self.answer = Some(String::from("The hub asks for its password again."));
            return;
        }
        match step {
            Step::Login => {
                if a.status == 401 {
                    self.job = None;
                    self.password.clear();
                    self.pw = Some(TextInput::new(InputMode::Lower));
                    self.answer = Some(String::from("Wrong password. Try again."));
                    return;
                }
                match text_of(&field(&v, "s")) {
                    Some(k) if crate::prefs::valid_hub_key(&k) => {
                        sys.prefs.hub_key = k;
                        sys.prefs_dirty = true;
                        self.password.clear();
                        self.begin(if self.voice.is_some() { Step::Dictate } else { Step::Build }, now);
                    }
                    _ => self.fail(&error.unwrap_or_else(|| format!("The hub did not answer the login (HTTP {}).", a.status))),
                }
            }
            Step::Build => match field(&v, "id") {
                Value::Num(n) if n >= 1.0 => {
                    let job = self.job.as_mut().unwrap();
                    job.step = Step::Poll(n as u32);
                    job.wait_until = now.wrapping_add(POLL_MS);
                }
                _ => self.fail(&error.unwrap_or_else(|| {
                    format!("The hub could not start the build (HTTP {}). It may be waking up: try again in a minute.", a.status)
                })),
            },
            Step::Dictate => {
                self.job = None;
                self.voice = None;
                match text_of(&field(&v, "text")).map(|t| String::from(t.trim())) {
                    Some(t) if !t.is_empty() => {
                        if !self.q.text.is_empty() && !self.q.text.ends_with(' ') {
                            self.q.text.push(' ');
                        }
                        self.q.text.extend(t.chars().take(VOICE_TEXT_MAX));
                        self.answer = Some(String::from("Check the words, then press Build."));
                    }
                    Some(_) => self.answer = Some(String::from("The hub heard no words. Hold # and try again.")),
                    None => self.fail(&error.unwrap_or_else(|| {
                        format!("The hub could not turn the recording into words (HTTP {}).", a.status)
                    })),
                }
            }
            Step::Poll(_) => {
                let status = text_of(&field(&v, "status")).unwrap_or_default();
                match status.as_str() {
                    "building" => {
                        let job = self.job.as_mut().unwrap();
                        if now.wrapping_sub(job.started) > BUILD_MAX_MS {
                            self.fail("Still building after six minutes. It will be on itel-hub.onrender.com/build when done.");
                        } else {
                            job.wait_until = now.wrapping_add(POLL_MS);
                        }
                    }
                    "ready" => {
                        let code = text_of(&field(&v, "code")).unwrap_or_default();
                        let name = text_of(&field(&v, "name"))
                            .or_else(|| script::header(&code, "name").map(String::from))
                            .unwrap_or_else(|| String::from("New app"));
                        self.job = None;
                        self.install(name, code, p);
                    }
                    "failed" => {
                        let why = text_of(&field(&v, "problem")).unwrap_or_default();
                        self.fail(&format!("The agent could not make a working app. {why}"));
                    }
                    _ => self.fail(&error.unwrap_or_else(|| format!("Odd answer from the hub (HTTP {}).", a.status))),
                }
            }
        }
    }

    /// Write the app into the apps folder, next to any app of the same name.
    fn install(&mut self, name: String, code: String, p: &mut dyn Platform) {
        let dir = p.apps_dir();
        let _ = p.create_dir(dir);
        let base = slug(&name);
        for n in 1..10 {
            let id = if n == 1 { base.clone() } else { format!("{base}-{n}") };
            let path = format!("{dir}/{id}.wapp");
            if p.read_file_prefix(&path, 1).is_some() {
                continue;
            }
            return match p.write_file(&path, code.as_bytes(), false) {
                Ok(()) => {
                    self.answer = Some(format!("Installed {name}. OK opens it; it is in Apps too."));
                    self.installed = Some((name, id, code));
                    self.q.text.clear();
                }
                Err(e) => self.fail(&format!("Could not save the app on the card: {e}")),
            };
        }
        self.fail("Too many apps with this name on the card.");
    }

    /// Hold #: record the request instead of typing it.
    fn start_voice(&mut self, p: &mut dyn Platform, now: u32) {
        if self.link == NetLink::Unavailable {
            self.answer = Some(String::from("No internet in this build, so the hub cannot hear you."));
        } else if p.record_start(VOICE_FILE) {
            self.rec = Some(now);
            self.installed = None;
            self.answer = Some(String::from("Listening. Say the app you want, then press any key."));
        } else {
            self.answer = Some(String::from("Could not record: no microphone in this build, or no SD card."));
        }
    }

    /// Close the recording and send it to the hub.
    fn end_voice(&mut self, sys: &mut Sys, p: &mut dyn Platform, now: u32) {
        if self.rec.take().is_none() {
            return;
        }
        p.record_stop();
        let audio = p.read_file_prefix(VOICE_FILE, VOICE_MAX_BYTES).unwrap_or_default();
        let _ = p.remove_file(VOICE_FILE);
        if audio.len() < 64 {
            self.answer = Some(String::from("Nothing was recorded."));
            return;
        }
        self.voice = Some(audio);
        self.excite.kick(12.0);
        if sys.prefs.hub_key.is_empty() {
            self.pw = Some(TextInput::new(InputMode::Lower));
            self.answer = Some(String::from("Once only: the itel hub's password."));
        } else {
            self.begin(Step::Dictate, now);
        }
    }

    fn start_build(&mut self, sys: &mut Sys, now: u32) {
        if self.job.is_some() {
            sys.say("The agent is still working.");
            return;
        }
        if self.q.text.trim().is_empty() {
            sys.say("Type the app you want first.");
            return;
        }
        if self.link == NetLink::Unavailable {
            self.answer = Some(String::from(
                "No internet in this build. Say the app at itel-hub.onrender.com/build, then put the \
                 file in the SD card's apps folder. Press * for Apps.",
            ));
            return;
        }
        self.request = String::from(self.q.text.trim());
        self.installed = None;
        self.excite.kick(12.0);
        if sys.prefs.hub_key.is_empty() {
            self.pw = Some(TextInput::new(InputMode::Lower));
            self.answer = Some(String::from("Once only: the itel hub's password."));
        } else {
            self.begin(Step::Build, now);
        }
    }
}

impl Screen for Agent {
    fn tick(&mut self, sys: &mut Sys, p: &mut dyn Platform, now: u32) {
        self.link = p.net_link();
        if self.rec.is_some_and(|t| now.wrapping_sub(t) >= VOICE_MAX_MS) {
            self.end_voice(sys, p, now);
        }
        let Some(job) = &mut self.job else { return };
        if !job.running {
            if (now.wrapping_sub(job.wait_until) as i32) < 0 {
                return;
            }
            match self.link {
                NetLink::Online => self.send(sys, p),
                NetLink::Connecting => {}
                NetLink::Unavailable => self.fail("No internet in this build."),
                NetLink::Off | NetLink::Failed(_) if !job.connect_asked => {
                    job.connect_asked = true;
                    if !p.net_connect() {
                        self.fail("Mobile data could not start.");
                    }
                }
                NetLink::Failed(why) => self.fail(why),
                NetLink::Off => self.fail("Mobile data is off."),
            }
            return;
        }
        match p.http_poll() {
            HttpState::Busy(n) => job.received = n,
            HttpState::Done(a) => {
                job.running = false;
                self.excite.kick(4.0);
                self.answered(a, sys, p, now);
            }
            HttpState::Failed(why) => {
                self.cert_retry = why.contains("certificate");
                let msg = if self.cert_retry {
                    format!("{why} Press OK to go on without checking it.")
                } else {
                    why
                };
                self.fail(&msg);
            }
            HttpState::Idle => self.fail("The request was lost. Try again."),
        }
    }

    fn long(&mut self, k: Key, _sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        if k == Key::Hash && self.pw.is_none() && self.job.is_none() && self.rec.is_none() {
            self.start_voice(p, now);
            return Nav::Stay;
        }
        if self.rec.is_some() {
            return Nav::Stay;
        }
        match &mut self.pw {
            Some(pw) => pw.long(k),
            None => self.q.long(k),
        };
        Nav::Stay
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        self.link = p.net_link();
        if self.rec.is_some() {
            self.end_voice(sys, p, now);
            return if k == Key::End { Nav::Pop } else { Nav::Stay };
        }
        if let Some(pw) = &mut self.pw {
            if pw.key(k, now) {
                return Nav::Stay;
            }
            match k {
                Key::SoftL | Key::Ok if !pw.text.is_empty() => {
                    self.password = core::mem::take(&mut pw.text);
                    self.pw = None;
                    self.begin(Step::Login, now);
                }
                Key::SoftR => {
                    if !pw.backspace() {
                        self.pw = None;
                        self.voice = None;
                        self.answer = None;
                    }
                }
                Key::End => return Nav::Pop,
                _ => {}
            }
            return Nav::Stay;
        }
        if self.job.is_some() {
            if matches!(k, Key::SoftR | Key::End) {
                let voice = self.voice.take().is_some();
                self.job = None;
                p.http_cancel();
                let _ = p.http_poll();
                self.answer = Some(String::from(if voice {
                    "Stopped."
                } else {
                    "Stopped. A build already started finishes on the hub."
                }));
                if k == Key::End {
                    return Nav::Pop;
                }
            }
            return Nav::Stay;
        }
        if k == Key::Star && self.q.text.is_empty() {
            return Nav::Push(Box::new(super::apps::AppList::new()));
        }
        if self.q.key(k, now) {
            self.excite.kick(3.0);
            self.installed = None;
            return Nav::Stay;
        }
        match k {
            Key::SoftL | Key::Ok => {
                if let (Some((name, id, code)), true) = (&self.installed, self.q.text.is_empty()) {
                    let run = super::apps::AppRun::open(name, id, Ok(code.clone()), p, now);
                    return Nav::Push(Box::new(run));
                }
                if self.cert_retry {
                    self.trust = true;
                }
                self.start_build(sys, now);
            }
            Key::SoftR => {
                if !self.q.backspace() {
                    return Nav::Pop;
                }
            }
            Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn leave(&mut self, p: &mut dyn Platform) {
        if self.rec.take().is_some() {
            p.record_stop();
            let _ = p.remove_file(VOICE_FILE);
        }
        self.voice = None;
        if self.job.as_ref().is_some_and(|j| j.running) {
            p.http_cancel();
            let _ = p.http_poll();
        }
        self.job = None;
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        if let Some(pw) = &self.pw {
            return (if pw.text.is_empty() { "" } else { "Log in" }, "", if pw.text.is_empty() { "Back" } else { "Del" });
        }
        if self.rec.is_some() {
            return ("Done", "", "");
        }
        if self.job.is_some() {
            return ("", "", "Stop");
        }
        let l = if self.installed.is_some() && self.q.text.is_empty() {
            "Open"
        } else if self.cert_retry {
            "Trust"
        } else {
            "Build"
        };
        (l, "", if self.q.text.is_empty() { "Back" } else { "Del" })
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let working = self.job.is_some();
        if working {
            self.excite.to(5.0);
        } else {
            self.excite.to(0.0);
        }
        let e = self.excite.at(cx.now, cx.policy);
        let t = cx.now as f32 / 1000.0;
        let (ccx, ccy) = (COLS as f32 / 2.0 - 0.5, 13.0);
        // Orbiting motes around a breathing core.
        let n = if cx.policy == Policy::Full { 22 } else { 10 };
        for i in 0..n {
            let r = 3.5 + unit(i * 3) * 5.0 + e * 0.15;
            let speed = 0.6 + unit(i * 7) * 0.9;
            let a = unit(i * 11) * 6.283 + t * speed * if i % 2 == 0 { 1.0 } else { -1.0 };
            let x = ccx + libm::cosf(a) * r;
            let y = ccy + libm::sinf(a) * r * 0.8;
            let c = P::mix(P::agent(), P::DORMANT, (r - 3.5) / 7.0);
            cell_sized(fb, x, y, 3, c);
        }
        let pulse = libm::sinf(t * 2.2) * 0.5 + 0.5;
        for dy in -1..=1 {
            for dx in -1..=1 {
                let core = dx == 0 && dy == 0;
                let c = if core { P::agent_core() } else { P::mix(P::agent(), P::agent_core(), pulse * 0.4) };
                cell_sized(fb, ccx + dx as f32, ccy + dy as f32, 5, c);
            }
        }
        fb.add((ccx * 6.0) as i32 - 14, (ccy * 6.0) as i32 - 14, 34, 34, P::agent(), (25.0 + pulse * 25.0 + e * 4.0).min(120.0) as u32);

        if let Some(pw) = &self.pw {
            text::centred(fb, W as i32 / 2, 140, "Hub password", P::agent());
            // Show the letter being typed, hide the rest.
            let n = pw.text.chars().count();
            let shown: String = pw.text.chars().enumerate().map(|(i, c)| if i + 1 == n { c } else { '*' }).collect();
            ui::field(fb, 12, 166, 216, &TextInput::with(&shown, pw.mode), cx.now, P::agent());
        } else {
            text::centred(fb, W as i32 / 2, 140, "Build an app", P::agent());
            ui::field(fb, 12, 166, 216, &self.q, cx.now, P::agent());
        }
        let status;
        let msg: Option<&str> = match &self.job {
            Some(j) => {
                status = match (j.step, self.link) {
                    (_, NetLink::Connecting) | (_, NetLink::Off) => String::from("Connecting mobile data..."),
                    (Step::Login, _) => String::from("Logging in to the hub..."),
                    (Step::Build, _) => String::from("Sending your request..."),
                    (Step::Dictate, _) => String::from("Sending your voice to the hub..."),
                    (Step::Poll(_), _) => {
                        let s = cx.now.wrapping_sub(j.started) / 1000;
                        format!("The agent is writing and testing your app... {s} s")
                    }
                };
                Some(&status)
            }
            None => self.answer.as_deref(),
        };
        let msg = msg.unwrap_or("Type what it should do, e.g. \"a shopping list\", or hold # and say it. * opens Apps.");
        let c = if working { P::agent() } else { P::DIM };
        text::small(|| text::wrap(Some(fb), 14, 200, 40, msg, 0, 11, c));
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::MockPlatform;
    use alloc::vec;

    fn sys() -> Sys {
        crate::Shell::new_minimal().sys
    }

    fn json(status: u16, body: &str) -> HttpState {
        HttpState::Done(HttpAnswer { status, body: body.as_bytes().to_vec(), truncated: false, untrusted: false })
    }

    fn typed(a: &mut Agent, s: &str) {
        a.q.text = String::from(s);
    }

    #[test]
    fn helpers_match_the_hub() {
        assert_eq!(slug("Tip Calc!"), "tip-calc");
        assert_eq!(slug(""), "app");
        assert_eq!(slug("A very long app name that goes on"), "a-very-long-app-name-tha");
        assert_eq!(form_escape("a b&c=d/é"), "a+b%26c%3Dd%2F%C3%A9");
    }

    #[test]
    fn voice_records_uploads_and_fills_the_field() {
        let (mut a, mut p, mut s) = (Agent::new(), MockPlatform::new(), sys());
        p.net = Some(NetLink::Online);
        s.prefs.hub_key = String::from("abc123");
        a.tick(&mut s, &mut p, 0);
        // No microphone: says so, nothing recorded.
        a.long(Key::Hash, &mut s, &mut p, 0);
        assert!(a.rec.is_none() && a.answer.as_deref().unwrap().contains("Could not record"));
        // With one: hold #, speak, any key.
        p.mic = Some(vec![7u8; 4000]);
        a.long(Key::Hash, &mut s, &mut p, 10);
        assert!(a.rec.is_some() && p.recording.is_some());
        assert_eq!(a.softkeys().0, "Done");
        a.key(Key::Ok, &mut s, &mut p, 2000);
        assert!(a.rec.is_none() && p.recording.is_none());
        a.tick(&mut s, &mut p, 2040);
        assert_eq!(p.http_started.last().unwrap().0, "https://itel-hub.onrender.com/api/dictate?s=abc123");
        assert_eq!(p.http_bodies.last().unwrap().len(), 4000);
        p.http_script.push(json(200, r#"{"text": " a shopping list "}"#));
        a.tick(&mut s, &mut p, 3000);
        assert_eq!(a.q.text, "a shopping list");
        assert!(a.job.is_none() && a.voice.is_none());
        // The hub without speech-to-text says why.
        a.long(Key::Hash, &mut s, &mut p, 4000);
        a.tick(&mut s, &mut p, 4000 + VOICE_MAX_MS); // the 30 s limit ends it
        assert!(a.rec.is_none());
        p.http_script.push(json(503, r#"{"error": "Speech-to-text is not set up on the hub."}"#));
        a.tick(&mut s, &mut p, 5000 + VOICE_MAX_MS);
        assert!(a.answer.as_deref().unwrap().contains("not set up"));
    }

    #[test]
    fn says_so_without_internet() {
        let (mut a, mut p, mut s) = (Agent::new(), MockPlatform::new(), sys());
        a.tick(&mut s, &mut p, 0);
        typed(&mut a, "A shopping list");
        a.key(Key::Ok, &mut s, &mut p, 0);
        assert!(a.answer.as_deref().unwrap().contains("No internet"));
        assert!(a.pw.is_none() && a.job.is_none());
        assert!(p.http_started.is_empty());
    }

    #[test]
    fn logs_in_once_builds_and_installs() {
        let (mut a, mut p, mut s) = (Agent::new(), MockPlatform::new(), sys());
        p.net = Some(NetLink::Off);
        p.net_after_connect = Some(NetLink::Online);
        p.written = Some(vec![(String::from("/sdcard/apps/shopping.wapp"), b"old".to_vec())]);
        a.tick(&mut s, &mut p, 0);
        typed(&mut a, "A shopping list");
        a.key(Key::Ok, &mut s, &mut p, 0);
        // No key yet: the password first.
        assert!(a.pw.is_some());
        a.pw.as_mut().unwrap().text = String::from("pw&1");
        a.key(Key::Ok, &mut s, &mut p, 0);
        a.tick(&mut s, &mut p, 10); // link off: bring it up
        assert_eq!(p.net_connects, 1);
        a.tick(&mut s, &mut p, 20);
        assert_eq!(p.http_started.last().unwrap().0, "https://itel-hub.onrender.com/api/login");
        assert_eq!(p.http_bodies.last().unwrap(), b"p=pw%261");
        p.http_script = vec![json(200, r#"{"s": "abc123"}"#)];
        a.tick(&mut s, &mut p, 30);
        assert_eq!(s.prefs.hub_key, "abc123");
        assert!(s.prefs_dirty);
        a.tick(&mut s, &mut p, 40);
        assert_eq!(p.http_started.last().unwrap().0, "https://itel-hub.onrender.com/api/build");
        assert_eq!(p.http_bodies.last().unwrap(), b"s=abc123&t=A+shopping+list");
        p.http_script = vec![json(200, r#"{"id": 7}"#)];
        a.tick(&mut s, &mut p, 50);
        let n = p.http_started.len();
        a.tick(&mut s, &mut p, 100); // waits between polls
        assert_eq!(p.http_started.len(), n);
        a.tick(&mut s, &mut p, 50 + POLL_MS);
        assert_eq!(p.http_started.last().unwrap().0, "https://itel-hub.onrender.com/api/app?id=7&s=abc123");
        p.http_script = vec![json(200, r#"{"id": 7, "status": "building", "name": null, "code": "", "problem": null}"#)];
        a.tick(&mut s, &mut p, 60 + POLL_MS);
        assert!(a.job.is_some());
        a.tick(&mut s, &mut p, 60 + 2 * POLL_MS);
        p.http_script = vec![json(
            200,
            r#"{"id": 7, "status": "ready", "name": "Shopping", "code": "// name: Shopping\nfn draw() { clear(\"black\") }\n", "problem": null}"#,
        )];
        a.tick(&mut s, &mut p, 70 + 2 * POLL_MS);
        assert!(a.job.is_none(), "{:?}", a.answer);
        let w = p.written.as_ref().unwrap();
        // The old shopping.wapp is kept; the new one goes next to it.
        assert_eq!(w.last().unwrap().0, "/sdcard/apps/shopping-2.wapp");
        assert!(w.last().unwrap().1.starts_with(b"// name: Shopping"));
        assert_eq!(a.softkeys().0, "Open");
        assert!(matches!(a.key(Key::Ok, &mut s, &mut p, 0), Nav::Push(_)));
    }

    #[test]
    fn a_stale_key_asks_for_the_password_again() {
        let (mut a, mut p, mut s) = (Agent::new(), MockPlatform::new(), sys());
        p.net = Some(NetLink::Online);
        s.prefs.hub_key = String::from("dead");
        a.tick(&mut s, &mut p, 0);
        typed(&mut a, "Dice");
        a.key(Key::Ok, &mut s, &mut p, 0);
        assert!(a.pw.is_none());
        a.tick(&mut s, &mut p, 1);
        p.http_script = vec![json(401, r#"{"error": "login needed"}"#)];
        a.tick(&mut s, &mut p, 2);
        assert!(a.pw.is_some());
        assert!(s.prefs.hub_key.is_empty());
    }

    #[test]
    fn a_failed_build_says_why_and_wrong_password_retries() {
        let (mut a, mut p, mut s) = (Agent::new(), MockPlatform::new(), sys());
        p.net = Some(NetLink::Online);
        s.prefs.hub_key = String::from("abc");
        a.tick(&mut s, &mut p, 0);
        typed(&mut a, "Thing");
        a.key(Key::Ok, &mut s, &mut p, 0);
        a.tick(&mut s, &mut p, 1);
        p.http_script = vec![json(200, r#"{"id": 3}"#)];
        a.tick(&mut s, &mut p, 2);
        a.tick(&mut s, &mut p, 2 + POLL_MS);
        p.http_script = vec![json(200, r#"{"status": "failed", "problem": "line 3: oops"}"#)];
        a.tick(&mut s, &mut p, 3 + POLL_MS);
        assert!(a.answer.as_deref().unwrap().contains("line 3: oops"));

        s.prefs.hub_key.clear();
        a.key(Key::Ok, &mut s, &mut p, 0);
        a.pw.as_mut().unwrap().text = String::from("bad");
        a.key(Key::Ok, &mut s, &mut p, 0);
        a.tick(&mut s, &mut p, 10);
        p.http_script = vec![json(401, r#"{"error": "wrong password"}"#)];
        a.tick(&mut s, &mut p, 11);
        assert!(a.pw.is_some());
        assert!(a.answer.as_deref().unwrap().contains("Wrong password"));
    }

    #[test]
    fn certificate_trouble_needs_a_second_ok() {
        let (mut a, mut p, mut s) = (Agent::new(), MockPlatform::new(), sys());
        p.net = Some(NetLink::Online);
        s.prefs.hub_key = String::from("abc");
        a.tick(&mut s, &mut p, 0);
        typed(&mut a, "Thing");
        a.key(Key::Ok, &mut s, &mut p, 0);
        a.tick(&mut s, &mut p, 1);
        assert!(!p.http_started.last().unwrap().1);
        p.http_script = vec![HttpState::Failed(String::from("The server's certificate is not trusted by this phone."))];
        a.tick(&mut s, &mut p, 2);
        assert_eq!(a.softkeys().0, "Trust");
        a.key(Key::Ok, &mut s, &mut p, 3);
        a.tick(&mut s, &mut p, 4);
        assert!(p.http_started.last().unwrap().1);
    }
}
