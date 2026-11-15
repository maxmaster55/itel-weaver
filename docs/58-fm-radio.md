# 58. FM radio under Linux

Status (2026-11-15): **the chip side works, the sound path is written but
not yet heard.** `wcnctl fm play 100.6` brings the Marlin2 chip up, opens
FM and tunes it (seen on the phone, docs/61 section 13). The audio path
from the chip to the loudspeaker is reconstructed from the stock code and
implemented in `ums9117-audio.c` (sysfs `fm`); it needs image **e0c9a9ff** (`/sdcard/ota/user-linux-e0c9a9ff.bin`, the
first with it; NAND write build kept) and nobody has listened to it yet. The wtui FM radio
app plays through it when the kernel has the path.

## What the FM radio is

- Not a separate chip: a function of the Unisoc **Marlin2** Wi-Fi /
  Bluetooth / FM chip (WCN) on SDIO1. Linux powers it, loads its firmware
  and runs the handshake (`ums9117-wcn.c`, `/dev/wcn`, `wcnctl`; docs/45,
  docs/61).
- FM commands are HCI vendor commands (opcode `0xFC8C`) in SDIO packets of
  type 1 (docs/61 section 7). The `fm_sipc_thread` / "SIPC" names in the
  stock kernel are only local naming; there is no SIPC on the wire.
- The headset cable is the antenna (`FM_Switch_Antenna Long` / `Short`,
  FM command 27).

## How stock gets the sound to the speaker

**Digitally, through the VBC, not through the codec's line input.** (The
earlier version of this page guessed an analog line-in path; that was
wrong.)

UserImg (`dump/backup-20261106-093440/user.bin`, base `0x88000000`):

- The FM audio device is `ARMVB_FM` (ops table `0x88682c04`: Play
  `0x8868270e`, Stop `0x8868279a`, SetVolume `0x88682518`, SetDevMode
  `0x88682660`, SetMute `0x886820ca`). ARMVB_FM_Play opens the audio
  device with **`AUDDEV_Open(0xC0000080, sample_rate)`** (veneer
  `0x88604bd8`); PCM playback uses `0xC0001000`. Then SetDevMode,
  SetVolume (gain from the audio NV mode table, index 18 + volume 1..15,
  sent as codec parameter 17 or 20 through `0x8867f77c`, plus a digital
  gain through `0x88b73b46`) and SetMute.
- `ARMVB_FM_AD`, `ARMVB_LINEIN` are recording devices (FM recording, line
  in); they are not on the play path.

Kernel (`dump/hello-20261106-092734/kernel.bin`, base `0x80E65E00`), traced
with `src/re/audio_trace_emu.py ... fm close 48000` (scenario added for
this):

- DAI open `0x81809b18` with `0xC0000080`: the DAI table `0x8196b75c`
  turns bit `0x80` into VBC path bit 2, set up by `0x81809914`. No AP DMA
  is opened (that is only for the PCM path).
- VBC writes of that path (after the same common part as PCM: clock, reset,
  `+0xc8`, `+0x00`, FIFO levels):

| Write | Stock |
|---|---|
| `+0x3c` bits 2:0 = 2 (PCM: 0) | `0x81813370(2)` |
| `+0xf8` \|= `0x2000`, \|= `0x4000` | `0x818131f4(1, 8)` |
| `+0xf8` \|= `0x10000` (the FM input on; off clears only this bit) | `0x8181326c(1)` |
| `+0xf8` bits 12:0 = 30 | `0x81813276(30)` |
| `+0x40` \|= `0x100`, bits 1:0 = 1, bits 3:2 = 1 (`0x105`; PCM: 0) | `0x818132aa(1)`, `0x818132b6(1, 8)` |
| `+0x18` \|= 1, \|= 2 (DA FIFOs on, **no** DMA request bits 8, 9) | `0x8181306c(1)` |
| 64 zero pairs into the DA FIFOs | `0x81813460(0x40)` |

  Closing (`0x81809914(.., 0)`): `+0x40` clear `0x100` and bits 3:0,
  `+0xf8` clear `0x10000`, `+0x3c` bits 2:0 = 0.
- The **codec** part (codec open `0x812c2cbc`, then codec ioctl 3 "output
  on" with route 1 = speaker) is the same register sequence as PCM
  playback in docs/42: DAC on, "lout", the PMIC's speaker PA.
- The stock FM driver itself (`kernel 0x811c7xxx`, ops table at RAM
  `0x81c28590`: init, open, close, play = tune, stop = mute, seek, ...)
  sends nothing about audio to the chip: open is command 0 with `00 01`.
  FM_Init only reads NV item 419 (seek thresholds); the values are not sent
  in the code read. Its two power/pin hooks are empty functions in this
  build, so the pins between the chip and the VBC are set once at boot by
  stock and Linux does not touch them.

So the radio's samples come from the Marlin2 into the VBC's FM input
(register `+0xf8`), the VBC sends them down its DA path, and the codec
plays them like PCM.

## The Linux side

- **Kernel** (`ums9117-audio.c`): sysfs
  `/sys/bus/platform/devices/40020000.audio/fm`. Write `1` (the rate in the
  `fm_rate` parameter, default 48000) or a rate (8000..48000) to set up
  the VBC FM path above plus the codec and speaker, and unmute the DAC;
  `0` turns it off. Reading prints `off` or `on RATE` and touches no
  register. While it is on, opening the PCM gives `EBUSY` (key sounds are
  silent); turning it on while a sound plays gives `EBUSY` (`wcnctl`
  retries for 4 s, wtui keeps its PCM 2 s after a sound). Speaker gain is
  the PCM's `spk_gain`.
- **wcnctl**: `wcnctl fm play MHZ [RATE]` (up, open, tune, route),
  `wcnctl fm stop`, `wcnctl fm route 0|1|RATE`, `wcnctl fm tune MHZ`,
  `wcnctl up`.
- **wtui** (`os/linux/tui/src/apps/radio.rs`): the `Wcn` backend is used
  when `/dev/wcn`, `/bin/wcnctl` and the sysfs `fm` file exist (else
  `NoDriver`, as before). Entering the app plays the last station (the
  first start takes ~12 s: "starting the radio chip..."), left/right tune,
  OK mutes, leaving the app stops the radio and gives the speaker back.
  Seek is not offered (the seek-result event is not proven): up/down step
  1 MHz. The signal bars come from the SNR of the tune answer (steps
  guessed).

## Not known / guessed

1. **The DAC rate.** Stock passes the FM device's rate to ARMVB_FM_Play;
   where it is set was not found. 48000 is a guess. Wrong rate = wrong
   pitch or noise: `wcnctl fm route 0; wcnctl fm route 44100` (or 32000)
   while the radio plays.
2. Whether the VBC's FM input needs the chip to be told to send its audio
   (stock sends nothing beyond open `00 01`, so probably not).
3. Whether the chip-to-VBC pins are still set up when Linux runs (stock
   sets them at boot; Linux does not change pin functions).
4. The meaning of `+0xf8` bits 12:0 = 30 and of `+0x3c` mode 2 (copied).
5. Headphone output (no headphone route in the Linux codec code yet) and
   volume steps (only `spk_gain`).
6. RSSI read 115 on every station tried; the scale is not known.

## Phone test (after installing the image)

1. `wcnctl info` shows `uapi 2`.
2. Headset plugged in (antenna). `wcnctl fm play 100.6` (or a local
   station): expect `tuned: status 0 ...` and `fm route: 1`.
   `cat /sys/bus/platform/devices/40020000.audio/fm` -> `on 48000`.
3. Listen to the speaker. Silent: `echo 15 > .../spk_gain` then 0 (which
   end is loud is a guess, docs/42). Wrong pitch or noise: try
   `wcnctl fm route 0; wcnctl fm route 44100`, then 32000, and report which
   sounds right.
4. `wcnctl fm stop`; a key sound in wtui must play again.
5. In wtui: Menu > FM radio, wait for the first start, tune with
   left/right, leave the app (the radio must stop).
