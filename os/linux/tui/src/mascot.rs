//! The system mascot: the face of WeaverOS. One mood bus for the whole
//! phone: `react(Ev)` shows a reaction for a while (a stronger one replaces a
//! weaker one), and when none is running the mascot shows the *ambient*
//! state the main loop works out from what is going on (a call ringing, music,
//! the Agent busy, night, a long idle).
//!
//! Every one of mascot-core's 49 states has a place: see `Ev::reaction`,
//! `app_state` and the ambient choice in bin/wtui.rs (the table in
//! `tests::every_state_is_used` keeps it that way).
//!
//! Drawing goes through a small cache per size: the mascot is rendered
//! (vendor/mascot-core, Clay when big, Flat when small) only when its frame
//! changes, at 12 fps (6 fps in calm mode, still when nothing happens), and
//! the cached pixels are blended onto the canvas.

use crate::gfx::{Canvas, Rgb};
use crate::theme::Theme;
use mascot_core::{EyeStyle, Look, Mascot, Palette, PixelShade, State, Style};
use std::cell::RefCell;
use std::time::Instant;

/// What happened.
#[derive(Clone, Debug, PartialEq)]
pub enum Ev {
    Boot,
    Key,
    Open(String),
    Lock,
    Unlock,
    Incoming,
    /// a ringing call with no number shown
    IncomingPrivate,
    CallUp,
    /// a call ended; long = it lasted a minute or more
    CallEnd { long: bool },
    Missed,
    /// funny = the text laughs (haha, lol, :D)
    Sms { known: bool, funny: bool },
    SmsSent,
    Notice,
    BattLow,
    Charging { low: bool },
    Full,
    NetLost,
    NetBack,
    DataUp,
    DataDown,
    CmdRun,
    Saved,
    Error,
    Toast,
    AgentSent,
    AgentReady,
    AgentFailed,
    /// the Agent screen is recording a voice request
    Listening,
    Alarm,
    WrongPin,
    Loading,
    LookChanged,
    LookReset,
}

impl Ev {
    /// (state, milliseconds, priority 0..9)
    fn reaction(&self) -> (State, u64, u8) {
        use State::*;
        match self {
            Ev::Boot => (Greet, 2500, 5),
            Ev::Key => (Listening, 1500, 1),
            Ev::Open(app) => (app_state(app), 1200, 2),
            Ev::Lock => (Sleepy, 1000, 4),
            Ev::Unlock => (Greet, 1500, 4),
            Ev::Incoming => (Excited, 1500, 8),
            Ev::IncomingPrivate => (Ghost, 1500, 8),
            Ev::CallUp => (Happy, 1500, 7),
            Ev::CallEnd { long: true } => (Heart, 2000, 6),
            Ev::CallEnd { long: false } => (Smile, 2000, 6),
            Ev::Missed => (Sad, 3000, 6),
            Ev::Sms { funny: true, .. } => (Laugh, 2500, 6),
            Ev::Sms { known: true, .. } => (Love, 2500, 6),
            Ev::Sms { known: false, .. } => (Notify, 2500, 6),
            Ev::SmsSent => (Proud, 1500, 4),
            Ev::Notice => (Notify, 2500, 5),
            Ev::BattLow => (Exclaim, 3000, 6),
            Ev::Charging { low: true } => (Droplet, 2000, 5),
            Ev::Charging { low: false } => (Bolt, 2000, 5),
            Ev::Full => (Star, 2000, 4),
            Ev::NetLost => (Confused, 2000, 4),
            Ev::NetBack => (Burst, 1500, 4),
            Ev::DataUp => (Comet, 1500, 3),
            Ev::DataDown => (Cloud, 1500, 3),
            Ev::CmdRun => (Working, 1500, 3),
            Ev::Saved => (Check, 1500, 3),
            Ev::Error => (Cross, 1500, 3),
            Ev::Toast => (Wink, 1200, 2),
            Ev::AgentSent => (Thinking, 2500, 6),
            Ev::AgentReady => (Responding, 3000, 6),
            Ev::AgentFailed => (Sad, 3000, 6),
            Ev::Listening => (Listening, 1500, 6),
            Ev::Alarm => (Bell, 2000, 8),
            Ev::WrongPin => (Angry, 1500, 5),
            Ev::Loading => (Swirl, 1500, 2),
            Ev::LookChanged => (Diamond, 1200, 3),
            Ev::LookReset => (Egg, 1500, 3),
        }
    }
}

/// Text that laughs.
pub fn is_funny(s: &str) -> bool {
    let l = s.to_lowercase();
    ["haha", "hehe", "lol", "lmao", ":d", "xd", "\u{1f602}", "\u{1f923}"].iter().any(|w| l.contains(w))
}

/// The face an app gets when it opens.
fn app_state(title: &str) -> State {
    use State::*;
    match title {
        "Messages" | "Inbox" => Bubble,
        "Settings" => Gear,
        "Appearance" => Diamond,
        "Torch" => Bulb,
        "Clock" => Hourglass,
        "Files" | "Browser" => Magnifier,
        "Music" => Play,
        "FM radio" | "Radio" => Narrating,
        "Games" => Cat,
        "Notes" | "Reader" => Reading,
        "Agent" | "Recorder" => Listening,
        "Terminal" => Working,
        "Calculator" => Thinking,
        "Converter" => Hexagon,
        "World clock" | "Network" => Orbit,
        "Contacts" => Heart,
        "Alerts" => Alert,
        "Power" => Bolt,
        "Calendar" => Star,
        "SIM tools" => Diamond,
        _ => Smile,
    }
}

/// Toast text that reads like a failure.
pub fn is_error(s: &str) -> bool {
    let l = s.to_ascii_lowercase();
    ["fail", "error", "not ", "no ", "can't", "cannot", "wrong", "denied", "busy"].iter().any(|w| l.contains(w))
}

struct Cache {
    size: u32,
    key: (u64, State, u32, bool, u8, u8),
    px: Vec<u16>,
    a: Vec<u8>,
}

pub struct Mood {
    m: Mascot,
    t0: Instant,
    react: Option<(State, u64, u8)>, // state, until (ms), priority
    pub ambient: State,
    /// the Agent screen is waiting on the cloud agent
    pub agent_busy: bool,
    /// when the last set_state happened (the morph runs MORPH_MS from it)
    morph_at: std::cell::Cell<Option<u64>>,
    caches: RefCell<Vec<Cache>>,
    /// rendering cost, for WTUI_DEBUG
    pub cost_us: std::cell::Cell<(u64, u64)>,
    keys: Vec<u64>,
    errors: Vec<u64>,
    /// a state shown on demand (Settings > Appearance's mood preview)
    pub preview: Option<State>,
    /// in a card app: reactions kept for the core's mascot (ipc Mascot)
    pub out: Option<Vec<Ev>>,
}

impl Mood {
    pub fn new() -> Mood {
        Mood { m: Mascot::new(State::Idle), t0: Instant::now(), react: None, ambient: State::Idle, agent_busy: false, morph_at: std::cell::Cell::new(None), caches: RefCell::new(Vec::new()), cost_us: std::cell::Cell::new((0, 0)), keys: Vec::new(), errors: Vec::new(), preview: None, out: None }
    }
    pub fn now(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }
    pub fn react(&mut self, e: Ev) {
        if let Some(q) = &mut self.out {
            q.push(e.clone());
        }
        // the mood preview shows its state, not the keys that pick it
        if self.preview.is_some() && matches!(e, Ev::Key | Ev::Open(_)) {
            return;
        }
        let now = self.now();
        let (mut st, mut ms, mut prio) = e.reaction();
        // streaks: mashing keys makes it silly, then dizzy; errors in a row set it alight
        let streak = |v: &mut Vec<u64>, win: u64| {
            v.retain(|&t| now - t < win);
            v.push(now);
            v.len()
        };
        match e {
            Ev::Key => match streak(&mut self.keys, 2000) {
                n if n >= 16 => (st, ms, prio) = (State::Dizzy, 2000, 3),
                n if n >= 8 => (st, ms, prio) = (State::Silly, 1500, 2),
                _ => {}
            },
            Ev::Error if streak(&mut self.errors, 10_000) >= 3 => (st, ms, prio) = (State::Flame, 2000, 4),
            _ => {}
        }
        let live = self.react.filter(|r| r.1 > now);
        if live.is_none_or(|r| prio >= r.2) {
            self.react = Some((st, now + ms, prio));
        }
    }
    /// The main loop should wake for the next mascot frame.
    pub fn wants_frames(&self, big_visible: bool, calm: bool) -> bool {
        self.busy() || (big_visible && !calm)
    }
    /// A reaction is running (the mascot moves even when small).
    pub fn busy(&self) -> bool {
        self.react.is_some_and(|r| r.1 > self.now()) || self.m_morphing()
    }
    fn m_morphing(&self) -> bool {
        // set_state stamps the time; the morph lasts MORPH_MS
        self.morph_at.get().is_some_and(|t| self.now() < t + mascot_core::MORPH_MS)
    }
    /// Move the mascot to what it should show now. Call once a frame.
    pub fn step(&mut self) -> State {
        let now = self.now();
        let st = match self.react {
            Some((s, until, _)) if until > now => s,
            _ => {
                self.react = None;
                self.preview.unwrap_or(self.ambient)
            }
        };
        if st != self.m.state() {
            self.m.set_state(st, now);
            self.morph_at.set(Some(now));
        }
        st
    }
    /// Draw the mascot `size` px square at (x, y) in the canvas's current view.
    /// `live` lets it breathe and blink (big faces); otherwise it holds still
    /// unless it is reacting.
    pub fn draw(&self, g: &mut Canvas, t: &Theme, x: i32, y: i32, size: u32, live: bool, calm: bool) {
        let now = self.now();
        let style = style_for(t, size, calm);
        let moving = live || self.busy();
        // the frame time: stepped to the style's fps; frozen when still
        let fps = style.fps.max(1) as u64;
        let animate = self.busy() || (moving && !calm);
        let ft = if animate { now - now % (1000 / fps) } else { self.still_at(now) };
        let key = (ft, self.m.state(), t.mascot, calm, t.mascot_finish, t.mascot_eyes);
        let mut caches = self.caches.borrow_mut();
        let i = match caches.iter().position(|c| c.size == size) {
            Some(i) => i,
            None => {
                caches.push(Cache { size, key: (u64::MAX, State::Idle, 0, false, 0, 0), px: vec![0; (size * size) as usize], a: vec![0; (size * size) as usize] });
                caches.len() - 1
            }
        };
        let c = &mut caches[i];
        if c.key != key {
            let t0 = Instant::now();
            let (px, a) = (&mut c.px, &mut c.a);
            self.m.render(ft, size, &style, |xx, yy, p| {
                let k = (yy * size + xx) as usize;
                px[k] = crate::gfx::c565(((p.r as u32) << 16) | ((p.g as u32) << 8) | p.b as u32);
                a[k] = p.a;
            });
            c.key = key;
            let (n, us) = self.cost_us.get();
            self.cost_us.set((n + 1, us + t0.elapsed().as_micros() as u64));
        }
        g.blit_alpha(x, y, size as i32, &c.px, &c.a);
    }
    /// A fixed moment in the current state, past its morph: a still face.
    fn still_at(&self, now: u64) -> u64 {
        match self.morph_at.get() {
            Some(t) if now < t + mascot_core::MORPH_MS => now,
            Some(t) => t + mascot_core::MORPH_MS + 400,
            None => 1200,
        }
    }
}

/// The mascot's palette from the theme: its body colour, eyes that read on it.
fn palette(t: &Theme) -> Palette {
    use mascot_core::Rgb as M;
    let body = M((t.mascot >> 16) as u8, (t.mascot >> 8) as u8, t.mascot as u8);
    let lum = 0.2126 * body.0 as f32 + 0.7152 * body.1 as f32 + 0.0722 * body.2 as f32;
    let eye = if lum > 150.0 { M::hex(0x1a1430) } else { M::WHITE };
    let mut p = Palette::from_body(body, eye);
    p.bg = M((t.ground >> 16) as u8, (t.ground >> 8) as u8, t.ground as u8);
    p
}

/// The finishes (Look, key, name), as Settings > Appearance offers them.
pub const LOOKS: [(Look, &str, &str); 7] = [
    (Look::Flat, "flat", "Flat"),
    (Look::Clay, "clay", "Clay"),
    (Look::Chrome, "chrome", "Chrome"),
    (Look::Outline, "outline", "Outline"),
    (Look::Neon, "neon", "Neon"),
    (Look::Pixel, "pixel", "Pixel"),
    (Look::Led, "led", "LED"),
];
/// The eye styles (style, key, name); upstream's default, Grok, first.
pub const EYES: [(EyeStyle, &str, &str); 8] = [
    (EyeStyle::Grok, "grok", "Grok"),
    (EyeStyle::Classic, "classic", "Classic"),
    (EyeStyle::Big, "big", "Big"),
    (EyeStyle::Round, "round", "Round"),
    (EyeStyle::Pupil, "pupil", "Pupil"),
    (EyeStyle::Block, "block", "Block"),
    (EyeStyle::Visor, "visor", "Visor"),
    (EyeStyle::Dot, "dot", "Dot"),
];
/// A finish slower than this per frame at BENCH_PX is not offered.
pub const MAX_US: u32 = 12_000;
pub const BENCH_PX: u32 = 84;
const LOOK_CLAY: usize = 1;

/// Render time per LOOKS entry at BENCH_PX on this phone (us), measured once
/// per binary (in the background at start) and kept in <data>/mascot-bench.txt.
static BENCH: std::sync::Mutex<Option<[u32; 7]>> = std::sync::Mutex::new(None);

pub fn bench_us() -> Option<[u32; 7]> {
    *BENCH.lock().unwrap()
}
/// Is LOOKS[i] fast enough to offer? (Unknown yet: yes.)
pub fn look_fast(i: usize) -> bool {
    bench_us().is_none_or(|b| b[i] <= MAX_US)
}
/// Measure the finishes unless this binary already did; runs in a thread.
pub fn start_bench(data: std::path::PathBuf) {
    let stamp = std::env::current_exe()
        .and_then(std::fs::metadata)
        .map(|m| format!("{}-{:?}", m.len(), m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs())))
        .unwrap_or_default();
    let f = data.join("mascot-bench.txt");
    if let Ok(s) = std::fs::read_to_string(&f) {
        let mut l = s.lines();
        if l.next() == Some(stamp.as_str()) {
            let v: Vec<u32> = l.filter_map(|x| x.split_whitespace().nth(1)?.parse().ok()).collect();
            if let Ok(a) = <[u32; 7]>::try_from(v) {
                *BENCH.lock().unwrap() = Some(a);
                return;
            }
        }
    }
    std::thread::spawn(move || {
        // after the start-up rush, at low priority (the UI keeps the CPU);
        // the best of 7 frames, so being preempted does not count
        std::thread::sleep(std::time::Duration::from_secs(20));
        unsafe { libc::nice(10) };
        let t = Theme::default_theme();
        let mut buf = vec![0u16; (BENCH_PX * BENCH_PX) as usize];
        let mut out = [0u32; 7];
        let m = Mascot::new(State::Happy);
        for (i, l) in LOOKS.iter().enumerate() {
            let mut st = style_for(&t, BENCH_PX, false);
            st.look = l.0;
            let times: Vec<u32> = (0..7)
                .map(|k| {
                    let t0 = Instant::now();
                    m.render_rgb565(1500 + k * 83, BENCH_PX, &st, mascot_core::Rgb::BLACK, &mut buf);
                    t0.elapsed().as_micros() as u32
                })
                .collect();
            out[i] = times.into_iter().min().unwrap_or(0);
        }
        let mut s = format!("{stamp}\n");
        for (i, l) in LOOKS.iter().enumerate() {
            s += &format!("{} {}\n", l.1, out[i]);
        }
        let _ = crate::cardq::put(&f, s, crate::cardq::When::Lazy);
        *BENCH.lock().unwrap() = Some(out);
    });
}

/// The finish in use at `size`: the chosen one, or auto (Clay when it is
/// fast enough here, Flat when small or slow).
pub fn look_for(t: &Theme, size: u32) -> Look {
    match t.mascot_finish {
        0 => {
            if size >= 40 && look_fast(LOOK_CLAY) {
                Look::Clay
            } else {
                Look::Flat
            }
        }
        n => LOOKS[(n as usize - 1).min(6)].0,
    }
}

fn style_for(t: &Theme, size: u32, calm: bool) -> Style {
    Style {
        look: look_for(t, size),
        palette: palette(t),
        eyes: EYES[(t.mascot_eyes as usize).min(7)].0,
        grid: if size < 32 { 16 } else { 32 },
        pixel_shade: PixelShade::Lit,
        pixel_outline: true,
        cat: false,
        life: !calm,
        fps: if calm { 6 } else { 12 },
        seed: 0.37,
    }
}

#[allow(dead_code)]
pub fn body(t: &Theme) -> Rgb {
    t.mascot
}

/// Render cost per look and size on this CPU (`wtui mascot-bench`).
pub fn bench() {
    let t = Theme::default_theme();
    let mut buf = vec![0u16; 96 * 96];
    for look in LOOKS.map(|l| l.0) {
        let mut line = format!("{look:?}:");
        for size in [20u32, 40, 72, 84, 96] {
            let mut s = style_for(&t, size, false);
            s.look = look;
            let m = Mascot::new(State::Idle);
            let n = if size > 60 { 20 } else { 60 };
            let t0 = Instant::now();
            for i in 0..n {
                m.render_rgb565(1000 + i * 83, size, &s, mascot_core::Rgb::BLACK, &mut buf);
            }
            line += &format!("  {size}px {} us", t0.elapsed().as_micros() as u64 / n);
        }
        println!("{line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every one of mascot-core's states is used somewhere: a reaction, an
    /// app, the ambient choice (bin/wtui.rs) or a streak.
    #[test]
    fn every_state_is_used() {
        let src = [include_str!("mascot.rs"), include_str!("bin/wtui.rs")].concat();
        let missing: Vec<&str> = State::ALL.iter().map(|s| format!("{s:?}")).filter(|n| !src.contains(&format!("=> {n},")) && !src.contains(&format!("({n},")) && !src.contains(&format!("S::{n}")) && !src.contains(&format!("State::{n},"))).map(|n| Box::leak(n.into_boxed_str()) as &str).collect();
        assert!(missing.is_empty(), "states with no use: {missing:?}");
        assert_eq!(State::ALL.len(), 49);
    }
}
