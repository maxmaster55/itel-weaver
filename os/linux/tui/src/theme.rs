//! Themes: a base (the ground, surfaces, text and bars) plus an accent the
//! owner picks on the phone (Settings > Appearance). The pair is kept in
//! <data>/theme.conf (key=value) and turned into a runtime `Theme` with
//! weaver-color: the accent is nudged until it reads on the ground, the text
//! on it is black or white, whichever reads better, so every combination
//! keeps text at 4.5:1 or more (checked by the tests below).
//!
//! The default is Rune Dark with Rune's blue: the neutrals and accents of the
//! Rune UI framework, given in OKLCH (hue 265 neutrals) and converted here.
//! Every base gets Rune's surfaces: cards a step above the ground with a
//! hairline edge, hairline separators, the status bar on the ground.

use crate::gfx::Rgb;
use std::path::Path;
use std::sync::LazyLock;
use weaver_color::Color;

/// A base theme: everything but the accent.
pub struct Base {
    pub key: &'static str,
    pub name: &'static str,
    pub light: bool,
    pub ground: Rgb,
    /// cards (grouped lists, panels)
    pub panel: Rgb,
    /// raised surfaces: chips, fields, menus over a screen
    pub card: Rgb,
    pub ink: Rgb,
    pub dim: Rgb,
    /// the accent when the user leaves it on "auto"
    pub accent: &'static str,
    /// a second, quieter accent (secondary marks)
    pub accent2: Rgb,
    /// the mascot's body colour when it does not follow the accent
    pub mascot: Rgb,
    /// the status and soft-key bars: None = on the ground
    pub band: Option<Rgb>,
    /// avatar tints: Soft's pastels, or Rune's quiet ones
    pub pastel: bool,
}

/// The owner's phone is blue; itel publishes no value for the IT9220's
/// shell, so this cobalt is an estimate.
pub const PHONE_BLUE: Rgb = 0x1f4fbf;

/// An OKLCH colour as 0xRRGGBB (weaver-color maps it into sRGB).
pub fn oklch(l: f32, c: f32, h: f32) -> Rgb {
    rgb(Color::oklch(l, c, h))
}

pub static BASES: LazyLock<[Base; 8]> = LazyLock::new(|| {
    [
        // Rune's tokens (rune/src/tok.rs): bg, card, text, text_secondary
        Base { key: "rune", name: "Rune dark", light: false, ground: oklch(0.185, 0.004, 265.0), panel: oklch(0.232, 0.005, 265.0), card: oklch(0.275, 0.006, 265.0), ink: oklch(0.955, 0.003, 265.0), dim: oklch(0.72, 0.008, 265.0), accent: "blue", accent2: oklch(0.66, 0.18, 300.0), mascot: 0x4f86f7, band: None, pastel: false },
        Base { key: "rune-light", name: "Rune light", light: true, ground: oklch(0.958, 0.004, 265.0), panel: 0xffffff, card: oklch(0.925, 0.005, 265.0), ink: oklch(0.225, 0.006, 265.0), dim: oklch(0.5, 0.01, 265.0), accent: "blue", accent2: oklch(0.6, 0.18, 300.0), mascot: 0x4f86f7, band: None, pastel: false },
        Base { key: "midnight", name: "Midnight sky", light: false, ground: 0x0a0f1a, panel: 0x151d2c, card: 0x1d2739, ink: 0xeaf4ff, dim: 0x9aabc2, accent: "sky", accent2: 0xaab5ff, mascot: 0x4f86f7, band: None, pastel: true },
        Base { key: "navy", name: "Deep navy", light: false, ground: 0x0f1a2e, panel: 0x1a2843, card: 0x233352, ink: 0xeef2fa, dim: 0xa3aec4, accent: "coral", accent2: 0x5cc8ff, mascot: 0xff9a76, band: None, pastel: true },
        Base { key: "dusk", name: "Dusk", light: false, ground: 0x141133, panel: 0x231e50, card: 0x2e2862, ink: 0xf1eeff, dim: 0xb1a9d8, accent: "periwinkle", accent2: 0xff8fb1, mascot: 0xb9a6ff, band: None, pastel: true },
        Base { key: "shell", name: "Phone shell", light: false, ground: 0x0d1526, panel: 0x17223a, card: 0x202d4a, ink: 0xf2f5fc, dim: 0xa4afc6, accent: "peach", accent2: 0x5cc8ff, mascot: 0x3a6be0, band: Some(PHONE_BLUE), pastel: true },
        Base { key: "light", name: "Soft light", light: true, ground: 0xfbf3ec, panel: 0xffffff, card: 0xf3e6dc, ink: 0x2b2330, dim: 0x6b5f69, accent: "coral", accent2: 0x7a6cd8, mascot: 0xff9a76, band: None, pastel: true },
        Base { key: "classic", name: "Terminal", light: false, ground: 0x0e1014, panel: 0x121519, card: 0x181b21, ink: 0xdde3ee, dim: 0x8a93a6, accent: "ember", accent2: 0x5ccfe6, mascot: 0xff8a3d, band: None, pastel: false },
    ]
});

/// An accent swatch's colour.
pub enum Tone {
    /// Rune's accents: chroma, hue and a lightness step from Rune's L
    /// (0.66 on dark grounds, 0.6 on light ones)
    Rune { c: f32, h: f32, dl: f32 },
    Hex(Rgb),
}

/// The accent swatches (key, name, colour): Rune's six, then Soft's.
pub const ACCENTS: [(&str, &str, Tone); 15] = [
    ("blue", "Blue", Tone::Rune { c: 0.17, h: 256.0, dl: 0.0 }),
    ("purple", "Purple", Tone::Rune { c: 0.18, h: 300.0, dl: 0.0 }),
    ("pink", "Pink", Tone::Rune { c: 0.19, h: 357.0, dl: 0.02 }),
    ("orange", "Orange", Tone::Rune { c: 0.16, h: 58.0, dl: 0.08 }),
    ("green", "Green", Tone::Rune { c: 0.16, h: 152.0, dl: 0.04 }),
    ("graphite", "Graphite", Tone::Rune { c: 0.012, h: 265.0, dl: -0.02 }),
    ("sky", "Sky", Tone::Hex(0x5cc8ff)),
    ("coral", "Coral", Tone::Hex(0xff9470)),
    ("peach", "Peach", Tone::Hex(0xffb38a)),
    ("periwinkle", "Periwinkle", Tone::Hex(0xaab5ff)),
    ("mint", "Mint", Tone::Hex(0x5fe0b0)),
    ("lime", "Lime", Tone::Hex(0xb8e05a)),
    ("rose", "Rose", Tone::Hex(0xff8fb1)),
    ("gold", "Gold", Tone::Hex(0xffc857)),
    ("ember", "Ember", Tone::Hex(0xff8a3d)),
];

/// Accent `i`'s colour as drawn on a light or a dark ground.
pub fn accent_rgb(i: usize, light: bool) -> Rgb {
    match ACCENTS[i].2 {
        Tone::Rune { c, h, dl } => oklch(if light { 0.6 } else { 0.66 } + dl, c, h),
        Tone::Hex(v) => v,
    }
}
/// The index of a base's own ("auto") accent.
pub fn auto_accent(b: &Base) -> usize {
    ACCENTS.iter().position(|a| a.0 == b.accent).unwrap_or(0)
}

/// What <data>/theme.conf holds.
#[derive(Clone, Debug, PartialEq)]
pub struct Conf {
    pub base: String,
    /// an ACCENTS key, or "auto" for the base's own
    pub accent: String,
    pub mascot_follows: bool,
    /// the mascot's finish: a crate::mascot::LOOKS key, or "auto" (Clay
    /// when this phone draws it fast enough, else Flat)
    pub finish: String,
    /// a crate::mascot::EYES key
    pub eyes: String,
}

impl Default for Conf {
    fn default() -> Self {
        Conf { base: "rune".into(), accent: "auto".into(), mascot_follows: false, finish: "auto".into(), eyes: "grok".into() }
    }
}

impl Conf {
    pub fn load(data: &Path) -> Conf {
        let mut c = Conf::default();
        let Ok(s) = std::fs::read_to_string(data.join("theme.conf")) else { return c };
        for l in s.lines() {
            let Some((k, v)) = l.split_once('=') else { continue };
            let v = v.trim();
            match k.trim() {
                "theme" if BASES.iter().any(|b| b.key == v) => c.base = v.into(),
                "accent" if v == "auto" || ACCENTS.iter().any(|a| a.0 == v) => c.accent = v.into(),
                "mascot_follows_accent" => c.mascot_follows = v == "1" || v == "true",
                "mascot_finish" if v == "auto" || crate::mascot::LOOKS.iter().any(|l| l.1 == v) => c.finish = v.into(),
                "mascot_eyes" if crate::mascot::EYES.iter().any(|e| e.1 == v) => c.eyes = v.into(),
                _ => {}
            }
        }
        c
    }
    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        let f = data.join("theme.conf");
        let tmp = f.with_extension("tmp");
        // synced before the rename: the phone loses power without warning
        // (a FAT card then keeps a 0-byte file)
        use std::io::Write;
        let mut o = std::fs::File::create(&tmp)?;
        write!(
            o,
            "# WeaverOS look (Settings > Appearance)\ntheme={}\naccent={}\nmascot_follows_accent={}\nmascot_finish={}\nmascot_eyes={}\n",
            self.base, self.accent, self.mascot_follows as u8, self.finish, self.eyes
        )?;
        o.sync_all()?;
        drop(o);
        std::fs::rename(tmp, f)
    }
    pub fn base_idx(&self) -> usize {
        BASES.iter().position(|b| b.key == self.base).unwrap_or(0)
    }
    /// 0 = auto, 1.. = mascot::LOOKS index + 1
    pub fn finish_slot(&self) -> u8 {
        crate::mascot::LOOKS.iter().position(|l| l.1 == self.finish).map_or(0, |i| i as u8 + 1)
    }
    pub fn eyes_idx(&self) -> u8 {
        crate::mascot::EYES.iter().position(|e| e.1 == self.eyes).unwrap_or(0) as u8
    }
    /// Index into ACCENTS, None for "auto".
    pub fn accent_idx(&self) -> Option<usize> {
        ACCENTS.iter().position(|a| a.0 == self.accent)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    pub light: bool,
    pub ground: Rgb,
    pub panel: Rgb,  // cards and grouped lists, a step above ground
    pub card: Rgb,   // raised surfaces: chips, fields, menus
    pub edge: Rgb,   // a card's hairline edge
    pub sep: Rgb,    // hairline separators between rows
    pub bar: Rgb,    // status and key bars
    pub bar_ink: Rgb, // text on the bars
    pub bar_dim: Rgb, // quieter text on the bars
    pub sel: Rgb,    // the focused row on a card
    pub line: Rgb,   // scroll marks, stronger rules
    pub faint: Rgb,  // tracks, empty gauges, unlit segments
    pub ink: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub accent_soft: Rgb, // accent tint for marks and glows
    pub on_accent: Rgb,
    pub accent2: Rgb,
    /// the mascot's body colour
    pub mascot: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
    pub danger: Rgb,
    #[allow(dead_code)]
    pub frost: Rgb,
    /// avatar tints: peach, lilac, mint, butter, sky, toned for the ground
    pub tiles: [Rgb; 5],
    /// the mascot's finish (0 = auto, else mascot::LOOKS index + 1) and eyes
    pub mascot_finish: u8,
    pub mascot_eyes: u8,
}

/// The avatar hues (Soft's pastels).
pub const TILE_HUES: [Rgb; 5] = [0xffb38a, 0xb9a6ff, 0x5fe0b0, 0xffd86b, 0x5cc8ff];

fn rgb(c: Color) -> Rgb {
    let [r, g, b, _] = c.to_rgba8();
    ((r as u32) << 16) | ((g as u32) << 8) | b as u32
}
fn col(v: Rgb) -> Color {
    Color::rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}
/// The colour as the RGB565 panel shows it.
pub fn shown(v: Rgb) -> Color {
    let p = crate::gfx::c565(v);
    let (r, g, b) = ((p >> 11) as u32 & 31, (p >> 5) as u32 & 63, p as u32 & 31);
    Color::rgb(((r << 3) | (r >> 2)) as u8, ((g << 2) | (g >> 4)) as u8, ((b << 3) | (b >> 2)) as u8)
}
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    shown(a).contrast(shown(b))
}
/// Move `c` toward `to` in small steps until it reaches `ratio` against every
/// one of `on`.
fn readable(c: Rgb, to: Rgb, on: &[Rgb], ratio: f32) -> Rgb {
    let mut x = col(c);
    for _ in 0..40 {
        if on.iter().all(|&b| contrast(rgb(x), b) >= ratio) {
            break;
        }
        x = x.mix(col(to), 0.06);
    }
    rgb(x)
}

impl Theme {
    pub fn from_conf(c: &Conf) -> Theme {
        let b = &BASES[c.base_idx()];
        let raw = accent_rgb(c.accent_idx().unwrap_or_else(|| auto_accent(b)), b.light);
        let mut t = Theme::build(b, raw, c.mascot_follows);
        t.mascot_finish = c.finish_slot();
        t.mascot_eyes = c.eyes_idx();
        t
    }
    pub fn build(b: &Base, accent_raw: Rgb, mascot_follows: bool) -> Theme {
        let ground = col(b.ground);
        let panel = col(b.panel);
        let ink = col(b.ink);
        let toward = |t: f32| rgb(ground.mix(ink, t));
        let on_panel = |t: f32| rgb(panel.mix(ink, t));
        // the focused row: a step lighter than its card, a breath of the accent
        let sel = rgb(panel.mix(ink, if b.light { 0.06 } else { 0.08 }).mix(col(accent_raw), 0.08));
        let (bar, bar_ink, bar_dim) = match b.band {
            Some(band) => (band, 0xffffff, 0xdce6ff),
            None => (b.ground, b.ink, b.dim),
        };
        // the accent is used as text on the ground, the cards, the selection
        // and the bars: it must read on all of them
        let accent = readable(accent_raw, b.ink, &[b.ground, b.panel, b.card, sel, bar], 4.5);
        let black = if b.light { b.ink } else { b.ground };
        let on_accent = if contrast(black, accent) >= contrast(0xffffff, accent) { black } else { 0xffffff };
        let (ok, warn, danger) = if b.light { (0x1f7a4a, 0x8a5a00, 0xb83232) } else { (0x5fd39a, 0xf2cc60, 0xff6b6b) };
        let fix = |c: Rgb| readable(c, b.ink, &[b.ground, b.panel, sel], 4.5);
        Theme {
            light: b.light,
            ground: b.ground,
            panel: b.panel,
            card: b.card,
            edge: on_panel(if b.light { 0.1 } else { 0.07 }),
            sep: on_panel(if b.light { 0.09 } else { 0.07 }),
            bar,
            bar_ink,
            bar_dim: readable(bar_dim, bar_ink, &[bar], 4.5),
            sel,
            line: toward(0.2),
            faint: on_panel(if b.light { 0.12 } else { 0.13 }),
            ink: b.ink,
            dim: readable(b.dim, b.ink, &[b.ground, b.panel, b.card, sel], 4.5),
            accent,
            accent_soft: rgb(col(accent).mix(ground, 0.45)),
            on_accent,
            accent2: b.accent2,
            mascot: if mascot_follows { accent_raw } else { b.mascot },
            ok: fix(ok),
            warn: fix(warn),
            danger: fix(danger),
            frost: fix(0x5ccfe6),
            // Soft: deep tints on dark, pastels on light; Rune: quiet tints
            tiles: TILE_HUES.map(|h| match (b.pastel, b.light) {
                (true, true) => rgb(col(h).mix(Color::rgb(255, 255, 255), 0.62)),
                (true, false) => rgb(ground.mix(col(h), 0.27)),
                (false, true) => rgb(panel.mix(col(h), 0.3)),
                (false, false) => rgb(panel.mix(col(h), 0.2)),
            }),
            mascot_finish: 0,
            mascot_eyes: 0,
        }
    }
    /// The theme in use when there is no theme.conf.
    #[allow(dead_code)]
    pub fn default_theme() -> Theme {
        Theme::from_conf(&Conf::default())
    }
    /// Every colour `a` (0..1) of the way from `under` to itself: how an
    /// element fading in or out over `under` is drawn (src/rune/paint.rs).
    pub fn faded(&self, under: Rgb, a: f32) -> Theme {
        let mut t = *self;
        let k = (a.clamp(0.0, 1.0) * 255.0) as u32;
        for c in t.colors_mut() {
            *c = crate::gfx::mix(*c, under, k);
        }
        t
    }
    /// Every colour, to fade between themes.
    fn colors_mut(&mut self) -> [&mut Rgb; 27] {
        let Theme { ground, panel, card, edge, sep, bar, bar_ink, bar_dim, sel, line, faint, ink, dim, accent, accent_soft, on_accent, accent2, mascot, ok, warn, danger, frost, tiles, .. } = self;
        let [t0, t1, t2, t3, t4] = tiles;
        [ground, panel, card, edge, sep, bar, bar_ink, bar_dim, sel, line, faint, ink, dim, accent, accent_soft, on_accent, accent2, mascot, ok, warn, danger, frost, t0, t1, t2, t3, t4]
    }
}

/// A theme change shown as a glide: every colour moves from the old theme to
/// the new one in OKLab (rune-motion's colour space), on one SETTLE spring.
pub struct Fade {
    from: [[f32; 3]; 27],
    to: [[f32; 3]; 27],
    target: Theme,
    p: crate::motion::Anim,
}

fn lab(v: Rgb) -> [f32; 3] {
    let f = |s: u32| ((v >> s) & 255) as f32 / 255.0;
    rune_motion::Color { r: f(16), g: f(8), b: f(0), a: 1.0 }.to_oklab()
}

impl Fade {
    pub fn new(t: Theme) -> Fade {
        let mut x = t;
        let to = x.colors_mut().map(|c| lab(*c));
        Fade { from: to, to, target: t, p: crate::motion::Anim::frac(1.0, crate::motion::tok::SETTLE) }
    }
    /// `cx.t` as drawn last frame (`shown`) was replaced by a screen with
    /// `want`: glide from what is on screen to it.
    pub fn retarget(&mut self, shown: &Theme, want: Theme) {
        let mut s = *shown;
        self.from = s.colors_mut().map(|c| lab(*c));
        let mut w = want;
        self.to = w.colors_mut().map(|c| lab(*c));
        self.target = want;
        self.p.snap(0.0);
        self.p.set_target(1.0);
    }
    /// Move on by dt; the theme to draw with, and whether it still moves.
    pub fn step(&mut self, dt: f64) -> (Theme, bool) {
        let moving = self.p.advance(dt);
        if !moving {
            return (self.target, false);
        }
        let p = self.p.value().clamp(0.0, 1.0) as f32;
        let mut t = self.target;
        for (i, c) in t.colors_mut().into_iter().enumerate() {
            let (a, b) = (self.from[i], self.to[i]);
            let m = rune_motion::Color::from_oklab([a[0] + (b[0] - a[0]) * p, a[1] + (b[1] - a[1]) * p, a[2] + (b[2] - a[2]) * p], 1.0);
            let q = |v: f32| (v * 255.0).round().clamp(0.0, 255.0) as u32;
            *c = (q(m.r) << 16) | (q(m.g) << 8) | q(m.b);
        }
        (t, true)
    }
    pub fn target(&self) -> &Theme {
        &self.target
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Text stays readable (4.5:1, as the RGB565 panel shows it) for every
    /// base, accent and mascot setting.
    #[test]
    fn every_combination_reads() {
        for b in BASES.iter() {
            for a in std::iter::once(None).chain((0..ACCENTS.len()).map(Some)) {
                let c = Conf { base: b.key.into(), accent: a.map_or("auto".into(), |i| ACCENTS[i].0.into()), mascot_follows: false, ..Conf::default() };
                let t = Theme::from_conf(&c);
                let pairs = [
                    ("ink/ground", t.ink, t.ground),
                    ("ink/panel", t.ink, t.panel),
                    ("ink/sel", t.ink, t.sel),
                    ("ink/card", t.ink, t.card),
                    ("dim/ground", t.dim, t.ground),
                    ("dim/panel", t.dim, t.panel),
                    ("dim/card", t.dim, t.card),
                    ("dim/sel", t.dim, t.sel),
                    ("accent/ground", t.accent, t.ground),
                    ("accent/panel", t.accent, t.panel),
                    ("accent/card", t.accent, t.card),
                    ("accent/sel", t.accent, t.sel),
                    ("on_accent/accent", t.on_accent, t.accent),
                    ("bar_ink/bar", t.bar_ink, t.bar),
                    ("bar_dim/bar", t.bar_dim, t.bar),
                    ("accent/bar", t.accent, t.bar),
                    ("danger/ground", t.danger, t.ground),
                    ("ok/ground", t.ok, t.ground),
                    ("ink/tile0", t.ink, t.tiles[0]),
                    ("ink/tile1", t.ink, t.tiles[1]),
                    ("ink/tile2", t.ink, t.tiles[2]),
                    ("ink/tile3", t.ink, t.tiles[3]),
                    ("ink/tile4", t.ink, t.tiles[4]),
                ];
                for (n, x, y) in pairs {
                    let r = contrast(x, y);
                    assert!(r >= 4.5, "{} + {}: {n} is {r:.2}", b.key, c.accent);
                }
            }
        }
    }

    /// Rune Dark's tokens land where Rune puts them (sRGB of its OKLCH).
    #[test]
    fn rune_dark_tokens() {
        let t = Theme::default_theme();
        let b = &BASES[0];
        assert_eq!(b.key, "rune");
        assert!(!t.light);
        // bg oklch(0.185 0.004 265) is a near-black blue-grey, the card a step up
        let l = |v: Rgb| col(v).to_oklch().l;
        assert!((l(t.ground) - 0.185).abs() < 0.01 && (l(t.panel) - 0.232).abs() < 0.01, "{:06x} {:06x}", t.ground, t.panel);
        // auto accent is Rune's blue: hue about 256
        let h = col(t.accent).to_oklch().h;
        assert!((h - 256.0).abs() < 12.0, "accent hue {h}");
    }

    #[test]
    fn fade_ends_on_target() {
        let a = Theme::default_theme();
        let b = Theme::from_conf(&Conf { base: "rune-light".into(), ..Conf::default() });
        let mut f = Fade::new(a);
        f.retarget(&a, b);
        let (mid, moving) = f.step(0.08);
        assert!(moving);
        assert!(mid.ground != a.ground && mid.ground != b.ground);
        let mut n = 0;
        loop {
            let (t, m) = f.step(1.0 / 30.0);
            if !m {
                assert!(t == b);
                break;
            }
            n += 1;
            assert!(n < 30);
        }
    }

    #[test]
    fn conf_round_trip() {
        let d = std::env::temp_dir().join(format!("wtui-theme-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(Conf::load(&d), Conf::default());
        let c = Conf { base: "dusk".into(), accent: "mint".into(), mascot_follows: true, finish: "pixel".into(), eyes: "visor".into() };
        c.save(&d).unwrap();
        assert_eq!(Conf::load(&d), c);
        std::fs::write(d.join("theme.conf"), "theme=nope\naccent=rose\n").unwrap();
        assert_eq!(Conf::load(&d), Conf { base: "rune".into(), accent: "rose".into(), mascot_follows: false, ..Conf::default() });
        let _ = std::fs::remove_dir_all(&d);
    }
}
