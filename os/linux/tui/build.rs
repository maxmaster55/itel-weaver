//! Bakes the fonts (the Linux console fonts in ../rootfs/src/wtui/font.h)
//! and the Lucide icons this interface uses (from weaver-icons, as 8-bit
//! coverage masks) into $OUT_DIR/assets.rs, so the binary carries bitmaps
//! only and not the whole icon set.
use std::fmt::Write;

/// Icon size in pixels.
const S: usize = 14;
const ICONS: &[(&str, &str)] = &[
    ("PHONE", "phone"), ("PHONE_IN", "phone-incoming"), ("PHONE_OFF", "phone-off"), ("MESSAGE", "message-square"),
    ("CONTACT", "contact"), ("HISTORY", "history"), ("APPS", "layout-grid"), ("FOLDER", "folder"), ("FILE", "file-text"),
    ("ALARM", "alarm-clock"), ("TIMER", "timer"), ("TORCH", "flashlight"), ("SIGNAL", "antenna"), ("TERMINAL", "square-terminal"),
    ("SETTINGS", "settings"), ("POWER", "power"), ("LOCK", "lock"), ("CLOCK", "clock"), ("GLOBE", "globe"), ("SUN", "sun"),
    ("KEYBOARD", "keyboard"), ("TRASH", "trash-2"), ("USER", "user"), ("CHEVRON", "chevron-right"), ("BATTERY", "battery"),
    ("BOLT", "zap"), ("SEND", "send"), ("MIC_OFF", "mic-off"), ("PAUSE", "pause"), ("GRID", "grid-3x3"), ("MUSIC", "music"), ("RADIO", "radio"), ("CALC", "calculator"), ("CALENDAR", "calendar"),
    ("NOTES", "notebook-pen"), ("MIC", "mic"), ("RULER", "ruler"), ("BOOK", "book-open"), ("SIMCARD", "smartphone"), ("GAME", "gamepad-2"),
    ("PLAY", "play"), ("NOTE", "music-2"), ("COMPASS", "compass"), ("PUZZLE", "puzzle"), ("WORLD", "earth"),
    ("AGENT", "bot"), ("BELL", "bell"),
];

fn seg_dist(px: f64, py: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    let t = if l > 0.0 { (((px - a.0) * dx + (py - a.1) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
    let (x, y) = (a.0 + t * dx - px, a.1 + t * dy - py);
    (x * x + y * y).sqrt()
}

fn raster(name: &str) -> Vec<u8> {
    let icon = weaver_icons::get(&format!("lucide:{name}")).or_else(|| weaver_icons::get(name)).unwrap_or_else(|| panic!("no icon {name}"));
    let lines = icon.polylines(0.1);
    let scale = S as f64 / 24.0;
    let half = 1.0; // stroke 2 units on the 24 grid, a touch bolder than scaled for 14 px
    let mut out = vec![0u8; S * S];
    const N: usize = 4; // 4x4 samples per pixel
    for y in 0..S {
        for x in 0..S {
            let mut hit = 0;
            for sy in 0..N {
                for sx in 0..N {
                    let gx = (x as f64 + (sx as f64 + 0.5) / N as f64) / scale;
                    let gy = (y as f64 + (sy as f64 + 0.5) / N as f64) / scale;
                    let near = lines.iter().any(|l| l.windows(2).any(|w| seg_dist(gx, gy, w[0], w[1]) <= half * 1.15));
                    hit += near as u32;
                }
            }
            out[y * S + x] = (hit * 255 / (N * N) as u32) as u8;
        }
    }
    out
}

fn font(src: &str, name: &str) -> Vec<u8> {
    let a = src.find(&format!("{name}[")).expect("font");
    let body = &src[a..src[a..].find("};").unwrap() + a];
    body.split(|c: char| c == ',' || c.is_whitespace() || c == '{')
        .filter_map(|t| t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")))
        .map(|h| u8::from_str_radix(h, 16).unwrap())
        .collect()
}

fn main() {
    let out = std::env::var("OUT_DIR").unwrap();
    let mut s = String::new();
    let fonts = std::fs::read_to_string("../rootfs/src/wtui/font.h").expect("font.h");
    println!("cargo:rerun-if-changed=../rootfs/src/wtui/font.h");
    println!("cargo:rerun-if-changed=build.rs");
    for (n, c) in [("FONT6X10", "font6x10"), ("FONT8X16", "font8x16")] {
        let d = font(&fonts, c);
        writeln!(s, "pub static {n}: [u8; {}] = {:?};", d.len(), d).unwrap();
    }
    writeln!(s, "pub const ICON_SIZE: usize = {S};").unwrap();
    for (c, n) in ICONS {
        writeln!(s, "pub static ICON_{c}: [u8; {}] = {:?};", S * S, raster(n)).unwrap();
    }
    std::fs::write(format!("{out}/assets.rs"), s).unwrap();
}
