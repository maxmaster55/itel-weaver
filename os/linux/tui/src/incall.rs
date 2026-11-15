//! In-call controls, shared by the call screen (apps/call.rs), wasm apps
//! (devapi/incall.rs) and devlink (`/call/...`): loudspeaker, microphone
//! mute, call volume, hold / swap / merge / end one (call waiting), plus the
//! call settings kept in <data>/calls.conf (volume, voicemail, speed dial,
//! quick replies).
//!
//! Everything goes to the stock modem as AT commands (docs/63-calls-in-call.md):
//!
//! | what | command | notes |
//! | --- | --- | --- |
//! | loudspeaker | `AT+SSAM=01` on, `AT+SSAM=0` earpiece | stock audio device mode (0 handhold, 1 handfree, 2 earphone). Values above 2 are refused here: `AT+SSAM=3` was followed by a phone reset. A bare `1` is not taken by this ATC's parser (reads back 0), `01` is. |
//! | mute | `AT+CMUT=01` / `AT+CMUT=0` | uplink mute; outside a call it reads back 0 |
//! | volume | `AT+CLVL=0..7` | kept in calls.conf, applied when a call connects |
//! | hold, swap, merge | `AT+CHLD=2`, `AT+CHLD=3` | 27.007 |
//! | end active (take the other) | `AT+CHLD=1` | |
//! | end held / reject waiting | `AT+CHLD=0` | |
//! | end one call | `AT+CHLD=1<idx>` | |

use crate::modem::{Call, Modem, Req};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};

/// What the call screen shows and the controls change.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct State {
    pub speaker: bool,
    pub muted: bool,
    pub vol: u8,
}

pub const VOL_MAX: u8 = 7;
/// Numbers that may be called from the lock screen and without a SIM.
pub const EMERGENCY: [&str; 6] = ["112", "122", "123", "180", "911", "999"];

static STATE: Mutex<State> = Mutex::new(State { speaker: false, muted: false, vol: 4 });
static MODEM: OnceLock<Modem> = OnceLock::new();
static DATA: OnceLock<PathBuf> = OnceLock::new();
/// ids for the AT requests sent from here (answers are not waited for)
static NEXT: AtomicU32 = AtomicU32::new(0xC000_0000);

/// Once at start: the modem handle and <data>; reads the remembered volume.
pub fn init(m: &Modem, data: &Path) {
    let _ = MODEM.set(m.clone());
    let _ = DATA.set(data.to_path_buf());
    let v = conf_get("vol").and_then(|v| v.parse().ok()).unwrap_or(4u8).min(VOL_MAX);
    STATE.lock().unwrap().vol = v;
}

pub fn state() -> State {
    *STATE.lock().unwrap()
}

pub fn is_emergency(num: &str) -> bool {
    EMERGENCY.contains(&num.trim())
}

/// Send one AT command; returns its request id (the answer arrives as
/// `Event::Done(id, ..)` to whichever screen is on top).
pub fn at(cmd: &str) -> u32 {
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    if let Some(m) = MODEM.get() {
        m.send(Req::Raw(id, cmd.into(), 8000));
    }
    id
}

pub fn speaker_cmd(on: bool) -> &'static str {
    if on {
        "AT+SSAM=01"
    } else {
        "AT+SSAM=0"
    }
}

pub fn set_speaker(on: bool) {
    at(speaker_cmd(on));
    STATE.lock().unwrap().speaker = on;
}
pub fn set_mute(on: bool) {
    at(if on { "AT+CMUT=01" } else { "AT+CMUT=0" });
    STATE.lock().unwrap().muted = on;
}
/// Call volume 0..7, remembered for the next calls.
pub fn set_volume(v: i32) -> u8 {
    let v = v.clamp(0, VOL_MAX as i32) as u8;
    at(&format!("AT+CLVL={v}"));
    STATE.lock().unwrap().vol = v;
    conf_set("vol", &v.to_string());
    v
}
pub fn volume_step(d: i32) -> u8 {
    set_volume(state().vol as i32 + d)
}

/// The call operations of 27.007 AT+CHLD. `which` names one call for
/// `EndOne` (its +CLCC index).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Op {
    /// active calls on hold and the held (or waiting) one active: hold,
    /// resume, swap, and "answer the waiting call, keep this one on hold"
    Swap,
    /// held and active together (a conference)
    Merge,
    /// end the active call, take the held or waiting one
    EndActive,
    /// end the held calls, or turn the waiting call away
    EndHeld,
    EndOne(u8),
}

pub fn chld(op: Op) {
    let a = match op {
        Op::Swap => "2".to_string(),
        Op::Merge => "3".into(),
        Op::EndActive => "1".into(),
        Op::EndHeld => "0".into(),
        Op::EndOne(i) => format!("1{i}"),
    };
    at(&format!("AT+CHLD={a}"));
}

/// Turn the ringing call away with quick reply `i` (0..3) as an SMS.
/// Err when nothing rings or the caller hides the number.
pub fn reject_with(i: usize) -> Result<(), &'static str> {
    let m = MODEM.get().ok_or("no modem")?;
    let c = m.calls().into_iter().find(|c| c.stat == 4 || c.stat == 5).ok_or("no ringing call")?;
    if c.num.is_empty() {
        return Err("private number");
    }
    let text = replies().get(i).cloned().ok_or("no such reply")?;
    m.send(Req::SmsSend(c.num, text));
    if m.calls().len() > 1 {
        chld(Op::EndHeld);
    } else {
        m.send(Req::Hangup);
    }
    Ok(())
}

/// Answer the ringing call (a waiting one: this call goes on hold).
pub fn answer_call() {
    let Some(m) = MODEM.get() else { return };
    if m.calls().len() > 1 {
        chld(Op::Swap);
    } else {
        m.send(Req::Answer);
    }
}

/// End every call.
pub fn hangup() {
    if let Some(m) = MODEM.get() {
        m.send(Req::Hangup);
    }
}

/// A call connected: put the remembered volume in and start unmuted. The
/// loudspeaker state is read back from the modem (`AT+SSAM?`, answer to the
/// returned id goes to [`answer`]).
pub fn on_connect() -> u32 {
    let v = state().vol;
    at(&format!("AT+CLVL={v}"));
    at("AT+CMUT=0");
    STATE.lock().unwrap().muted = false;
    at("AT+SSAM?")
}

/// The modem's answer to `AT+SSAM?`.
pub fn answer(txt: &str) {
    if let Some(v) = txt.lines().find_map(|l| l.trim().strip_prefix("+SSAM:")) {
        if let Ok(m) = v.trim().parse::<u8>() {
            STATE.lock().unwrap().speaker = m == 1;
        }
    }
}

/// Every call ended: back to the earpiece, microphone on.
pub fn on_end() {
    let s = state();
    if s.speaker {
        set_speaker(false);
    }
    if s.muted {
        set_mute(false);
    }
}

/// The calls as the modem lists them, for devlink and apps.
pub fn calls() -> Vec<Call> {
    MODEM.get().map(|m| m.calls()).unwrap_or_default()
}

/// A JSON description of the calls and the controls (devlink GET /call).
pub fn json(name_of: impl Fn(&str) -> Option<String>) -> String {
    let s = state();
    let calls: Vec<String> = calls()
        .iter()
        .map(|c| {
            let name = name_of(&c.num).unwrap_or_default();
            format!(
                "{{\"idx\":{},\"incoming\":{},\"state\":\"{}\",\"number\":\"{}\",\"name\":\"{}\"}}",
                c.idx,
                c.incoming,
                stat_name(c.stat),
                esc(&c.num),
                esc(&name)
            )
        })
        .collect();
    format!("{{\"calls\":[{}],\"speaker\":{},\"muted\":{},\"volume\":{}}}\n", calls.join(","), s.speaker, s.muted, s.vol)
}

pub fn stat_name(s: u8) -> &'static str {
    match s {
        0 => "active",
        1 => "held",
        2 => "dialling",
        3 => "alerting",
        4 => "incoming",
        5 => "waiting",
        _ => "?",
    }
}

fn esc(s: &str) -> String {
    s.chars().filter(|c| *c != '"' && *c != '\\' && (*c as u32) >= 32).collect()
}

// ------------------------------------------------------------ calls.conf

fn conf_path() -> Option<PathBuf> {
    DATA.get().map(|d| d.join("calls.conf"))
}

fn conf_read() -> Vec<(String, String)> {
    let Some(p) = conf_path() else { return Vec::new() };
    std::fs::read_to_string(p)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('=').map(|(k, v)| (k.trim().to_string(), v.to_string())))
        .collect()
}

pub fn conf_get(key: &str) -> Option<String> {
    conf_read().into_iter().find(|(k, _)| k == key).map(|(_, v)| v).filter(|v| !v.is_empty())
}

/// Set (or with "" remove) one value; written atomically.
pub fn conf_set(key: &str, val: &str) -> bool {
    let Some(p) = conf_path() else { return false };
    let mut all = conf_read();
    all.retain(|(k, _)| k != key);
    let val: String = val.chars().filter(|c| *c != '\n' && *c != '\r').collect();
    if !val.is_empty() {
        all.push((key.into(), val));
    }
    let s: String = all.iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    let tmp = p.with_extension("new");
    std::fs::write(&tmp, s).is_ok() && std::fs::rename(&tmp, &p).is_ok()
}

pub fn voicemail() -> Option<String> {
    conf_get("voicemail")
}
/// Speed dial number for key 2..9.
pub fn speed(k: u8) -> Option<String> {
    conf_get(&format!("speed{k}"))
}

pub const DEFAULT_REPLIES: [&str; 4] = ["Can't talk now, I'll call you back.", "I'm in a meeting.", "On my way.", "Please send me a message."];

/// The four quick replies for "reject with a message".
pub fn replies() -> [String; 4] {
    let mut r = DEFAULT_REPLIES.map(String::from);
    for (i, x) in r.iter_mut().enumerate() {
        if let Some(v) = conf_get(&format!("reply{}", i + 1)) {
            *x = v;
        }
    }
    r
}
pub fn set_reply(i: usize, text: &str) -> bool {
    i < 4 && conf_set(&format!("reply{}", i + 1), text)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ssam_answer() {
        answer("+SSAM: 1");
        assert!(state().speaker);
        answer("+SSAM: 0");
        assert!(!state().speaker);
    }
    #[test]
    fn emergency() {
        assert!(is_emergency("112") && is_emergency("122") && !is_emergency("0112"));
    }
}
