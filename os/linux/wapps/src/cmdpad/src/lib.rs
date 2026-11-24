//! Command Pad: type a shell command on the phone, save it ready to use.
#![no_std]

use weaver_sdk::{app, draw_text, ink, key, fs, prefs, set_softkeys, text, Column};

static mut SAVED: bool = false;
static mut MSG: &str = "";

fn init() {
    text::begin(120);
    let mut b = [0u8; 128];
    let s = prefs::get("cmd", &mut b);
    text::restore(s);
}

fn render(_t: i32) {
    set_softkeys("Clear", "Save", "Back");
    let mut c = Column::new();
    c.title("Command Pad");
    c.text("Type a command, OK saves it.", ink::DIM);
    c.text("# abc/ABC/123, 0 space, * del", ink::DIM);

    let mut b = [0u8; 160];
    let s = text::get(&mut b);
    // wrap the command over 5 lines of 36 chars
    let bytes = s.as_bytes();
    let mut row = 6;
    let mut i = 0;
    while i < bytes.len() && row < 11 {
        let mut e = (i + 36).min(bytes.len());
        while e < bytes.len() && !s.is_char_boundary(e) { e += 1 }
        draw_text(1, row, &s[i..e], ink::INK);
        i = e;
        row += 1;
    }
    if bytes.is_empty() {
        draw_text(1, 6, "_", ink::PINK);
    }
    if unsafe { SAVED } {
        draw_text(1, 13, "Saved. Ready in cmd.txt", ink::OK);
    }
    draw_text(1, 24, unsafe { MSG }, ink::DIM);
}

fn on_key(k: i32) -> bool {
    unsafe { SAVED = false };
    match k {
        key::OK => {
            text::commit();
            let mut b = [0u8; 160];
            let s = text::get(&mut b);
            prefs::set("cmd", s);
            fs::write("cmd.txt", s.as_bytes());
            unsafe { SAVED = true };
        }
        key::SOFT_L => text::clear(),
        key::STAR => { text::backspace(); }
        key::HASH => text::cycle_mode(),
        k if (key::DIGIT..key::DIGIT + 10).contains(&k) => {
            text::key((b'0' + (k - key::DIGIT) as u8) as char);
        }
        _ => return false,
    }
    true
}

app! {
    manifest: r#"{"id":"cmdpad","name":"Command Pad","short":"CMD","group":"tools","capabilities":["screen","prefs"],"perms":[]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
