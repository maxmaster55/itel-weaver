# Interface, design and apps

wtui and its Rune design, apps written in Weave, media, sounds.

## Contents

- [WeaverOS in Rune's design](#67-rune-design)
- [WeaverOS apps and the voice app builder](#34-weave-apps)
- [Audiobooks](#68-audiobooks)
- [Files and media in WeaverOS](#08-files-and-media)
- [WeaverOS sounds](#07-sound-design)
- [The Glowgrid look (pixal_design_system)](#33-glowgrid-design)

<a id="67-rune-design"></a>

## WeaverOS in Rune's design

Owner's request (2026-11-18): restyle all of wtui (`os/linux/tui`) in the
design language of the Rune UI framework (github.com/maxmaster55/rune), move
its animation onto `rune-motion`, and keep it fast and small. The design
references are Rune's 2x mock-ups (480x640, halved here to the 240x320 LCD).

### Tokens (`src/theme.rs`, `src/ui.rs`)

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

### Components (`src/ui.rs`)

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

### Motion (`src/motion.rs`)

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

### Speed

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

### Measured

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

### Checked where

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

<a id="34-weave-apps"></a>

## WeaverOS apps and the voice app builder

As of 2026-11-10. The owner asked for a phone where you say what app you
want and an agent builds and installs it. This is the first working form.

### How it fits together

```
 you speak/type ──> itel hub /build (Render) ──> Claude writes a .wapp
                                │                       │
                                │   weave.py compiles + test-runs it,
                                │   errors go back to Claude (≤4 tries)
                                ▼
                     Download name.wapp ──> SD card /apps ──> Apps on the phone
```

- **Apps are data, not firmware.** An app is one Weave source file
  (`.wapp`): a small JavaScript-like language made for this phone and for
  an agent to write in one go. Installing is copying a file; no reflash.
- **Two implementations of one spec.** The phone runs apps with a
  tree-walking interpreter in `os/shell/src/script/` (no_std, bounded:
  step budget per call, 32-deep calls, nesting limit, list/text caps).
  The hub checks apps with `apps/itel-hub/weave.py`. Both test suites run
  `apps/weave/tests/conformance.wapp` (expected output in
  `conformance.txt`), the 20 cases in `errors.txt`, and the example apps,
  so a change to one implementation that is not made in the other fails a
  test.
- **The spec is the agent's prompt.** `apps/itel-hub/weave_spec.md` is
  both the language reference and what the builder sends Claude. A Sonnet
  agent given only that file wrote six apps (quiz, tasks, breakout,
  calculator, pomodoro, habits; in `apps/weave/more/`) that all passed the
  checker first time and run in the simulator.

### On the phone

- Launcher tile **Apps** (replaced Battery, which is in Settings). It lists
  `/sdcard/apps/*.wapp` (`Platform::apps_dir`; the simulator uses `/apps`
  under its card folder) and six built-ins (`apps/weave/*.wapp`: tip
  calculator, snake, notes, stopwatch, dice, converter). An installed file
  with a built-in's name replaces it. `*` rescans the card.
- `screens/apps.rs`: `AppRun` compiles the app, runs its setup, then calls
  `draw()` every frame, `key(k)` per key, `tick(dt)` if defined, and
  `on_text` after a `prompt`. Errors show an "App stopped" screen with the
  line number and are logged.
- Saved data: `<apps dir>/.data/<file name>.json`, written at most every
  2 s and when leaving the app.
- Agent screen (`screens/agent.rs`): type the app you want, Build. With a
  data link (hosted build, docs/connectivity.md) it asks the hub's password once
  (`POST /api/login`, the key it gets back is kept as `hub_key` in
  settings), sends the request (`POST /api/build`), asks every 4 s
  (`GET /api/app`), and writes the finished app to the apps folder as
  `<slug>.wapp` (`-2`, `-3` ... next to an app of the same name; nothing is
  overwritten). OK then opens it. A 401 asks for the password again; a
  certificate the phone cannot check needs a second OK ("Trust"). Without
  a data link it says so and points to the hub's web page and the SD card.
  `*` opens Apps.
- Simulator: `WOS_SIM_NET=1 WOS_SIM_HUB=http://127.0.0.1:PORT` points the
  Agent at a local hub.

### What is missing

- **Install from the phone itself** works only in the hosted build (stock
  kernel kept as radio firmware, docs/connectivity.md). WeaverOS-only has no data link.
  Not device-tested yet. "Change it" for an installed app is not on the
  phone yet (the hub has it at `/build`).
- **Dictation on the phone** needs a microphone driver (same thread) and
  then speech-to-text on the server (the hub would accept audio and use a
  speech API). Until then, dictate on any browser with a mic.
- Apps cannot use the network, files, camera or radio; only what
  `weave_spec.md` lists.

<a id="68-audiobooks"></a>

## Audiobooks

wtui app (All apps / Menu > Audiobooks), `os/linux/tui/src/apps/audiobooks.rs`.
It plays through the music engine (`src/media.rs`); there is no second
audio path, so calls, the headset button and unplugging pause and resume a
book exactly as they do music.

### Books on the card

```
/sdcard/Audiobooks/<folder>/
  book.mp3            one CBR MP3 (or several parts: played in name order as one book)
  info.txt            optional: title=, author=, chapter lines
  cover.jpg|cover.png optional
  .position           written by wtui (see below)
```

`info.txt` chapter lines are `HH:MM:SS Title` (or `MM:SS`), in book time
(across parts), with or without a `chapters=` prefix:

```
title=The Long Test
author=Ada Weaver
chapters=
00:00:00 Opening
00:45:00 Middle Ground
```

No `info.txt`: the folder name is the title.

### Keys (player)

| Key | Does |
|---|---|
| OK | play / pause |
| Left / 4, Right / 6 | back / on 30 s |
| 1 / 3 | previous / next chapter (no chapters: 5 min); 1 within 3 s of a chapter start goes to the one before |
| `*` / `#` | slower / faster: 0.75 1 1.25 1.5 1.75 2 (kept per book) |
| 5 | bookmark here |
| Up / Down | volume |
| Options | Chapters, Bookmarks (Delete on the left key), Add bookmark, Jump to time (type HHMM), Sleep timer |
| Back | save the place and go to the library |

Library: books sorted by last played, a "Continue <book>" row on top,
title, author, percent and time left (at the book's speed).

### How it works

- **No scan, byte seeks.** A 5-hour 100 MB MP3 is opened with nanomp3's
  `skip_scan` (the default scan reads the whole file and keeps a frame index
  of several MB). `media::cbr()` reads the first frames (skipping a
  Xing/Info frame, which LAME writes at another bitrate) for the bitrate; the
  length is `(size - start) / bytes per second` and a seek is
  `seek_to_byte(start + ms * bytes per second)`. VBR files would get wrong
  times; the books are CBR.
- **Speed without a pitch change:** `libsonic` 0.1, a pure-Rust port of
  Sonic (the speech speed-up Android/ExoPlayer use; pitch-synchronous
  overlap-add tuned for voice, no dependencies). It sits after the
  resampler, at 22.05 kHz mono, and is only created once the speed is not
  1x (and then kept until a seek, so nothing buffered is lost).
- **Sleep timer:** `media::Sleep::At(Instant)`, or `Sleep::Pos(part, ms)`
  for the end of a chapter (which may lie in a later part; jumping to
  another chapter moves it). The gain ramps down over the last 10 s (at the
  current speed), then the book pauses, so it can be resumed.
- **Position:** media.rs calls a save hook (`media::on_save`) with (part,
  ms) every 10 s of playing, on pause (including a call, the headset and the
  sleep timer), when the part is left or ends; Back and Power > Restart /
  Power off call `media::save_now()`. The hook runs on its own short thread
  and writes `<book>/.position` (`pos=` ms in the book, `speed=`, `played=`
  unix time, one `mark=` per bookmark) through a temp file and rename,
  under one lock. Opening a book resumes 5 s before the saved place (from the
  start if it had finished).

### Measured on the phone (2026-11-18, Book1: 99.6 MB, 5:31:53, mono 22.05 kHz 40k CBR)

`/proc` ticks of wtui and its `media` thread while playing:

| | media thread | whole wtui | system busy |
|---|---|---|---|
| 1.0x (no Sonic) | 1.2 % | 2-3 % | 9 % |
| 2.0x (Sonic) | 4.6 % | 6 % | 13 % |
| 1.0x after a 2x run (Sonic kept, passing through) | 1.6 % | 3 % | 9 % |

- Jump to 4:30:00 in the 100 MB file: playing from 4:30:03 about 1 s after
  OK (byte seek; nothing scanned). The library opens at once (only the
  first 8 KB of each MP3 is read).
- wtui RSS stayed at 3.7 MB while playing (no frame index).
- Release binary: +57 KB raw, +23 KB xz (2,178,396 -> 2,201,768 B). That
  is more than the ~1.4 KB the image has spare; wtui itself runs from the
  card, so only a new UserImg needs the room. About 7 KB of it is libsonic.

### Not done

- No `dev_*` wasm API, SDK module, PROMPT.md section or devlink endpoint for
  books yet (the size budget was the reason); `media` play/pause/seek already
  reach apps through the existing music calls.
- Speed and sleep apply to books only; music always plays at 1x.
- The segmented speed control is drawn in audiobooks.rs with the same
  signature as the Rune kit's `ui::segmented`; switch to that once the Rune
  restyle lands.

<a id="08-files-and-media"></a>

## Files and media in WeaverOS

Open Files in the launcher. OK opens a file or folder; `*` opens details.
Unknown and damaged files get an information screen: OK opens a hex preview
of the first 4 KiB; the left softkey tries a text preview.

| Kind | Current behavior |
| --- | --- |
| Text, Markdown, JSON, CSV, logs, source, XML, SVG source | Text reader; recognizes UTF-8 BOM, UTF-16 BOM and legacy 8-bit text |
| HTML | Readable text; scripts and styles omitted |
| PNG, JPEG, BMP, GIF, WebP, ICO, PNM, TGA, TIFF, QOI | Image viewer; first GIF frame; fit, zoom and pan |
| WAV, MP3, AAC/M4A, FLAC, Ogg/Vorbis, Opus, AMR, AIFF, WMA | Audio playback when the pinned decoder supports the file's codec |
| MP4, 3GP, AVI/MJPEG, MOV, MKV, WebM, MPEG, WMV, FLV | Video playback when the pinned decoder supports the file's codec |
| PDF | Extractable text from the first 50 pages; scans need OCR |
| DOCX, ODT/ODS/ODP, PPTX, EPUB; XLSX shared strings | Text preview; omits document formatting, images and numeric spreadsheet cells; e-book sections in filename order |
| vCard | Preview each number, import the selected contact; prevents exact duplicates |
| iCalendar | Event text preview; does not add events to the clock |
| ZIP, TAR | Read-only content listing; no extraction |
| Other, encrypted, legacy Office, MIDI, damaged files | Information and hex/text fallback |

Image keys: left softkey / 2 zooms in, 8 zooms out, arrows pan, OK fits.
Media opens paused: OK toggles playback, Left/Right seek five seconds,
Up/Down change media volume. Back closes the file and reaps its decoder.
Playback audio is included in the simulator's `session.wav`.

All viewers live in the shared no_std shell. The simulator supplies host
decoders through Platform: FFmpeg/FFprobe, Poppler and libarchive are
pinned in `flake.nix`. RAM mode reports that these decoders/audio/storage
are unavailable; real phone media still needs MOCOR integration.

Limits: 512 KiB text preview, 4 MiB native archive listing, 512 archive
entries, 256 contact numbers, 1024x1024 decoded images, 240x200 video at
10 fps. Audio/video stream through bounded buffers instead of loading
whole tracks or movies. Decoder processes have bounded output, probe
deadlines and read timeouts. The simulated SD card is a canonical path
boundary; paths and symlinks cannot open files outside it.

Build and try your own SD-card folder (third argument):

```sh
cd os
RUSTFLAGS="-Clinker-features=-lld" cargo build -p wp-sim --release
cd ..
nix develop .#kernel -c os/target/release/wp-sim \
  "wait:3600 ok 6 wait:700 snap:files" os/target/my-files /path/to/sdcard
```

Generate original fixtures and run real decoder tests:

```sh
nix develop .#kernel -c python3 os/sim/tests/make-files.py
nix develop .#kernel -c env RUSTFLAGS=-Clinker-features=-lld \
  /home/maxmaster/.local/bin/cargo test --manifest-path os/Cargo.toml \
  -p wp-sim real_file_decoders -- --ignored
```

<a id="07-sound-design"></a>

## WeaverOS sounds

The shared `os/shell/src/sound.rs` renderer supplies five original ringtones
(Ember, Wire, Strata, Mote, Classic) and five shorter notification cues
(Spark, Ping, Orbit, Pixel, Chime). The styles range from warm arpeggios to
bright game-like signals. Stable tone indices preserve existing settings.

Settings > Sound > Ringtone / Message tone opens a picker. Up/Down selects,
Listen previews, OK saves, and Back cancels. Selection, saving, navigation
and sleep stop a preview. Silent mode and zero ring volume mute previews
and keypad tones. Alarms use alarm volume and ring even in silent mode;
Stop or Snooze ends playback. Only physical presses click, not key repeat.

The renderer streams 22,050 Hz signed 16-bit mono PCM with fixed-point
oscillators, short attack/release envelopes and a quiet echo. It allocates
nothing. Platforms implement asynchronous `play_sound` and `stop_sound`;
alarms repeat, other sounds finish after one phrase. A keypad voice can
mix with a preview or alert.

The simulator writes `session.wav` beside `session.gif`, including silence
so audio follows the script timeline. Export individual tones for listening:

```sh
cd os
RUSTFLAGS="-Clinker-features=-lld" cargo build -p wp-sim --release
./target/release/wp-sim --export-sounds target/sounds
```

RAM mode has no audio driver: Listen explains that audio is unavailable,
and alarms still show their visual alert. Speaker playback on the phone
and real incoming-message/call events still need MOCOR integration.

<a id="33-glowgrid-design"></a>

## The Glowgrid look (pixal_design_system)

WeaverOS now follows the owner's design system, **Glowgrid**
(github.com/maxmaster55/pixal_design_system): pixel art lit from within.
The world is dark, and every bright pixel is a light. This note maps the
system onto the 240x320 RGB565 panel.

### Colour (`os/living/src/palette.rs`)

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

### Type (`os/living/src/text.rs`)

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

### Components (`os/shell/src/ui.rs`)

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

### Scenes (`os/living/src/scene.rs`)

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

### Checking it

```sh
cd os && RUSTFLAGS="-Clinker-features=-lld" cargo build -p wp-sim --release
./target/release/wp-sim "wait:3600 snap:home ok wait:900 snap:apps" out/
```
