//! Bakes the Inter and Noto Sans Arabic faces (assets/fonts, SIL OFL 1.1) into 8-bit
//! coverage atlases (deflated), the Lucide icons at 14 and 20 px, and the console
//! fonts (the Linux console fonts in ../rootfs/src/wtui/font.h)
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
    ("AGENT", "bot"), ("BELL", "bell"), ("HEADPHONES", "headphones"),
    ("SPARKLES", "sparkles"), ("PLUS", "plus"), ("INFO", "info"), ("ALERT", "circle-alert"), ("KEY", "key-round"),
    // the app drawer (apps/drawer.rs): pin / unpin, search, list view, move, the card
    ("PIN", "pin"), ("PIN_OFF", "pin-off"), ("SEARCH", "search"), ("LIST", "list"), ("LEFT", "arrow-left"), ("RIGHT", "arrow-right"),
    ("SDCARD", "memory-stick"),
];

fn seg_dist(px: f64, py: f64, a: (f64, f64), b: (f64, f64)) -> f64 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let l = dx * dx + dy * dy;
    let t = if l > 0.0 { (((px - a.0) * dx + (py - a.1) * dy) / l).clamp(0.0, 1.0) } else { 0.0 };
    let (x, y) = (a.0 + t * dx - px, a.1 + t * dy - py);
    (x * x + y * y).sqrt()
}

fn raster(name: &str) -> Vec<u8> {
    raster_at(name, S)
}

fn raster_at(name: &str, sz: usize) -> Vec<u8> {
    let icon = weaver_icons::get(&format!("lucide:{name}")).or_else(|| weaver_icons::get(name)).unwrap_or_else(|| panic!("no icon {name}"));
    let lines = icon.polylines(0.1);
    let scale = sz as f64 / 24.0;
    let half = 1.0; // stroke 2 units on the 24 grid, a touch bolder than scaled for 14 px
    let mut out = vec![0u8; sz * sz];
    const N: usize = 4; // 4x4 samples per pixel
    for y in 0..sz {
        for x in 0..sz {
            let mut hit = 0;
            for sy in 0..N {
                for sx in 0..N {
                    let gx = (x as f64 + (sx as f64 + 0.5) / N as f64) / scale;
                    let gy = (y as f64 + (sy as f64 + 0.5) / N as f64) / scale;
                    let near = lines.iter().any(|l| l.windows(2).any(|w| seg_dist(gx, gy, w[0], w[1]) <= half * 1.15));
                    hit += near as u32;
                }
            }
            out[y * sz + x] = (hit * 255 / (N * N) as u32) as u8;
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
    for (c, n) in ICONS {
        writeln!(s, "pub static ICON20_{c}: [u8; {}] = {:?};", 20 * 20, raster_at(n, 20)).unwrap();
    }
    // the 20 px version of a 14 px icon
    writeln!(s, "pub fn icon20(m: &[u8]) -> &'static [u8] {{").unwrap();
    for (c, _) in ICONS {
        writeln!(s, "    if std::ptr::eq(m.as_ptr(), ICON_{c}.as_ptr()) {{ return &ICON20_{c}; }}").unwrap();
    }
    writeln!(s, "    &ICON20_APPS\n}}").unwrap();
    faces(&mut s);
    std::fs::write(format!("{out}/assets.rs"), s).unwrap();
}

/// The type scale: (const name, file, px per em, characters, the Arabic
/// face its missing characters come from). Inter (Rune's sans; the files
/// are cut by assets/fonts/subset-inter.py, with tabular figures).
const FACES: &[(&str, &str, f32, &str, &str)] = &[
    ("R11", "Inter-Regular", 11.0, TEXT, "AR11"),
    ("R13", "Inter-Regular", 13.0, TEXT, "AR13"),
    ("M11", "Inter-Medium", 11.0, TEXT, "AR11"),
    ("M13", "Inter-Medium", 13.0, TEXT, "AR13"),
    ("SB13", "Inter-SemiBold", 13.0, TEXT, "ASB13"),
    ("SB16", "Inter-SemiBold", 16.0, TEXT, "ASB16"),
    ("SB20", "Inter-SemiBold", 20.0, TEXT, "ASB20"),
    // numbers being dialled and initials in avatars: an Arabic initial is
    // drawn from the 20 px face (a 28 px Arabic atlas would be 76 KB)
    ("SB28", "Inter-SemiBold", 28.0, BIG, "ASB20"),
    // the home and lock clocks
    ("M52", "Inter-Medium", 52.0, DIGITS, ""),
    ("L60", "Inter-Light", 60.0, DIGITS, ""),
    // Noto Sans Arabic (src/arabic.rs shapes text to these presentation
    // forms); a touch larger than Inter so the letters read at 11 px
    ("AR11", "NotoSansArabic-Regular", 11.0 * AR_K, ARABIC, ""),
    ("AR13", "NotoSansArabic-Regular", 13.0 * AR_K, ARABIC, ""),
    ("ASB13", "NotoSansArabic-SemiBold", 13.0 * AR_K, ARABIC, ""),
    ("ASB16", "NotoSansArabic-SemiBold", 16.0 * AR_K, ARABIC, ""),
    ("ASB20", "NotoSansArabic-SemiBold", 20.0 * AR_K, ARABIC, ""),
];
const AR_K: f32 = 1.15;
/// The Arabic presentation forms B (letters, lam-alef), punctuation and
/// Arabic-Indic digits.
fn arabic_chars() -> String {
    let mut s = String::from(" \u{060C}\u{061B}\u{061F}\u{0640}\u{066A}\u{066B}\u{066C}");
    s.extend((0x0660..=0x0669).chain(0x06F0..=0x06F9).chain(0xFE80..=0xFEFC).filter_map(char::from_u32));
    s
}
const ARABIC: &str = "";
const TEXT: &str = " !\"#$%&'()*+,-./0123456789:;<=>?@ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`abcdefghijklmnopqrstuvwxyz{|}~·•…°←→↑↓–—’“”‹›×✓";
const DIGITS: &str = " 0123456789:.APM";
const BIG: &str = " 0123456789+*#,;:.-()pwABCDEFGHIJKLMNOPQRSTUVWXYZ";

/// Each face: glyph table (char, advance in 1/4 px, x and y offsets from
/// the pen on the baseline, size, offset) and one coverage array.
fn faces(s: &mut String) {
    use ab_glyph::{point, Font, FontRef, ScaleFont};
    let ar = arabic_chars();
    for (name, file, em, chars, ext) in FACES {
        let chars: &str = if chars.is_empty() { &ar } else { chars };
        let path = format!("assets/fonts/{file}.ttf");
        println!("cargo:rerun-if-changed={path}");
        let data = std::fs::read(&path).expect("font");
        let f = FontRef::try_from_slice(&data).unwrap();
        let scale = ab_glyph::PxScale::from(em * f.height_unscaled() / f.units_per_em().unwrap());
        let sf = f.as_scaled(scale);
        let mut alpha: Vec<u8> = Vec::new();
        let mut glyphs = Vec::new();
        for ch in chars.chars() {
            let id = f.glyph_id(ch);
            if id.0 == 0 && ch != ' ' {
                continue; // not in the font: the bitmap font draws it
            }
            let adv = (sf.h_advance(id) * 4.0).round() as u32;
            let (mut x0, mut y0, mut w, mut h) = (0i32, 0i32, 0u32, 0u32);
            let off = alpha.len();
            if let Some(o) = f.outline_glyph(id.with_scale_and_position(scale, point(0.0, 0.0))) {
                let b = o.px_bounds();
                x0 = b.min.x as i32;
                y0 = b.min.y as i32;
                w = b.width() as u32;
                h = b.height() as u32;
                let mut a = vec![0u8; (w * h) as usize];
                o.draw(|x, y, c| {
                    if x < w && y < h {
                        a[(y * w + x) as usize] = (c.clamp(0.0, 1.0) * 255.0).round() as u8;
                    }
                });
                alpha.extend_from_slice(&a);
            }
            glyphs.push(format!("super::Glyph {{ c: {}, adv: {adv}, x: {x0}, y: {y0}, w: {w}, h: {h}, off: {off} }}", ch as u32));
        }
        // deflated: gfx::Atlas inflates a face the first time it is drawn
        let z = miniz_oxide::deflate::compress_to_vec(&alpha, 10);
        writeln!(s, "pub static {name}_Z: [u8; {}] = {:?};", z.len(), z).unwrap();
        writeln!(s, "pub static {name}_G: [super::Glyph; {}] = [{}];", glyphs.len(), glyphs.join(", ")).unwrap();
        let ext = if ext.is_empty() { "None".to_string() } else { format!("Some(&{ext})") };
        writeln!(s, "pub static {name}: super::Face = super::Face {{ ascent: {}, descent: {}, glyphs: &{name}_G, alpha: super::Atlas::new(&{name}_Z, {}), ext: {ext} }};", sf.ascent().round() as i32, (-sf.descent()).round() as i32, alpha.len()).unwrap();
    }
}
