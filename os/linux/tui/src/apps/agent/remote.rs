//! The Agent's network side: agent.conf, sending a request (Claude Code
//! routine trigger or GitHub issue), finding a request GitHub already has,
//! reading the reply branch, fetching the app and closing an issue. Every
//! step returns a [`Fail`] that says, in words, what went wrong and whether
//! trying again can help. Blocking: run it on the agent worker.

use super::fail::{self, Fail};
use super::voice;
use crate::net::{self, json_q, json_str, Resp};
use std::path::Path;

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
    /// the issue label (issue mode); phone-agent unless set for a test
    pub label: String,
}

impl Conf {
    pub fn load(data: &Path) -> Result<Conf, String> {
        let s = std::fs::read_to_string(data.join("agent.conf")).map_err(|_| "no agent.conf".to_string())?;
        let mut c = Conf { github_api: "https://api.github.com".into(), branch_prefix: "claude/phone-agent-".into(), poll_s: 20, label: "phone-agent".into(), ..Default::default() };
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
                "label" => c.label = v,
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
    pub fn gh(&self) -> Vec<(&'static str, String)> {
        vec![
            ("Authorization", format!("Bearer {}", self.github_token)),
            ("X-GitHub-Api-Version", "2022-11-28".into()),
        ]
    }
    /// GitHub JSON headers for a write.
    pub fn gh_json(&self) -> Vec<(&'static str, String)> {
        let mut h = self.gh();
        h.push(("Content-Type", "application/json".into()));
        h.push(("Accept", "application/vnd.github+json".into()));
        h
    }
    pub fn api(&self, path: &str) -> String {
        format!("{}/repos/{}/{path}", self.github_api, self.repo)
    }
    /// The issue number when `link` is an issue of this repo (one this phone
    /// opened with the owner's token); None for anything else.
    pub fn issue_of(&self, link: &str) -> Option<u64> {
        let rest = link.strip_prefix("https://github.com/")?.strip_prefix(self.repo.as_str())?.strip_prefix("/issues/")?;
        rest.parse().ok()
    }
}

/// One HTTP request, with "no data" said up front and transport errors
/// put in words. Over GPRS a step often fails once and works a moment later
/// (a lost DNS answer, the link being set up again by phoned's data
/// watcher), so a transport failure that is safe to repeat is tried once
/// more here, and a missing route is waited for briefly, before the step
/// fails and the store's backoff takes over.
pub fn call(method: &str, url: &str, h: &[(&str, String)], body: &[u8]) -> Result<Resp, Fail> {
    let mut tried = false;
    loop {
        if !route_soon() {
            return Err(Fail::no_data());
        }
        let f = match net::request(method, url, h, body) {
            Ok(r) => return Ok(r),
            Err(e) => fail::net(&e),
        };
        if tried || !fail::retry_now(method, &f) {
            return Err(f);
        }
        eprintln!("agent: {method} {}: {} ({}), once more", url.split('?').next().unwrap_or(url), f.why, f.raw);
        tried = true;
        std::thread::sleep(std::time::Duration::from_secs(3));
    }
}

/// A default route now, or within ROUTE_WAIT s: phoned's reconnect takes
/// the address and route down and puts them back a few seconds later.
fn route_soon() -> bool {
    const ROUTE_WAIT: u32 = 15;
    for i in 0..=ROUTE_WAIT {
        if net::data_route() {
            return true;
        }
        if i < ROUTE_WAIT {
            std::thread::sleep(std::time::Duration::from_secs(1));
        }
    }
    false
}

/// A recorded request on its voice branch: (branch, seconds).
pub type Voice = (String, f64);

/// What the agent reads: the request, plus where to answer (and, for a
/// voice request, where the audio is).
pub fn payload(id: &str, branch: &str, text: &str, voice: Option<&Voice>) -> String {
    let Some((vb, secs)) = voice else {
        return format!(
            "WeaverOS phone request\nrequest-id: {id}\nreply-branch: {branch}\nInstructions: os/tools/phone-agent/PROMPT.md in the repo.\n\n{text}\n"
        );
    };
    format!(
        "WeaverOS phone request\nrequest-id: {id}\nreply-branch: {branch}\nvoice-branch: {vb}\nvoice-file: {}\nInstructions: os/tools/phone-agent/PROMPT.md in the repo (section \"Voice requests\").\n\n\
         Voice request, {secs:.0} s, IMA ADPCM WAV 16 kHz mono. The language is likely Egyptian Arabic: transcribe it first \
         (os/tools/phone-agent/transcribe.py), then use the context to fix mis-heard words.\n{text}\n",
        voice::FILE
    )
}

/// Send the request; Ok(the session or issue link).
pub fn send(c: &Conf, id: &str, text: &str, voice: Option<&Voice>) -> Result<String, Fail> {
    let branch = format!("{}{id}", c.branch_prefix);
    let body = payload(id, &branch, text, voice);
    if c.mode == "routine" {
        let h = [
            ("Authorization", format!("Bearer {}", c.routine_token)),
            ("anthropic-version", "2023-06-01".into()),
            ("anthropic-beta", "experimental-cc-routine-2026-04-01".into()),
            ("Content-Type", "application/json".into()),
        ];
        let r = call("POST", &c.routine_url, &h, format!("{{\"text\":{}}}", json_q(&body)).as_bytes())?;
        if r.code != 200 {
            let mut f = fail::http("routine", r.code, &r.text());
            if r.code == 401 || r.code == 403 {
                f.why = "The routine refused the token (agent.conf)".into();
            }
            return Err(f);
        }
        return Ok(json_str(&r.text(), "claude_code_session_url").unwrap_or_default());
    }
    let title: String = match voice {
        Some((_, secs)) if text.is_empty() => format!("voice request ({secs:.0} s)"),
        Some((_, secs)) => format!("voice request ({secs:.0} s): {}", one_line(text, 40)),
        None => one_line(text, 60),
    };
    let j = format!("{{\"title\":{},\"body\":{},\"labels\":[{}]}}", json_q(&format!("Phone: {title}")), json_q(&body), json_q(&c.label));
    let r = call("POST", &c.api("issues"), &c.gh_json(), j.as_bytes())?;
    if r.code != 201 {
        return Err(fail::http("issue", r.code, &r.text()));
    }
    issue_link(&r.text()).ok_or_else(|| Fail::local("GitHub answered without the issue link"))
}

fn one_line(s: &str, n: usize) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(n).collect()
}

/// The issue's own html_url (not its author's), from an issue's JSON.
fn issue_link(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    v.get("html_url")?.as_str().map(str::to_string)
}

/// A request a previous try may have opened already (its answer was lost on
/// the way back): the link of the newest labelled issue whose body carries
/// `request-id: <id>`. Only asked on a retry, so a lost answer never makes a
/// second issue.
pub fn find_sent(c: &Conf, id: &str) -> Result<Option<String>, Fail> {
    if c.mode == "routine" {
        return Ok(None);
    }
    let url = c.api(&format!("issues?labels={}&state=all&sort=created&direction=desc&per_page=10", c.label));
    let r = call("GET", &url, &c.gh_json(), &[])?;
    if r.code != 200 {
        return Err(fail::http("issue check", r.code, &r.text()));
    }
    Ok(find_in_list(&r.text(), id))
}

fn find_in_list(json: &str, id: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let mark = format!("request-id: {id}\n");
    v.as_array()?
        .iter()
        .find(|i| i.get("body").and_then(|b| b.as_str()).is_some_and(|b| b.contains(&mark)))
        .and_then(|i| i.get("html_url")?.as_str().map(str::to_string))
}

/// Is the voice branch of a request already on GitHub (a previous try
/// uploaded it)?
pub fn voice_there(c: &Conf, id: &str) -> Result<bool, Fail> {
    let r = call("GET", &c.api(&format!("git/ref/heads/{}", voice::branch(id))), &c.gh_json(), &[])?;
    match r.code {
        200 => Ok(true),
        404 => Ok(false),
        n => Err(fail::http("voice check", n, &r.text())),
    }
}

/// A file from the reply branch: Ok(None) while it is not there yet.
pub fn fetch(c: &Conf, id: &str, path: &str) -> Result<Option<Vec<u8>>, Fail> {
    let mut h = c.gh();
    h.push(("Accept", "application/vnd.github.raw".into()));
    let url = c.api(&format!("contents/{path}?ref={}{id}", c.branch_prefix));
    let r = call("GET", &url, &h, &[])?;
    match r.code {
        200 => Ok(Some(r.body)),
        404 => Ok(None),
        n => Err(fail::http("reply", n, &r.text())),
    }
}

/// The agent's status file on the reply branch.
#[derive(Default, Debug, PartialEq)]
pub struct Status {
    /// working, done or failed
    pub state: String,
    pub message: String,
    pub app: String,
    pub file: String,
    pub en: String,
    pub ar: String,
}

pub fn status(c: &Conf, id: &str) -> Result<Option<Status>, Fail> {
    let Some(b) = fetch(c, id, &format!("phone-agent/{id}/status.json"))? else { return Ok(None) };
    Ok(Some(parse_status(&String::from_utf8_lossy(&b), id)))
}

fn parse_status(s: &str, id: &str) -> Status {
    let v: serde_json::Value = serde_json::from_str(s).unwrap_or_default();
    let f = |k: &str| v.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
    let app = f("app");
    let file = match f("file") {
        x if x.is_empty() => format!("phone-agent/{id}/{app}.wasm"),
        x => x,
    };
    Status { state: f("state"), message: f("message"), app, file, en: f("understood_en"), ar: f("understood_ar") }
}

/// Fetch the delivered app, check it compiles and save it in `apps`;
/// Ok(its name).
pub fn deliver(c: &Conf, id: &str, file: &str, apps: &Path) -> Result<String, Fail> {
    let name = Path::new(file).file_stem().and_then(|n| n.to_str()).unwrap_or("").to_string();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(Fail::local(&format!("The app's file name is odd ({file})")));
    }
    // not on the branch yet: GitHub can lag a push by a few seconds
    let b = fetch(c, id, file)?.ok_or_else(|| Fail { again: true, wait: 20, ..Fail::local("The app is not on the branch yet") })?;
    if b.len() < 8 || &b[..4] != b"\0asm" {
        return Err(Fail::local("The agent's file is not an app"));
    }
    if let Err(e) = wasmi::Module::new(&crate::wasm::engine(), &b[..]) {
        return Err(Fail { raw: e.to_string(), ..Fail::local("The app does not load on this phone") });
    }
    let _ = std::fs::create_dir_all(apps);
    let p = apps.join(format!("{name}.wasm"));
    let tmp = apps.join(format!(".{name}.wasm.part"));
    std::fs::write(&tmp, &b).and_then(|_| std::fs::rename(&tmp, &p)).map_err(|e| Fail { raw: e.to_string(), ..Fail::local("Could not save the app on the card") })?;
    Ok(name)
}

/// Close an issue this phone opened (`done`: completed, else not planned).
pub fn close(c: &Conf, n: u64, done: bool) -> Result<(), Fail> {
    let j = format!("{{\"state\":\"closed\",\"state_reason\":\"{}\"}}", if done { "completed" } else { "not_planned" });
    let r = call("PATCH", &c.api(&format!("issues/{n}")), &c.gh_json(), j.as_bytes())?;
    match r.code {
        200 => Ok(()),
        // gone already: nothing left to close
        404 | 410 => Ok(()),
        n => Err(fail::http("close", n, &r.text())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issue_numbers_only_for_our_repo() {
        let c = Conf { repo: "o/r".into(), ..Default::default() };
        assert_eq!(c.issue_of("https://github.com/o/r/issues/59"), Some(59));
        assert_eq!(c.issue_of("https://github.com/o/other/issues/59"), None);
        assert_eq!(c.issue_of("https://github.com/o/r2/issues/59"), None);
        assert_eq!(c.issue_of("https://claude.ai/code/session_1"), None);
    }

    #[test]
    fn finds_a_sent_request() {
        let j = r#"[{"html_url":"https://github.com/o/r/issues/7","body":"WeaverOS phone request\nrequest-id: 20261116-233803-669d\nreply-branch: x"},
                    {"html_url":"https://github.com/o/r/issues/6","body":null}]"#;
        assert_eq!(find_in_list(j, "20261116-233803-669d").as_deref(), Some("https://github.com/o/r/issues/7"));
        // an id that only starts the same does not match
        assert_eq!(find_in_list(j, "20261116-233803-66"), None);
    }

    #[test]
    fn issue_link_is_the_issue_not_the_user() {
        let j = r#"{"url":"u","user":{"html_url":"https://github.com/someone"},"html_url":"https://github.com/o/r/issues/9"}"#;
        assert_eq!(issue_link(j).as_deref(), Some("https://github.com/o/r/issues/9"));
    }

    #[test]
    fn status_file() {
        let s = parse_status(r#"{"state":"done","message":"Built \"Stop\"","app":"stop","understood_ar":"اعمل"}"#, "id1");
        assert_eq!((s.state.as_str(), s.app.as_str(), s.file.as_str(), s.ar.as_str()), ("done", "stop", "phone-agent/id1/stop.wasm", "اعمل"));
        assert_eq!(parse_status("not json", "x").state, "");
    }
}
