//! Torch beat: plays a song from the card (or listens to the microphone)
//! and flashes the torch on the beat, or whenever the bass gets loud; the
//! 16 bands dance as bars. The phone does the FFT (weaver-phone
//! `audio::analyze`), the app only decides when to light up.
//!
//! Keys: OK play/pause, Left/Right other song, Up/Down bass threshold,
//! # beat or bass mode, left soft key song/mic.
#![no_std]

use core::fmt::Write;
use weaver_phone::{audio, keep_awake, mic, torch, ASKING};
use weaver_sdk::{app, ink, key, prefs, px, set_softkeys, Buf};

struct S {
    mic: bool,
    /// true: flash on beats; false: while bass > threshold
    beat_mode: bool,
    threshold: i32,
    song: i32,
    songs: i32,
    lit_until: i32,
    flashes: i32,
    started: bool,
    msg: &'static str,
    spec: audio::Spectrum,
    /// smoothed bars for drawing
    bars: [i32; audio::BANDS],
}

static mut ST: S = S {
    mic: false,
    beat_mode: true,
    threshold: 620,
    song: 0,
    songs: 0,
    lit_until: 0,
    flashes: 0,
    started: false,
    msg: "",
    spec: audio::Spectrum { level: 0, peak: 0, beat: false, beats: 0, bass: 0, mid: 0, treble: 0, bpm: 0, bands: [0; audio::BANDS] },
    bars: [0; audio::BANDS],
};

#[allow(static_mut_refs)]
fn st() -> &'static mut S {
    unsafe { &mut ST }
}

fn init() {
    let s = st();
    s.threshold = prefs::get_int("threshold").map_or(620, |v| v as i32);
    s.beat_mode = prefs::get_int("beat").map_or(true, |v| v != 0);
    s.song = prefs::get_int("song").unwrap_or(0) as i32;
    s.songs = audio::song_count().max(0);
    keep_awake(true);
}

fn play_song() {
    let s = st();
    if s.songs <= 0 {
        s.msg = "no songs on the card";
        return;
    }
    s.song = s.song.rem_euclid(s.songs);
    let mut b = [0u8; 200];
    let p = audio::song(s.song, &mut b);
    s.msg = if audio::play(p) == 0 { "" } else { "cannot play that file" };
    s.started = true;
    prefs::set_int("song", s.song as i64);
}

fn render(t: i32) {
    let s = st();
    // the source
    let src = if s.mic { audio::MIC } else { audio::OUTPUT };
    if s.mic && !mic::running() {
        match mic::start() {
            0 => s.msg = "",
            ASKING => s.msg = "allow the microphone?",
            _ => s.msg = "microphone not available",
        }
    }
    match audio::analyze(src) {
        Ok(sp) => s.spec = sp,
        Err(ASKING) => s.msg = "allow the microphone?",
        Err(_) => s.spec = audio::Spectrum::default(),
    }
    let sp = s.spec;
    // the torch
    let fire = if s.beat_mode { sp.beat } else { sp.bass > s.threshold };
    if fire {
        if t >= s.lit_until {
            s.flashes += 1;
        }
        s.lit_until = t + if s.beat_mode { 90 } else { 40 };
    }
    let lit = t < s.lit_until;
    torch::set(lit);

    // the picture: 480 x 480 canvas, drawn at half size
    set_softkeys(if s.mic { "Song" } else { "Mic" }, if s.mic { "" } else if audio::playing() { "Pause" } else { "Play" }, "Back");
    px::clear(ink::CANVAS);
    px::text(24, 14, "Torch beat", px::T_23, ink::INK);
    let mut b = Buf::<64>::new();
    if s.mic {
        let _ = write!(b, "listening to the mic");
    } else {
        let mut tb = [0u8; 48];
        let title = audio::title(&mut tb);
        let _ = write!(b, "{}", if title.is_empty() { "OK plays a song from the card" } else { title });
    }
    px::text(24, 52, b.as_str(), px::T_13, ink::DIM);

    // 16 bars
    let (x0, base, w, hmax) = (24, 330, 26, 220);
    for i in 0..audio::BANDS {
        let v = sp.bands[i];
        // rise fast, fall slowly
        let cur = &mut s.bars[i];
        *cur = if v > *cur { v } else { (*cur * 6 + v * 2) / 8 };
        let h = (*cur * hmax / 1000).max(2);
        let x = x0 + i as i32 * (w + 1);
        let c = if i < 3 && lit { ink::AMBER } else if i < 3 { ink::PINK } else if i < 9 { ink::COLD } else { ink::PURPLE };
        px::rect(x, base - h, w - 3, h, c);
    }
    // threshold line (bass mode)
    if !s.beat_mode {
        let y = base - s.threshold * hmax / 1000;
        px::line(x0, y, x0 + 3 * (w + 1) - 3, y, ink::ALERT);
    }
    // the torch lamp
    let (cx, cy) = (400, 120);
    if lit {
        px::circle(cx, cy, 46, ink::AMBER);
    }
    px::ring(cx, cy, 34, if lit { ink::INK } else { ink::GHOST });
    px::circle(cx, cy, 24, if lit { ink::INK } else { ink::SURFACE });

    // numbers
    let mut n = Buf::<64>::new();
    let _ = write!(n, "{}  bass {}  bpm {}", if s.beat_mode { "beat" } else { "bass" }, sp.bass / 10, sp.bpm);
    px::text(24, 350, n.as_str(), px::T_15, ink::INK);
    let mut m = Buf::<64>::new();
    let _ = write!(m, "flashes {}  level {}  fft {} us", s.flashes, sp.level / 10, audio::analysis_cost_us());
    px::text(24, 380, m.as_str(), px::T_13, ink::DIM);
    let hint = if !s.msg.is_empty() {
        s.msg
    } else if s.beat_mode {
        "# bass mode   </> song"
    } else {
        "# beat mode   up/down threshold"
    };
    px::text(24, 410, hint, px::T_13, if s.msg.is_empty() { ink::GHOST } else { ink::ALERT });
}

fn on_key(k: i32) -> bool {
    let s = st();
    match k {
        key::OK if !s.mic => {
            if audio::active() && s.started {
                audio::toggle_pause();
            } else {
                play_song();
            }
        }
        key::LEFT | key::RIGHT if !s.mic => {
            s.song += if k == key::LEFT { -1 } else { 1 };
            play_song();
        }
        key::UP => s.threshold = (s.threshold + 40).min(960),
        key::DOWN => s.threshold = (s.threshold - 40).max(80),
        key::HASH => s.beat_mode = !s.beat_mode,
        key::SOFT_L => {
            s.mic = !s.mic;
            if s.mic {
                audio::stop();
            } else {
                mic::stop();
            }
            s.msg = "";
        }
        _ => return false,
    }
    prefs::set_int("threshold", s.threshold as i64);
    prefs::set_int("beat", s.beat_mode as i64);
    true
}

app! {
    manifest: r#"{"id":"torchbeat","name":"Torch beat","short":"BEAT","group":"tools","capabilities":["screen","prefs"],"perms":["torch","audio","mic","awake"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
