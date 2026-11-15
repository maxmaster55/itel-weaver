//! Audiobook: pick an audio file from the card, listen, skip, and resume
//! where you stopped (position saved per book).
#![no_std]

use core::fmt::Write;
use weaver_phone::audio;
use weaver_sdk::{app, draw_text, ink, key, prefs, px, set_softkeys, Buf};

static mut SEL: i32 = 0;
static mut PLAYING_UI: bool = false; // player screen shown
static mut VOL: i32 = 70;
static mut RESUME_MS: i32 = 0; // seek here once the file has loaded
static mut CUR: i32 = -1;
static mut SAVE_T: i32 = 0;

fn pos_key(i: i32) -> Buf<16> {
    let mut b = Buf::<16>::new();
    let _ = write!(b, "pos{i}");
    b
}

fn init() {
    unsafe {
        SEL = prefs::get_int("last").unwrap_or(0) as i32;
        VOL = prefs::get_int("vol").unwrap_or(70) as i32;
    }
}

fn start(i: i32) {
    let mut p = [0u8; 200];
    let path = audio::song(i, &mut p);
    if path.is_empty() {
        return;
    }
    audio::play(path);
    audio::set_volume(unsafe { VOL });
    unsafe {
        CUR = i;
        PLAYING_UI = true;
        RESUME_MS = prefs::get_int(pos_key(i).as_str()).unwrap_or(0) as i32;
    }
    prefs::set_int("last", i as i64);
}

fn save() {
    let c = unsafe { CUR };
    if c >= 0 && audio::active() {
        prefs::set_int(pos_key(c).as_str(), audio::position_ms() as i64);
    }
}

fn mmss(ms: i32, b: &mut Buf<24>) {
    let s = ms / 1000;
    if s >= 3600 {
        let _ = write!(b, "{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60);
    } else {
        let _ = write!(b, "{}:{:02}", s / 60, s % 60);
    }
}

fn render(t_ms: i32) {
    let n = audio::song_count();
    draw_text(1, 0, "AUDIOBOOK", ink::PINK);
    if !unsafe { PLAYING_UI } {
        set_softkeys("", "Play", "Back");
        if n <= 0 {
            draw_text(1, 3, "No audio files on the card.", ink::DIM);
            draw_text(1, 4, "Copy mp3 / wav / ogg books", ink::DIM);
            draw_text(1, 5, "to the SD card.", ink::DIM);
            return;
        }
        let sel = unsafe { SEL }.clamp(0, n - 1);
        unsafe { SEL = sel };
        let first = (sel - 8).max(0);
        for row in 0..18 {
            let i = first + row;
            if i >= n {
                break;
            }
            let mut p = [0u8; 200];
            let path = audio::song(i, &mut p);
            let name = path.rsplit('/').next().unwrap_or(path);
            let mut line = Buf::<48>::new();
            let _ = write!(line, "{}{}", if i == sel { "> " } else { "  " }, name);
            let s = line.as_str();
            let mut cut = s.len().min(38);
            while !s.is_char_boundary(cut) {
                cut -= 1;
            }
            let ink_c = if i == sel { ink::INK } else { ink::DIM };
            draw_text(1, 2 + row, &s[..cut], ink_c);
        }
        return;
    }

    // player
    if unsafe { RESUME_MS } > 0 && audio::active() && audio::duration_ms() >= 0 {
        let r = unsafe { RESUME_MS };
        unsafe { RESUME_MS = 0 };
        audio::seek_by(r / 1000);
    }
    let playing = audio::playing();
    set_softkeys("Books", if playing { "Pause" } else { "Play" }, "Back");

    let mut tb = [0u8; 120];
    let title = audio::title(&mut tb);
    let mut nm = [0u8; 200];
    let fallback = {
        let p = audio::song(unsafe { CUR }, &mut nm);
        p.rsplit('/').next().unwrap_or(p)
    };
    let shown = if title.is_empty() { fallback } else { title };
    let mut fb = [0u8; 96];
    let shown = weaver_phone::arabic::fit(shown, px::T_13, 440, &mut fb);
    let x = if weaver_phone::arabic::is_rtl(shown) {
        460 - px::text_width(shown, px::T_13)
    } else {
        20
    };
    px::text(x, 40, shown, px::T_13, ink::INK);

    let pos = audio::position_ms();
    let dur = audio::duration_ms();
    let mut a = Buf::<24>::new();
    mmss(pos, &mut a);
    px::text_centred(240, 170, a.as_str(), px::T_CLOCK, ink::INK);
    if dur > 0 {
        let mut d = Buf::<24>::new();
        let _ = write!(d, "of ");
        mmss(dur, &mut d);
        px::text_centred(240, 260, d.as_str(), px::T_13, ink::DIM);
        px::frame(20, 320, 440, 20, 2, ink::STROKE_STRONG);
        let w = (pos as i64 * 436 / dur as i64).clamp(0, 436) as i32;
        px::rect(22, 322, w, 16, ink::PINK);
    }
    let mut v = Buf::<24>::new();
    let _ = write!(v, "volume {}%", unsafe { VOL });
    px::text(20, 360, v.as_str(), px::T_13, ink::DIM);
    draw_text(1, 20, "LEFT/RIGHT skip 10s  4/6 +-60s", ink::DIM);
    draw_text(1, 21, "UP/DOWN volume   1/3 +-5 min", ink::DIM);
    if !playing && !audio::active() {
        let mut e = [0u8; 80];
        let er = audio::error(&mut e);
        draw_text(1, 23, if er.is_empty() { "finished" } else { er }, ink::ALERT);
    }
    if t_ms - unsafe { SAVE_T } > 5000 {
        unsafe { SAVE_T = t_ms };
        save();
    }
}

fn on_key(k: i32) -> bool {
    if !unsafe { PLAYING_UI } {
        let n = audio::song_count();
        match k {
            key::UP => unsafe { SEL = (SEL - 1).max(0) },
            key::DOWN => unsafe { SEL = (SEL + 1).min((n - 1).max(0)) },
            key::OK | key::SOFT_L => {
                if n > 0 {
                    start(unsafe { SEL });
                }
            }
            _ => return false,
        }
        return true;
    }
    match k {
        key::OK => {
            if audio::active() {
                audio::toggle_pause();
            } else {
                start(unsafe { CUR });
            }
        }
        key::LEFT => {
            audio::seek_by(-10);
        }
        key::RIGHT => {
            audio::seek_by(10);
        }
        k if k == key::DIGIT + 4 => {
            audio::seek_by(-60);
        }
        k if k == key::DIGIT + 6 => {
            audio::seek_by(60);
        }
        k if k == key::DIGIT + 1 => {
            audio::seek_by(-300);
        }
        k if k == key::DIGIT + 3 => {
            audio::seek_by(300);
        }
        key::UP | key::DOWN => unsafe {
            VOL = (VOL + if k == key::UP { 10 } else { -10 }).clamp(0, 100);
            audio::set_volume(VOL);
            prefs::set_int("vol", VOL as i64);
        },
        key::SOFT_L => {
            save();
            audio::stop();
            unsafe { PLAYING_UI = false };
        }
        key::SOFT_R => {
            save();
            return false; // closes the app; the book keeps playing until it closes
        }
        _ => return false,
    }
    true
}

app! {
    manifest: r#"{"id":"audiobook","name":"Audiobook","short":"book","group":"media","capabilities":["screen","prefs"],"perms":["audio","awake"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
