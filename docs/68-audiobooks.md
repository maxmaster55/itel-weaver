# 68. Audiobooks

wtui app (All apps / Menu > Audiobooks), `os/linux/tui/src/apps/audiobooks.rs`.
It plays through the music engine (`src/media.rs`); there is no second
audio path, so calls, the headset button and unplugging pause and resume a
book exactly as they do music.

## Books on the card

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

## Keys (player)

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

## How it works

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

## Measured on the phone (2026-11-18, Book1: 99.6 MB, 5:31:53, mono 22.05 kHz 40k CBR)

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

## Not done

- No `dev_*` wasm API, SDK module, PROMPT.md section or devlink endpoint for
  books yet (the size budget was the reason); `media` play/pause/seek already
  reach apps through the existing music calls.
- Speed and sleep apply to books only; music always plays at 1x.
- The segmented speed control is drawn in audiobooks.rs with the same
  signature as the Rune kit's `ui::segmented`; switch to that once the Rune
  restyle lands.
