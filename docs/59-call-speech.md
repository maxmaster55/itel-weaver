# 59. Speech in calls: the phone says its message (2026-11-14)

The owner wants the phone to call them when an agent finishes a task and
**say** the message. `POST /notify` on wtui's devlink (or
`scripts/phone-notify.sh "text"`) now does that: the phone dials the owner,
1 s after the answer it says the text twice (1.2 s apart), then hangs up.

## How stock plays audio to the far end

Stock's user image has an audio codec plug-in **UPLINK_CODEC**
(`uplink_codec_adp.c`, user `0x88688F30..0x886899C4`, registered by
`0x8868982E` from the audio init `0x88B72FBE`, handle stored at
`0x81C23DC4`). Its only stock user is a loopback test (`0x88426E7E`):
DOWNLINK_CODEC → device PCMDEV (`0x81C23E0C`) → UPLINK_CODEC, i.e. the
codec reads PCM from a device and sends it up the call. Under the codec
(its Play `0x886896B4`) sits a small layer-1 interface in the kernel image
(`layer1_audio.c`), which is all we need:

| Kernel | What |
|---|---|
| `0x80FC338E(mode, cb, a, b)` | start: stores `cb` in the L1 audio context `0x81C277A8 + 0x58`, mode at `+0x24`; sends DSP audio command 11 `(a, b, mode)` through the L1 task (signal `0x3DC`), or directly (`0x81556EFC`) when `*(0x81C277AC) == 1`. The codec passes `(0, cb, 0, 1)`; `a`/`b` come from its `SET_UPLINKIFTONET` ext-op (bytes at `0x81C39089`/`0x81C39088`, defaults 0 and 1) |
| DSP response 17 → `0x81180470` → `0x80FC37D0` | every 20 ms the DSP asks for an uplink frame: stock calls `cb()`. `cb` returns 0 after it wrote a frame, nonzero when it had none (mode 3 then writes a 32-byte "no data" frame; mode 0 writes nothing) |
| `0x80FC369E(buf, n)` | write `n` ≤ 320 samples: `0x8147CB4C` copies them into a 3-slot ring (`0x500` bytes each) at DSP shared block B `+0x54B4`, index at `+0x1DA2` |
| `0x80FC36BC()` | stop: clears `cb`, sends the stop command |

The UPLINK_CODEC's own frame callback (`0x886890C0`) hands 160 samples
(`0xA0`, 20 ms at 8 kHz) per call. `DSP_CODEC` has the same path as
`EXT_START_UPLOAD_DATA` / `WRITE_VOICE_DATA` / `EXT_STOP_UPLOAD_DATA`
(user `0x8841E5C0..0x8841E6C8`), which also switches the codec on first
(`0x80FC1C12(1)`, DSP cmd 0); during a call it is already on.

**Mix or replace:** not decoded. The mixing (if any) is inside the GSM DSP
(command 11). With the codec's defaults `a = 0, b = 1` the owner's side
hears the speech (see the tests); whether the microphone is mixed in is
not known.

## What runs where

- **mocord** (`os/linux/rootfs/src/mocord.c`): live command
  `!say:FILE[:REPEAT[:GAPMS[:A:B]]]` on the AT socket (port 4750) loads raw
  8 kHz mono S16LE (or a WAV with such data), builds REPEAT copies with
  GAPMS of silence between, and calls the start function with its own
  frame callback (`say_frame`: 160 samples per DSP request through
  `0x80FC369E`). When the data runs out the serve thread calls the stop
  function. `!say:stop`, `!say:status` (samples played, frames, idle
  requests). Only during a call.
- **wsay** (`os/linux/rootfs/src/wsay.c`, `scripts/build-wsay.sh`): eSpeak NG
  1.52 compiled in statically (1.0 MB), English data (0.9 MB) in
  `/sdcard/.weaveros/tts/espeak-ng-data`; voice en-us, 150 wpm; output
  resampled 22050 → 8000 Hz (windowed sinc, 3.4 kHz cut-off), peak at
  -3 dBFS. `wsay -o /tmp/say.pcm TEXT` prints the length in ms. A 4 s
  sentence takes 1.3 s on the phone. Installed as
  `/sdcard/.weaveros/mocord/wsay`.
- **wtui**: `speech.rs` renders the text while the phone rings
  (`CallScreen::notify`), and `call.rs` plays it 1 s after the answer
  (`!say:/tmp/say.pcm:2:1200`), hangs up 1.5 s after it ends, and sends
  `!say:stop` when the call ends early. Without speech (wsay missing or
  failed) it keeps the old 15 s hang-up.
- **PC fallback:** devlink `PUT /say` (raw 8 kHz S16LE) stores a rendering
  for the next `/notify` (used if under 5 minutes old).
  `PC_TTS=1 scripts/phone-notify.sh "text"` renders with espeak-ng on the
  PC and `scripts/wav-to-8k.py`.

## Tests on the phone (2026-11-14, owner's number, alert before each)

| # | What | Result |
|---|---|---|
| 1 | `ATD` + `!say:/tmp/say.pcm:2:1000` (PC-rendered 4.9 s sentence) | connected after 10 s, voice flag `0x81C277B8 = 1`; 537 frames delivered in ~11.5 s (one per ~21 ms, 0 underruns), stop, `ATH`, normal clearing, no assert |
| 2 | `/notify` | lost: mocord died to `dsp assert 0x1c20` (memory pressure while a second 5 MB wtui started from `/tmp`), the call was never placed |
| 3 | `/notify` | not answered (0 s in calls.txt) |
| 4 | `/notify` with wsay on the phone | answered; `speech: !say:/tmp/say.pcm:2:1200 -> playing 101950 samples (12743 ms)`, 638 frames, wtui hung up 15 s after the answer, no assert |

The logs show the frames reaching the DSP's uplink ring at the call's
frame rate. **Whether the owner heard the speech has to be confirmed by the
owner** (the agent cannot hear the far end).

## Install

```
scripts/build-mocord.sh            # mocord with !say  (stop phoned before copying mocord!)
scripts/build-wsay.sh              # -> /mnt/data/agent-scratch/wsay/{wsay,tts/}
```
Copy `wsay` to `/sdcard/.weaveros/mocord/` and `tts/` to `/sdcard/.weaveros/`.
Copying over a running mocord truncates it on the FAT card and the PMIC
watchdog then reboots the phone: `phoned stop` first.

## Open

- What `a`/`b` of DSP command 11 mean (mix with the microphone, gain).
- Arabic or other voices: add `<lang>_dict` and the `lang/` file to the card.
