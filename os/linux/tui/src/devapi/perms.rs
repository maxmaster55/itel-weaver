//! App permissions. An app lists what it uses in its manifest
//! (`"perms": ["torch", "audio", "mic", ...]`); an undeclared one is refused.
//! The sensitive ones (calls, sms, mic, net, contacts) also need the owner's
//! yes, asked once on first use and kept in <data>/wapps/perms.txt
//! ("app perm 1|0" per line); Settings > Apps shows and revokes them.

use std::path::{Path, PathBuf};

/// Every permission an app can declare, with what it unlocks (shown in the
/// prompt and in Settings > Apps).
pub const ALL: [(&str, &str); 15] = [
    ("torch", "turn the torch on and off"),
    ("lights", "change the screen and keypad lights"),
    ("vibrate", "vibrate the phone"),
    ("audio", "play sounds and music"),
    ("mic", "use the microphone"),
    ("calls", "make and end phone calls, read the call log"),
    ("sms", "send and read text messages"),
    ("contacts", "read and add contacts"),
    ("net", "use the internet and mobile data"),
    ("fm", "play the FM radio"),
    ("alarm", "set the alarm and the timer"),
    ("notify", "post notifications"),
    ("awake", "keep the screen on"),
    ("wifi", "see and join Wi-Fi networks"),
    ("bluetooth", "see and use Bluetooth devices"),
];

/// Need the owner's yes, not only the manifest.
pub const SENSITIVE: [&str; 7] = ["calls", "sms", "mic", "net", "contacts", "wifi", "bluetooth"];

pub fn what(perm: &str) -> &'static str {
    ALL.iter().find(|(p, _)| *p == perm).map_or("do something", |(_, w)| w)
}

pub fn file(data: &Path) -> PathBuf {
    data.join("wapps").join("perms.txt")
}

/// (app, perm, allowed) as saved.
pub fn load(data: &Path) -> Vec<(String, String, bool)> {
    std::fs::read_to_string(file(data))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.to_string(), w.next()?.to_string(), w.next()? == "1"))
        })
        .collect()
}

pub fn save(data: &Path, all: &[(String, String, bool)]) -> bool {
    let p = file(data);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let s: String = all.iter().map(|(a, p, ok)| format!("{a} {p} {}\n", u8::from(*ok))).collect();
    let tmp = p.with_extension("new");
    std::fs::write(&tmp, s).is_ok() && std::fs::rename(&tmp, &p).is_ok()
}

/// The owner's answer for this app, if asked before.
pub fn answer(data: &Path, app: &str, perm: &str) -> Option<bool> {
    load(data).into_iter().find(|(a, p, _)| a == app && p == perm).map(|(_, _, ok)| ok)
}

/// Keep (or with None, forget) the owner's answer.
pub fn set(data: &Path, app: &str, perm: &str, ok: Option<bool>) {
    let mut all = load(data);
    all.retain(|(a, p, _)| !(a == app && p == perm));
    if let Some(ok) = ok {
        all.push((app.into(), perm.into(), ok));
    }
    save(data, &all);
}

/// The "perms" list from the manifest JSON (a small reader: strings
/// between the brackets after "perms"). Old manifests' "capabilities" do
/// not grant device access.
pub fn declared(manifest: &str) -> Vec<String> {
    let Some(at) = manifest.find("\"perms\"") else { return Vec::new() };
    let rest = &manifest[at + 7..];
    let Some(open) = rest.find('[') else { return Vec::new() };
    let Some(close) = rest[open..].find(']') else { return Vec::new() };
    rest[open + 1..open + close]
        .split(',')
        .map(|s| s.trim().trim_matches('"').to_string())
        .filter(|s| ALL.iter().any(|(p, _)| p == s))
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_perms() {
        let m = r#"{"id":"x","name":"X","perms":["torch", "mic","bogus"],"capabilities":["screen"]}"#;
        assert_eq!(super::declared(m), vec!["torch", "mic"]);
        assert!(super::declared(r#"{"id":"x"}"#).is_empty());
    }
}
