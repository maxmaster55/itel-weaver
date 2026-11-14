//! Named system icons from vendored open-source SVGs.
//!
//! Google Material Icons, Apache-2.0. Original SVGs, pinned commit,
//! digests and license live in `assets/icons/`. Silhouettes are thresholded
//! to hard pixel edges; all app code addresses them by semantic name.
use crate::px;

#[path = "icon_data.rs"]
mod data;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Terminal,
    Apps,
    Files,
    Wifi,
    Bluetooth,
    Battery,
    Media,
    Settings,
    Bell,
    Chevron,
    Check,
    Play,
    Pause,
    Next,
    Prev,
    Clock,
    Notes,
    Agent,
    Power,
    Restart,
    Shield,
    Download,
    Info,
    Sun,
    Volume,
    Moon,
    File,
    Home,
    Gesture,
    Memory,
}

impl Icon {
    /// Stable semantic names for theme and package authors.
    pub fn name(self) -> &'static str {
        match self {
            Self::Terminal => "terminal",
            Self::Apps => "apps",
            Self::Files => "folder",
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Battery => "battery",
            Self::Media => "music",
            Self::Settings => "settings",
            Self::Bell => "notifications",
            Self::Chevron => "back",
            Self::Check => "check",
            Self::Play => "play",
            Self::Pause => "pause",
            Self::Next => "next",
            Self::Prev => "previous",
            Self::Clock => "clock",
            Self::Notes => "notes",
            Self::Agent => "agent",
            Self::Power => "power",
            Self::Restart => "restart",
            Self::Shield => "shield",
            Self::Download => "download",
            Self::Info => "info",
            Self::Sun => "brightness",
            Self::Gesture => "gesture",
            Self::Memory => "memory",
            Self::Volume => "volume",
            Self::Moon => "moon",
            Self::File => "file",
            Self::Home => "home",
        }
    }
}

/// Draw at a top-left pixel position, with a square extent in physical pixels.
/// Prefer 24 or 48 for exact integer scaling. Other sizes use nearest-neighbor
/// sampling, with no smoothing. The host applies the physical circular mask.
pub fn draw(icon: Icon, x: i32, y: i32, size: i32, color: i32) {
    if size <= 0 {
        return;
    }
    rasterize(icon, x, y, size, |x, y, w, h| px::rect(x, y, w, h, color));
}

/// Centered placement for status glyphs and action tiles.
pub fn draw_centered(icon: Icon, cx: i32, cy: i32, size: i32, color: i32) {
    draw(icon, cx - size / 2, cy - size / 2, size, color);
}

/// Resolve installed app identity to a familiar system symbol.
pub fn for_app(id: &str) -> Icon {
    match id {
        "terminal" => Icon::Terminal,
        "files" => Icon::Files,
        "notes" => Icon::Notes,
        "music" | "media" => Icon::Media,
        "settings" => Icon::Settings,
        "notifications" => Icon::Bell,
        "network" | "vpn" => Icon::Wifi,
        "clock" | "face" | "home" => Icon::Clock,
        "agent" => Icon::Agent,
        "sysinfo" | "diag" => Icon::Info,
        _ => Icon::Apps,
    }
}

fn rasterize(icon: Icon, x: i32, y: i32, size: i32, mut span: impl FnMut(i32, i32, i32, i32)) {
    // Rasterize each destination row, batching adjacent lit pixels into spans.
    // Integer sampling preserves the upstream silhouette without fractional AA.
    let bitmap = data::bitmap(icon);
    for dy in 0..size {
        let row = bitmap[(dy * 24 / size) as usize];
        let mut dx = 0;
        while dx < size {
            if row & (1 << (dx * 24 / size)) == 0 {
                dx += 1;
                continue;
            }
            let start = dx;
            while dx < size && row & (1 << (dx * 24 / size)) != 0 {
                dx += 1;
            }
            span(x + start, y + dy, dx - start, 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integer_scaling_retains_the_upstream_mask_and_bounds() {
        for icon in [
            Icon::Files,
            Icon::Settings,
            Icon::Bell,
            Icon::Bluetooth,
            Icon::Play,
            Icon::Next,
        ] {
            let mut pixels = [[false; 48]; 48];
            rasterize(icon, 0, 0, 48, |x, y, w, h| {
                assert_eq!(h, 1);
                assert!(x >= 0 && y >= 0 && x + w <= 48 && y < 48);
                for xx in x..x + w {
                    pixels[y as usize][xx as usize] = true;
                }
            });
            for (y, row) in pixels.iter().enumerate() {
                for (x, &pixel) in row.iter().enumerate() {
                    assert_eq!(pixel, data::bitmap(icon)[y / 2] & (1 << (x / 2)) != 0);
                }
            }
            assert!(pixels.iter().flatten().any(|p| *p));
        }
    }
}
