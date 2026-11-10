# 39. Sound and microphone in the hosted build

Status: written and checked offline on 2026-11-10. Not yet run on a phone.

In the hosted build the stock kernel owns the audio codec and the audio DSP,
so WeaverOS asks the stock audio service (mmisrvaud, in the UserImg) the same
way the stock ringer, text-to-speech and recorder do. All calls run on the UI
task. Addresses are in `os/userimg/src/fw/it9220-ls2404-20240815.h`
(`FW_AUD_*`); `src/re/fw_map_check.py` checks them.

## What the stock code shows

- `MMISRVMGR_Request("audio service", req, type)` 0x882df046 returns a handle.
  `req` is 0x14 bytes: +0 u16 priority (0x12c tones and TTS, 0x136 recorder),
  +4 byte auto-free, +0xc client name, +0x10 notify function. `type` is 0xe8
  bytes: +0 type, +0xca u16 route, +0xcc volume, +0xe0 u16 = 1.
- `MMISRVAUD_Play(handle, 0)` 0x88a8eb76 returns 1 when started.
  `MMISRVAUD_Stop` 0x88a8ebc8, `MMISRVMGR_Free` 0x882df0f0,
  set volume 0x88a8ef3c (0..7).
- Tones: 0x88a8f218 `(priority, type, id, ms, hz, flag)` builds a "TONE SRV"
  request that frees itself at the end and replaces the tone that is playing.
  Type 7 is a DTMF key, 8 a generic tone id, 9 a custom frequency (the fifth
  argument). Stock callers found use types 7 and 8 only; type 9 is read from
  the function body. Stop: 0x88a8f3f0.
- Ring buffer (type 2): +4 format, +8 data, +0xc length. The stock TTS example
  at 0x883a40e4 uses format 8 and its data starts with `#!AMR`, so format 8 is
  AMR, not WAV. The WAV format number is not confirmed (5 or 6), so PCM
  playback is not used yet.
- Record file (type 4), stock 0x88ad0f84 and 0x88ad12ee: +4 format, +8 source
  (0 microphone, 1 call), +0xc 0, +0x14 file name (UTF-16), +0x18 name length,
  route 0x1a, volume 9. Format 0 is ADPCM .wav, 1 .amr, 2 .mp3 (suffix check
  at 0x88ad0d42; the recorder app maps its own setting at 0x8811eede).

## What WeaverOS does

- `wos_tone(hz, ms, volume)` and `wos_tone_stop()` in glue.c. The shell's
  ringtones, message tones, alarm and key clicks are played as their lead
  melody, one tone per note (`Sound::lead_note`), from the 40 ms tick.
- `wos_rec_start(name, chars)` and `wos_rec_stop(handle)`: AMR into a new
  file on the SD card. `Platform::record_start/record_stop`.
- Sound stays off after boot until Settings > Hardware test > Sound has been
  tried once, so a fault in this untested path cannot hit every key press or
  an incoming call. Remove `sound_armed` once a phone has played it.
- Settings > Hardware test has Sound, Microphone: record, Microphone: stop.
  Stop reports whether `/sdcard/mic-test.amr` starts with `#!AMR`.
- A hand-back to stock stops the tone and closes a running recording.

## Voice typing

- Agent screen: hold `#`, say the app, press any key (30 s at most). The
  recording goes to `/sdcard/dictate.amr`, is read back, deleted, and posted
  to the hub's `/api/dictate` as `audio/amr`. The words land in the text
  field to check before Build. The hub password is asked first when no key
  is stored.
- Hub: `transcribe()` in apps/itel-hub/app.py converts with ffmpeg and calls
  an OpenAI-compatible transcription API. It needs `STT_API_KEY` or
  `OPENAI_API_KEY` on the server; without one the phone shows that
  speech-to-text is not set up. The conversion and the API call are not
  tested here (no ffmpeg or key in the build container); the routing is.

## Open

- First device run of sound, recording and voice typing.
- A speech-to-text key on the hub (the owner's choice of provider).
- PCM playback (the full synthesized sounds) once the WAV format number is
  known.
