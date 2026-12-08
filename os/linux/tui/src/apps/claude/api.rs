//! The Messages API, pure: the request (headers, body), the SSE stream as
//! events, stop reasons and the mapping of errors to words. No I/O.

use super::conf::Conf;
use crate::apps::agent::fail::Fail;
use serde_json::{json, Value};

pub const VERSION: &str = "2023-06-01";
pub const BETA: &str = "server-side-fallback-2026-07-01";
pub const SYSTEM: &str = "You are Claude on a small keypad phone (240x320 screen, slow mobile data). Answer briefly, in plain text, in the user's language. No tables; code only when asked.";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Role {
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Msg {
    pub role: Role,
    pub text: String,
}

impl Msg {
    #[cfg(test)]
    pub fn user(t: &str) -> Msg {
        Msg { role: Role::User, text: t.into() }
    }
    pub fn assistant(t: &str) -> Msg {
        Msg { role: Role::Assistant, text: t.into() }
    }
}

pub fn url(c: &Conf) -> String {
    format!("{}/v1/messages", c.api_url)
}

pub fn headers(c: &Conf) -> Vec<(&'static str, String)> {
    vec![
        ("x-api-key", c.api_key.clone()),
        ("anthropic-version", VERSION.into()),
        ("content-type", "application/json".into()),
        ("anthropic-beta", BETA.into()),
    ]
}

/// What the API accepts: empty turns dropped, consecutive turns of one role
/// joined (after a failed reply two user turns can follow each other), no
/// leading assistant turn, and no trailing one (an assistant prefill is not
/// sent: the last message is always the user's).
pub fn normalize(msgs: &[Msg]) -> Vec<Msg> {
    let mut out: Vec<Msg> = Vec::new();
    for m in msgs.iter().filter(|m| !m.text.trim().is_empty()) {
        match out.last_mut() {
            Some(l) if l.role == m.role => {
                l.text.push_str("\n\n");
                l.text.push_str(&m.text);
            }
            None if m.role == Role::Assistant => {}
            _ => out.push(m.clone()),
        }
    }
    while out.last().is_some_and(|m| m.role == Role::Assistant) {
        out.pop();
    }
    out
}

/// The request body. Err when there is no user turn to send.
pub fn body(c: &Conf, msgs: &[Msg]) -> Result<String, String> {
    let msgs = normalize(msgs);
    if msgs.is_empty() {
        return Err("nothing to send".into());
    }
    let m: Vec<Value> = msgs.iter().map(|m| json!({"role": if m.role == Role::User { "user" } else { "assistant" }, "content": m.text})).collect();
    // no temperature/top_p/top_k, budget_tokens, thinking "disabled" or prefill
    let v = json!({
        "model": c.model,
        "max_tokens": c.max_tokens,
        "stream": true,
        "system": SYSTEM,
        "messages": m,
        "output_config": {"effort": c.effort},
        "thinking": {"type": "adaptive"},
        "fallbacks": "default",
        "cache_control": {"type": "ephemeral"},
    });
    Ok(v.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stop {
    EndTurn,
    MaxTokens,
    Refusal,
    PauseTurn,
    Other(String),
}

impl Stop {
    pub fn parse(s: &str) -> Stop {
        match s {
            "end_turn" => Stop::EndTurn,
            "max_tokens" => Stop::MaxTokens,
            "refusal" => Stop::Refusal,
            "pause_turn" => Stop::PauseTurn,
            o => Stop::Other(o.into()),
        }
    }
    pub fn as_str(&self) -> &str {
        match self {
            Stop::EndTurn => "end_turn",
            Stop::MaxTokens => "max_tokens",
            Stop::Refusal => "refusal",
            Stop::PauseTurn => "pause_turn",
            Stop::Other(s) => s,
        }
    }
}

/// One stream event the app cares about.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Start { model: String },
    Block { thinking: bool },
    /// thinking text is neither shown nor stored
    Thinking,
    Text(String),
    Stop { reason: Stop, detail: String },
    End,
    Error { kind: String, message: String },
}

/// Incremental SSE reader: feed it bytes as they arrive, split anywhere.
#[derive(Default)]
pub struct Sse {
    line: Vec<u8>,
    event: String,
    data: Vec<String>,
}

impl Sse {
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<Ev> {
        let mut out = Vec::new();
        for &b in bytes {
            if b != b'\n' {
                self.line.push(b);
                continue;
            }
            let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).trim_end_matches('\r').to_string();
            if line.is_empty() {
                if !self.data.is_empty() {
                    out.extend(dispatch(&self.event, &self.data.join("\n")));
                }
                self.event.clear();
                self.data.clear();
            } else if let Some(v) = line.strip_prefix("event:") {
                self.event = v.trim().into();
            } else if let Some(v) = line.strip_prefix("data:") {
                self.data.push(v.strip_prefix(' ').unwrap_or(v).into());
            }
            // comments (":") and other fields are ignored
        }
        out
    }
}

fn s<'a>(v: &'a Value, path: &[&str]) -> &'a str {
    path.iter().try_fold(v, |v, k| v.get(k)).and_then(Value::as_str).unwrap_or("")
}

fn dispatch(event: &str, data: &str) -> Vec<Ev> {
    let Ok(v) = serde_json::from_str::<Value>(data) else { return vec![] };
    let ty = v.get("type").and_then(Value::as_str).unwrap_or(event);
    match ty {
        "message_start" => vec![Ev::Start { model: s(&v, &["message", "model"]).into() }],
        "content_block_start" => {
            let t = s(&v, &["content_block", "type"]);
            let mut o = vec![Ev::Block { thinking: t.contains("thinking") }];
            let first = s(&v, &["content_block", "text"]);
            if t == "text" && !first.is_empty() {
                o.push(Ev::Text(first.into()));
            }
            o
        }
        "content_block_delta" => match s(&v, &["delta", "type"]) {
            "text_delta" if !s(&v, &["delta", "text"]).is_empty() => vec![Ev::Text(s(&v, &["delta", "text"]).into())],
            "thinking_delta" => vec![Ev::Thinking],
            _ => vec![],
        },
        "message_delta" => match v.pointer("/delta/stop_reason").and_then(Value::as_str) {
            Some(r) => {
                let d = v.pointer("/delta/stop_details");
                let detail = d.and_then(|d| ["explanation", "message", "category"].iter().find_map(|k| d.get(k)?.as_str())).unwrap_or("");
                vec![Ev::Stop { reason: Stop::parse(r), detail: detail.into() }]
            }
            None => vec![],
        },
        "message_stop" => vec![Ev::End],
        "error" => vec![Ev::Error { kind: s(&v, &["error", "type"]).into(), message: one_line(s(&v, &["error", "message"])) }],
        _ => vec![], // ping, content_block_stop, unknown
    }
}

fn one_line(m: &str) -> String {
    m.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect()
}

/// The words for an HTTP status (or an in-stream error that stands for one)
/// and the API's own message. `retry_after` is the header's seconds. The
/// text is built from the status and `message` only: never from headers.
pub fn fail_of(code: u16, message: &str, retry_after: Option<u64>) -> Fail {
    let raw = format!("HTTP {code} {message}").trim_end().to_string();
    let says = |lead: &str| if message.is_empty() { lead.to_string() } else { format!("{lead}: {message}") };
    let wait = retry_after.unwrap_or(0);
    match code {
        401 | 403 => Fail::new("The API key was not accepted: check claude.conf", &raw, false, 0),
        400 | 404 | 422 => Fail::new(&says("Claude said"), &raw, false, 0),
        413 => Fail::new("The conversation is too long to send", &raw, false, 0),
        429 => Fail::new("Claude asks to slow down (rate limit)", &raw, true, wait),
        408 | 500..=599 => Fail::new("Claude is busy right now", &raw, true, wait),
        _ => Fail::new(&format!("Claude said no (HTTP {code})"), &raw, false, 0),
    }
}

/// A non-2xx answer: `body` is the API's JSON `{"error":{"type","message"}}`.
pub fn http_fail(code: u16, body: &str, retry_after: Option<u64>) -> Fail {
    let message = serde_json::from_str::<Value>(body).map(|v| one_line(s(&v, &["error", "message"]))).unwrap_or_default();
    fail_of(code, &message, retry_after)
}

/// An `error` event inside a stream.
pub fn event_fail(kind: &str, message: &str) -> Fail {
    let code = match kind {
        "overloaded_error" => 529,
        "rate_limit_error" => 429,
        "authentication_error" => 401,
        "permission_error" => 403,
        "invalid_request_error" => 400,
        "not_found_error" => 404,
        "request_too_large" => 413,
        "api_error" => 500,
        _ => 0,
    };
    fail_of(code, message, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conf() -> Conf {
        Conf::parse("api_key=sk-secret\n").unwrap()
    }

    #[test]
    fn body_golden() {
        let b = body(&conf(), &[Msg::user("hi"), Msg::assistant("hello"), Msg::user("more")]).unwrap();
        let v: Value = serde_json::from_str(&b).unwrap();
        assert_eq!(
            v,
            json!({
                "model": "claude-opus-5-5", "max_tokens": 4096, "stream": true, "system": SYSTEM,
                "messages": [{"role":"user","content":"hi"},{"role":"assistant","content":"hello"},{"role":"user","content":"more"}],
                "output_config": {"effort": "low"}, "thinking": {"type": "adaptive"}, "fallbacks": "default",
                "cache_control": {"type": "ephemeral"}
            })
        );
        for k in ["temperature", "top_p", "top_k", "budget_tokens"] {
            assert!(!b.contains(k), "{k}");
        }
        assert!(!b.contains("disabled") && !b.contains("sk-secret"));
        let h = headers(&conf());
        assert_eq!(h[0], ("x-api-key", "sk-secret".to_string()));
        assert!(h.contains(&("anthropic-version", "2023-06-01".into())) && h.contains(&("anthropic-beta", "server-side-fallback-2026-07-01".into())));
        assert_eq!(url(&conf()), "https://api.anthropic.com/v1/messages");
    }

    #[test]
    fn last_role_is_user_and_turns_join() {
        let m = normalize(&[Msg::assistant("orphan"), Msg::user("a"), Msg::user("b"), Msg::assistant("r"), Msg::user("c"), Msg::assistant("tail")]);
        assert_eq!(m, vec![Msg::user("a\n\nb"), Msg::assistant("r"), Msg::user("c")]);
        assert_eq!(m.last().unwrap().role, Role::User);
        assert!(body(&conf(), &[Msg::assistant("x")]).is_err());
    }

    const STREAM: &str = "event: message_start\r\ndata: {\"type\":\"message_start\",\"message\":{\"model\":\"claude-opus-5-5\",\"role\":\"assistant\"}}\r\n\r\n\
event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":0,\"content_block\":{\"type\":\"thinking\",\"thinking\":\"\"}}\n\n\
event: ping\ndata: {\"type\":\"ping\"}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"hmm\"}}\n\n\
event: content_block_start\ndata: {\"type\":\"content_block_start\",\"index\":1,\"content_block\":{\"type\":\"text\",\"text\":\"\"}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"Héllo \"}}\n\n\
event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"index\":1,\"delta\":{\"type\":\"text_delta\",\"text\":\"مرحبا\"}}\n\n\
event: content_block_stop\ndata: {\"type\":\"content_block_stop\",\"index\":1}\n\n\
event: message_delta\ndata: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{}}\n\n\
event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

    fn expected() -> Vec<Ev> {
        vec![
            Ev::Start { model: "claude-opus-5-5".into() },
            Ev::Block { thinking: true },
            Ev::Thinking,
            Ev::Block { thinking: false },
            Ev::Text("Héllo ".into()),
            Ev::Text("مرحبا".into()),
            Ev::Stop { reason: Stop::EndTurn, detail: String::new() },
            Ev::End,
        ]
    }

    #[test]
    fn sse_same_events_split_at_every_byte() {
        let all = Sse::default().feed(STREAM.as_bytes());
        assert_eq!(all, expected());
        let b = STREAM.as_bytes();
        for cut in 0..=b.len() {
            let mut p = Sse::default();
            let mut got = p.feed(&b[..cut]);
            got.extend(p.feed(&b[cut..]));
            assert_eq!(got, expected(), "cut {cut}");
        }
        let mut p = Sse::default();
        let one: Vec<Ev> = b.iter().flat_map(|x| p.feed(&[*x])).collect();
        assert_eq!(one, expected());
    }

    #[test]
    fn stop_reasons_and_error_events() {
        let ev = |d: &str| Sse::default().feed(format!("data: {d}\n\n").as_bytes());
        let r = ev(r#"{"type":"message_delta","delta":{"stop_reason":"refusal","stop_details":{"category":"cyber","explanation":"no"}}}"#);
        assert_eq!(r, vec![Ev::Stop { reason: Stop::Refusal, detail: "no".into() }]);
        assert_eq!(ev(r#"{"type":"message_delta","delta":{"stop_reason":"max_tokens"}}"#), vec![Ev::Stop { reason: Stop::MaxTokens, detail: String::new() }]);
        assert_eq!(ev(r#"{"type":"message_delta","delta":{"stop_reason":"pause_turn"}}"#)[0], Ev::Stop { reason: Stop::PauseTurn, detail: String::new() });
        assert_eq!(ev(r#"{"type":"message_delta","delta":{"stop_reason":"weird"}}"#)[0], Ev::Stop { reason: Stop::Other("weird".into()), detail: String::new() });
        assert!(ev(r#"{"type":"message_delta","delta":{"stop_reason":null}}"#).is_empty());
        let e = ev(r#"{"type":"error","error":{"type":"overloaded_error","message":"Overloaded"}}"#);
        assert_eq!(e, vec![Ev::Error { kind: "overloaded_error".into(), message: "Overloaded".into() }]);
        assert!(event_fail("overloaded_error", "x").again);
        assert!(!event_fail("authentication_error", "x").again);
        assert!(ev("not json").is_empty());
    }

    #[test]
    fn http_errors_in_words() {
        let key = http_fail(401, r#"{"type":"error","error":{"type":"authentication_error","message":"invalid x-api-key"}}"#, None);
        assert!(!key.again && key.why.contains("claude.conf"));
        assert_eq!(http_fail(403, "", None).why, key.why);
        let rl = http_fail(429, r#"{"error":{"message":"slow"}}"#, Some(17));
        assert!(rl.again && rl.wait == 17 && rl.why.contains("slow down"));
        for c in [500, 529, 503] {
            assert!(http_fail(c, "", None).again, "{c}");
        }
        let bad = http_fail(400, r#"{"error":{"type":"invalid_request_error","message":"max_tokens: too\nbig"}}"#, None);
        assert_eq!((bad.again, bad.why.as_str()), (false, "Claude said: max_tokens: too big"));
        assert_eq!(bad.raw, "HTTP 400 max_tokens: too big");
        assert!(!http_fail(413, "", None).again);
        assert!(!http_fail(418, "", None).again);
    }
}
