//! What the devlink service (`wtui-apps devlink`, devsvc.rs) asks of the
//! core that only the core can do: the in-call controls (the core owns the
//! in-call state the call screen shows), the call list with that state, a
//! tone or a buzz from the core's speaker (it knows about calls). Answers
//! are "CODE JSON" text (ipc `DevAnswer`); the JSON is written by hand, the
//! core has no serde_json.

use crate::app::Cx;
use crate::incall::{self, Op};
use crate::ipc::DevReq;

/// A JSON string.
pub fn js(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 0x20 => o.push_str(&format!("\\u{:04x}", c as u32)),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn ok(json: String) -> String {
    format!("200 {json}")
}
fn err(code: u16, msg: &str) -> String {
    format!("{code} {{\"error\":{}}}", js(msg))
}

/// The answer to a request the core's loop does not handle itself (Home,
/// a call to the owner, the screen and Run are the loop's).
pub fn answer(cx: &mut Cx, req: &DevReq) -> String {
    match req {
        DevReq::CallCtl { what, on, value, step, idx, held, reply } => call_ctl(cx, what, *on, *value, *step, *idx, *held, *reply),
        DevReq::CallState => ok(call_state(cx)),
        DevReq::Tone { hz, ms } => {
            let (hz, ms) = ((*hz).clamp(20, 10_000), (*ms).clamp(1, 5000));
            let played = !cx.host && cx.snd.buzz(hz, ms);
            ok(format!("{{\"hz\":{hz},\"ms\":{ms},\"played\":{played}}}"))
        }
        DevReq::Vibrate { ms } => {
            let ms = (*ms).min(5000);
            if !cx.host {
                cx.snd.buzz(crate::app::VIB_HZ, ms);
                let _ = std::fs::write("/sys/class/leds/vibrator/brightness", if ms > 0 { "1" } else { "0" });
                if ms > 0 {
                    // the PMIC output off again after the time
                    std::thread::spawn(move || {
                        std::thread::sleep(std::time::Duration::from_millis(ms as u64));
                        let _ = std::fs::write("/sys/class/leds/vibrator/brightness", "0");
                    });
                }
            }
            ok(format!("{{\"ms\":{ms}}}"))
        }
        _ => err(404, "not a core request"),
    }
}

/// `GET /call`: the calls, and the in-call state the call screen shows.
fn call_state(cx: &Cx) -> String {
    let calls: Vec<String> = cx
        .calls
        .iter()
        .map(|c| {
            let st = ["active", "held", "dialling", "ringing out", "incoming", "waiting"].get(c.stat as usize).copied().unwrap_or("?");
            let name = crate::apps::contacts::name_in(&cx.data, &c.num).map_or("null".into(), |n| js(&n));
            format!("{{\"idx\":{},\"number\":{},\"name\":{name},\"state\":{},\"incoming\":{}}}", c.idx, js(&c.num), js(st), c.incoming)
        })
        .collect();
    let state = cx.calls.first().map_or("idle", |c| ["active", "held", "dialling", "ringing out", "incoming", "waiting"].get(c.stat as usize).copied().unwrap_or("?"));
    let s = incall::state();
    format!("{{\"state\":{},\"calls\":[{}],\"speaker\":{},\"muted\":{},\"volume\":{}}}", js(state), calls.join(","), s.speaker, s.muted, s.vol)
}

/// `POST /call/speaker|mute|volume|hold|merge|end|reject|answer` (crate::incall).
#[allow(clippy::too_many_arguments)]
fn call_ctl(cx: &Cx, what: &str, on: Option<bool>, value: Option<i64>, step: Option<i64>, idx: Option<i64>, held: bool, reply: i64) -> String {
    if cx.calls.is_empty() && what != "volume" {
        return err(409, "no call");
    }
    match what {
        "answer" => {
            // a waiting call: the current one goes on hold
            incall::answer_call();
            ok("{\"ok\":true}".into())
        }
        "speaker" | "mute" => {
            let Some(on) = on else { return err(400, "on=true|false") };
            if what == "speaker" {
                incall::set_speaker(on);
            } else {
                incall::set_mute(on);
            }
            ok(format!("{{\"{what}\":{on}}}"))
        }
        "volume" => {
            let v = match (value, step) {
                (Some(v), _) => incall::set_volume(v as i32),
                (None, Some(d)) => incall::volume_step(d.clamp(-7, 7) as i32),
                _ => return err(400, "value=0..7 or step=+1/-1"),
            };
            ok(format!("{{\"volume\":{v}}}"))
        }
        // hold / resume / swap between two calls / answer a waiting one
        "hold" => {
            incall::chld(Op::Swap);
            ok("{\"sent\":\"AT+CHLD=2\"}".into())
        }
        "merge" => {
            incall::chld(Op::Merge);
            ok("{\"sent\":\"AT+CHLD=3\"}".into())
        }
        // which=active (default: end it, take the other), held (end held /
        // turn a waiting call away), or idx=N (that call)
        "end" => {
            if let Some(i) = idx {
                if !cx.calls.iter().any(|c| c.idx as i64 == i) {
                    return err(404, "no such call idx (GET /call)");
                }
                incall::chld(Op::EndOne(i as u8));
                return ok(format!("{{\"sent\":\"AT+CHLD=1{i}\"}}"));
            }
            incall::chld(if held { Op::EndHeld } else { Op::EndActive });
            ok(format!("{{\"sent\":\"{}\"}}", if held { "AT+CHLD=0" } else { "AT+CHLD=1" }))
        }
        "reject" => {
            let r = reply.clamp(0, 3) as usize;
            match incall::reject_with(r) {
                Ok(()) => ok(format!("{{\"rejected\":true,\"reply\":{}}}", js(&incall::replies()[r]))),
                Err(e) => err(409, e),
            }
        }
        _ => err(404, "unknown call control"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_strings_are_escaped() {
        assert_eq!(js("a\"b\\c\nd"), "\"a\\\"b\\\\c\\u000ad\"");
        assert_eq!(err(409, "no \"call\""), "409 {\"error\":\"no \\\"call\\\"\"}");
    }
}
