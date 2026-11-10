# 36. Vibration motor and keypad light

Both are current drivers inside the PMIC (SC2720), reached over ADI like the
flashlight (docs/10-torch.md). No radio and no stock code is needed, so they
work in both builds: WeaverOS-only (`os/phone/haptics.c`) and hosted
(`os/userimg/src/glue.c`, through the stock ADI read/write in the firmware
map).

## Where it comes from

Stock kernel `analog_phy.c` (the same file as the flashlight):

| Stock function | What it does |
|---|---|
| `0x80f46e4c` analog init | `0x40608c08 \|= 0x200` (module enable), `0x40608c10 \|= 0x80` and `\|= 0x1000` (clocks) |
| `0x80f46f50` keypad light(level) | `0x40608df8 = (reg & 0x0fff) \| level << 12`, then clear bit 11 (power down). Off: set bit 11. Level 1..15 |
| `0x80f46f98` vibrator(level) | `0x40608e00 \|= level` (1..7), then clear bits 8 and 9 (power down). Off: set bits 8 and 9. The trace string prints level + 28 as tenths of a volt (level 1 = 2.9 V, 7 = 3.5 V) |

## In WeaverOS

- `Platform::vibrate(ms) -> bool` and `Platform::set_key_light(level) -> bool`
  (`os/shell/src/platform.rs`). The default returns false: a build without the
  driver says so and nothing pretends.
- The platform bounds every vibration in time: `vibrate(ms)` stores a
  deadline and the frame loop switches the motor off (`vibrate_poll`).
  `vibrate(0)` stops at once. The motor is also switched off on exit, on
  sleep, and in the hosted build on hand-back and on the fault screen.
- Key light: on (level 8 of 15) while awake, off when the screen sleeps.
- An arriving SMS vibrates for 400 ms when "vibrate on ring" is set.
- Settings > Hardware test: Vibrate, Key light on / dim / off. A row says
  "Not in this build." when the driver is missing or the register did not
  read back as written.

## Status

Checked in firmware and by host tests only. Not device-tested: the motor and
the LEDs need the owner's check on the phone. If the key light is too bright
or too dim, change `KEY_LIGHT` in `os/shell/src/lib.rs`.

Not done yet: sound output and the microphone (VBC at 0x40020000, codec in
the same PMIC; stock `audio_hal.c`, `audio_dai_vbc.c`, `sprd_codec_state_v0.c`).
