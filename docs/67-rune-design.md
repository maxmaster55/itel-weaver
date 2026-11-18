# 67. WeaverOS in Rune's design

Owner's request (2026-11-18): restyle all of wtui (`os/linux/tui`) in the
design language of the Rune UI framework (github.com/maxmaster55/rune), move
its animation onto `rune-motion`, and keep it fast and small. The design
references are Rune's 2x mock-ups (480x640, halved here to the 240x320 LCD).

## Tokens (`src/theme.rs`, `src/ui.rs`)

Rune's colours are OKLCH; wtui converts them once at start with
`weaver-color` (`theme::oklch`) and keeps RGB565-ready `Rgb` values.

| Token | Rune dark | Rune light |
|---|---|---|
| ground (bg) | oklch(0.185 0.004 265) | oklch(0.958 0.004 265) |
| panel (card) | oklch(0.232 0.004 265) | white |
| ink (text) | oklch(0.955 …) | oklch(0.225 …) |
| dim (secondary) | oklch(0.72 …) | oklch(0.5 …) |
| edge | the card's 1 px hairline | |
| sep | row separators inside a card | |

Accents (hue, chroma; L is 0.66 on dark, 0.60 on light): blue (256, 0.17),
purple (300, 0.18), pink (357, 0.19), orange (58, 0.16), green (152, 0.16),
graphite (265, 0.012). Text on the accent is black or white, whichever
reads at 4.5:1 (Rune blue takes dark text). Rune dark with blue is the
default; Rune light and the older bases (Midnight, Navy, Dusk, Shell, Light,
Classic) and the Soft accents stay in Settings > Appearance. The test
`every_combination_reads` checks 4.5:1 for every base, accent and surface.

Layout, halved from the mock-ups: status bar 18 px, soft-key bar 26 px,
cards 12 px radius, rows 8 px, gutter 6 px, padding 8 px.

Type: Inter 4.1 (OFL) replaces Lexend Deca. It is subset to the characters
wtui draws (`assets/fonts/subset-inter.py`), with digits remapped to the
tabular figures so clocks do not wobble. Faces: Regular 11/13, Medium 11/13,
SemiBold 13/16/20, SemiBold 28 (digits, capitals and dialling marks only),
Medium 52 and Light 60 (digits). Arabic stays Noto Sans Arabic; the
28 px Arabic face is gone (SemiBold 28 falls back to the 20 px one).

## Components (`src/ui.rs`)

Every screen draws with these; no screen has its own card or row drawing.

- `surface`: Rune's grouped card (panel fill, hairline edge). `panel` adds a
  sentence-case label inside its top; `section` is a label above a card.
- `raised` + `scrim`: sheets, dialogs and menus over a screen (Agent
  options, delete confirmations, the in-call menu, the alert banner).
- `List`: a grouped card sized to its rows, hairline separators, the focused
  row as `focus_row` (a step lighter, 1 px accent ring); `draw_plain` for a
  list inside a sheet. Selection and scroll glide.
- `tile` / `tile_ring`: app squircles (Home dock, Menu) with a gliding ring.
- `switch`: the pill switch; its thumb glides and the track fades to the
  accent (Settings toggles, Appearance).
- `segmented`: a track with a gliding thumb (Clock's Stopwatch/Timer/Alarm).
- `button`, `pill`, `badge`, `keycap` (Lock's "Press * then OK"),
  `key_button` (Answer / Decline / End call, with the key under the label),
  `msg_bubble` (Messages and Agent chats: mine on the accent, theirs on a
  surface, the sender's bottom corner nearly square), `bubble` (the mascot's
  speech, toasts).
- The soft-key bar: a hairline, left/right labels, the centre key as an
  accent button.

## Motion (`src/motion.rs`)

`rune-motion` (git dependency pinned to rev `10a3958`) replaces
weaver-motion. Its springs are given as duration and bounce, and an
`Animated` value is sampled at a time, so retargeting mid-flight keeps
position and speed. `motion::Anim` wraps it with its own clock (advanced by
the frame loop's dt) and stops as soon as the value is within what a frame
can show (0.25 px, or 0.002 for fractions) instead of the spring's own 1/256
threshold, so the loop sleeps sooner. Reduce motion makes every change jump.

| What | Token |
|---|---|
| screen push / pop | GLIDE (0.32 s) / GLIDE_EXIT (0.26 s) |
| list highlight, menu focus, dock ring | SNAP (0.25 s) |
| list scroll | GLIDE |
| toast in / out, alert banner | POP / POP_EXIT |
| switch thumbs, segmented thumb, Settings knobs | SNAP |
| theme / accent change | SETTLE (0.3 s): all 27 theme colours lerp in OKLab |
| torch glow | SETTLE |

`motion::progress(spring, t)` samples a spring statelessly, for motion that
is a pure function of time (the alert banner).

## Speed

- Nothing animates when idle: every `Anim` reports whether it still moves,
  and the loop only redraws while something does (or a clock ticks).
- The LCD gets only the changed rows (first to last changed row, found
  without allocating).
- Glyphs and icons blit through one clipped alpha-mask routine with a packed
  RGB565 blend (`gfx::mask`, `blend565`).
- No allocation in the shared components' frame path (`badge`, `avatar`,
  labels).

- Colours round to the nearest RGB565 value (`gfx::c565`); truncating gave
  light neutrals a magenta cast.

## Measured

Base: `098bdd4` (the branch before the restyle), built the same way.

| armv7 build | base | Rune | change |
|---|---|---|---|
| wtui | 6,396,724 B | 6,389,060 B | -7,664 B |
| wtui.xz (`xz --lzma2=preset=9e,lc=2,lp=2,pb=2,nice=273 --check=crc32`) | 2,178,596 B | 2,171,776 B | -6,820 B |
| font atlases (raw) | ~298 KB | 220,181 B | -78 KB |
| Latin atlases only | 109,212 B (Lexend) | 107,716 B (Inter) | -1,496 B |

The first build of the restyle was 15 KB *larger* in xz. The cause was
`List::draw`: generic over the row closure, its new body (card, separators,
focus row, scroll mark) was copied into each of the ~40 list screens, about
2.8 KB each. The row loop is now a non-generic, non-inlined
`List::rows(&mut dyn FnMut)`; only a thin wrapper is generic.

rune-motion itself costs a little more code than weaver-motion: about
4.6 KB for `animate_to`, 1.8 KB for `sample` and 2.5 KB for `Anim::advance`,
against 0.8 KB for weaver-motion's `Spring::advance`. The fonts, the shared
list body and dropping weaver-layout pay for it.

Frame times (`WTUI_DEBUG=1`, 30-frame windows while something moves; the
same key script: dock, menu scroll, list moves, screen pushes and pops):

| | base | Rune |
|---|---|---|
| PC: draw / draw+show | 346 / 1,056 µs | 232 / 743 µs |
| PC: worst frame gap | 85 ms | 59 ms |
| phone: draw / draw+show | 3,386 / 4,425 µs | 3,099 / 3,928 µs |
| phone: worst frame gap | 34-48 ms | 34-48 ms |

On the phone most of a frame is the mascot (3-9 ms per render when it
redraws); the frame budget is 33 ms, so both are well inside it.

## Checked where

- **PC** (`wtui --fbout --keys --fake --host`): every screen, in Rune dark
  and Rune light, including incoming / answering / in-call / ended calls,
  the call menu, message bubbles with "sending…" and "not sent", the Agent
  chat list, chats, options sheet and delete dialog. 72 unit tests pass,
  among them 4.5:1 contrast for every base, accent and surface.
- **Phone**: the Rune build ran as the phone's wtui for about 20 minutes
  (2026-11-18), and the frame-time run above used it. Calls were not made
  with it. Screenshots of it on the LCD were not taken: another build was
  installed over it, and the SD card then went read-only (a FAT error on a
  file delete; the card was already marked "not properly unmounted").
