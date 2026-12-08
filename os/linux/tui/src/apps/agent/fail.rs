//! Why an Agent step failed, in words the owner can act on, and whether
//! trying again later can help. The raw error stays alongside for the chat's
//! details and the log.
//!
//! Seen on the phone (requests.tsv, 2026-11-15/16): every send failure was a
//! DNS lookup on EDGE ("failed to lookup address information"), and the owner
//! pressed Retry five times in four minutes while data was down; each try
//! failed at once and made a new request.

/// A failed step.
#[derive(Clone, Debug, PartialEq)]
pub struct Fail {
    /// a few words for the screen
    pub why: String,
    /// what the network or GitHub said
    pub raw: String,
    /// trying again later can help (no data, timeouts, GitHub busy)
    pub again: bool,
    /// the least wait before the next try, seconds
    pub wait: u64,
    /// it failed before a byte reached the server (no route, no DNS,
    /// refused): the request certainly did not arrive
    pub before: bool,
}

impl Fail {
    pub(crate) fn new(why: &str, raw: &str, again: bool, wait: u64) -> Fail {
        Fail { why: why.into(), raw: raw.into(), again, wait, before: false }
    }
    fn early(self) -> Fail {
        Fail { before: true, ..self }
    }
    /// No default route: mobile data is off or down.
    pub fn no_data() -> Fail {
        Fail::new("No data connection", "no default route", true, 10).early()
    }
    /// A local problem that will not go away by itself.
    pub fn local(why: &str) -> Fail {
        Fail::new(why, why, false, 0)
    }
}

/// A transport error from `net::request` (DNS, TCP, TLS, timeouts).
pub fn net(raw: &str) -> Fail {
    let e = raw.to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|k| e.contains(k));
    if has(&["no dns answer", "lookup address", "name resolution"]) {
        Fail::new("Can't look up GitHub (DNS)", raw, true, 10).early()
    } else if has(&["unreachable", "no route"]) {
        Fail::new("No data connection", raw, true, 10).early()
    } else if has(&["connection refused"]) {
        Fail::new("The connection dropped", raw, true, 10).early()
    } else if has(&["timed out", "temporarily unavailable", "would block"]) {
        Fail::new("The network is too slow (timed out)", raw, true, 15)
    } else if has(&["notvalidyet", "expired"]) {
        // certificates are checked against the phone's clock
        Fail::new("The phone's clock looks wrong", raw, true, 60)
    } else if has(&["certificate", "tls", "handshake", "alert"]) {
        Fail::new("Secure link refused", raw, true, 60)
    } else if has(&["too large"]) {
        Fail::new("GitHub's answer was too big", raw, false, 0)
    } else {
        // refused, reset, broken pipe, cut off mid-answer
        Fail::new("The connection dropped", raw, true, 10)
    }
}

/// An HTTP answer that is not what the step wanted. `what` names the step
/// ("issue", "voice blob", ...); `body` is GitHub's JSON.
pub fn http(what: &str, code: u16, body: &str) -> Fail {
    let msg = crate::net::json_str(body, "message").unwrap_or_default();
    let raw = format!("{what}: HTTP {code} {msg}").trim_end().to_string();
    match code {
        401 => Fail::new("GitHub refused the token (agent.conf)", &raw, false, 0),
        403 | 429 if msg.to_ascii_lowercase().contains("rate limit") || code == 429 => Fail::new("GitHub asks to slow down", &raw, true, 120),
        403 => Fail::new("The token may not do this (agent.conf)", &raw, false, 0),
        404 => Fail::new("Repo not found, or the token can't see it", &raw, false, 0),
        410 => Fail::new("Issues are turned off on the repo", &raw, false, 0),
        422 => Fail::new("GitHub refused the request", &raw, false, 0),
        408 | 500..=599 => Fail::new("GitHub is busy right now", &raw, true, 30),
        _ => Fail::new("GitHub said no", &raw, false, 0),
    }
}

/// Whether a failed request may go again at once (once, a few seconds
/// later): only when the failure can pass by itself and repeating it cannot
/// make a second copy, that is it failed before a byte reached the server
/// (DNS, no route, refused) or it only reads (GET). A timeout is not
/// repeated here: it already took 20-45 s, and the backoff waits longer.
pub fn retry_now(method: &str, f: &Fail) -> bool {
    f.again && f.wait < 60 && !f.why.contains("timed out") && (f.before || method == "GET")
}

/// Seconds to wait before try `n` (1 = the first retry): 5 s doubling to
/// five minutes, never under the failure's own wait.
pub fn backoff(n: u32, f: &Fail) -> u64 {
    let b = match n {
        0 | 1 => 5,
        2 => 15,
        3 => 30,
        4 => 60,
        5 => 120,
        _ => 300,
    };
    b.max(f.wait)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transport_words() {
        // the exact strings seen on the phone and from net.rs
        let f = net("api.github.com: failed to lookup address information: Temporary failure in name resolution");
        assert!(f.again && f.why.contains("DNS"));
        assert!(net("api.github.com: no DNS answer").why.contains("DNS"));
        assert_eq!(net("api.github.com: Network is unreachable (os error 101)").why, "No data connection");
        assert!(net("Resource temporarily unavailable (os error 11)").why.contains("timed out"));
        assert!(net("invalid peer certificate: NotValidYet").why.contains("clock"));
        let d = net("no HTTP header");
        assert!(d.again && d.why.contains("dropped"));
    }

    #[test]
    fn http_words() {
        assert!(!http("issue", 401, r#"{"message":"Bad credentials"}"#).again);
        let r = http("issue", 403, r#"{"message":"API rate limit exceeded for user"}"#);
        assert!(r.again && r.wait >= 120);
        assert!(!http("issue", 403, r#"{"message":"Resource not accessible by personal access token"}"#).again);
        assert!(http("issue", 502, "").again);
        assert_eq!(http("issue", 422, r#"{"message":"Validation Failed"}"#).raw, "issue: HTTP 422 Validation Failed");
    }

    #[test]
    fn what_goes_again_at_once() {
        let dns = net("api.github.com: no DNS answer");
        // never reached the server: safe for a POST too
        assert!(retry_now("POST", &dns) && retry_now("GET", &dns));
        // cut off mid-answer: a GET reads again, a POST may have made an issue
        let cut = net("Connection reset by peer (os error 104)");
        assert!(retry_now("GET", &cut) && !retry_now("POST", &cut));
        // slow, refused for good, or a clock problem: left to the backoff
        assert!(!retry_now("GET", &net("connection timed out")));
        assert!(!retry_now("GET", &net("Resource temporarily unavailable (os error 11)")));
        assert!(!retry_now("GET", &net("invalid peer certificate: NotValidYet")));
        assert!(!retry_now("GET", &http("issue", 401, "")));
    }

    #[test]
    fn backoff_grows_and_caps() {
        let f = Fail::no_data();
        assert_eq!(backoff(1, &f), 10);
        assert_eq!(backoff(3, &f), 30);
        assert_eq!(backoff(40, &f), 300);
    }
}
