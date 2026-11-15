//! The system mascot: the face of WeaverOS. One mood bus for the whole
//! phone: `react(Ev)` shows a reaction for a while (a stronger one replaces a
//! weaker one), and when none is running the mascot shows the *ambient*
//! state the main loop works out from what is going on (a call ringing, music,
//! the Agent busy, night, a long idle).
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
    CallUp,
    CallEnd,
    Missed,
    Sms { known: bool },
    Notice,
    BattLow,
    Charging,
    Full,
    NetLost,
    NetBack,
    DataUp,
    DataDown,
    CmdRun,
    Error,
    Toast,
    AgentSent,
    AgentReady,
    AgentFailed,
    Alarm,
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
            Ev::CallUp => (Happy, 1500, 7),
            Ev::CallEnd => (Smile, 2000, 6),
            Ev::Missed => (Sad, 3000, 6),
            Ev::Sms { known: true } => (Love, 2500, 6),
            Ev::Sms { known: false } => (Notify, 2500, 6),
            Ev::Notice => (Notify, 2500, 5),
            Ev::BattLow => (Sad, 3000, 6),
            Ev::Charging => (Bolt, 2000, 5),
            Ev::Full => (Proud, 2000, 4),
            Ev::NetLost => (Confused, 2000, 4),
            Ev::NetBack => (Happy, 1500, 4),
            Ev::DataUp => (Star, 1500, 3),
            Ev::DataDown => (Cloud, 1500, 3),
            Ev::CmdRun => (Working, 1500, 3),
            Ev::Error => (Dizzy, 1500, 3),
            Ev::Toast => (Wink, 1200, 2),
            Ev::AgentSent => (Thinking, 2500, 6),
            Ev::AgentReady => (Proud, 3000, 6),
            Ev::AgentFailed => (Sad, 3000, 6),
            Ev::Alarm => (Bell, 2000, 8),
        }
    }
}

/// The face an app gets when it opens.
fn app_state(title: &str) -> State {
    use State::*;
    match title {
        "Messages" | "Inbox" => Bubble,
        "Settings" | "Appearance" => Gear,
        "Torch" => Bulb,
        "Clock" => Hourglass,
        "Files" => Magnifier,
        "Music" => Play,
        "Radio" => Narrating,
        "Games" => Excited,
        "Notes" | "Reader" => Reading,
        "Agent" => Listening,
        "Terminal" => Working,
        "Calculator" => Thinking,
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
    key: (u64, State, u32, bool),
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
}

impl Mood {
    pub fn new() -> Mood {
        Mood { m: Mascot::new(State::Idle), t0: Instant::now(), react: None, ambient: State::Idle, agent_busy: false, morph_at: std::cell::Cell::new(None), caches: RefCell::new(Vec::new()), cost_us: std::cell::Cell::new((0, 0)) }
    }
    pub fn now(&self) -> u64 {
        self.t0.elapsed().as_millis() as u64
    }
    pub fn react(&mut self, e: Ev) {
        let (st, ms, prio) = e.reaction();
        let now = self.now();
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
                self.ambient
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
        let key = (ft, self.m.state(), t.mascot, calm);
        let mut caches = self.caches.borrow_mut();
        let i = match caches.iter().position(|c| c.size == size) {
            Some(i) => i,
            None => {
                caches.push(Cache { size, key: (u64::MAX, State::Idle, 0, false), px: vec![0; (size * size) as usize], a: vec![0; (size * size) as usize] });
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

fn style_for(t: &Theme, size: u32, calm: bool) -> Style {
    Style {
        // Clay reads as a character when big; at status-bar size Flat is crisper and cheaper
        look: if size >= 40 { Look::Clay } else { Look::Flat },
        palette: palette(t),
        eyes: EyeStyle::Grok,
        grid: 32,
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
    for look in [Look::Flat, Look::Pixel, Look::Clay, Look::Chrome] {
        let mut line = format!("{look:?}:");
        for size in [20u32, 40, 68, 72, 96] {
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
