//! LOOM System Agent Mascot & Matching Pixelated-Dither Card Icon Library.
//!
//! Renders:
//! 1. The legacy `LOOM` AI Mascot inside a clean 2-layer
//!    pixelated dither circle (`▓` + `▒`) with **big, high-contrast 5×3 / 4×3 white
//!    (`ink::INK`) eyes** and **zero distracting blue clutter** around the face.
//! 2. Matching **Pixelated-Dither Card Icons** (`CardIcon`) inside the
//!    same pixelated circle for legacy Watch Cards & Settings.
//!
//! Legacy poses are static until their motion is ported to Weaver tracks.

use crate::round::{cos_q12, isqrt, sin_q12, Round};

// These legacy cell ornaments predate the Weaver animation API. Render a
// settled pose until their individual tracks are ported to weave_core; raw
// timestamps must never drive breathing, morphing, blinking, or icon motion.
const SETTLED_POSE_MS: i32 = 2400;
use crate::{draw_char, ink, H, W};

/// All 12 expressive reactions of the LOOM Agent Mascot.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Emotion {
    /// Settled boot face. The former manual boot morph remains frozen until
    /// its animation is ported to a Weaver track.
    BootMorph = 0,
    /// Big 5×3 arched `^ ^` happy eyes & wide curved white smile.
    Happy = 1,
    /// Squinted 5×2 left eye, huge 5×3 raised right eye & pondering mouth.
    Thinking = 2,
    /// Big 5×3 drooping outer eyes (`/ \`) & clear downturned frown arc.
    Sad = 3,
    /// Heavy 5×3 half-hooded grumpy eyelids glancing sideways & high wavy pout.
    Sulking = 4,
    /// Big 5×3 fierce V-slanted eyes (`\ /`) & wide gritted scowl.
    Angry = 5,
    /// Giant 5×3 hollow ring eyes with center pupils & big round `"O"` mouth.
    Surprised = 6,
    /// Big 4×3 attentive eyes with glint cutout & live syllable-animated talking mouth.
    Speaking = 7,
    /// Big 4×3 open left eye, bold 5×3 happy wink on right & confident grin.
    Winking = 8,
    /// Big 5×2 closed U-shaped peaceful eyelids & slow breathing mouth.
    Sleeping = 9,
    /// Giant 5×3 diamond/star eyes & big open D-shaped beaming smile.
    Excited = 10,
    /// Big 4×3 calm blinking eyes with glint cutout & gentle flat smile.
    Neutral = 11,
}

pub const ALL_EMOTIONS: [Emotion; 12] = [
    Emotion::BootMorph,
    Emotion::Happy,
    Emotion::Thinking,
    Emotion::Sad,
    Emotion::Sulking,
    Emotion::Angry,
    Emotion::Surprised,
    Emotion::Speaking,
    Emotion::Winking,
    Emotion::Sleeping,
    Emotion::Excited,
    Emotion::Neutral,
];

impl Emotion {
    #[allow(non_upper_case_globals)]
    /// Semantic alias: Cheerful / helpful smile (`Emotion::Happy`).
    pub const Smiling: Emotion = Emotion::Happy;
    #[allow(non_upper_case_globals)]
    /// Semantic alias: Triumphant achievement celebration (`Emotion::Excited`).
    pub const Proud: Emotion = Emotion::Excited;
    #[allow(non_upper_case_globals)]
    /// Semantic alias: Fierce warning or critical threat (`Emotion::Angry`).
    pub const Alert: Emotion = Emotion::Angry;
    #[allow(non_upper_case_globals)]
    /// Semantic alias: Doubtful / grumpy / refusal frown (`Emotion::Sulking`).
    pub const Skeptical: Emotion = Emotion::Sulking;
    #[allow(non_upper_case_globals)]
    /// Semantic alias: Questioning / exploratory pondering (`Emotion::Thinking`).
    pub const Curious: Emotion = Emotion::Thinking;
    #[allow(non_upper_case_globals)]
    /// Semantic alias: Night / ambient rest mode (`Emotion::Sleeping`).
    pub const Sleepy: Emotion = Emotion::Sleeping;

    pub fn from_index(idx: i32) -> Self {
        ALL_EMOTIONS[idx.rem_euclid(ALL_EMOTIONS.len() as i32) as usize]
    }

    pub fn name(self) -> &'static str {
        match self {
            Emotion::BootMorph => "✦ BOOT MORPH",
            Emotion::Happy => "✦ HAPPY",
            Emotion::Thinking => "✦ THINKING",
            Emotion::Sad => "✦ SAD",
            Emotion::Sulking => "✦ SULKING",
            Emotion::Angry => "✦ ANGRY",
            Emotion::Surprised => "✦ SURPRISED",
            Emotion::Speaking => "✦ SPEAKING",
            Emotion::Winking => "✦ WINKING",
            Emotion::Sleeping => "✦ SLEEPING",
            Emotion::Excited => "✦ EXCITED",
            Emotion::Neutral => "✦ NEUTRAL",
        }
    }

    pub fn subtitle(self) -> &'static str {
        match self {
            Emotion::BootMorph => "ORB -> SMILING MASCOT",
            Emotion::Happy => "READY & SMILING",
            Emotion::Thinking => "PONDERING & REASONING",
            Emotion::Sad => "EMPATHETIC FROWN",
            Emotion::Sulking => "POUTING & GRUMPY",
            Emotion::Angry => "FIERCE ALERT MODE",
            Emotion::Surprised => "EUREKA SHOCK!",
            Emotion::Speaking => "VOICE SYNTHESIS ACTIVE",
            Emotion::Winking => "GOT IT! WINK",
            Emotion::Sleeping => "AMBIENT DOZE MODE",
            Emotion::Excited => "STAR-STRUCK SUCCESS",
            Emotion::Neutral => "CALM ATTENTIVE IDLE",
        }
    }
}

/// Dynamic emotion inference for the Loom Mascot based on response text and intent.
///
/// Maps agent response sentiment and intent into Loom Mascot emotions:
/// - While waiting/streaming: `Emotion::Thinking`
/// - Cheerful / helpful / success: `Emotion::Smiling` / `Emotion::Happy` / `Emotion::Proud`
/// - Surprising / warning / critical: `Emotion::Surprised` / `Emotion::Alert`
/// - Doubtful / error: `Emotion::Skeptical` / `Emotion::Curious`
/// - Idle / night: `Emotion::Sleepy`
pub fn infer_emotion(text: &str) -> Emotion {
    infer_emotion_at(text, -1)
}

/// Dynamic emotion inference with optional hour-of-day (0..23).
pub fn infer_emotion_at(text: &str, hour: i32) -> Emotion {
    let t = text.trim();
    if t.is_empty() {
        if hour >= 0 && !(6..23).contains(&hour) {
            return Emotion::Sleepy;
        }
        return Emotion::Neutral;
    }

    // Helper for case-insensitive substring matching without alloc/std
    fn contains_ci(haystack: &str, needle: &str) -> bool {
        let h_bytes = haystack.as_bytes();
        let n_bytes = needle.as_bytes();
        if n_bytes.is_empty() || n_bytes.len() > h_bytes.len() {
            return false;
        }
        for i in 0..=(h_bytes.len() - n_bytes.len()) {
            let mut matched = true;
            for j in 0..n_bytes.len() {
                let hb = h_bytes[i + j].to_ascii_lowercase();
                let nb = n_bytes[j].to_ascii_lowercase();
                if hb != nb {
                    matched = false;
                    break;
                }
            }
            if matched {
                return true;
            }
        }
        false
    }

    // Critical / warning / security alert
    for kw in &[
        "warning",
        "critical",
        "alert",
        "danger",
        "hazard",
        "threat",
        "emergency",
        "fail",
        "failure",
        "crash",
        "corrupt",
        "breach",
        "overheat",
        "depleted",
        "offline",
        "severe",
        "fatal",
        "attack",
        "throttle",
        "danger",
    ] {
        if contains_ci(t, kw) {
            return Emotion::Alert;
        }
    }

    // Surprising / eureka / shock
    for kw in &[
        "surpris",
        "shock",
        "unexpected",
        "wow",
        "unbelievable",
        "astonish",
        "whoa",
        "eureka",
        "incredible",
        "?!",
    ] {
        if contains_ci(t, kw) {
            return Emotion::Surprised;
        }
    }

    // Doubtful / error / refusal
    for kw in &[
        "error",
        "invalid",
        "cannot",
        "unable",
        "refus",
        "declin",
        "doubt",
        "suspicious",
        "unlikely",
        "unsure",
        "skeptical",
        "unclear",
        "disagree",
        "impossible",
    ] {
        if contains_ci(t, kw) {
            return Emotion::Skeptical;
        }
    }

    // Curious / questioning
    for kw in &[
        "curious",
        "wonder",
        "explore",
        "consider",
        "hypothesis",
        "what if",
        "fascinating",
        "intriguing",
    ] {
        if contains_ci(t, kw) {
            return Emotion::Curious;
        }
    }
    if t.ends_with('?') {
        return Emotion::Curious;
    }

    // Idle / night / sleepy
    for kw in &[
        "sleep",
        "goodnight",
        "night",
        "bedtime",
        "rest",
        "nap",
        "dream",
        "quiet",
        "idle",
        "zzz",
        "sleepy",
        "midnight",
    ] {
        if contains_ci(t, kw) {
            return Emotion::Sleepy;
        }
    }
    if hour >= 0 && !(6..23).contains(&hour) {
        return Emotion::Sleepy;
    }

    // Proud / triumph / high achievement
    for kw in &[
        "proud",
        "triumph",
        "victory",
        "mastered",
        "champion",
        "achievement",
        "stellar",
        "brilliant",
        "outstanding",
        "spectacular",
        "we did it",
        "accomplish",
    ] {
        if contains_ci(t, kw) {
            return Emotion::Proud;
        }
    }

    // Cheerful / helpful / success
    for kw in &[
        "great",
        "glad",
        "happy",
        "success",
        "done",
        "completed",
        "welcome",
        "pleasure",
        "awesome",
        "perfect",
        "good",
        "excellent",
        "enjoy",
        "cheers",
        "celebrat",
        "congratulat",
        "hooray",
        "yes",
        "ready",
        "ok",
        "all set",
        "fixed",
        "helped",
        "nominal",
        "healthy",
    ] {
        if contains_ci(t, kw) {
            return Emotion::Smiling;
        }
    }

    Emotion::Smiling
}

/// Matching Pixelated-Dither Card Icons rendered in the same breathing circle style.
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CardIcon {
    /// Swinging pixelated bell with clapper & dither sound-wave arcs.
    Notifications = 0,
    /// Pixelated energy cell with animated rising charge bars.
    Battery = 1,
    /// Concentric radiating wireless signal wave arcs from a beacon core.
    Network = 2,
    /// Pixelated 60Hz sunburst / circular display dial.
    Display = 3,
    /// Pixelated Mali-G68 GPU die with pulsing dual Valhall shader cores & pins.
    Gpu = 4,
    /// Pixelated `>_` command prompt with blinking block cursor.
    Terminal = 5,
}

pub const ALL_CARD_ICONS: [CardIcon; 6] = [
    CardIcon::Notifications,
    CardIcon::Battery,
    CardIcon::Network,
    CardIcon::Display,
    CardIcon::Gpu,
    CardIcon::Terminal,
];

/// Animated Pixelated-Dither App Icons for the centered Watch App Selector (`PAGE_APPS`).
/// Every app built for Loom OS renders an icon in the exact same breathing 2-layer
/// pixelated circle (`▓` + `▒`) with bold monochrome pixel art (`█`, `▓`, `▒`, `▄`, `▀`).
#[repr(i32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppIcon {
    /// `music`: Bouncing pixelated eighth-note (`♪`) & equalizer bars.
    Music = 0,
    /// `notes`: Pixelated notebook page with animated writing lines.
    Notes = 1,
    /// `sysinfo`: Live oscillating hardware telemetry waveform & gauge.
    Sysinfo = 2,
    /// `pckb`: Pixelated mechanical keycap matrix with animated keypress.
    Keyboard = 3,
    /// `vpn`: Pixelated security shield & pulsing lock core.
    Vpn = 4,
    /// `face` / `home`: Pixelated analog watch hands ticking around a center pivot.
    WatchFace = 5,
    /// `hello`: Pixelated greeting beacon / pulsing star-burst.
    Hello = 6,
    /// `settings`: Animated pixelated mechanical gear & rotating axle.
    Settings = 7,
    /// `diag`: Pixelated diagnostic gauge with a sweeping needle.
    Diag = 8,
    /// Deterministic animated pixel-art crest for any custom/new app ID.
    Custom(u8) = 9,
}

impl AppIcon {
    /// Resolve any installed `.wasm` app `id` into its official Pixelated-Dither `AppIcon`.
    pub fn from_app_id(id: &str) -> Self {
        match id {
            "music" => AppIcon::Music,
            "notes" => AppIcon::Notes,
            "sysinfo" => AppIcon::Sysinfo,
            "pckb" => AppIcon::Keyboard,
            "keyboard" => AppIcon::Keyboard,
            "vpn" => AppIcon::Vpn,
            "face" | "home" => AppIcon::WatchFace,
            "hello" => AppIcon::Hello,
            "settings" => AppIcon::Settings,
            "diag" => AppIcon::Diag,
            other => {
                let mut hash: u8 = 0x5A;
                for &b in other.as_bytes() {
                    hash = hash.wrapping_mul(33).wrapping_add(b);
                }
                AppIcon::Custom(hash)
            }
        }
    }
}

/// Integer atan2 approximation in degrees `0..360` for `dy`, `dx`.
fn atan2_deg(dy: i32, dx: i32) -> i32 {
    if dx == 0 && dy == 0 {
        return 0;
    }
    let ax = dx.abs();
    let ay = dy.abs();
    let (mn, mx) = if ax < ay { (ax, ay) } else { (ay, ax) };
    let oct_deg = (mn * 45) / mx.max(1);
    let deg_q1 = if ax >= ay { oct_deg } else { 90 - oct_deg };
    match (dx >= 0, dy >= 0) {
        (true, true) => deg_q1,
        (false, true) => 180 - deg_q1,
        (false, false) => 180 + deg_q1,
        (true, false) => (360 - deg_q1) % 360,
    }
}

/// Render the clean 2-layer breathing pixelated circle (`▓` in `ink::INK` + `▒` in `ink::MID`).
fn draw_pixel_circle<F>(
    t: i32,
    cy: i32,
    scale_pct: i32,
    morph_q10: i32,
    grow_q10: i32,
    set_cell: &mut F,
) where
    F: FnMut(i32, i32, char, i32),
{
    let scale = scale_pct.clamp(60, 110);
    let phase = (t / 4) % 360;
    let breathe = (sin_q12(phase) * 4) / 4096;

    let y_min = (cy - 7).max(4);
    let y_max = (cy + 7).min(21);
    for y in y_min..=y_max {
        for x in 5..=34 {
            let dx10 = (2 * x - 39) * 5;
            let dy10 = (y - cy) * 20;
            let dist = isqrt(dx10 * dx10 + dy10 * dy10);
            let ang = atan2_deg(dy10, dx10);

            let swirl_raw = (sin_q12((3 * ang - phase * 2).rem_euclid(360)) * 14
                + cos_q12((2 * ang + phase).rem_euclid(360)) * 10
                + sin_q12((phase * 2).rem_euclid(360)) * 9)
                / 4096;
            let swirl = (swirl_raw * (1000 - morph_q10)) / 1000;
            let ring_alive = (morph_q10
                * (breathe + (sin_q12((2 * ang + phase).rem_euclid(360)) * 3) / 4096))
                / 1000;

            let eff_dist = dist - (swirl * grow_q10) / 1000 - ring_alive;
            // Generous hollow interior (98) so big 5x3 eyes and card icons have maximum clarity
            let inner_hollow = (morph_q10 * 98 * scale) / 100_000;
            let outer_radius = (((108 + (morph_q10 * 14) / 1000) * grow_q10) / 1000 * scale) / 100;

            if eff_dist < inner_hollow {
                continue;
            }

            let core_lim = (42 * grow_q10 * (1000 - morph_q10)) / 1_000_000 * scale / 100;
            let mid_lim = (74 * grow_q10 * (1000 - morph_q10 / 2)) / 1_000_000 * scale / 100;

            if morph_q10 < 950 && eff_dist <= core_lim {
                set_cell(x, y, '█', ink::INK);
            } else if morph_q10 < 950 && eff_dist <= mid_lim {
                set_cell(x, y, '▓', ink::MID);
            } else if eff_dist <= outer_radius {
                let rim_span = (outer_radius - inner_hollow).max(1);
                let rim_pos_pct = ((eff_dist - inner_hollow) * 100) / rim_span;
                if rim_pos_pct < 55 {
                    set_cell(x, y, '▓', ink::INK);
                } else {
                    set_cell(x, y, '▒', ink::MID);
                }
            }
        }
    }
}

/// Draw a big `4×3` solid white eye with a crisp 1-cell dark glint cutout.
fn draw_big_open_eye<F>(ox: i32, top_y: i32, glint_dx: i32, glint_dy: i32, set_cell: &mut F)
where
    F: FnMut(i32, i32, char, i32),
{
    for dy in 0..3 {
        for dx in 0..4 {
            if dx == glint_dx && dy == glint_dy {
                continue;
            }
            set_cell(ox + dx, top_y + dy, '█', ink::INK);
        }
    }
}

/// Draw a big `5×3` arched happy eye (`^` shape) in pure high-contrast `ink::INK`.
fn draw_big_happy_arch_eye<F>(ox: i32, top_y: i32, set_cell: &mut F)
where
    F: FnMut(i32, i32, char, i32),
{
    // Top row of arch: . █ █ █ .
    for dx in 1..=3 {
        set_cell(ox + dx, top_y, '█', ink::INK);
    }
    // Middle row of arch: █ ▀ . ▀ █
    set_cell(ox, top_y + 1, '█', ink::INK);
    set_cell(ox + 1, top_y + 1, '▀', ink::INK);
    set_cell(ox + 3, top_y + 1, '▀', ink::INK);
    set_cell(ox + 4, top_y + 1, '█', ink::INK);
    // Lower tips of arch: ▀ . . . ▀
    set_cell(ox, top_y + 2, '▀', ink::INK);
    set_cell(ox + 4, top_y + 2, '▀', ink::INK);
}

/// Draw the centered LOOM Mascot at full size (`cy = 12`, spanning rows `5..=19` in the 40x26 grid).
pub fn draw(emotion: Emotion, t_ms: i32) {
    draw_with(emotion, t_ms, 12, 100, &mut |x, y, ch, i| {
        draw_char(x, y, ch, i);
    });
}

/// Draw the LOOM Mascot with custom vertical center `cy` and `scale_pct`.
pub fn draw_at(emotion: Emotion, t_ms: i32, cy: i32, scale_pct: i32) {
    draw_with(emotion, t_ms, cy, scale_pct, &mut |x, y, ch, i| {
        draw_char(x, y, ch, i);
    });
}

/// Core Mascot renderer supporting both guest `draw_char` and host framebuffer/test sinks.
pub fn draw_with<F>(emotion: Emotion, _t_ms: i32, cy: i32, scale_pct: i32, put: &mut F)
where
    F: FnMut(i32, i32, char, i32),
{
    let disc = Round::new(W, H);
    let t = SETTLED_POSE_MS;

    let boot_t = if emotion == Emotion::BootMorph {
        t
    } else {
        3000
    };
    let morph_q10 = if emotion == Emotion::BootMorph {
        ((boot_t - 1100) * 1000 / 550).clamp(0, 1000)
    } else {
        1000
    };
    let grow_q10 = if emotion == Emotion::BootMorph {
        (350 + (boot_t * 650 / 400)).clamp(350, 1000)
    } else {
        1000
    };

    let mut set_cell = |x: i32, y: i32, ch: char, i: i32| {
        if (3..=22).contains(&y) && disc.visible(x, y) {
            put(x, y, ch, i);
        }
    };

    // 1. Clean Living Pixelated Circle (▓ inner + ▒ outer, zero stray pixels or blue clutter)
    draw_pixel_circle(t, cy, scale_pct, morph_q10, grow_q10, &mut set_cell);

    if morph_q10 < 450 {
        return;
    }

    // 2. Render Big, Crystal-Clear Facial Expression inside the Clean Pixelated Circle
    let blink = (t % 2900) < 140;
    let top_y = cy - 3; // Eyes span 3 full rows: top_y, top_y + 1, top_y + 2
    let smile_y = cy + 1; // Mouth spans smile_y .. smile_y + 2
    let active = if emotion == Emotion::BootMorph {
        Emotion::Happy
    } else {
        emotion
    };

    match active {
        Emotion::Happy | Emotion::BootMorph => {
            let smile_p = if emotion == Emotion::BootMorph {
                ((boot_t - 1700) * 100 / 450).clamp(0, 100)
            } else {
                100
            };
            if blink {
                for ex in 12..=16 {
                    set_cell(ex, top_y + 1, '█', ink::INK);
                }
                for ex in 23..=27 {
                    set_cell(ex, top_y + 1, '█', ink::INK);
                }
            } else if smile_p < 40 {
                draw_big_open_eye(13, top_y, 2, 0, &mut set_cell);
                draw_big_open_eye(23, top_y, 2, 0, &mut set_cell);
            } else {
                draw_big_happy_arch_eye(12, top_y, &mut set_cell);
                draw_big_happy_arch_eye(23, top_y, &mut set_cell);
            }

            // Big clear curved white smile (no blue cheek blocks!)
            let span = 1 + (smile_p * 3) / 100; // up to 4
            for dx in -span..=span {
                let adx = dx.abs();
                let sy = if adx >= 3 { smile_y } else { smile_y + 1 };
                set_cell(19 + dx, sy, '█', ink::INK);
                set_cell(20 + dx, sy, '█', ink::INK);
            }
        }

        Emotion::Thinking => {
            let look = if sin_q12((t / 5) % 360) > 0 { 1 } else { 0 };
            // Left eye: big 5×2 squinted white block
            for dx in 0..5 {
                if dx == 2 + look {
                    set_cell(12 + dx, top_y + 1, '▄', ink::INK);
                } else {
                    set_cell(12 + dx, top_y + 1, '█', ink::INK);
                }
                set_cell(12 + dx, top_y + 2, '▀', ink::INK);
            }
            // Right brow raised + huge 5×3 wide right eye
            for dx in 0..5 {
                set_cell(23 + dx, top_y - 1, '▄', ink::INK);
            }
            for dy in 0..3 {
                for dx in 0..5 {
                    if dx == 2 + look && dy == 0 {
                        continue;
                    }
                    set_cell(23 + dx, top_y + dy, '█', ink::INK);
                }
            }
            // Shifted pondering mouth
            for x in 18..=24 {
                let sy = if x >= 23 { smile_y } else { smile_y + 1 };
                set_cell(x, sy, '█', ink::INK);
            }
        }

        Emotion::Sad => {
            // Left eye: big 5×3 drooping outward (/ shape)
            for x in 14..=16 {
                set_cell(x, top_y, '█', ink::INK);
            }
            for x in 12..=16 {
                set_cell(x, top_y + 1, '█', ink::INK);
            }
            for x in 12..=14 {
                set_cell(x, top_y + 2, '█', ink::INK);
            }

            // Right eye: big 5×3 drooping outward (\ shape)
            for x in 23..=25 {
                set_cell(x, top_y, '█', ink::INK);
            }
            for x in 23..=27 {
                set_cell(x, top_y + 1, '█', ink::INK);
            }
            for x in 25..=27 {
                set_cell(x, top_y + 2, '█', ink::INK);
            }

            // Big downturned frown arc
            for dx in -4i32..=4 {
                let sy = if dx.abs() >= 3 {
                    smile_y + 2
                } else {
                    smile_y + 1
                };
                set_cell(19 + dx, sy, '█', ink::INK);
                set_cell(20 + dx, sy, '█', ink::INK);
            }
        }

        Emotion::Sulking => {
            let glance = if sin_q12((t / 6) % 360) > 0 { 1 } else { 0 };
            for ox in [12, 23] {
                // Heavy flat upper lid (▓)
                for dx in 0..5 {
                    set_cell(ox + dx, top_y, '▓', ink::MID);
                }
                // Big 5×2 lower eye with side-glance cutout
                for dy in 1..=2 {
                    for dx in 0..5 {
                        if dy == 1 && dx == 1 + glance {
                            continue;
                        }
                        set_cell(ox + dx, top_y + dy, '█', ink::INK);
                    }
                }
            }
            // High tight wavy pout
            for (x, dy) in [
                (16, 1),
                (17, 0),
                (18, 1),
                (19, 0),
                (20, 0),
                (21, 1),
                (22, 0),
                (23, 1),
            ] {
                set_cell(x, smile_y + dy, '█', ink::INK);
            }
        }

        Emotion::Angry => {
            // Left eye: big 5×3 slanting sharply inward (\ shape)
            for x in 12..=14 {
                set_cell(x, top_y, '█', ink::INK);
            }
            for x in 12..=16 {
                set_cell(x, top_y + 1, '█', ink::INK);
            }
            for x in 14..=16 {
                set_cell(x, top_y + 2, '█', ink::INK);
            }

            // Right eye: big 5×3 slanting sharply inward (/ shape)
            for x in 25..=27 {
                set_cell(x, top_y, '█', ink::INK);
            }
            for x in 23..=27 {
                set_cell(x, top_y + 1, '█', ink::INK);
            }
            for x in 23..=25 {
                set_cell(x, top_y + 2, '█', ink::INK);
            }

            // Wide gritted scowl
            for dx in -4i32..=4 {
                let sy = if dx.abs() >= 3 {
                    smile_y + 2
                } else {
                    smile_y + 1
                };
                set_cell(19 + dx, sy, '█', ink::INK);
                set_cell(20 + dx, sy, '█', ink::INK);
            }
        }

        Emotion::Surprised => {
            // Giant 5×3 hollow ring eyes (center pupil cutout at dx=2, dy=1)
            for ox in [12, 23] {
                for dy in 0..3 {
                    for dx in 0..5 {
                        if dx == 2 && dy == 1 {
                            continue;
                        }
                        set_cell(ox + dx, top_y + dy, '█', ink::INK);
                    }
                }
            }
            // Big hollow "O" mouth
            for x in 18..=21 {
                set_cell(x, smile_y, '█', ink::INK);
                set_cell(x, smile_y + 2, '█', ink::INK);
            }
            for x in [17, 18, 21, 22] {
                set_cell(x, smile_y + 1, '█', ink::INK);
            }
        }

        Emotion::Speaking => {
            draw_big_open_eye(13, top_y, 2, 0, &mut set_cell);
            draw_big_open_eye(23, top_y, 2, 0, &mut set_cell);

            let syl = (t / 110) % 3;
            if syl == 0 {
                for x in 16..=23 {
                    set_cell(x, smile_y, '█', ink::INK);
                    set_cell(x, smile_y + 2, '█', ink::INK);
                }
                for x in [15, 16, 23, 24] {
                    set_cell(x, smile_y + 1, '█', ink::INK);
                }
                set_cell(19, smile_y + 1, '▒', ink::MID);
                set_cell(20, smile_y + 1, '▒', ink::MID);
            } else if syl == 1 {
                for x in 15..=24 {
                    set_cell(x, smile_y + 1, '█', ink::INK);
                }
            } else {
                for x in 17..=22 {
                    set_cell(x, smile_y + 1, '█', ink::INK);
                    set_cell(x, smile_y + 2, '▀', ink::INK);
                }
            }
        }

        Emotion::Winking => {
            draw_big_open_eye(13, top_y, 2, 0, &mut set_cell);
            draw_big_happy_arch_eye(23, top_y, &mut set_cell);

            for dx in -4..=4 {
                let sy = if dx >= 3 || dx <= -4 {
                    smile_y
                } else {
                    smile_y + 1
                };
                set_cell(19 + dx, sy, '█', ink::INK);
                set_cell(20 + dx, sy, '█', ink::INK);
            }
        }

        Emotion::Sleeping => {
            // Big 5×2 closed U-shaped eyelids
            for ox in [12, 23] {
                set_cell(ox, top_y + 1, '█', ink::INK);
                set_cell(ox + 4, top_y + 1, '█', ink::INK);
                for dx in 0..5 {
                    set_cell(ox + dx, top_y + 2, '█', ink::INK);
                }
            }
            // Calm breathing mouth
            let ch = if sin_q12((t / 6) % 360) > 1000 {
                '█'
            } else {
                '▄'
            };
            for x in 18..=21 {
                set_cell(x, smile_y + 1, ch, ink::MID);
            }
        }

        Emotion::Excited => {
            // Giant 5×3 diamond/star eyes
            for ox in [12, 23] {
                for dx in 1..=3 {
                    set_cell(ox + dx, top_y, '█', ink::INK);
                    set_cell(ox + dx, top_y + 2, '█', ink::INK);
                }
                for dx in 0..5 {
                    let ch = if dx == 2 { '✦' } else { '█' };
                    set_cell(ox + dx, top_y + 1, ch, ink::INK);
                }
            }
            // Big open D-shaped beaming smile
            for x in 15..=24 {
                set_cell(x, smile_y, '█', ink::INK);
            }
            for x in 16..=23 {
                set_cell(x, smile_y + 1, '█', ink::INK);
            }
            for x in 17..=22 {
                set_cell(x, smile_y + 2, '▀', ink::INK);
            }
        }

        Emotion::Neutral => {
            if blink {
                for ex in 13..=16 {
                    set_cell(ex, top_y + 1, '█', ink::INK);
                }
                for ex in 23..=26 {
                    set_cell(ex, top_y + 1, '█', ink::INK);
                }
            } else {
                draw_big_open_eye(13, top_y, 2, 0, &mut set_cell);
                draw_big_open_eye(23, top_y, 2, 0, &mut set_cell);
            }
            for x in 16..=23 {
                set_cell(x, smile_y + 1, '█', ink::INK);
            }
        }
    }
}

/// Draw a matching Pixelated-Dither Card Icon inside the living pixelated circle.
pub fn draw_card_icon(icon: CardIcon, t_ms: i32, cy: i32, scale_pct: i32) {
    draw_card_icon_with(icon, t_ms, cy, scale_pct, &mut |x, y, ch, i| {
        draw_char(x, y, ch, i);
    });
}

/// Core Card Icon renderer supporting both guest `draw_char` and host/test sinks.
pub fn draw_card_icon_with<F>(icon: CardIcon, _t_ms: i32, cy: i32, scale_pct: i32, put: &mut F)
where
    F: FnMut(i32, i32, char, i32),
{
    let disc = Round::new(W, H);
    let t = SETTLED_POSE_MS;
    let mut set_cell = |x: i32, y: i32, ch: char, i: i32| {
        if (3..=22).contains(&y) && disc.visible(x, y) {
            put(x, y, ch, i);
        }
    };

    // Draw the matching breathing 2-layer pixelated circle (▓ + ▒)
    draw_pixel_circle(t, cy, scale_pct, 1000, 1000, &mut set_cell);

    let pulse = (t / 330) % 3;

    match icon {
        CardIcon::Notifications => {
            let swing = sin_q12((t / 3) % 360) / 3000;
            let bx = 19 + swing;
            // Bell top knob
            set_cell(bx, cy - 4, '▄', ink::INK);
            set_cell(bx + 1, cy - 4, '▄', ink::INK);
            // Bell dome
            for x in (bx - 2)..=(bx + 3) {
                set_cell(x, cy - 3, '█', ink::INK);
            }
            for y in [cy - 2, cy - 1] {
                for x in (bx - 3)..=(bx + 4) {
                    set_cell(x, y, '█', ink::INK);
                }
            }
            // Wide bell rim
            for x in (bx - 5)..=(bx + 6) {
                set_cell(x, cy, '█', ink::INK);
            }
            // Swinging clapper
            set_cell(bx - swing, cy + 1, '█', ink::INK);
            set_cell(bx + 1 - swing, cy + 1, '█', ink::INK);
            // Dither sound-wave arcs on sides
            if pulse >= 1 {
                for y in [cy - 2, cy - 1] {
                    set_cell(12, y, '▓', ink::MID);
                    set_cell(27, y, '▓', ink::MID);
                }
            }
        }

        CardIcon::Battery => {
            // Terminal nub at top
            for x in 18..=21 {
                set_cell(x, cy - 4, '▄', ink::INK);
            }
            // Battery body frame
            for x in 15..=24 {
                set_cell(x, cy - 3, '█', ink::INK);
                set_cell(x, cy + 2, '█', ink::INK);
            }
            for y in (cy - 3)..=(cy + 2) {
                set_cell(15, y, '█', ink::INK);
                set_cell(24, y, '█', ink::INK);
            }
            // Animated pixelated dither charge bars inside
            for row in 0..4 {
                let y = (cy + 1) - row;
                let active = row <= pulse + 1;
                let (ch, c_ink) = if active {
                    ('█', ink::INK)
                } else {
                    ('▒', ink::DIM)
                };
                for x in 17..=22 {
                    set_cell(x, y, ch, c_ink);
                }
            }
        }

        CardIcon::Network => {
            // Base beacon core at bottom
            for y in [cy + 1, cy + 2] {
                set_cell(19, y, '█', ink::INK);
                set_cell(20, y, '█', ink::INK);
            }
            // Inner wireless wave arc
            let w1 = if pulse >= 0 { ink::INK } else { ink::MID };
            for x in 17..=22 {
                set_cell(x, cy - 1, '█', w1);
            }
            for x in [15, 16, 23, 24] {
                set_cell(x, cy, '█', w1);
            }
            // Outer wireless wave arc
            let w2 = if pulse >= 1 { ink::INK } else { ink::MID };
            for x in 15..=24 {
                set_cell(x, cy - 3, '▓', w2);
            }
            for x in [13, 14, 25, 26] {
                set_cell(x, cy - 2, '▓', w2);
            }
        }

        CardIcon::Display => {
            // Solid inner screen/sun core
            for y in (cy - 2)..=cy {
                for x in 17..=22 {
                    set_cell(x, y, '█', ink::INK);
                }
            }
            // Animated cardinal pixel rays
            let ray_ch = if pulse % 2 == 0 { '█' } else { '▓' };
            for x in [19, 20] {
                set_cell(x, cy - 4, ray_ch, ink::INK);
                set_cell(x, cy + 2, ray_ch, ink::INK);
            }
            for x in [13, 14, 25, 26] {
                set_cell(x, cy - 1, ray_ch, ink::INK);
            }
        }

        CardIcon::Gpu => {
            // Top & bottom chip pins
            for x in [16, 19, 20, 23] {
                set_cell(x, cy - 4, '▄', ink::MID);
                set_cell(x, cy + 2, '▀', ink::MID);
            }
            // Left & right chip pins
            for y in [cy - 2, cy] {
                set_cell(13, y, '█', ink::MID);
                set_cell(26, y, '█', ink::MID);
            }
            // Chip package outline
            for x in 14..=25 {
                set_cell(x, cy - 3, '█', ink::INK);
                set_cell(x, cy + 1, '█', ink::INK);
            }
            for y in (cy - 3)..=(cy + 1) {
                set_cell(14, y, '█', ink::INK);
                set_cell(25, y, '█', ink::INK);
            }
            // Dual Valhall MP2 shader cores pulsing inside
            let core_ch = if pulse % 2 == 0 { '█' } else { '▓' };
            for y in (cy - 2)..=cy {
                for x in [16, 17, 18, 21, 22, 23] {
                    set_cell(x, y, core_ch, ink::INK);
                }
            }
        }

        CardIcon::Terminal => {
            // '>' chevron on left
            for (dx, dy) in [
                (14, -3),
                (15, -3),
                (16, -2),
                (17, -2),
                (18, -1),
                (19, -1),
                (16, 0),
                (17, 0),
                (14, 1),
                (15, 1),
            ] {
                set_cell(dx, cy + dy, '█', ink::INK);
            }
            // Blinking '_' block cursor on right
            let cur_ch = if (t / 400) % 2 == 0 { '█' } else { '▒' };
            for x in 21..=25 {
                set_cell(x, cy + 1, cur_ch, ink::INK);
            }
        }
    }
}

/// Draw a centered Pixelated-Dither App Icon by its manifest `id` (e.g. `"music"`, `"notes"`, `"sysinfo"`).
pub fn draw_app_icon_by_id(id: &str, t_ms: i32, cy: i32, scale_pct: i32) {
    let icon = AppIcon::from_app_id(id);
    draw_app_icon_with(icon, t_ms, cy, scale_pct, &mut |x, y, ch, i| {
        draw_char(x, y, ch, i);
    });
}

/// Draw a centered Pixelated-Dither App Icon inside the living pixelated circle.
pub fn draw_app_icon(icon: AppIcon, t_ms: i32, cy: i32, scale_pct: i32) {
    draw_app_icon_with(icon, t_ms, cy, scale_pct, &mut |x, y, ch, i| {
        draw_char(x, y, ch, i);
    });
}

/// Core App Icon renderer supporting both guest `draw_char` and host/test sinks.
pub fn draw_app_icon_with<F>(icon: AppIcon, _t_ms: i32, cy: i32, scale_pct: i32, put: &mut F)
where
    F: FnMut(i32, i32, char, i32),
{
    let disc = Round::new(W, H);
    let t = SETTLED_POSE_MS;
    let mut set_cell = |x: i32, y: i32, ch: char, i: i32| {
        if (3..=22).contains(&y) && disc.visible(x, y) {
            put(x, y, ch, i);
        }
    };

    // Draw the matching breathing 2-layer pixelated circle (▓ + ▒)
    draw_pixel_circle(t, cy, scale_pct, 1000, 1000, &mut set_cell);

    let pulse = (t / 300) % 3;

    match icon {
        AppIcon::Music => {
            // Pixelated eighth-note (♪) with bouncing equalizer bars
            for x in 18..=23 {
                set_cell(x, cy - 3, '█', ink::INK);
            }
            for y in (cy - 3)..=(cy + 1) {
                set_cell(18, y, '█', ink::INK);
                set_cell(23, y, '█', ink::INK);
            }
            // Note heads at bottom
            for x in 15..=18 {
                set_cell(x, cy + 1, '█', ink::INK);
                set_cell(x, cy + 2, '▀', ink::INK);
            }
            for x in 20..=23 {
                set_cell(x, cy, '█', ink::INK);
                set_cell(x, cy + 1, '▀', ink::INK);
            }
            // Bouncing dither equalizer bars on left & right
            for dy in 0..=pulse {
                set_cell(13, cy + 1 - dy, '▓', ink::MID);
                set_cell(26, cy + 1 - dy, '▓', ink::MID);
            }
        }

        AppIcon::Notes => {
            // Pixelated notebook page (cols 15..24, rows cy-3..cy+2)
            for x in 15..=24 {
                set_cell(x, cy - 3, '█', ink::INK);
                set_cell(x, cy + 2, '█', ink::INK);
            }
            for y in (cy - 3)..=(cy + 2) {
                set_cell(15, y, '█', ink::INK);
                set_cell(24, y, '█', ink::INK);
            }
            // Animated writing lines inside page
            for x in 17..=22 {
                set_cell(x, cy - 2, '▄', ink::INK);
                set_cell(x, cy - 1, '▄', ink::INK);
            }
            let pen_len = 2 + pulse * 2;
            for dx in 0..pen_len {
                set_cell(17 + dx, cy, '█', ink::INK);
            }
        }

        AppIcon::Sysinfo => {
            // Live oscillating hardware waveform / ECG pulse inside circle
            let shift = (t / 180) % 4;
            for x in 13..=26 {
                let rel = (x - 13 + shift) % 6;
                let wy = match rel {
                    1 => cy - 2,
                    2 => cy - 3,
                    3 => cy + 1,
                    4 => cy + 2,
                    _ => cy - 1,
                };
                set_cell(x, wy, '█', ink::INK);
                if wy != cy - 1 {
                    set_cell(x, cy - 1, '▒', ink::DIM);
                }
            }
        }

        AppIcon::Keyboard => {
            // Pixelated 3×2 mechanical keycap grid (cols 14..25, rows cy-2..cy+1)
            let active_key = (t / 350) % 6;
            for row in 0..2 {
                for col in 0..3 {
                    let k_idx = row * 3 + col;
                    let kx = 14 + col * 4;
                    let ky = (cy - 2) + row * 2;
                    let ch = if k_idx == active_key { '▓' } else { '█' };
                    let k_ink = if k_idx == active_key {
                        ink::MID
                    } else {
                        ink::INK
                    };
                    for dx in 0..3 {
                        set_cell(kx + dx, ky, ch, k_ink);
                    }
                }
            }
            // Spacebar at bottom (cy + 2)
            for x in 16..=23 {
                set_cell(x, cy + 2, '▀', ink::INK);
            }
        }

        AppIcon::Vpn => {
            // Pixelated security lock / shield
            for x in 18..=21 {
                set_cell(x, cy - 3, '▄', ink::INK);
            }
            set_cell(17, cy - 2, '█', ink::INK);
            set_cell(22, cy - 2, '█', ink::INK);
            // Lock body (rows cy-1..cy+2, cols 15..24)
            for y in (cy - 1)..=(cy + 2) {
                for x in 15..=24 {
                    if (x == 19 || x == 20) && (y == cy || y == cy + 1) {
                        set_cell(x, y, if pulse == 0 { '▒' } else { '▓' }, ink::MID);
                    } else {
                        set_cell(x, y, '█', ink::INK);
                    }
                }
            }
        }

        AppIcon::WatchFace => {
            // Pixelated analog clock hands ticking around center pivot (19..20, cy-1)
            set_cell(19, cy - 1, '█', ink::INK);
            set_cell(20, cy - 1, '█', ink::INK);
            // Hour hand pointing up-left
            set_cell(17, cy - 2, '█', ink::INK);
            set_cell(18, cy - 2, '█', ink::INK);
            set_cell(16, cy - 3, '█', ink::INK);
            // Minute hand sweeping right/down
            let m_dy = pulse - 1;
            for dx in 1..=4 {
                set_cell(20 + dx, cy - 1 + (dx * m_dy) / 3, '▓', ink::INK);
            }
        }

        AppIcon::Hello => {
            // Pixelated pulsing star-burst / beacon
            for y in (cy - 2)..=cy {
                for x in 18..=21 {
                    set_cell(x, y, '█', ink::INK);
                }
            }
            let r_ch = if pulse % 2 == 0 { '█' } else { '▓' };
            for x in 19..=20 {
                set_cell(x, cy - 4, r_ch, ink::INK);
                set_cell(x, cy - 3, r_ch, ink::INK);
                set_cell(x, cy + 1, r_ch, ink::INK);
                set_cell(x, cy + 2, r_ch, ink::INK);
            }
            for x in [14, 15, 16, 23, 24, 25] {
                set_cell(x, cy - 1, r_ch, ink::INK);
            }
        }

        AppIcon::Settings => {
            // Pixelated mechanical cogwheel / gear with rotating teeth gleam & center axle hub
            let spin_phase = ((t / 200) % 4) as usize;
            // 1. Solid circular gear wheel body (cols 16..=23, rows cy-2..=cy)
            for y in (cy - 2)..=cy {
                for x in 16..=23 {
                    set_cell(x, y, '█', ink::INK);
                }
            }
            // 2. Central axle hole with subtle pulsing core
            let hub_ink = if pulse == 0 { ink::MID } else { ink::DIM };
            set_cell(19, cy - 1, '▓', hub_ink);
            set_cell(20, cy - 1, '▓', hub_ink);
            set_cell(19, cy, '▓', hub_ink);
            set_cell(20, cy, '▓', hub_ink);

            // 3. 8 gear teeth with rotating gleam around the circumference
            // Teeth pairs: 0: (N, S), 1: (NE, SW), 2: (E, W), 3: (SE, NW)
            let get_ink = |pair: usize| -> i32 {
                if pair == spin_phase {
                    ink::INK
                } else {
                    ink::MID
                }
            };

            // N tooth (pair 0)
            let n_ink = get_ink(0);
            for x in 19..=20 {
                set_cell(x, cy - 4, '▀', n_ink);
                set_cell(x, cy - 3, '█', n_ink);
            }
            // S tooth (pair 0)
            let s_ink = get_ink(0);
            for x in 19..=20 {
                set_cell(x, cy + 1, '█', s_ink);
                set_cell(x, cy + 2, '▄', s_ink);
            }

            // NE tooth (pair 1)
            let ne_ink = get_ink(1);
            for x in 22..=23 {
                set_cell(x, cy - 3, '▀', ne_ink);
            }
            // SW tooth (pair 1)
            let sw_ink = get_ink(1);
            for x in 16..=17 {
                set_cell(x, cy + 1, '▄', sw_ink);
            }

            // E tooth (pair 2)
            let e_ink = get_ink(2);
            for x in 24..=25 {
                set_cell(x, cy - 1, '█', e_ink);
            }
            // W tooth (pair 2)
            let w_ink = get_ink(2);
            for x in 14..=15 {
                set_cell(x, cy - 1, '█', w_ink);
            }

            // SE tooth (pair 3)
            let se_ink = get_ink(3);
            for x in 22..=23 {
                set_cell(x, cy + 1, '▄', se_ink);
            }
            // NW tooth (pair 3)
            let nw_ink = get_ink(3);
            for x in 16..=17 {
                set_cell(x, cy - 3, '▀', nw_ink);
            }
        }

        AppIcon::Diag => {
            // Pixelated diagnostic gauge: a dithered dial arc with DIM
            // tick marks, a bold INK needle that sweeps between three
            // positions, and a hub at the bottom centre.
            //
            // Arc (MID dither).
            for x in 18..=21 {
                set_cell(x, cy - 4, '\u{2593}', ink::MID);
            }
            set_cell(16, cy - 3, '\u{2593}', ink::MID);
            set_cell(17, cy - 3, '\u{2593}', ink::MID);
            set_cell(22, cy - 3, '\u{2593}', ink::MID);
            set_cell(23, cy - 3, '\u{2593}', ink::MID);
            set_cell(15, cy - 2, '\u{2593}', ink::MID);
            set_cell(24, cy - 2, '\u{2593}', ink::MID);
            set_cell(14, cy - 1, '\u{2593}', ink::MID);
            set_cell(25, cy - 1, '\u{2593}', ink::MID);

            // Tick marks, just inside the arc.
            set_cell(18, cy - 3, '\u{2591}', ink::DIM);
            set_cell(21, cy - 3, '\u{2591}', ink::DIM);
            set_cell(17, cy - 2, '\u{2591}', ink::DIM);
            set_cell(22, cy - 2, '\u{2591}', ink::DIM);

            // Needle: three sweep positions, one per pulse phase.
            let needle: [(i32, i32); 3] = match pulse % 3 {
                0 => [(19, cy - 1), (18, cy - 2), (17, cy - 2)],
                1 => [(19, cy - 1), (19, cy - 2), (19, cy - 3)],
                _ => [(19, cy - 1), (20, cy - 2), (21, cy - 2)],
            };
            for (x, y) in needle {
                set_cell(x, y, '\u{2588}', ink::INK);
            }

            // Hub.
            set_cell(19, cy, '\u{2588}', ink::INK);
            set_cell(20, cy, '\u{2588}', ink::INK);
        }

        AppIcon::Custom(seed) => {
            // Symmetric animated pixelated-dither crest derived from `seed`
            for dy in -3i32..=2 {
                for dx in 0..4 {
                    let bit = ((seed as i32)
                        .wrapping_add(dx * 7)
                        .wrapping_add((dy + 3) * 13))
                        & 3;
                    if bit != 0 {
                        let ch = if (bit + pulse) % 3 == 0 { '▓' } else { '█' };
                        let c_ink = if ch == '▓' { ink::MID } else { ink::INK };
                        set_cell(19 - dx, cy + dy, ch, c_ink);
                        set_cell(20 + dx, cy + dy, ch, c_ink);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::vec::Vec;

    #[test]
    fn legacy_ornaments_do_not_animate_from_raw_timestamps() {
        for &emotion in &ALL_EMOTIONS {
            let mut start = Vec::new();
            let mut later = Vec::new();
            draw_with(emotion, 0, 12, 100, &mut |x, y, ch, i| {
                start.push((x, y, ch, i))
            });
            draw_with(emotion, 5000, 12, 100, &mut |x, y, ch, i| {
                later.push((x, y, ch, i))
            });
            assert_eq!(start, later, "legacy mascot moved without Weaver");
        }
        for &icon in &ALL_CARD_ICONS {
            let mut start = Vec::new();
            let mut later = Vec::new();
            draw_card_icon_with(icon, 0, 10, 84, &mut |x, y, ch, i| {
                start.push((x, y, ch, i))
            });
            draw_card_icon_with(icon, 5000, 10, 84, &mut |x, y, ch, i| {
                later.push((x, y, ch, i))
            });
            assert_eq!(start, later, "legacy card moved without Weaver");
        }
        for id in [
            "music", "notes", "sysinfo", "pckb", "keyboard", "vpn", "face", "home", "hello",
        ] {
            let icon = AppIcon::from_app_id(id);
            let mut start = Vec::new();
            let mut later = Vec::new();
            draw_app_icon_with(icon, 0, 10, 84, &mut |x, y, ch, i| {
                start.push((x, y, ch, i))
            });
            draw_app_icon_with(icon, 5000, 10, 84, &mut |x, y, ch, i| {
                later.push((x, y, ch, i))
            });
            assert_eq!(start, later, "legacy icon moved without Weaver");
        }
    }

    #[test]
    fn all_12_mascot_emotions_stay_strictly_inside_circular_disc() {
        let r = Round::new(W, H);
        for &em in &ALL_EMOTIONS {
            for t_ms in [100, 1400, 2200] {
                let mut cells = Vec::new();
                draw_with(em, t_ms, 12, 100, &mut |x, y, ch, i| {
                    cells.push((x, y, ch, i));
                });
                assert!(!cells.is_empty(), "{em:?} at t={t_ms} drew nothing");
                for &(x, y, ch, i) in &cells {
                    assert!(
                        (3..=22).contains(&y) && r.visible(x, y),
                        "{em:?} drew ({x},{y}) ch={ch:?} outside circular disc"
                    );
                    assert_ne!(
                        i,
                        ink::COLD,
                        "{em:?} drew distracting blue ink::COLD at ({x},{y})"
                    );
                }
            }
        }
    }

    #[test]
    fn all_6_card_icons_stay_strictly_inside_circular_disc() {
        let r = Round::new(W, H);
        for &ic in &ALL_CARD_ICONS {
            for t_ms in [0, 350, 700] {
                let mut cells = Vec::new();
                draw_card_icon_with(ic, t_ms, 10, 84, &mut |x, y, ch, i| {
                    cells.push((x, y, ch, i));
                });
                assert!(!cells.is_empty(), "{ic:?} at t={t_ms} drew nothing");
                for &(x, y, ch, _) in &cells {
                    assert!(
                        (3..=22).contains(&y) && r.visible(x, y),
                        "{ic:?} drew ({x},{y}) ch={ch:?} outside circular disc"
                    );
                }
            }
        }
    }

    #[test]
    fn all_app_icons_stay_strictly_inside_circular_disc() {
        let r = Round::new(W, H);
        for id in [
            "music", "notes", "sysinfo", "pckb", "keyboard", "vpn", "face", "home", "hello",
            "settings", "diag", "spin", "custom",
        ] {
            let icon = AppIcon::from_app_id(id);
            for t_ms in [0, 300, 600] {
                let mut cells = Vec::new();
                draw_app_icon_with(icon, t_ms, 10, 84, &mut |x, y, ch, i| {
                    cells.push((x, y, ch, i));
                });
                assert!(!cells.is_empty(), "{id} at t={t_ms} drew nothing");
                for &(x, y, ch, _) in &cells {
                    assert!(
                        (3..=22).contains(&y) && r.visible(x, y),
                        "{id} drew ({x},{y}) ch={ch:?} outside circular disc"
                    );
                }
            }
        }
    }

    #[test]
    fn emotion_semantic_aliases_match_target_variants() {
        assert_eq!(Emotion::Smiling, Emotion::Happy);
        assert_eq!(Emotion::Proud, Emotion::Excited);
        assert_eq!(Emotion::Alert, Emotion::Angry);
        assert_eq!(Emotion::Skeptical, Emotion::Sulking);
        assert_eq!(Emotion::Curious, Emotion::Thinking);
        assert_eq!(Emotion::Sleepy, Emotion::Sleeping);
    }

    #[test]
    fn dynamic_emotion_mapping_classifies_sentiment_and_intent() {
        // Cheerful / helpful / success
        assert_eq!(
            infer_emotion("All systems nominal, great job!"),
            Emotion::Smiling
        );
        assert_eq!(
            infer_emotion("Task completed successfully."),
            Emotion::Smiling
        );
        assert_eq!(
            infer_emotion("We achieved victory, outstanding record!"),
            Emotion::Proud
        );

        // Warning / critical
        assert_eq!(
            infer_emotion("WARNING: Battery depleted, thermal critical!"),
            Emotion::Alert
        );
        assert_eq!(
            infer_emotion("Danger: fatal memory failure crash"),
            Emotion::Alert
        );

        // Surprising / eureka
        assert_eq!(
            infer_emotion("Wow, unexpected signal discovered, eureka!"),
            Emotion::Surprised
        );
        assert_eq!(
            infer_emotion("Incredible burst of radiation?!"),
            Emotion::Surprised
        );

        // Doubtful / error / refusal
        assert_eq!(
            infer_emotion("Request refused: invalid permission error"),
            Emotion::Skeptical
        );
        assert_eq!(
            infer_emotion("I doubt this is possible, unable to run"),
            Emotion::Skeptical
        );

        // Curious / questioning
        assert_eq!(
            infer_emotion("Curious phenomenon, let us wonder why"),
            Emotion::Curious
        );
        assert_eq!(
            infer_emotion("What if particles can bridge the gap?"),
            Emotion::Curious
        );

        // Night / sleepy
        assert_eq!(
            infer_emotion("Goodnight! Going to sleep now, zzz..."),
            Emotion::Sleepy
        );
        assert_eq!(infer_emotion_at("", 23), Emotion::Sleepy);
        assert_eq!(infer_emotion_at("", 2), Emotion::Sleepy);
    }
}
