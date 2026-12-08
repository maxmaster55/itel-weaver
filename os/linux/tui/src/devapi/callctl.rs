//! In-call controls for wasm apps (perm `calls`): loudspeaker, mute,
//! volume, hold / swap / merge / end one, answer a waiting call, reject with
//! a quick reply; the calls one by one; contact lookup by number (perm
//! `contacts`). The work is done by crate::incall, the same code the call
//! screen uses, so the screen shows what an app changed.
//!
//! | import | does |
//! | --- | --- |
//! | `dev_call_ctl(op, arg) -> i32` | 1 speaker(arg 0/1), 2 mute(0/1), 3 volume(0..7, returns it), 4 volume step(±n), 5 hold/resume/swap, 6 merge, 7 end the active call (take the other), 8 end held / turn the waiting call away, 9 end call idx=arg, 10 answer (a waiting call: this one holds), 11 reject the ringing call with quick reply arg (0..3) |
//! | `dev_call_ctl_i32(which) -> i32` | 1 speaker on, 2 muted, 3 volume, 4 number of calls |
//! | `dev_call_at(i, which) -> i32` | call i (0..count): 1 +CLCC index, 2 state (0 active 1 held 2 dialling 3 alerting 4 incoming 5 waiting), 3 incoming |
//! | `dev_call_at_str(i, field, out, cap) -> len` | 1 number, 2 contact name (perm `contacts` too; "" when not a contact) |
//! | `dev_contact_lookup(p, n, out, cap) -> len` | the contact name for a number in any form (+20…, 0020…, 0…); `NONE` when not found |
//! | `dev_quickreply_str(i, out, cap) -> len` | quick reply i (0..3) |
//! | `dev_quickreply_set(i, p, n) -> i32` | change quick reply i (max 160 bytes; empty = default) |
//!
//! Limits: at most 20 control calls a second per app; the call screen stays
//! the owner's (it shows every change and can undo it).

use super::{read_str, rate_ok, write_str, ERR, LIMIT, NONE};
use crate::incall::{self, Op};
use crate::wasm::HostState;
use std::time::Duration;
use wasmi::{Caller, Linker};

pub fn link(l: &mut Linker<HostState>) -> Result<(), String> {
    macro_rules! def {
        ($n:literal, $f:expr) => {
            l.func_wrap("loom", $n, $f).map_err(|e| format!("link {}: {e}", $n))?;
        };
    }
    def!("dev_call_ctl", |mut c: Caller<HostState>, op: i32, arg: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        if !rate_ok(&format!("{}/callctl", d.app_id), 20, Duration::from_secs(1), Duration::ZERO) {
            return LIMIT;
        }
        let calls = incall::calls();
        let up = calls.iter().any(|c| c.stat <= 1);
        match op {
            1 | 2 | 5 | 6 | 7 | 9 if calls.is_empty() => NONE,
            1 if up => {
                incall::set_speaker(arg != 0);
                0
            }
            2 if up => {
                incall::set_mute(arg != 0);
                0
            }
            3 => incall::set_volume(arg) as i32,
            4 => incall::volume_step(arg.clamp(-7, 7)) as i32,
            5 => {
                incall::chld(Op::Swap);
                0
            }
            6 => {
                incall::chld(Op::Merge);
                0
            }
            7 => {
                incall::chld(Op::EndActive);
                0
            }
            8 => {
                incall::chld(Op::EndHeld);
                0
            }
            9 if (1..=9).contains(&arg) && calls.iter().any(|c| c.idx as i32 == arg) => {
                incall::chld(Op::EndOne(arg as u8));
                0
            }
            10 if calls.iter().any(|c| c.stat == 4 || c.stat == 5) => {
                incall::answer_call();
                0
            }
            11 if (0..4).contains(&arg) => incall::reject_with(arg as usize).map_or(ERR, |_| 0),
            1 | 2 | 10 => NONE,
            _ => ERR,
        }
    });
    def!("dev_call_ctl_i32", |mut c: Caller<HostState>, which: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        let s = incall::state();
        match which {
            1 => i32::from(s.speaker),
            2 => i32::from(s.muted),
            3 => s.vol as i32,
            4 => incall::calls().len() as i32,
            _ => ERR,
        }
    });
    def!("dev_call_at", |mut c: Caller<HostState>, i: i32, which: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        let calls = incall::calls();
        let Some(k) = calls.get(i.max(0) as usize).filter(|_| i >= 0) else { return ERR };
        match which {
            1 => k.idx as i32,
            2 => k.stat as i32,
            3 => i32::from(k.incoming),
            _ => ERR,
        }
    });
    def!("dev_call_at_str", |mut c: Caller<HostState>, i: i32, field: i32, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        let calls = incall::calls();
        let Some(k) = calls.get(i.max(0) as usize).filter(|_| i >= 0) else { return ERR };
        let v = match field {
            1 => k.num.clone(),
            2 => {
                if let Err(e) = d.gate("contacts") {
                    return e;
                }
                crate::apps::contacts::name_in(&d.data, &k.num).unwrap_or_default()
            }
            _ => return ERR,
        };
        write_str(&mut c, out, cap, &v)
    });
    def!("dev_contact_lookup", |mut c: Caller<HostState>, p: i32, n: i32, out: i32, cap: i32| -> i32 {
        let Some(num) = read_str(&mut c, p, n) else { return ERR };
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("contacts") {
            return e;
        }
        match crate::apps::contacts::name_in(&d.data, &num) {
            Some(name) => write_str(&mut c, out, cap, &name),
            None => NONE,
        }
    });
    def!("dev_quickreply_str", |mut c: Caller<HostState>, i: i32, out: i32, cap: i32| -> i32 {
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        let Some(r) = incall::replies().get(i.max(0) as usize).filter(|_| i >= 0).cloned() else { return ERR };
        write_str(&mut c, out, cap, &r)
    });
    def!("dev_quickreply_set", |mut c: Caller<HostState>, i: i32, p: i32, n: i32| -> i32 {
        let Some(text) = read_str(&mut c, p, n) else { return ERR };
        let d = &mut c.data_mut().dev;
        if let Err(e) = d.gate("calls") {
            return e;
        }
        if !(0..4).contains(&i) || text.len() > 160 {
            return ERR;
        }
        if incall::set_reply(i as usize, &text) {
            0
        } else {
            ERR
        }
    });
    Ok(())
}
