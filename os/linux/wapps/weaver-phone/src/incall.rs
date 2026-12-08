//! In-call controls (perm `calls`): loudspeaker, mute, call volume, hold /
//! swap / merge / end one call, answer a waiting call, reject a ringing call
//! with a quick reply; each call one by one; and the contact name for a
//! number (perm `contacts`). The phone's call screen shows every change.
//!
//! ```ignore
//! use weaver_phone::incall;
//! if incall::count() > 0 {
//!     incall::speaker(true);
//!     incall::volume_step(1);
//! }
//! let mut buf = [0u8; 64];
//! let who = incall::contact_name("+201001234567", &mut buf); // "" when unknown
//! ```

#[link(wasm_import_module = "loom")]
extern "C" {
    fn dev_call_ctl(op: i32, arg: i32) -> i32;
    fn dev_call_ctl_i32(which: i32) -> i32;
    fn dev_call_at(i: i32, which: i32) -> i32;
    fn dev_call_at_str(i: i32, field: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_contact_lookup(p: *const u8, n: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_quickreply_str(i: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_quickreply_set(i: i32, p: *const u8, n: i32) -> i32;
}

/// States of one call, as [`state_of`] gives them.
pub const ACTIVE: i32 = 0;
pub const HELD: i32 = 1;
pub const DIALLING: i32 = 2;
pub const ALERTING: i32 = 3;
pub const INCOMING: i32 = 4;
pub const WAITING: i32 = 5;

fn ctl(op: i32, arg: i32) -> i32 {
    unsafe { dev_call_ctl(op, arg) }
}

/// Loudspeaker on or off (the earpiece). `NONE` without a call up.
pub fn speaker(on: bool) -> i32 {
    ctl(1, on as i32)
}
/// Microphone off (true) or on. `NONE` without a call up.
pub fn mute(on: bool) -> i32 {
    ctl(2, on as i32)
}
/// Call volume 0..7 (kept for the next calls); returns the volume set.
pub fn set_volume(v: i32) -> i32 {
    ctl(3, v)
}
/// Volume up (+1) or down (-1); returns the volume now.
pub fn volume_step(d: i32) -> i32 {
    ctl(4, d)
}
/// Hold the call, resume a held one, or swap between two.
pub fn hold_swap() -> i32 {
    ctl(5, 0)
}
/// Join the held and the active call.
pub fn merge() -> i32 {
    ctl(6, 0)
}
/// End the active call and take the held or waiting one.
pub fn end_active() -> i32 {
    ctl(7, 0)
}
/// End the held calls, or turn a waiting call away.
pub fn end_held() -> i32 {
    ctl(8, 0)
}
/// End one call by its index ([`index_of`]).
pub fn end_one(idx: i32) -> i32 {
    ctl(9, idx)
}
/// Answer the ringing call; a waiting one: the current call goes on hold.
pub fn answer() -> i32 {
    ctl(10, 0)
}
/// Reject the ringing call and send quick reply `i` (0..3) as an SMS.
pub fn reject_with_reply(i: i32) -> i32 {
    ctl(11, i)
}

pub fn is_speaker() -> bool {
    unsafe { dev_call_ctl_i32(1) == 1 }
}
pub fn is_muted() -> bool {
    unsafe { dev_call_ctl_i32(2) == 1 }
}
pub fn volume() -> i32 {
    unsafe { dev_call_ctl_i32(3) }
}
/// How many calls there are (active, held, ringing, waiting).
pub fn count() -> i32 {
    unsafe { dev_call_ctl_i32(4) }
}
/// The modem's index of call `i` (0..count).
pub fn index_of(i: i32) -> i32 {
    unsafe { dev_call_at(i, 1) }
}
/// [`ACTIVE`], [`HELD`], ... of call `i`.
pub fn state_of(i: i32) -> i32 {
    unsafe { dev_call_at(i, 2) }
}
pub fn is_incoming(i: i32) -> bool {
    unsafe { dev_call_at(i, 3) == 1 }
}
pub fn number_of(i: i32, buf: &mut [u8]) -> &str {
    let n = unsafe { dev_call_at_str(i, 1, buf.as_mut_ptr(), buf.len() as i32) };
    super::text(buf, n)
}
/// The contact name of call `i` ("" when not a contact; perm `contacts`).
pub fn name_of(i: i32, buf: &mut [u8]) -> &str {
    let n = unsafe { dev_call_at_str(i, 2, buf.as_mut_ptr(), buf.len() as i32) };
    super::text(buf, n)
}
/// The contact name for a number in any form (+20…, 0020…, 0…); "" when
/// none (perm `contacts`).
pub fn contact_name<'a>(number: &str, buf: &'a mut [u8]) -> &'a str {
    let n = unsafe { dev_contact_lookup(number.as_ptr(), number.len() as i32, buf.as_mut_ptr(), buf.len() as i32) };
    super::text(buf, n)
}
/// Quick reply `i` (0..3).
pub fn quick_reply(i: i32, buf: &mut [u8]) -> &str {
    let n = unsafe { dev_quickreply_str(i, buf.as_mut_ptr(), buf.len() as i32) };
    super::text(buf, n)
}
/// Change quick reply `i` (max 160 bytes; "" puts the default back).
pub fn set_quick_reply(i: i32, text: &str) -> i32 {
    unsafe { dev_quickreply_set(i, text.as_ptr(), text.len() as i32) }
}
