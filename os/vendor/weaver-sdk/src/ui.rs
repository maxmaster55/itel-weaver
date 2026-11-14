//! Native round-screen components for the Better Design UI.
//!
//! Pixel coordinates, restrained surfaces, Material icons, and consistent
//! selection rails replace the old character-grid visual language. Ink roles
//! keep palettes interchangeable. Layout uses the chord at both vertical ends
//! of a control so labels and actions remain clear of the round bezel.

use crate::{ink, px};

/// Derive a stable component identity without allocating. `slot` disambiguates
/// repeated controls. Keep it independent of readings, selection and geometry.
/// For dynamic lists, use the persistent row ID as `key` and a constant slot.
pub fn component_id(kind: &str, key: &str, slot: u64) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for byte in kind.bytes().chain(core::iter::once(0)).chain(key.bytes()) {
        hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
    }
    (hash ^ slot).wrapping_mul(0x100000001b3)
}

/// A reusable construction scope for custom normal UI components. The host
/// applies the same Weaver construction renderer used by generated WUI nodes.
pub fn construction(
    kind: &str,
    key: &str,
    slot: u64,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
) -> px::ComponentScope {
    px::component(component_id(kind, key, slot), x, y, w, h)
}

// Immediate-mode helpers lack application IDs. Their stable slot uses the
// orthogonal anchor to distinguish repeated rows/meters; changing data never
// changes identity. Dynamic/reflowing content should use construction() above.
fn slot(x: i32, y: i32) -> u64 {
    ((x as u32 as u64) << 32) | y as u32 as u64
}

/// Appearance is a live host setting; navigation and app state stay intact.
pub fn is_dot_matrix() -> bool {
    crate::service_i32(crate::svc::SKIN_MODE) == 1
}

/// The panel, in pixels.
pub const W: i32 = px::W;
pub const H: i32 = px::H;

/// Design units: the spec's 240u square, centred on the circle.
pub const DESIGN_UNITS: i32 = 240;
/// The conservative safe radius, in design units (`docs/02`: Rs = 104u).
pub const SAFE_RADIUS_U: i32 = 104;

/// The design space is 240u across a 480px panel: two pixels per unit.
pub const fn du(u: i32) -> i32 {
    u * 2
}

/// The side margin a full-width row uses: 20u, which keeps text clear of
/// the curve at the rows where a row is widest.
pub const MARGIN: i32 = 60;

/// A 1px hairline: the design's standard border weight.
pub const HAIRLINE: i32 = 1;
/// The selected outline: 2px, hardware pixel-snapped.
pub const SELECT_RAIL: i32 = 3;

/// The chamfer on a mechanical button, in pixels.
pub const CHAMFER: i32 = 6;

pub use crate::icons::{for_app as icon_for_app, Icon};

/// Keep a rectangular control wholly inside an inset circular safe region.
/// Both vertical ends are checked; a center-only test clips tall controls.
pub fn round_bounds(y: i32, height: i32, inset: i32) -> (i32, i32) {
    let radius = (W / 2 - inset.max(0)).max(0);
    let dy = (y - H / 2).abs().max((y + height.max(1) - 1 - H / 2).abs());
    let half = crate::round::isqrt((radius * radius - dy * dy).max(0));
    (W / 2 - half, half * 2)
}

/// The safe content width at a given row, in pixels.
///
/// The spec's conservative radius is 104u, which is 208px on this panel.
pub fn safe_width(y: i32, height: i32) -> i32 {
    round_bounds(y, height, W / 2 - du(SAFE_RADIUS_U)).1
}

/// The x of a block of `width` centred on the panel.
pub fn centred_x(width: i32) -> i32 {
    (W - width) / 2
}

/// The top status arc: the live radios and the fuel state.
///
/// Nothing here is decorative. A radio that is off says so, a battery the
/// service did not report says `--`, and the whole strip stays inside the
/// upper chord where the panel is narrowest.
pub fn top_bar(wifi: bool, bt: bool, battery_pct: i32, charging: bool) {
    let _construction = construction("status", "", 0, 170, 42, 150, 20);
    // A centered chord, rather than a rectangular desktop status bar.
    let y = 42;
    crate::icons::draw_centered(
        Icon::Wifi,
        183,
        y + 10,
        20,
        if wifi { ink::COLD } else { ink::DIM },
    );
    crate::icons::draw_centered(
        Icon::Bluetooth,
        213,
        y + 10,
        20,
        if bt { ink::COLD } else { ink::DIM },
    );
    px::frame(238, y + 3, 28, 14, HAIRLINE, ink::MID);
    px::rect(266, y + 7, 3, 6, ink::MID);
    let known = (0..=100).contains(&battery_pct);
    if known {
        px::rect(
            240,
            y + 5,
            24 * battery_pct / 100,
            10,
            if charging { ink::AMBER } else { ink::OK },
        );
    }
    let mut value = crate::Buf::<12>::new();
    use core::fmt::Write;
    if known {
        let _ = write!(value, "{}%", battery_pct);
    } else {
        let _ = write!(value, "--%");
    }
    px::text(278, y + 2, value.as_str(), px::T_13, ink::MID);
}

/// A page title: porcelain text, centred, with the accent rule under it.
/// Returns the first free row below the rule.
pub fn title(text: &str) -> i32 {
    let _construction = construction("title", text, 0, 80, 40, 320, 29);
    px::text_centred(W / 2, 40, text, px::T_17, ink::INK);
    // A short accent bar over a full-width hairline: the Instrument rule
    // is one strong mark, not a decorated band.
    px::rect(W / 2 - 14, 66, 28, 2, ink::PINK);
    px::rect(80, 66, 80, 1, ink::GHOST);
    px::rect(W - 160, 66, 80, 1, ink::GHOST);
    84
}

/// A hairline divider, drawn to the chord width.
pub fn divider(x: i32, y: i32, w: i32) {
    let _construction = construction("divider", "", slot(x, y), x, y, w, 1);
    px::rect(x, y, w, 1, ink::GHOST);
}

/// A recessed instrument panel with an optional header.
/// Returns the first free row inside the panel.
pub fn panel(x: i32, y: i32, w: i32, h: i32, header: &str) -> i32 {
    let _construction = construction("panel", header, slot(x, y), x, y, w, h);
    draw_panel(x, y, w, h, header)
}

/// Draw a panel and keep its construction/clipping scope alive while drawing
/// children. Unlike `panel()`, this gives child values and icons a real parent
/// bound throughout construction and layout retargeting.
pub fn panel_with<R>(
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    header: &str,
    content: impl FnOnce(i32) -> R,
) -> R {
    let _construction = construction("panel", header, slot(x, y), x, y, w, h);
    let content_y = draw_panel(x, y, w, h, header);
    content(content_y)
}

fn draw_panel(x: i32, y: i32, w: i32, h: i32, header: &str) -> i32 {
    px::rect(x, y, w, h, ink::SURFACE);
    px::frame(x, y, w, h, HAIRLINE, ink::GHOST);
    if header.is_empty() {
        return y + 8;
    }
    text_fit(x + 10, y + 8, (w - 20).max(0), header, px::T_11, ink::MID);
    let rule = y + 8 + px::text_height(px::T_11) + 4;
    px::rect(x + 8, rule, (w - 16).max(0), 1, ink::GHOST);
    rule + 6
}

/// A physical segmented meter with a mandatory numeric annotation.
///
/// `permille` below zero means the reading is unknown: the bar stays empty
/// rather than showing a plausible number.
pub fn segmented_meter(x: i32, y: i32, w: i32, h: i32, permille: i32, segments: i32, lit: i32) {
    let _construction = construction("meter", "", slot(x, y), x, y, w, h);
    if segments <= 0 || w <= 0 || h <= 0 {
        return;
    }
    let gap = 3;
    let segments = segments.min((w + gap) / (gap + 1));
    if segments == 0 {
        return;
    }
    let seg_w = ((w - gap * (segments - 1)) / segments).max(1);
    let filled = if permille < 0 {
        0
    } else {
        ((permille.clamp(0, 1000) * segments) / 1000).min(segments)
    };
    for i in 0..segments {
        let sx = x + i * (seg_w + gap);
        if i < filled {
            if is_dot_matrix() {
                let radius = ((h.min(seg_w) - 1) / 2).max(0);
                if radius == 0 {
                    px::rect(sx + seg_w / 2, y + h / 2, 1, 1, lit);
                } else {
                    px::circle(sx + (seg_w - 1) / 2, y + (h - 1) / 2, radius, lit);
                }
            } else {
                px::rect(sx, y, seg_w, h, lit);
            }
        } else {
            px::rect(sx, y, seg_w, h, ink::CANVAS);
            px::frame(sx, y, seg_w, h, HAIRLINE, ink::GHOST);
        }
    }
}

/// A hero value: the number first, the unit beside it, the label under it.
pub fn value(x: i32, y: i32, value: &str, unit: &str, label: &str) {
    let w = px::text_width(value, px::T_23);
    let number_width = w + if unit.is_empty() {
        0
    } else {
        4 + px::text_width(unit, px::T_11)
    };
    let bounds_w = number_width.max(px::text_width(label, px::T_11));
    let number_h = px::text_height(px::T_23).max(if unit.is_empty() {
        0
    } else {
        10 + px::text_height(px::T_11)
    });
    let bounds_h = if label.is_empty() {
        number_h
    } else {
        number_h.max(px::text_height(px::T_23) + 2 + px::text_height(px::T_11))
    };
    let _construction = construction("value", label, slot(x, y), x, y, bounds_w, bounds_h);
    px::text(x, y, value, px::T_23, ink::INK);
    if !unit.is_empty() {
        px::text(x + w + 4, y + 10, unit, px::T_11, ink::MID);
    }
    if !label.is_empty() {
        px::text(
            x,
            y + px::text_height(px::T_23) + 2,
            label,
            px::T_11,
            ink::MID,
        );
    }
}

/// Bound a label by its measured advance and retain a visible truncation cue.
pub fn text_fit(x: i32, y: i32, width: i32, text: &str, size: i32, color: i32) {
    let count = (width.max(0) / px::text_width("M", size).max(1)) as usize;
    if count == 0 {
        return;
    }
    if text.chars().count() <= count {
        px::text(x, y, text, size, color);
    } else {
        let head = crate::clip_chars(text, count.saturating_sub(3));
        px::text(x, y, head, size, color);
        px::text(
            x + px::text_width(head, size),
            y,
            crate::clip_chars("...", count),
            size,
            color,
        );
    }
}

/// A list row: a recessed panel with a 1px rule, a glyph, a label and an
/// optional second line.
///
/// The focused row keeps the same geometry and changes only its fill and
/// its rail, so nothing jumps when the rotary moves.
pub fn row(x: i32, y: i32, w: i32, h: i32, glyph: Icon, label: &str, sub: &str, focused: bool) {
    let _construction = construction("row", label, slot(x, y), x, y, w, h);
    let fill = if focused { ink::RAISED } else { ink::SURFACE };
    px::rect(x, y, w, h, fill);
    px::frame(x, y, w, h, HAIRLINE, ink::GHOST);
    let cy = y + h / 2;
    if focused {
        // The Instrument selection mark: a crisp orange rail, top and
        // left, the way a selected channel is marked on real equipment.
        px::rect(x, y, SELECT_RAIL, h, ink::PINK);
        px::rect(x, y, w, 2, ink::PINK);
    }
    crate::icons::draw_centered(
        glyph,
        x + 26,
        cy,
        24,
        if focused { ink::PINK } else { ink::MID },
    );
    let tx = x + 48;
    if sub.is_empty() {
        text_fit(
            tx,
            cy - px::text_height(px::T_15) / 2,
            w - 58,
            label,
            px::T_15,
            ink::INK,
        );
    } else {
        text_fit(tx, y + 10, w - 58, label, px::T_15, ink::INK);
        text_fit(
            tx,
            y + h - 10 - px::text_height(px::T_11),
            w - 58,
            sub,
            px::T_11,
            ink::MID,
        );
    }
}

/// A mechanical action button: a chamfered tile with a glyph and a label.
pub fn dock(x: i32, y: i32, w: i32, h: i32, glyph: Icon, label: &str, focused: bool) {
    let _construction = construction("dock", label, slot(x, y), x, y, w, h);
    let fill = if focused { ink::RAISED } else { ink::SURFACE };
    px::chamfer(x, y, w, h, CHAMFER, fill);
    px::chamfer_frame(x, y, w, h, CHAMFER, HAIRLINE, ink::GHOST);
    if focused {
        // The selected control carries the accent on its top edge.
        px::rect(x + CHAMFER, y, w - 2 * CHAMFER, 2, ink::PINK);
    }
    crate::icons::draw_centered(
        glyph,
        x + w / 2,
        y + h / 2 - 8,
        24,
        if focused { ink::PINK } else { ink::MID },
    );
    let label_width = px::text_width(label, px::T_11).min((w - 12).max(0));
    text_fit(
        x + (w - label_width) / 2,
        y + h - 20,
        label_width,
        label,
        px::T_11,
        ink::MID,
    );
}

/// The bottom key hints. The design puts one small line at the bottom; the
/// hints are the only thing that tells a first-time wearer what BACK does.
pub fn hints(left: &str, centre: &str, right: &str) {
    let y = 420;
    text_fit(120, y, 77, left, px::T_11, ink::DIM);
    if !centre.is_empty() {
        let width = px::text_width(centre, px::T_11).min(77);
        text_fit((W - width) / 2, y, width, centre, px::T_11, ink::DIM);
    }
    if !right.is_empty() {
        let width = px::text_width(right, px::T_11).min(77);
        text_fit(360 - width, y, width, right, px::T_11, ink::DIM);
    }
}

/// Page marks: the current page is a solid accent bar, the others a tick.
pub fn dots(page: i32, count: i32, y: i32) {
    let gap = 16;
    let total = (count - 1) * gap;
    let mut x = W / 2 - total / 2;
    for i in 0..count {
        if i == page {
            px::rect(x - 5, y - 1, 10, 3, ink::PINK);
        } else {
            px::rect(x - 2, y, 4, 2, ink::GHOST);
        }
        x += gap;
    }
}

/// A horizontal progress rule, the media player's scrub bar.
pub fn progress(x: i32, y: i32, w: i32, permille: i32, played: i32, rest: i32) {
    let _construction = construction("progress", "", slot(x, y), x, y, w, 4);
    px::rect(x, y, w, 4, rest);
    let done = (w * permille.clamp(0, 1000)) / 1000;
    if done > 0 {
        px::rect(x, y, done, 4, played);
    }
}

/// Compatibility adapter for the shared, upstream-sourced icon API.
pub fn icon(which: Icon, cx: i32, cy: i32, half_size: i32, ink: i32) {
    let _construction = construction(
        "icon",
        "",
        slot(cx, cy),
        cx - half_size,
        cy - half_size,
        half_size * 2,
        half_size * 2,
    );
    crate::icons::draw_centered(which, cx, cy, half_size * 2, ink);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn construction_ids_are_stable_and_distinguish_repeated_controls() {
        let first = component_id("row", "network", 17);
        assert_eq!(first, component_id("row", "network", 17));
        assert_ne!(first, component_id("row", "network", 18));
        assert_ne!(first, component_id("meter", "network", 17));
        assert_ne!(first, component_id("row", "cpu", 17));
    }

    #[test]
    fn status_slots_fit_the_inset_disc() {
        for (x, y, w, h) in [
            (173, 42, 20, 20),
            (203, 42, 20, 20),
            (238, 45, 31, 14),
            (278, 44, 32, 17),
        ] {
            let (left, width) = round_bounds(y, h, 16);
            assert!(x >= left && x + w <= left + width, "status slot {x},{y}");
        }
    }

    #[test]
    fn the_safe_width_shrinks_towards_the_edges() {
        let equator = safe_width(240, 1);
        let upper = safe_width(90, 1);
        let lower = safe_width(400, 1);
        assert!(equator > upper, "{equator} !> {upper}");
        assert!(upper > lower, "{upper} !> {lower}");
        // The conservative radius is 104u, so the equator is 208u wide.
        assert!(equator <= du(SAFE_RADIUS_U) * 2);
    }
}
