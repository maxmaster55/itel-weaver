//! Volume: raise or lower the music and call volume.
#![no_std]

use core::fmt::Write;
use weaver_phone::{audio, incall};
use weaver_sdk::{app, draw_bar, draw_text, ink, key, set_softkeys, Buf, Column};

static mut ROW: i32 = 0; // 0 music, 1 call
static mut MUSIC: i32 = 50;
static mut CALL: i32 = 4;

fn init() {
    let v = audio::volume();
    if (0..=100).contains(&v) {
        unsafe { MUSIC = v };
    }
    let c = incall::volume();
    if (0..=7).contains(&c) {
        unsafe { CALL = c };
    }
}

fn render(_t: i32) {
    let (row, music, call) = unsafe { (ROW, MUSIC, CALL) };
    set_softkeys("Max", "Beep", "Back");
    let mut c = Column::new();
    c.title("Volume");
    c.text("Up/Down pick, Left/Right change", ink::DIM);
    c.text("0-9 set music, OK plays a beep", ink::DIM);

    let mut b = Buf::<32>::new();
    let _ = write!(b, "{} Music {}%", if row == 0 { ">" } else { " " }, music);
    draw_text(1, 8, b.as_str(), if row == 0 { ink::INK } else { ink::MID });
    draw_bar(1, 9, 38, music as f32 / 100.0, ink::OK);

    let mut b = Buf::<32>::new();
    let _ = write!(b, "{} Call {}/7", if row == 1 { ">" } else { " " }, call);
    draw_text(1, 12, b.as_str(), if row == 1 { ink::INK } else { ink::MID });
    draw_bar(1, 13, 38, call as f32 / 7.0, ink::COLD);
}

fn set_music(v: i32) {
    let v = v.clamp(0, 100);
    unsafe { MUSIC = v };
    audio::set_volume(v);
}

fn set_call(v: i32) {
    let v = v.clamp(0, 7);
    unsafe { CALL = v };
    incall::set_volume(v);
}

fn change(dir: i32) {
    if unsafe { ROW } == 0 {
        set_music(unsafe { MUSIC } + dir * 10);
    } else {
        set_call(unsafe { CALL } + dir);
    }
}

fn on_key(k: i32) -> bool {
    match k {
        key::UP | key::DOWN => unsafe { ROW = 1 - ROW },
        key::RIGHT => change(1),
        key::LEFT => change(-1),
        key::SOFT_L => {
            set_music(100);
            set_call(7);
        }
        key::OK => {
            audio::tone(880, 300, 80);
        }
        k if (key::DIGIT..=key::DIGIT + 9).contains(&k) => set_music((k - key::DIGIT) * 10 + if k == key::DIGIT + 9 { 10 } else { 0 }),
        _ => return false,
    }
    true
}

app! {
    manifest: r#"{"id":"volume","name":"Volume","short":"VOL","group":"tools","capabilities":["screen"],"perms":["audio","calls"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
