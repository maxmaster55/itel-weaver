//! Template WeaverOS app: a tap counter that remembers its count.
//!
//! What the phone gives an app (full list: docs/57-phone-agent.md):
//! - a 40x26 text grid (`draw_text`, `draw_bar`, `Column`), each cell 6x11 px;
//! - a 480x480 pixel canvas (`px::*`) drawn at half size on the 240 px screen;
//! - keys through `on_key` (`key::*`; digits are `key::DIGIT + n`);
//! - soft key labels (`set_softkeys`), prefs that persist (`prefs::*`),
//!   the clock, battery and network readings (`service_i32`), toasts
//!   (`notify::post`), multi-tap text entry (`text::*`), and files in the
//!   app's own folder (`fs::*`);
//! - the phone's hardware and services through `weaver_phone`: torch,
//!   lights, vibration, sound with live analysis (bands, beat), microphone,
//!   calls, SMS, contacts, FM, alarm, HTTP. Declare each one used in the
//!   manifest's "perms" (calls/sms/mic/net/contacts also ask the owner).
//!   Every feature, its SDK function and its permission:
//!   os/tools/capabilities.json; examples: os/tools/phone-agent/PROMPT.md.
//! Apps are `no_std` with no allocator: format into `Buf<N>` with `write!`.
#![no_std]

use core::fmt::Write;
use weaver_phone::{battery, torch, vibrate};
use weaver_sdk::{app, draw_text, ink, key, prefs, px, set_softkeys, Buf, Column};

static mut COUNT: i64 = 0;
static mut LIGHT: bool = false;

fn init() {
    unsafe { COUNT = prefs::get_int("count").unwrap_or(0) };
}

fn render(t_ms: i32) {
    let n = unsafe { COUNT };
    set_softkeys("Reset", "+1", "Back");

    let mut c = Column::new();
    c.title("Counter");
    c.text("OK adds one, Reset clears", ink::DIM);
    c.text("* torch on/off", ink::DIM);

    // a big number on the pixel canvas (480x480 space, drawn at half size)
    let mut b = Buf::<24>::new();
    let _ = write!(b, "{n}");
    px::frame(80, 170, 320, 120, 4, ink::STROKE_STRONG);
    px::text_centred(240, 214, b.as_str(), px::T_CLOCK, ink::INK);

    // a pulse that moves along the bottom (t_ms = ms since the app opened)
    let mut bat = Buf::<24>::new();
    let _ = write!(bat, "battery {}%", battery::percent());
    px::text(80, 310, bat.as_str(), px::T_13, ink::DIM);

    let x = (t_ms / 40) % 38;
    draw_text(1 + x, 22, "*", ink::COLD);
}

fn on_key(k: i32) -> bool {
    match k {
        key::OK => {
            unsafe { COUNT += 1 };
        }
        key::SOFT_L => unsafe { COUNT = 0 },
        key::STAR => {
            // the phone turns it off again when the app closes
            unsafe { LIGHT = !LIGHT };
            torch::set(unsafe { LIGHT });
            vibrate::ms(40);
            return true;
        }
        _ => return false, // not used: SOFT_R / red close the app
    }
    prefs::set_int("count", unsafe { COUNT });
    true
}

app! {
    manifest: r#"{"id":"template","name":"Template","short":"TMPL","group":"tools","capabilities":["screen","prefs"],"perms":["torch","vibrate"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
