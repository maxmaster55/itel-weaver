//! Themes: a base (the ground, surfaces, text and bars) plus an accent the
//! owner picks on the phone (Settings > Appearance). The pair is kept in
//! <data>/theme.conf (key=value) and turned into a runtime `Theme` with
//! weaver-color: the accent is nudged until it reads on the ground, the text
//! on it is black or white, whichever reads better, so every combination
//! keeps text at 4.5:1 or more (checked by the tests below).

use crate::gfx::Rgb;
use std::path::Path;
use weaver_color::Color;

/// A base theme: everything but the accent.
pub struct Base {
    pub key: &'static str,
    pub name: &'static str,
    pub light: bool,
    pub ground: Rgb,
    /// panels and cards
    pub panel: Rgb,
    /// raised cards, chips
    pub card: Rgb,
    pub ink: Rgb,
    pub dim: Rgb,
    /// the accent when the user leaves it on "auto"
    pub accent: &'static str,
    /// a second, quieter accent (tiles, secondary marks)
    pub accent2: Rgb,
    /// the mascot's body colour when it does not follow the accent
    pub mascot: Rgb,
    /// the status and soft-key bars: None = a step above the ground
    pub band: Option<Rgb>,
}

/// The owner's phone is blue; itel publishes no value for the IT9220's
/// shell, so this cobalt is an estimate.
pub const PHONE_BLUE: Rgb = 0x1f4fbf;

pub const BASES: [Base; 6] = [
    Base { key: "midnight", name: "Midnight sky", light: false, ground: 0x0a0f1a, panel: 0x151d2c, card: 0x1d2739, ink: 0xeaf4ff, dim: 0x9aabc2, accent: "sky", accent2: 0xaab5ff, mascot: 0x4f86f7, band: None },
    Base { key: "navy", name: "Deep navy", light: false, ground: 0x0f1a2e, panel: 0x1a2843, card: 0x233352, ink: 0xeef2fa, dim: 0xa3aec4, accent: "coral", accent2: 0x5cc8ff, mascot: 0xff9a76, band: None },
    Base { key: "dusk", name: "Dusk", light: false, ground: 0x141133, panel: 0x231e50, card: 0x2e2862, ink: 0xf1eeff, dim: 0xb1a9d8, accent: "periwinkle", accent2: 0xff8fb1, mascot: 0xb9a6ff, band: None },
    Base { key: "shell", name: "Phone shell", light: false, ground: 0x0d1526, panel: 0x17223a, card: 0x202d4a, ink: 0xf2f5fc, dim: 0xa4afc6, accent: "peach", accent2: 0x5cc8ff, mascot: 0x3a6be0, band: Some(PHONE_BLUE) },
    Base { key: "light", name: "Soft light", light: true, ground: 0xfbf3ec, panel: 0xffffff, card: 0xf3e6dc, ink: 0x2b2330, dim: 0x6b5f69, accent: "coral", accent2: 0x7a6cd8, mascot: 0xff9a76, band: None },
    Base { key: "classic", name: "Terminal", light: false, ground: 0x0e1014, panel: 0x121519, card: 0x181b21, ink: 0xdde3ee, dim: 0x8a93a6, accent: "ember", accent2: 0x5ccfe6, mascot: 0xff8a3d, band: None },
];

/// The accent swatches (key, name, colour). "ember" is the old default.
pub const ACCENTS: [(&str, &str, Rgb); 9] = [
    ("sky", "Sky", 0x5cc8ff),
    ("coral", "Coral", 0xff9470),
    ("peach", "Peach", 0xffb38a),
    ("periwinkle", "Periwinkle", 0xaab5ff),
    ("mint", "Mint", 0x5fe0b0),
    ("lime", "Lime", 0xb8e05a),
    ("rose", "Rose", 0xff8fb1),
    ("gold", "Gold", 0xffc857),
    ("ember", "Ember", 0xff8a3d),
];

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
        Conf { base: "midnight".into(), accent: "auto".into(), mascot_follows: false, finish: "auto".into(), eyes: "grok".into() }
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

#[derive(Clone, Copy)]
pub struct Theme {
    pub light: bool,
    pub ground: Rgb,
    pub panel: Rgb,  // panel fill, a step above ground
    pub card: Rgb,   // raised cards and chips
    pub bar: Rgb,    // status and key bars
    pub bar_ink: Rgb, // text on the bars
    pub bar_dim: Rgb, // quieter text on the bars
    pub sel: Rgb,    // selected row
    pub line: Rgb,   // borders
    pub faint: Rgb,  // empty gauge cells, unlit segments
    pub ink: Rgb,
    pub dim: Rgb,
    pub accent: Rgb,
    pub accent_soft: Rgb, // accent tint for selection edges and glows
    pub on_accent: Rgb,
    pub accent2: Rgb,
    /// the mascot's body colour
    pub mascot: Rgb,
    pub ok: Rgb,
    pub warn: Rgb,
    pub danger: Rgb,
    #[allow(dead_code)]
    pub frost: Rgb,
    /// app tile fills: peach, lilac, mint, butter, sky, toned for the ground
    pub tiles: [Rgb; 5],
    /// the mascot's finish (0 = auto, else mascot::LOOKS index + 1) and eyes
    pub mascot_finish: u8,
    pub mascot_eyes: u8,
}

/// The tile hues (Soft's pastels).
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
        let raw = match c.accent_idx() {
            Some(i) => ACCENTS[i].2,
            None => ACCENTS.iter().find(|a| a.0 == b.accent).map_or(0x5cc8ff, |a| a.2),
        };
        let mut t = Theme::build(b, raw, c.mascot_follows);
        t.mascot_finish = c.finish_slot();
        t.mascot_eyes = c.eyes_idx();
        t
    }
    pub fn build(b: &Base, accent_raw: Rgb, mascot_follows: bool) -> Theme {
        let ground = col(b.ground);
        let ink = col(b.ink);
        let toward = |t: f32| rgb(ground.mix(ink, t));
        let sel = rgb(ground.mix(ink, if b.light { 0.08 } else { 0.11 }).mix(col(accent_raw), 0.12));
        let (bar, bar_ink, bar_dim) = match b.band {
            Some(band) => (band, 0xffffff, 0xdce6ff),
            None => (rgb(ground.mix(ink, if b.light { 0.04 } else { 0.05 })), b.ink, b.dim),
        };
        // the accent is used as text on the ground, the panels, the selection
        // and the bars: it must read on all of them
        let accent = readable(accent_raw, b.ink, &[b.ground, b.panel, sel, bar], 4.5);
        let black = if b.light { b.ink } else { b.ground };
        let on_accent = if contrast(black, accent) >= contrast(0xffffff, accent) { black } else { 0xffffff };
        let (ok, warn, danger) = if b.light { (0x1f7a4a, 0x8a5a00, 0xb83232) } else { (0x5fd39a, 0xf2cc60, 0xff6b6b) };
        let fix = |c: Rgb| readable(c, b.ink, &[b.ground, b.panel, sel], 4.5);
        Theme {
            light: b.light,
            ground: b.ground,
            panel: b.panel,
            card: b.card,
            bar,
            bar_ink,
            bar_dim: readable(bar_dim, bar_ink, &[bar], 4.5),
            sel,
            line: toward(0.2),
            faint: toward(0.1),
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
            // dark: deep tints that do not glare; light: soft pastels
            tiles: TILE_HUES.map(|h| if b.light { rgb(col(h).mix(Color::rgb(255, 255, 255), 0.62)) } else { rgb(ground.mix(col(h), 0.27)) }),
            mascot_finish: 0,
            mascot_eyes: 0,
        }
    }
    /// The theme in use when there is no theme.conf.
    #[allow(dead_code)]
    pub fn default_theme() -> Theme {
        Theme::from_conf(&Conf::default())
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
                    ("dim/sel", t.dim, t.sel),
                    ("accent/ground", t.accent, t.ground),
                    ("accent/panel", t.accent, t.panel),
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

    #[test]
    fn conf_round_trip() {
        let d = std::env::temp_dir().join(format!("wtui-theme-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        assert_eq!(Conf::load(&d), Conf::default());
        let c = Conf { base: "dusk".into(), accent: "mint".into(), mascot_follows: true, finish: "pixel".into(), eyes: "visor".into() };
        c.save(&d).unwrap();
        assert_eq!(Conf::load(&d), c);
        std::fs::write(d.join("theme.conf"), "theme=nope\naccent=rose\n").unwrap();
        assert_eq!(Conf::load(&d), Conf { base: "midnight".into(), accent: "rose".into(), mascot_follows: false, ..Conf::default() });
        let _ = std::fs::remove_dir_all(&d);
    }
}
