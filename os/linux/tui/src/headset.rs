//! The headset jack (docs/device.md). The PMIC driver polls the jack and its button
//! (sysfs `headset`: "plugged button presses raw"); the audio driver's
//! `route` sends the PCM and the FM radio to the speaker or the headphone.
//! The main loop calls `poll` a few times a second: plugging in moves the
//! sound to the headset, pulling it out moves it back and pauses the music,
//! the button plays/pauses. Apps read `state` through dev_headset_i32.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};

pub const JACK: &str = "/sys/bus/platform/devices/40600000.pmic/headset";
pub const ROUTE: &str = "/sys/bus/platform/devices/40020000.audio/route";

/// 0 out, 1 in, 2 not known (no driver)
static PLUGGED: AtomicU8 = AtomicU8::new(2);
static PRESSES: AtomicU32 = AtomicU32::new(0);
/// 0 speaker, 1 headphone, 2 not known (no route file)
static ROUTED: AtomicU8 = AtomicU8::new(2);

#[derive(Debug, PartialEq)]
pub enum Change {
    In,
    Out,
    Button,
}

/// (plugged, button down, presses) from the driver.
pub fn read() -> Option<(bool, bool, u32)> {
    let s = std::fs::read_to_string(JACK).ok()?;
    parse(&s)
}

fn parse(s: &str) -> Option<(bool, bool, u32)> {
    let mut w = s.split_whitespace();
    let p = w.next()? == "1";
    let b = w.next()? == "1";
    let n = w.next()?.parse().ok()?;
    Some((p, b, n))
}

/// Some(plugged) once the driver has answered.
pub fn plugged() -> Option<bool> {
    match PLUGGED.load(Ordering::Relaxed) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Some(true) when the sound goes to the headphone.
pub fn routed_to_headphone() -> Option<bool> {
    match ROUTED.load(Ordering::Relaxed) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Send the sound to the headphone or the speaker (the driver switches a
/// sound or the radio that is playing at once).
pub fn set_route(headphone: bool) -> bool {
    let ok = std::fs::write(ROUTE, if headphone { "headphone" } else { "speaker" }).is_ok();
    if ok {
        ROUTED.store(u8::from(headphone), Ordering::Relaxed);
    }
    ok
}

/// For apps: bit 0 plugged, bit 1 button down, bit 2 sound on the
/// headphone, bits 8.. button presses since boot; -1 without the driver.
pub fn state() -> i32 {
    let Some((p, b, n)) = read() else { return -1 };
    let hp = routed_to_headphone() == Some(true);
    i32::from(p) | i32::from(b) << 1 | i32::from(hp) << 2 | ((n & 0x7f_ffff) as i32) << 8
}

/// Changes since the last call. The first call only learns the state (and
/// sets the route to match a headset that was in at boot).
pub fn poll() -> Vec<Change> {
    let mut out = Vec::new();
    let Some((p, _, n)) = read() else { return out };
    let was = PLUGGED.swap(u8::from(p), Ordering::Relaxed);
    let old_n = PRESSES.swap(n, Ordering::Relaxed);
    if was == 2 {
        set_route(p);
        return out;
    }
    if was != u8::from(p) {
        out.push(if p { Change::In } else { Change::Out });
    }
    if n != old_n && was == 1 && p {
        out.push(Change::Button);
    }
    out
}

/// Main loop, a few times a second: follow the jack.
pub fn tick(cx: &mut crate::app::Cx) {
    for c in poll() {
        match c {
            Change::In => {
                set_route(true);
                cx.say("Headset in: sound on the headset");
            }
            Change::Out => {
                set_route(false);
                if crate::media::indicator() == Some(true) {
                    crate::media::toggle_pause();
                    cx.say("Headset out: music paused");
                } else {
                    cx.say("Headset out: sound on the speaker");
                }
            }
            Change::Button => {
                if crate::media::indicator().is_some() {
                    crate::media::toggle_pause();
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn parses() {
        assert_eq!(super::parse("1 0 3 0x1000\n"), Some((true, false, 3)));
        assert_eq!(super::parse("0 0 0 0xffffffff nomic\n"), Some((false, false, 0)));
        assert_eq!(super::parse(""), None);
    }
}
