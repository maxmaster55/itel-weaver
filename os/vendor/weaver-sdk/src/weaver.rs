//! Weaver: the shared Loom OS component kit.
//!
//! Small, composable drawing primitives for the 40x26 character-cell
//! round panel: title pills, hair-lines, list rows with the inverse
//! selection bar, whole-cell meters, page dots, status chips and the
//! destructive Confirm Gate.
//!
//! Every component obeys the four invariants the design language is
//! built on:
//!
//! 1. **The circle is law.** Each function first asks `Round::row_span`
//!    what is visible on that row and draws only through that chord, so
//!    nothing ever passes under the bezel -- even while a page is
//!    translated during a 180 ms carousel slide (callers clip translated
//!    coordinates themselves through their own `put` closure, e.g. the
//!    shell's `ui::cell`).
//! 2. **The cell is the material.** Meters advance in whole cells
//!    (`█` lit, `░` unlit). There is no sub-cell gradient anywhere in
//!    this module, and no fabricated data: anything that is unknown is
//!    rendered by the caller as `--` and the meter draws unlit cells.
//! 3. **Only the font's glyphs.** Every character the kit emits is
//!    checked against `SAFE_GLYPHS`; anything the 6x12 PSF2 font cannot
//!    show becomes `?`, which is exactly what the panel would draw.
//! 4. **Bars are inverse.** A space in a normal ink paints the panel
//!    background, so a "bar" in a normal channel is invisible. Only
//!    `ink::INV` (7) and `ink::INV_ALERT` (8) paint a solid block with
//!    the glyph punched out of it, so the kit routes every bar through
//!    `bar_channel`.
//!
//! Like `round.rs`, the `_with` variants take a `put` sink so tests (and
//! any non-host backend) can capture cells.

use crate::clip_chars;
use crate::round::Round;
use crate::{ink, W};

/// Visible content rows; rows 0-2 and 23-25 are bezel / status chrome.
pub const ROW_TOP: i32 = 3;
pub const ROW_BOT: i32 = 22;

/// The title-pill row and its subtitle / hair-line row.
pub const TITLE_ROW: i32 = 4;
pub const SUBTITLE_ROW: i32 = 5;

/// The carousel page-dots row.
pub const DOTS_ROW: i32 = 21;

/// Glyphs the 6x12 PSF2 font actually contains. Must stay in sync with
/// `SAFE_GLYPHS` in `runtime/host/src/screen.rs`; anything outside this
/// set renders as `?` on the panel.
pub const SAFE_GLYPHS: &str = concat!(
    " !\"#$%&'()*+,-./0123456789:;<=>?@",
    "ABCDEFGHIJKLMNOPQRSTUVWXYZ[\\]^_`",
    "abcdefghijklmnopqrstuvwxyz{|}~",
    "│─┌┐└┘├┤╭╮╰╯",
    "█▓▒░",
    "▸▲▼◀▶●·•",
    "▁▂▃▄▅▆▇▀",
    "⚡✦🔔♪⚙📶■✓",
);

/// True when `c` survives the panel font. Review tooling and tests use
/// this; the kit itself never emits an unsafe glyph.
pub fn is_safe_glyph(c: char) -> bool {
    SAFE_GLYPHS.contains(c)
}

/// The glyph to draw for `c`: itself when the font has it, `?` when it
/// does not -- exactly what the panel would render anyway (the host maps
/// unknown code points to a placeholder), so callers feeding raw agent
/// or notification text get the same picture without the drift.
fn glyph_for(c: char) -> char {
    if is_safe_glyph(c) {
        c
    } else {
        '?'
    }
}

/// The channel a bar is drawn in.
///
/// The host renderer paints a solid block only for the two inverse
/// channels (`INV`, `INV_ALERT`); in every other channel a space is
/// simply the panel background, so the "bar" would be invisible and the
/// label would be unreadable. `ALERT` is routed to the inverse alert
/// channel because a destructive gate is the one place a red block
/// belongs; everything else is the ordinary raised pill.
pub fn bar_channel(requested: i32) -> i32 {
    if requested == ink::ALERT || requested == ink::INV_ALERT {
        ink::INV_ALERT
    } else {
        ink::INV
    }
}

// ---- geometry --------------------------------------------------------

fn disc() -> Round {
    Round::new(W, 26)
}

/// Raw visible span `(lo, hi)` inclusive on row `y`, or None off-disc.
pub fn span(y: i32) -> Option<(i32, i32)> {
    if !(ROW_TOP..=ROW_BOT).contains(&y) {
        return None;
    }
    disc().row_span(y)
}

/// Conservative inner chord `(x0, x1)` -- one cell inside the raw span on
/// each side, so sequential layouts draw through a chord that is visible
/// on the pixel circle for the whole row height.
pub fn chord(y: i32) -> Option<(i32, i32)> {
    span(y).map(|(lo, hi)| {
        let x0 = (lo + 1).min(hi);
        let x1 = (hi - 1).max(x0);
        (x0, x1)
    })
}

/// Width of the inner chord on row `y`; 0 when the row is off-disc.
pub fn chord_width(y: i32) -> i32 {
    chord(y).map_or(0, |(x0, x1)| x1 - x0 + 1)
}

fn chars_w(s: &str) -> i32 {
    s.chars().count() as i32
}

/// Draw `text` at `x`, mapping every character through the font check.
fn put_text<F>(put: &mut F, x: i32, y: i32, text: &str, i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    for (k, c) in text.chars().enumerate() {
        put(x + k as i32, y, glyph_for(c), i);
    }
}

// ---- text placement --------------------------------------------------

/// Clip to the inner chord and centre on row `y`.
pub fn centered_with<F>(put: &mut F, y: i32, text: &str, i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1).max(0) as usize;
    let text = clip_chars(text, width);
    let start = x0 + ((width as i32 - chars_w(text)) / 2).max(0);
    put_text(put, start, y, text, i);
}

/// Left-aligned inside the inner chord.
pub fn left_with<F>(put: &mut F, y: i32, text: &str, i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1).max(0) as usize;
    let text = clip_chars(text, width);
    put_text(put, x0, y, text, i);
}

/// Right-aligned inside the inner chord -- the instrument convention for
/// a value that sits opposite its label.
pub fn right_with<F>(put: &mut F, y: i32, text: &str, i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1).max(0) as usize;
    let text = clip_chars(text, width);
    let start = x1 - chars_w(text) + 1;
    put_text(put, start, y, text, i);
}

/// `key` in tertiary ink at the chord start, `value` at column offset 11.
/// Mirrors `Column::kv` but is chord- and offset-aware through `put`.
pub fn kv_with<F>(put: &mut F, y: i32, key: &str, val: &str, vi: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = x1 - x0 + 1;
    let key = clip_chars(key, 10.min(width.max(0) as usize));
    put_text(put, x0, y, key, ink::DIM);
    if width > 11 {
        let val = clip_chars(val, (width - 11) as usize);
        put_text(put, x0 + 11, y, val, vi);
    }
}

// ---- structural components ------------------------------------------

/// Hair-line `─` across the inner chord, tertiary-ink by default.
pub fn hairline_with<F>(put: &mut F, y: i32, i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    for x in x0..=x1 {
        put(x, y, '─', i);
    }
}

/// Raised focus pill: an inverse bar spanning `text + 4` cells (two-cell
/// breathing room each side), centred inside the row's raw span, with the
/// text punched out of the bar in the same channel.
/// Returns `(start, width)` of the bar, or None if the row is off-disc.
///
/// `requested` selects the colour: `ink::ALERT` (or `ink::INV_ALERT`)
/// gives the red destructive block, anything else the ordinary amber
/// raised pill. A bar in a normal channel would be invisible, so the
/// channel is routed through `bar_channel`.
pub fn pill_with<F>(put: &mut F, y: i32, text: &str, requested: i32) -> Option<(i32, i32)>
where
    F: FnMut(i32, i32, char, i32),
{
    let (lo, hi) = span(y)?;
    let pad = 2;
    let usable = ((hi - lo + 1) - 2 * pad).max(0) as usize;
    let text = clip_chars(text, usable);
    let total = chars_w(text) + 2 * pad;
    let start = lo + (((hi - lo + 1) - total).max(0)) / 2;
    let bar = bar_channel(requested);
    for x in start..start + total {
        put(x, y, ' ', bar);
    }
    for (k, c) in text.chars().enumerate() {
        put(start + pad + k as i32, y, glyph_for(c), bar);
    }
    Some((start, total))
}

/// Title-pill pair across rows 4-5: the page title as a raised pill on
/// row 4, then a subtitle centred in secondary ink -- or a hair-line when
/// the page has nothing to say above its first section.
pub fn header_with<F>(put: &mut F, title: &str, subtitle: Option<&str>)
where
    F: FnMut(i32, i32, char, i32),
{
    let _ = pill_with(put, TITLE_ROW, title, ink::INV);
    match subtitle {
        Some(s) => centered_with(put, SUBTITLE_ROW, s, ink::MID),
        None => hairline_with(put, SUBTITLE_ROW, ink::GHOST),
    }
}

/// A list row. Selected: the inverse selection bar spans the whole inner
/// chord (the bar reads as a raised pill, not just the text). Not
/// selected: the label sits at the chord start in `i` (pass `MID` for
/// resting rows, `INK` for the row nearest the selection).
pub fn list_row_with<F>(put: &mut F, y: i32, text: &str, selected: bool, i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1) as usize;
    if selected {
        for x in x0..=x1 {
            put(x, y, ' ', ink::INV);
        }
        let text = clip_chars(text, width.saturating_sub(2));
        put_text(put, x0 + 1, y, text, ink::INV);
    } else {
        let text = clip_chars(text, width);
        put_text(put, x0, y, text, i);
    }
}

/// Small tag with ASCII brackets, centred: `[ TAG ]`. The brackets are
/// tertiary ink and the word carries the status colour, so the tag reads
/// as one instrument label instead of shouting.
pub fn chip_with<F>(put: &mut F, y: i32, text: &str, i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1).max(0) as usize;
    let body = clip_chars(text, width.saturating_sub(4));
    let total = chars_w(body) + 4;
    let start = x0 + ((width as i32 - total).max(0)) / 2;
    put_text(put, start, y, "[", ink::DIM);
    put_text(put, start + 1, y, " ", i);
    put_text(put, start + 2, y, body, i);
    put_text(put, start + 2 + chars_w(body), y, " ", i);
    put_text(put, start + 3 + chars_w(body), y, "]", ink::DIM);
}

/// Carousel page dots on row 21: `●` for the active page, `·` for the
/// rest, spaced one blank cell apart, centred on the inner chord.
pub fn page_dots_with<F>(put: &mut F, index: i32, count: i32, active_i: i32, rest_i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    if count <= 0 {
        return;
    }
    let index = index.clamp(0, count - 1);
    let Some((x0, x1)) = chord(DOTS_ROW) else {
        return;
    };
    let total = count * 2 - 1;
    let start = x0 + (((x1 - x0 + 1) - total).max(0)) / 2;
    for i in 0..count {
        put(
            start + i * 2,
            DOTS_ROW,
            if i == index { '●' } else { '·' },
            if i == index { active_i } else { rest_i },
        );
    }
}

/// Word-wrap a string into (first line, remainder), breaking on spaces
/// and never splitting a UTF-8 sequence. A word wider than `max_chars`
/// is hard-clipped on its first line; the caller may wrap again.
///
/// Returns `("", "")` for an empty string so callers can branch cleanly.
pub fn wrap_words(s: &str, max_chars: usize) -> (&str, &str) {
    if max_chars == 0 || s.is_empty() {
        return ("", s);
    }
    if s.chars().count() <= max_chars {
        return (s, "");
    }
    let head = clip_chars(s, max_chars);
    // The break landed exactly on a space: the head is a whole line.
    if head.ends_with(' ') || s[head.len()..].starts_with(' ') {
        let line = head.trim_end();
        return (line, s[line.len()..].trim_start());
    }
    // Otherwise break at the last space inside the head.
    match head.rfind(' ') {
        Some(i) => (&head[..i], s[i + 1..].trim_start()),
        // One long word: hard clip, the caller may wrap again.
        None => (head, &s[head.len()..]),
    }
}

/// Centre `text` plus `extra` trailing cells as one group on row `y`.
fn put_centered_line<F>(put: &mut F, y: i32, text: &str, extra: i32, i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1).max(0) as usize;
    let total = chars_w(text) + extra;
    let start = x0 + ((width as i32 - total) / 2).max(0);
    put_text(put, start, y, text, i);
    for k in 0..extra {
        put(start + chars_w(text) + k, y, '.', i);
    }
}

/// Draw `text` wrapped into at most `max_rows` rows starting at `y0`,
/// each line centred and clipped to `width` characters.
///
/// When the text does not fit, the last line is cut on a word boundary
/// and marked with `...`: a preview that ends mid-word reads as a bug.
/// Returns the number of lines actually drawn.
pub fn wrapped_with<F>(put: &mut F, text: &str, y0: i32, max_rows: i32, width: usize, i: i32) -> i32
where
    F: FnMut(i32, i32, char, i32),
{
    let max_rows = max_rows.max(0);
    let mut rest = text;
    let mut row = y0;
    let mut drawn = 0;
    while row < y0 + max_rows {
        let (head, tail) = wrap_words(rest, width);
        if head.is_empty() {
            break;
        }
        let last = row == y0 + max_rows - 1;
        if last && !tail.is_empty() {
            // The preview does not fit: cut on a word boundary and say so.
            let (line, _) = wrap_words(rest, width.saturating_sub(3));
            if line.is_empty() {
                break;
            }
            put_centered_line(put, row, line, 3, i);
        } else {
            put_centered_line(put, row, head, 0, i);
        }
        drawn += 1;
        row += 1;
        rest = tail;
        if rest.is_empty() {
            break;
        }
    }
    drawn
}

// ---- meters ----------------------------------------------------------

/// Whole-cell meter glyph string: `█` for the lit cells, `░` unlit.
/// `permille` is 0..=1000; values outside clamp. Returns the slice of
/// `out` that was filled (at most `width` cells * 3 bytes).
///
/// The caller passes its own buffer (typically one `Buf::<N>` per gauge)
/// because guests have no allocator.
pub fn meter_str(permille: i32, width: i32, out: &mut [u8]) -> &str {
    let width = width.clamp(0, 40);
    let actually_lit = lit_cells(permille, width);
    let mut len = 0usize;
    for idx in 0..width {
        let g: &str = if idx < actually_lit { "█" } else { "░" };
        if len + g.len() > out.len() {
            break;
        }
        let n = g.len();
        out[len..len + n].copy_from_slice(g.as_bytes());
        len += n;
    }
    core::str::from_utf8(&out[..len]).unwrap_or("░")
}

/// How many cells of a `width`-cell meter are lit at `permille`.
/// A non-positive value means "unknown": nothing is lit, because a
/// half-filled gauge would be a fabricated reading.
fn lit_cells(permille: i32, width: i32) -> i32 {
    if permille <= 0 {
        0
    } else {
        (permille.min(1000) * width + 500) / 1000
    }
}

/// Draw one meter of `width` cells starting at `x0`, intersected with the
/// inner chord. Whole cells only; an unknown value (caller passes
/// `permille <= 0`) stays all unlit -- never a fake partial fill.
pub fn meter_with<F>(
    put: &mut F,
    y: i32,
    x0: i32,
    width: i32,
    permille: i32,
    lit_i: i32,
    unlit_i: i32,
) where
    F: FnMut(i32, i32, char, i32),
{
    meter_sweep_with(put, y, x0, width, permille, -1, lit_i, unlit_i);
}

/// Draw one meter with a single shimmer cell.
///
/// `sweep` is the cell index that carries the mid-shade `▒` instead of
/// `█`/`░`; -1 disables it. The design language allows exactly one
/// shimmer and only while something is actually moving (charging), so
/// this is the only animated part of the kit.
pub fn meter_sweep_with<F>(
    put: &mut F,
    y: i32,
    x0: i32,
    width: i32,
    permille: i32,
    sweep: i32,
    lit_i: i32,
    unlit_i: i32,
) where
    F: FnMut(i32, i32, char, i32),
{
    let Some((cx0, cx1)) = chord(y) else { return };
    let width = width.clamp(0, 40);
    let lit = lit_cells(permille, width);
    for idx in 0..width {
        let x = x0 + idx;
        if x < cx0 {
            continue;
        }
        if x > cx1 {
            break;
        }
        let g = if idx == sweep {
            '▒'
        } else if idx < lit {
            '█'
        } else {
            '░'
        };
        put(x, y, g, if g == '█' { lit_i } else { unlit_i });
    }
}

/// Labelled meter row: `label` in tertiary ink, then the bar through the
/// rest of the chord with a two-cell gap. `permille <= 0` (unknown
/// reading) draws all-unlit cells, which is the honest state.
pub fn gauge_with<F>(put: &mut F, y: i32, label: &str, permille: i32, lit_i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let label = clip_chars(label, 8.min((x1 - x0 + 1).max(0) as usize));
    put_text(put, x0, y, label, ink::DIM);
    if x1 - x0 > 10 {
        meter_with(put, y, x0 + 10, x1 - x0 - 9, permille, lit_i, ink::GHOST);
    }
}

/// Draw the meter cells of a gauge, returning the cells drawn.
///
/// `sweep_permille` is the shimmer position as a per-mille of the
/// meter's width (0..=1000), or -1 for no shimmer. The caller does not
/// need to know how many cells the meter has: the kit maps the position
/// onto the cells it actually drew.
fn gauge_meter<F>(
    put: &mut F,
    y: i32,
    x: i32,
    cells: i32,
    permille: i32,
    sweep_permille: i32,
    lit_i: i32,
) where
    F: FnMut(i32, i32, char, i32),
{
    if cells <= 0 {
        return;
    }
    let sweep = if sweep_permille < 0 {
        -1
    } else {
        ((sweep_permille.min(1000) * cells) / 1000).min(cells - 1)
    };
    meter_sweep_with(put, y, x, cells, permille, sweep, lit_i, ink::GHOST);
}

/// The full instrument row: `label` (tertiary) at the chord start, the
/// whole-cell meter next to it, `value` right-aligned at the chord end.
/// `value` is the caller's honest reading -- `--` when unknown.
///
/// `meter_cells` is how many cells the gauge may use; the meter never
/// grows past it, so a long value does not turn the bar into a wall.
pub fn gauge_value_with<F>(
    put: &mut F,
    y: i32,
    label: &str,
    permille: i32,
    value: &str,
    meter_cells: i32,
    lit_i: i32,
    val_i: i32,
) where
    F: FnMut(i32, i32, char, i32),
{
    gauge_value_sweep_with(
        put,
        y,
        label,
        permille,
        value,
        meter_cells,
        -1,
        lit_i,
        val_i,
    );
}

/// The full instrument row with a single shimmer cell travelling along
/// the meter.
pub fn gauge_value_sweep_with<F>(
    put: &mut F,
    y: i32,
    label: &str,
    permille: i32,
    value: &str,
    meter_cells: i32,
    sweep_permille: i32,
    lit_i: i32,
    val_i: i32,
) where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1).max(0) as usize;
    let label = clip_chars(label, 6.min(width));
    put_text(put, x0, y, label, ink::DIM);
    let value = clip_chars(value, 14.min(width));
    let vx = x1 - chars_w(value) + 1;
    put_text(put, vx, y, value, val_i);
    let m0 = x0 + chars_w(label) + 1;
    let m1 = vx - 2;
    let cells = (m1 - m0 + 1).min(meter_cells.clamp(0, 40));
    gauge_meter(put, y, m0, cells, permille, sweep_permille, lit_i);
}

/// The watch-face gauge: `label`, the meter and `value` as one group,
/// centred on the row. A watch face is symmetrical, so its readouts are
/// centred rather than split across the row.
pub fn gauge_centered_with<F>(
    put: &mut F,
    y: i32,
    label: &str,
    permille: i32,
    value: &str,
    meter_cells: i32,
    lit_i: i32,
    val_i: i32,
) where
    F: FnMut(i32, i32, char, i32),
{
    gauge_centered_sweep_with(
        put,
        y,
        label,
        permille,
        value,
        meter_cells,
        -1,
        lit_i,
        val_i,
    );
}

/// The watch-face gauge with a single shimmer cell travelling along the
/// meter.
pub fn gauge_centered_sweep_with<F>(
    put: &mut F,
    y: i32,
    label: &str,
    permille: i32,
    value: &str,
    meter_cells: i32,
    sweep_permille: i32,
    lit_i: i32,
    val_i: i32,
) where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1).max(0) as usize;
    let label = clip_chars(label, 6.min(width));
    let value = clip_chars(value, 10.min(width));
    let room = (width as i32 - chars_w(label) - chars_w(value) - 2).max(0);
    let cells = meter_cells.clamp(0, 40).min(room);
    let total = chars_w(label) + 1 + cells + 1 + chars_w(value);
    let start = x0 + ((width as i32 - total) / 2).max(0);
    put_text(put, start, y, label, ink::DIM);
    gauge_meter(
        put,
        y,
        start + chars_w(label) + 1,
        cells,
        permille,
        sweep_permille,
        lit_i,
    );
    put_text(put, start + chars_w(label) + 1 + cells + 1, y, value, val_i);
}

/// A two-tone hint line: `key` in one channel and `rest` in another,
/// the whole line centred as one string. `OK : POWER MENU` reads as a
/// keybinding instead of a caption.
pub fn hint_with<F>(put: &mut F, y: i32, key: &str, rest: &str, key_i: i32, rest_i: i32)
where
    F: FnMut(i32, i32, char, i32),
{
    let Some((x0, x1)) = chord(y) else { return };
    let width = (x1 - x0 + 1).max(0) as usize;
    let key = clip_chars(key, width);
    let rest = clip_chars(rest, width.saturating_sub(chars_w(key) as usize));
    let total = chars_w(key) + chars_w(rest);
    let start = x0 + ((width as i32 - total) / 2).max(0);
    put_text(put, start, y, key, key_i);
    put_text(put, start + chars_w(key), y, rest, rest_i);
}

// ---- confirm gate ----------------------------------------------------

const TRI: [&str; 5] = ["▄█▄", "▄███▄", "██ █ ██", "███ █ ███", "█████████"];

/// The destructive-action Confirm Gate (rows 4..=18):
///
/// - row 4  `ARE YOU SURE?` in the inverse alert channel (red block)
/// - rows 6-10 warning triangle, ALERT
/// - row 12 action name, ALERT (the caller's exact action string)
/// - row 14 detail line in secondary ink, if provided
/// - row 16 `▶ OK : EXECUTE` in the inverse alert channel
/// - row 18 `BACK : CANCEL` in secondary ink
///
/// Static by design: the gate's structure is the urgency. `BACK` always
/// cancels -- that keybinding lives in the caller.
pub fn confirm_gate_with<F>(put: &mut F, title: &str, detail: Option<&str>)
where
    F: FnMut(i32, i32, char, i32),
{
    let _ = pill_with(put, TITLE_ROW, "ARE YOU SURE?", ink::INV_ALERT);
    for (k, row) in TRI.iter().enumerate() {
        centered_with(put, 6 + k as i32, row, ink::ALERT);
    }
    centered_with(put, 12, title, ink::ALERT);
    if let Some(d) = detail {
        centered_with(put, 14, d, ink::MID);
    }
    let _ = pill_with(put, 16, "▶ OK : EXECUTE", ink::INV_ALERT);
    centered_with(put, 18, "BACK : CANCEL", ink::MID);
}

// ---- honest-telemetry helpers ---------------------------------------

/// `Some(text)`/`--`: unavailable readings say so plainly and never
/// fabricate a number.
pub fn honest(val: Option<&str>) -> &str {
    val.filter(|s| !s.is_empty()).unwrap_or("--")
}

#[cfg(test)]
mod tests {
    use super::*;
    extern crate std;
    use std::string::String;
    use std::vec::Vec;

    type Sink = Vec<(i32, i32, char, i32)>;

    fn sink() -> Sink {
        Vec::new()
    }

    fn cells(sink: &Sink) -> &[(i32, i32, char, i32)] {
        sink
    }

    fn round_() -> Round {
        Round::new(W, 26)
    }

    /// Every kit output lands inside the disc and the safe row band, and
    /// every glyph is one the panel font can show.
    fn assert_invariants(sink: &Sink) {
        let r = round_();
        for &(x, y, ch, _) in cells(sink) {
            assert!((ROW_TOP..=ROW_BOT).contains(&y), "row {} outside band", y);
            assert!(r.visible(x, y), "cell {x},{y} under the bezel");
            assert!(is_safe_glyph(ch), "unsafe glyph {:?}", ch);
        }
    }

    #[test]
    fn chord_is_inner_span() {
        let (lo, hi) = round_().row_span(12).unwrap();
        let (x0, x1) = chord(12).unwrap();
        assert_eq!(x0, lo + 1);
        assert_eq!(x1, hi - 1);
        assert_eq!(chord(0), None);
        assert_eq!(chord(1), None);
        assert_eq!(chord(23), None);
        assert_eq!(chord(26), None);
    }

    #[test]
    fn chord_is_centred_on_the_grid() {
        // The disc is centred on the grid, so every chord is centred on
        // the same axis: that is why "centred on the chord" and
        // "centred on the panel" are the same thing.
        for y in ROW_TOP..=ROW_BOT {
            let (x0, x1) = chord(y).unwrap();
            assert_eq!(x0 + x1, 39, "row {y} chord not centred");
        }
    }

    #[test]
    fn centered_clips_and_centres() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        centered_with(&mut p, 12, "0123456789", ink::INK);
        centered_with(&mut p, 3, "WAY TOO LONG TO FIT THE TOP ROW", ink::MID);
        assert_invariants(&s);
        let first: Vec<_> = cells(&s).iter().take_while(|c| c.1 == 12).collect();
        assert_eq!(first.len(), 10);
        assert_eq!(first.last().unwrap().0 - first.first().unwrap().0, 9);
        assert_eq!(first.first().unwrap().0, 15); // (40-10)/2, centred
    }

    #[test]
    fn pill_spans_text_plus_padding() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        let (start, w) = pill_with(&mut p, 4, "HI", ink::INK).unwrap();
        assert_eq!(w, 6); // 2 + 2 + 2 padding
        let bars: Vec<_> = cells(&s).iter().filter(|c| c.2 == ' ').collect();
        assert_eq!(bars.len(), 6);
        assert_eq!(cells(&s).first().unwrap().0, start);
        // Centred: bar end mirrors bar start around the row centre.
        assert!(start >= 14 && start + w <= 26); // row 4 raw span 9..30
                                                 // Text that cannot fit is clipped, never split a UTF-8 tail.
        let mut s2 = sink();
        let mut p2 = |x, y, ch, i| s2.push((x, y, ch, i));
        let (_, w2) = pill_with(&mut p2, 3, "VERY LONG TITLE THAT CLIPS", ink::INK).unwrap();
        assert!(w2 <= 12); // row 3 span fits 12
        assert_invariants(&s2);
        assert_invariants(&s);
    }

    #[test]
    fn pill_bar_is_always_an_inverse_channel() {
        // A space in a normal ink paints the panel background, so a bar
        // drawn in a normal channel would be invisible. Every bar the kit
        // draws must be one of the two inverse channels.
        for requested in [ink::INK, ink::MID, ink::DIM, ink::GHOST, ink::OK] {
            let mut s = sink();
            let mut p = |x, y, ch, i| s.push((x, y, ch, i));
            pill_with(&mut p, 4, "HI", requested);
            assert!(
                cells(&s).iter().all(|c| c.3 == ink::INV),
                "channel {requested} produced a non-inverse bar"
            );
        }
        // The destructive channel stays red.
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        pill_with(&mut p, 4, "HI", ink::ALERT);
        assert!(cells(&s).iter().all(|c| c.3 == ink::INV_ALERT));
    }

    #[test]
    fn hairline_follows_chord() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        hairline_with(&mut p, 5, ink::GHOST);
        assert!(cells(&s).iter().all(|c| c.2 == '─'));
        assert_invariants(&s);
        let (x0, x1) = chord(5).unwrap();
        assert_eq!(cells(&s).first().unwrap().0, x0);
        assert_eq!(cells(&s).last().unwrap().0, x1);
    }

    #[test]
    fn header_draws_title_and_rule() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        header_with(&mut p, "SYSTEM", None);
        assert!(cells(&s).iter().any(|c| c.1 == TITLE_ROW && c.2 == 'S'));
        assert!(cells(&s)
            .iter()
            .all(|c| c.1 == TITLE_ROW || c.1 == SUBTITLE_ROW));
        assert!(cells(&s).iter().any(|c| c.1 == SUBTITLE_ROW && c.2 == '─'));
        assert_invariants(&s);
    }

    #[test]
    fn header_subtitle_replaces_the_rule() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        header_with(&mut p, "SYSTEM", Some("SM-L310"));
        assert!(cells(&s).iter().any(|c| c.1 == SUBTITLE_ROW && c.2 == 'S'));
        assert!(cells(&s).iter().all(|c| c.2 != '─'));
        assert_invariants(&s);
    }

    #[test]
    fn list_row_bar_spans_full_chord() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        list_row_with(&mut p, 12, "SELECTED", true, ink::MID);
        let (x0, x1) = chord(12).unwrap();
        let bars: Vec<_> = cells(&s).iter().filter(|c| c.2 == ' ').collect();
        assert_eq!(bars.len(), (x1 - x0 + 1) as usize);
        assert!(cells(&s).iter().any(|c| c.2 == 'S' && c.3 == ink::INV));
        assert_invariants(&s);
    }

    #[test]
    fn list_row_resting_keeps_ink() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        list_row_with(&mut p, 12, "REST", false, ink::OK);
        assert!(cells(&s).iter().all(|c| c.3 == ink::OK));
        assert!(cells(&s).iter().all(|c| c.2 != ' '));
        assert_invariants(&s);
    }

    #[test]
    fn meter_whole_cells() {
        let mut buf = [0u8; 128];
        assert_eq!(meter_str(0, 8, &mut buf), "░░░░░░░░");
        assert_eq!(meter_str(1000, 8, &mut buf), "████████");
        assert_eq!(meter_str(500, 8, &mut buf), "████░░░░");
        assert_eq!(meter_str(750, 8, &mut buf), "██████░░");
        assert_eq!(meter_str(-5, 8, &mut buf), "░░░░░░░░");
        assert_eq!(meter_str(1200, 8, &mut buf), "████████");
        assert_eq!(meter_str(500, 0, &mut buf), "");
    }

    #[test]
    fn meter_respects_small_buffer() {
        let mut buf = [0u8; 4]; // one and a bit cells
        let got = meter_str(1000, 8, &mut buf);
        assert_eq!(got, "█"); // clipped whole cells, never mid-character
    }

    #[test]
    fn meter_draw_clips_to_chord() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        let (cx0, cx1) = chord(16).unwrap();
        meter_with(&mut p, 16, cx0 - 3, 10, 500, ink::OK, ink::GHOST);
        assert_invariants(&s);
        // Cells left of the chord are skipped, not drawn before it.
        assert!(cells(&s)
            .iter()
            .all(|c| c.0 >= cx0 && c.0 <= cx1 && c.1 == 16));
        assert!(cells(&s).iter().any(|c| c.2 == '█'));
        assert!(cells(&s).iter().any(|c| c.2 == '░'));
    }

    #[test]
    fn meter_sweep_is_one_shade_cell() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        meter_sweep_with(&mut p, 16, 4, 8, 500, 2, ink::OK, ink::GHOST);
        let shades: Vec<_> = cells(&s).iter().filter(|c| c.2 == '▒').collect();
        assert_eq!(shades.len(), 1);
        assert_invariants(&s);
    }

    #[test]
    fn unknown_meter_stays_unlit() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        gauge_with(&mut p, 16, "BAT", -1, ink::OK);
        let row16: Vec<_> = cells(&s).iter().filter(|c| c.1 == 16).collect();
        assert!(row16.iter().all(|c| c.2 != '█'), "no fake fill");
        assert!(row16.iter().any(|c| c.2 == '░'));
        let mut p2 = |x, y, ch, i| s.push((x, y, ch, i));
        gauge_with(&mut p2, 17, "BAT", 600, ink::OK);
        assert!(cells(&s).iter().any(|c| c.2 == '█' && c.1 == 17));
        assert_invariants(&s);
    }

    #[test]
    fn gauge_value_row_has_label_meter_and_value() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        gauge_value_with(&mut p, 11, "RAM", 500, "128/256 MB", 16, ink::OK, ink::INK);
        assert_invariants(&s);
        let (x0, x1) = chord(11).unwrap();
        // Label at the chord start, value right-aligned at the chord end.
        assert!(cells(&s).iter().any(|c| c.2 == 'R' && c.0 == x0));
        assert!(cells(&s).iter().any(|c| c.2 == 'B' && c.0 == x1));
        // The meter sits between them.
        assert!(cells(&s).iter().any(|c| c.2 == '█'));
        // ...and never grows past the cells it was given.
        let lit = cells(&s).iter().filter(|c| c.2 == '█').count();
        assert!(lit <= 16, "meter drew {lit} cells");
    }

    #[test]
    fn centred_gauge_is_one_group() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        gauge_centered_with(&mut p, 16, "BAT", 500, "84%", 12, ink::INK, ink::INK);
        assert_invariants(&s);
        // label + 12 cells + value == 20 cells, centred in the 36-cell chord.
        let (x0, _) = chord(16).unwrap();
        assert_eq!(cells(&s).first().unwrap().0, x0 + 8);
        let lit = cells(&s).iter().filter(|c| c.2 == '█').count();
        assert_eq!(lit, 6); // half of 12
        assert!(cells(&s).iter().any(|c| c.2 == '8' && c.3 == ink::INK));
    }

    #[test]
    fn centred_gauge_shrinks_when_the_row_is_narrow() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        gauge_centered_with(&mut p, 3, "BAT", 500, "84%", 12, ink::INK, ink::INK);
        assert_invariants(&s);
        // Row 3 is 10 cells wide: the meter gets whatever is left.
        let lit = cells(&s).iter().filter(|c| c.2 == '█').count();
        assert!(lit <= 10);
    }

    #[test]
    fn gauge_sweep_position_maps_onto_cells() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        // A sweep at the far end of the meter still lands on a cell.
        gauge_value_sweep_with(&mut p, 11, "BAT", 500, "50%", 12, 1000, ink::OK, ink::INK);
        let shades: Vec<_> = cells(&s).iter().filter(|c| c.2 == '▒').collect();
        assert_eq!(shades.len(), 1);
        assert_invariants(&s);
        // -1 means no shimmer at all.
        let mut s2 = sink();
        let mut p2 = |x, y, ch, i| s2.push((x, y, ch, i));
        gauge_value_sweep_with(&mut p2, 11, "BAT", 500, "50%", 12, -1, ink::OK, ink::INK);
        assert!(cells(&s2).iter().all(|c| c.2 != '▒'));
        assert_invariants(&s2);
    }

    #[test]
    fn hint_line_is_centred_as_one_string() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        hint_with(&mut p, 20, "OK", " : POWER MENU", ink::INK, ink::GHOST);
        assert_invariants(&s);
        let (x0, x1) = chord(20).unwrap();
        let text: String = cells(&s).iter().map(|c| c.2).collect();
        assert_eq!(text, "OK : POWER MENU");
        // 15 cells centred in the 24-cell chord: the spare cell goes right.
        assert_eq!(cells(&s).first().unwrap().0, x0 + ((x1 - x0 + 1 - 15) / 2));
        assert!(cells(&s).iter().any(|c| c.2 == 'O' && c.3 == ink::INK));
        assert!(cells(&s).iter().any(|c| c.2 == 'P' && c.3 == ink::GHOST));
    }

    #[test]
    fn page_dots_position_and_marks() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        page_dots_with(&mut p, 2, 6, ink::INK, ink::GHOST);
        // Six dots, two blanks apart -> 11 cells wide, centred on row 21.
        let dots: Vec<_> = cells(&s).iter().filter(|c| c.2 != '·').collect();
        assert_eq!(dots.len(), 1);
        assert_eq!(dots[0].1, DOTS_ROW);
        assert_eq!(dots[0].2, '●');
        let all: Vec<_> = cells(&s).to_vec();
        assert_eq!(all.len(), 6);
        assert_eq!(all.first().unwrap().0, 14); // chord(21) = 10..29, total 11 -> start 14
        assert_invariants(&s);
    }

    #[test]
    fn page_dots_degenerate() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        page_dots_with(&mut p, 0, 0, ink::INK, ink::GHOST);
        page_dots_with(&mut p, 9, 3, ink::INK, ink::GHOST);
        assert_invariants(&s); // clamped, nothing outside
    }

    #[test]
    fn chip_is_bracketed() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        chip_with(&mut p, 12, "READY", ink::OK);
        let text: String = cells(&s).iter().map(|c| c.2).collect();
        assert_eq!(text, "[ READY ]");
        // The brackets are tertiary, the word carries the status colour.
        assert!(cells(&s)
            .iter()
            .all(|c| c.2 == '[' || c.2 == ']' || c.3 == ink::OK));
        assert!(cells(&s).iter().any(|c| c.2 == '[' && c.3 == ink::DIM));
        assert_invariants(&s);
    }

    #[test]
    fn kv_layout_has_gap() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        kv_with(&mut p, 12, "UPTIME", "123 MIN", ink::MID);
        assert!(cells(&s).iter().any(|c| c.2 == 'U' && c.3 == ink::DIM));
        assert!(cells(&s).iter().any(|c| c.2 == '1' && c.3 == ink::MID));
        let v = cells(&s).iter().find(|c| c.2 == 'U').unwrap().0;
        assert_eq!(v, chord(12).unwrap().0);
        assert_invariants(&s);
    }

    #[test]
    fn right_aligned_value_sits_on_the_chord_end() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        right_with(&mut p, 12, "42%", ink::INK);
        let (x0, x1) = chord(12).unwrap();
        assert_eq!(cells(&s).last().unwrap().0, x1);
        assert!(cells(&s).first().unwrap().0 > x0);
        assert_invariants(&s);
    }

    #[test]
    fn wrap_words_breaks_on_spaces() {
        assert_eq!(
            wrap_words("hello world again", 11),
            ("hello world", "again")
        );
        assert_eq!(wrap_words("hello world again", 8), ("hello", "world again"));
        assert_eq!(wrap_words("short", 40), ("short", ""));
        assert_eq!(
            wrap_words("supercalifragilistic", 8),
            ("supercal", "ifragilistic")
        );
        assert_eq!(wrap_words("anything", 0), ("", "anything"));
        assert_eq!(wrap_words("", 10), ("", ""));
    }

    #[test]
    fn wrapped_with_fills_rows_then_stops() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        let drawn = wrapped_with(&mut p, "one two three four five", 10, 3, 8, ink::MID);
        assert_eq!(drawn, 3);
        assert_invariants(&s);
        let rows: Vec<i32> = cells(&s).iter().map(|c| c.1).collect();
        assert!(rows.contains(&10) && rows.contains(&11) && rows.contains(&12));
        assert!(!rows.contains(&13));
    }

    #[test]
    fn a_preview_that_does_not_fit_ends_on_a_word() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        let text = "The charger was unplugged overnight so the fuel gauge settled \
                    at eighteen percent which means the watch will stop reporting";
        wrapped_with(&mut p, text, 10, 4, 32, ink::MID);
        assert_invariants(&s);
        let last: String = cells(&s)
            .iter()
            .filter(|c| c.1 == 13)
            .map(|c| c.2)
            .collect();
        assert!(last.ends_with("..."), "last line was {last:?}");
        // The cut lands on a whole word: the character that follows the
        // cut line in the source text is a space, not a word tail.
        let cut = last.trim_end_matches('.');
        let at = text.find(cut).expect("cut line is a prefix of the source");
        assert!(
            text[at + cut.len()..].starts_with(' '),
            "cut inside a word: {last:?}"
        );
    }

    #[test]
    fn confirm_gate_layout() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        confirm_gate_with(&mut p, "POWER OFF", Some("Turn off the watch"));
        assert!(cells(&s)
            .iter()
            .any(|c| c.1 == TITLE_ROW && c.3 == ink::INV_ALERT));
        assert!(cells(&s)
            .iter()
            .any(|c| c.1 == 12 && c.2 == 'P' && c.3 == ink::ALERT));
        assert!(cells(&s)
            .iter()
            .any(|c| c.1 == 14 && c.2 == 'T' && c.3 == ink::MID));
        assert!(cells(&s)
            .iter()
            .any(|c| c.2 == '▶' && c.1 == 16 && c.3 == ink::INV_ALERT));
        assert!(cells(&s)
            .iter()
            .any(|c| c.1 == 18 && c.2 == 'B' && c.3 == ink::MID));
        assert_invariants(&s);
    }

    #[test]
    fn multibyte_text_never_splits() {
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        centered_with(
            &mut p,
            12,
            "🐩 ▓▒░ ⚡ ✦ very long 🔔 text for clipping",
            ink::MID,
        );
        list_row_with(&mut p, 16, "🐩🐩🐩🐩🐩🐩🐩🐩🐩🐩...", true, ink::MID);
        chip_with(&mut p, 17, "▸▸▸生态文明建设▸▸▸", ink::MID);
        assert_invariants(&s);
        // The unknown code points became the font's placeholder, exactly
        // as the panel would have drawn them.
        assert!(cells(&s).iter().any(|c| c.2 == '?'));
    }

    #[test]
    fn honest_reports_dash() {
        assert_eq!(honest(None), "--");
        assert_eq!(honest(Some("")), "--");
        assert_eq!(honest(Some("47%")), "47%");
    }

    #[test]
    fn safe_glyph_table_matches_host() {
        // Spot-check the characters the kit and the shell pages emit; if
        // these ever drift from runtime/host/src/screen.rs, the panel
        // renders '?'.
        for c in "█▓▒░─●·•▸▶▲✦⚡✓ [END]".chars() {
            assert!(is_safe_glyph(c), "{:?} missing from SAFE_GLYPHS", c);
        }
        assert!(!is_safe_glyph('▷'));
        assert!(!is_safe_glyph('○'));
    }

    #[test]
    fn everything_out_of_band_is_dropped() {
        // Degenerate calls never emit cells, never panic.
        let mut s = sink();
        let mut p = |x, y, ch, i| s.push((x, y, ch, i));
        pill_with(&mut p, 2, "BAD", ink::INK);
        pill_with(&mut p, 24, "BAD", ink::INK);
        centered_with(&mut p, -1, "BAD", ink::INK);
        hairline_with(&mut p, 25, ink::GHOST);
        list_row_with(&mut p, 0, "BAD", true, ink::MID);
        meter_with(&mut p, 3, 0, 5, 1000, ink::OK, ink::GHOST);
        gauge_with(&mut p, 26, "X", 500, ink::OK);
        chip_with(&mut p, 22 + 1, "BAD", ink::OK);
        assert!(cells(&s).is_empty());
    }
}
