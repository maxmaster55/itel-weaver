//! Template WeaverOS app: a tap counter that remembers its count.
//!
//! What the phone gives an app (full list: docs/57-phone-agent.md):
//! - a 40x26 text grid (`draw_text`, `draw_bar`, `Column`), each cell 6x11 px;
//! - a 480x480 pixel canvas (`px::*`) drawn at half size on the 240 px screen;
//! - keys through `on_key` (`key::*`; digits are `key::DIGIT + n`);
//! - soft key labels (`set_softkeys`), prefs that persist (`prefs::*`),
//!   the clock, battery and network readings (`service_i32`), toasts
//!   (`notify::post`), multi-tap text entry (`text::*`), and files in the
//!   app's own folder (`fs::*`).
//! Apps are `no_std` with no allocator: format into `Buf<N>` with `write!`.
#![no_std]

use core::fmt::Write;
use weaver_sdk::{app, draw_text, ink, key, prefs, px, set_softkeys, Buf, Column};

static mut COUNT: i64 = 0;

fn init() {
    unsafe { COUNT = prefs::get_int("count").unwrap_or(0) };
}

fn render(t_ms: i32) {
    let n = unsafe { COUNT };
    set_softkeys("Reset", "+1", "Back");

    let mut c = Column::new();
    c.title("Counter");
    c.text("OK adds one, Reset clears", ink::DIM);

    // a big number on the pixel canvas (480x480 space, drawn at half size)
    let mut b = Buf::<24>::new();
    let _ = write!(b, "{n}");
    px::frame(80, 170, 320, 120, 4, ink::STROKE_STRONG);
    px::text_centred(240, 214, b.as_str(), px::T_CLOCK, ink::INK);

    // a pulse that moves along the bottom (t_ms = ms since the app opened)
    let x = (t_ms / 40) % 38;
    draw_text(1 + x, 22, "*", ink::COLD);
}

fn on_key(k: i32) -> bool {
    match k {
        key::OK => {
            unsafe { COUNT += 1 };
        }
        key::SOFT_L => unsafe { COUNT = 0 },
        _ => return false, // not used: SOFT_R / red close the app
    }
    prefs::set_int("count", unsafe { COUNT });
    true
}

app! {
    manifest: r#"{"id":"template","name":"Template","short":"TMPL","group":"tools","capabilities":["screen","prefs"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
