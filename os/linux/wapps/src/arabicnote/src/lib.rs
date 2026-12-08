//! Arabic note: the example for Arabic in apps. A one-note pad typed on the
//! Arabic keypad (# goes abc, ABC, عربي), kept in prefs, drawn right-aligned
//! when it reads right to left, plus a fixed line mixing Arabic, English and
//! digits. Text calls shape Arabic themselves; weaver_phone::arabic adds the
//! keypad language and the layout helpers (docs: os/tools/phone-agent/PROMPT.md).
#![no_std]

use weaver_phone::arabic;
use weaver_sdk::{app, ink, key, prefs, px, set_softkeys, text};

const RIGHT: i32 = 460;
const LEFT: i32 = 20;

fn init() {
    text::begin(120);
    let mut b = [0u8; 400];
    text::restore(prefs::get("note", &mut b));
    // open in Arabic: the owner writes Arabic first
    arabic::keypad(true);
}

/// One line, right-aligned if it reads right to left.
fn line(y: i32, s: &str, size: i32, c: i32) {
    let mut b = [0u8; 400];
    let s = arabic::fit(s, size, RIGHT - LEFT, &mut b);
    let x = if arabic::is_rtl(s) { RIGHT - px::text_width(s, size) } else { LEFT };
    px::text(x, y, s, size, c);
}

fn render(_t: i32) {
    let mode = match arabic::keypad_mode() {
        arabic::ARABIC => "\u{0639}\u{0631}\u{0628}\u{064A}",
        arabic::UPPER => "ABC",
        _ => "abc",
    };
    set_softkeys("Save", mode, "Back");
    line(20, "\u{0623}\u{0647}\u{0644}\u{0627} \u{0628}\u{0643} \u{0641}\u{064A} WeaverOS", px::T_15, ink::INK);
    line(70, "\u{0627}\u{0644}\u{0633}\u{0627}\u{0639}\u{0629} 8:30 \u{0645}\u{0633}\u{0627}\u{0621}\u{064B} (Cairo)", px::T_13, ink::DIM);
    px::frame(LEFT - 8, 120, RIGHT - LEFT + 16, 70, 3, ink::STROKE_STRONG);
    let mut b = [0u8; 400];
    let s = text::get(&mut b);
    if s.is_empty() {
        line(142, "\u{0627}\u{0643}\u{062A}\u{0628} \u{0647}\u{0646}\u{0627}", px::T_13, ink::GHOST);
    } else {
        line(142, s, px::T_13, ink::INK);
    }
    line(220, "# abc / ABC / \u{0639}\u{0631}\u{0628}\u{064A}", px::T_11, ink::DIM);
}

fn on_key(k: i32) -> bool {
    match k {
        key::HASH => text::cycle_mode(),
        key::SOFT_L | key::OK => {
            text::commit();
            let mut b = [0u8; 400];
            prefs::set("note", text::get(&mut b));
        }
        key::SOFT_R => return text::backspace(),
        key::STAR => {
            text::key('*');
        }
        _ if (key::DIGIT..key::DIGIT + 10).contains(&k) => {
            text::key((b'0' + (k - key::DIGIT) as u8) as char);
        }
        _ => return false,
    }
    true
}

app! {
    manifest: r#"{"id":"arabicnote","name":"Arabic note","short":"arab","group":"tools","capabilities":["screen","prefs"],"perms":[]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
