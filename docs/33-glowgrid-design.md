# 33. The Glowgrid look (pixal_design_system)

WeaverOS now follows the owner's design system, **Glowgrid**
(github.com/maxmaster55/pixal_design_system): pixel art lit from within.
The world is dark, and every bright pixel is a light. This note maps the
system onto the 240x320 RGB565 panel.

## Colour (`os/living/src/palette.rs`)

The dark world is shared by every theme (Glowgrid `tokens.json`):

| Token | Value | Used for |
|---|---|---|
| `BG` | #0B0714 | screen ground |
| `SURFACE` | #170D24 | fields, cards, row dividers |
| `RAISED` | #241433 | selection bar, toasts |
| `STONE` | #3B2A3F | seams, outlines (`ui::SEAM`) |
| `STONE_LIT` | #8A5A5A | idle scroll bars |
| `INK` / `DIM` | #E9DEF0 / #A493B0 | text on dark (glowgrid.css body/caption) |
| `PAPER_INK` | #1C1226 | text on the reader's paper |
| stone / air ramps | 7 + 6 steps | the cave scenes, dithered |

The lights come from the theme, chosen in **Settings > Display > Theme**:

| | accent | accent-hot | glow-1 (`ok`) | glow-2 | glow-3 (`cold`) | `decide` |
|---|---|---|---|---|---|---|
| Ember (default) | #FF8A2A | #FFD36B | #7CF36B | #E94BD6 | #4BC6E9 | #FFD36B |
| Forge | #FF9A3C | #FFC56A | #FFE08A | #F07A22 | #BDF0FF | #BDF0FF |
| Frost | #4BC6E9 | #BDF0FF | #8FE3F7 | #E6FBFF | #FFD36B | #FFD36B |

Old meanings kept: `agent()` (glow-2; a violet in Frost, whose glow-2 is
near white) is only the agent; `decide()` means a person must decide.
`DANGER` (#F0505A) is the one colour Glowgrid does not have.

The theme lives next to the text size in one `usize` (`style.rs`: bits 0-3
size, 4-7 theme), so the hosted build still has no writable statics
(`wp_text_size_slot`). Prefs key: `theme=0|1|2`.

## Type (`os/living/src/text.rs`)

| Role | Face | Size | API |
|---|---|---|---|
| Body text | IBM Plex Sans, anti-aliased (16 levels) | 12 / 13 / 15 px (setting) | `text::draw`, `wrap`, `fit` |
| Labels: status bar, kickers, running heads | Silkscreen caps | 8 px | `text::label` |
| Softkeys | Silkscreen caps | 16 px | `label_in(Face::LabelBig, ..)` |
| Screen titles | Pixelify Sans Bold, hard 1 px shadow | 16 px | `ui::title`, `text::display` |
| Numbers, code | VT323 | 16 / 32 px | `draw_face(Face::Code, ..)` |

`os/living/tools/gen_fonts.py <pixal_design_system>/fonts` rasterises
printable ASCII into `assets/*.wf` (about 30 KB in all); anything else
draws as '?'. Pixel faces are thresholded so they stay hard. The faces are
SIL OFL 1.1 (`assets/fonts-OFL/`). The big cell clock and dialer digits
keep the 3x5 living-pixel glyphs: they are already hard pixel art.

## Components (`os/shell/src/ui.rs`)

- `ui::panel`: fill with stepped (pixel) corners and a hard black offset
  shadow. `ui::step_rect`, `ui::marker` (the two-step accent square).
- Lists: raised selection panel with a 2 px hard shadow and the row's light
  as a marker; long titles are cut with "...".
- Softkeys: Silkscreen labels; the OK key is a Glowgrid button (accent
  fill, dark label, hard shadow).
- Fields: surface box with pixel corners, a 2 px bottom edge in the focus
  colour, a block caret blinking at 1 Hz.
- Titles: Pixelify in the hot accent with a title-shadow, led by a marker.
  A title passed a meaningful light (agent, decide, SIM gold, ok) keeps it.
- Toasts: raised card, 3 px hard shadow, accent marker.
- Page transitions: an ordered-dither dissolve in 8 hard steps on 3 px
  blocks (Glowgrid "dither dissolves, 8 steps").
- Reader: colour on dark covers, ink on paper inside: pages are the theme's
  paper tint with ink text, the running head is a Silkscreen label.

## Scenes (`os/living/src/scene.rs`)

Home and lock draw a seeded cave (RULES.md section 5) on a 60x80 art grid,
upscaled 4x: cellular-automaton rock with chambers carved for the clock,
the focal light and a pool; point lights with i/(1+d^2/r^2) falloff; stone
and air ramps with a 4x4 Bayer dither tinted by the lights; a glowing pool;
then soft additive halos. The still frame is baked once per theme into a
150 KB buffer (about 50 ms), so a frame is a copy plus the sparks.

Motion is Glowgrid's 12 fps with held frames: 14 sparks rise from the pool
in whole art pixels, wobble and flicker, the focal crystal pulses on a
3.9 s sine and its highlights wink. Battery saver (and Reduce motion) shows
the still frame.

Seeds shipped: home 1337 (focal crystal; hidden while charging, when the
cell battery takes its place), lock 2605 (the padlock is the focal light).

## Checking it

```sh
cd os && RUSTFLAGS="-Clinker-features=-lld" cargo build -p wp-sim --release
./target/release/wp-sim "wait:3600 snap:home ok wait:900 snap:apps" out/
```
