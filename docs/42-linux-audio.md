# 42. Sound under Linux (2026-11-13)

Status: the stock register sequence for loudspeaker playback is
reconstructed and a Linux driver and the interface's sound output are
written from it. **Nothing here has played on a phone yet.** The microphone
path is documented, not implemented.

## How the sequence was obtained

`src/re/audio_trace_emu.py` runs the stock KernelImg's own audio code in
Unicorn (audio_hal.c, audio_dai_vbc.c, sprd_codec_state_v0.c, the SC2720
codec and VBC layers, dma_hal.c and dma_phy.c) and prints every PMIC (ADI)
and memory-mapped register write in order, with the stock code address that
made it. RTOS calls are replaced by small stand-ins; the codec state
machine, its timer and the audio_hal task are stepped the way the stock
task loops do it.

```sh
nix develop .#kernel -c python3 src/re/audio_trace_emu.py dump/hello-*/kernel.bin play close 22050
nix develop .#kernel -c python3 src/re/audio_trace_emu.py dump/hello-*/kernel.bin rec 16000
```

Addresses below are for the phone's own kernel dump (file offset 0 =
`0x80E65E00`). "Proven" means: this write is in that trace. The emulated
registers start at 0, so the trace shows which bits stock sets and clears,
not the values the real registers hold.

What the trace cannot show: values that come from the phone's audio
calibration data through the UserImg (speaker gain, speaker PA set-up
byte), and anything about timing on real hardware.

## The path

```
PCM buffer (RAM)
  -> AP DMA 0x20100000, two channels, requests 30 and 29 (interrupt SPI 50)
  -> VBC 0x40020000: DA FIFOs at 0x40021004 (request 30) and 0x40021000 (29)
  -> codec digital part 0x40000000: sample rate, DAC enables, mute
  -> SC2720 codec over ADI: analog 0x40608700, CFGA 0x40608800,
     PMIC global 0x40608c00
  -> "lout" driver + speaker PA, both inside the PMIC
```

- The speaker amplifier is the PMIC's own. Stock calls an amplifier hook
  `0x80eb5782(on)`; on this phone the product GPIO table entry for id 0x1f
  (`0x8194c570`: type 4 = callback only, GPIO 0xffff) points at
  `0x80eafd00`, which calls the SC2720 PA function `0x812c3450(0, on)`.
  There is no amplifier GPIO.
- Stock opens the path with flags `0xC0001000` for PCM playback (DAI table
  `0x8196b75c` maps it to the DAC bit, codec table `0x8196b6e4` to path 1).
  `0xC0008000` is a different mode (the VBC is handed over, no AP DMA).
- Stock feeds each FIFO from its own 16-bit buffer (left and right kept
  apart), one DMA transaction at a time, and re-arms the channel from the
  transaction-done interrupt (`0x818092d4`, `0x81809266`).

## Stock sequence, loudspeaker playback

APB set/clear aliases: `0x402e1000 + r` sets bits of `0x402e0000 + r`,
`0x402e2000 + r` clears them.

### VBC (dai init `0x81809ab4`, dai open `0x81809b18`)

| Step | Write | Stock code |
|---|---|---|
| AP drives the VBC | `0x402e2020 = 0xc0000` | `0x81812e70` |
| VBC clock | `0x402e1000 = 0x80000` | `0x818133b6` |
| VBC reset | `0x402e1008 = 0x100000`, then `0x402e2008 = 0x100000` | `0x81813800` |
| interface | VBC+0x3c: clear 8:6, clear 2:0 | `0x81813384`, `0x81813370` |
| DA on | +0xc8 \|= 2, \|= 1; +0x00 \|= 1, \|= 2 | `0x818133de` |
| | +0x38 &= ~3; +0x3c &= ~0x100000 | |
| FIFO levels | +0xe4 bits 17:0 = 80 << 9 \| 160 | `0x8181302c` |
| AD side | +0xc8 \|= 0x20, \|= 0x10; +0x80 3:0 = 0; +0x3c &= ~0x40000; +0x38 &= ~0x30; +0xec = levels | `0x818133de` |
| DA path | +0x40 3:0 = 0; +0x3c 2:0 = 0 | `0x818132b6`, `0x81813370` |
| DA FIFOs | +0x18 \|= 1, \|= 2 | `0x81812e74` |

### DMA (`_VBC_DMA_Open` `0x81809592`, dma_phy.c)

The AP DMA has the register layout mainline's `drivers/dma/sprd-dma.c`
drives: channel n at `0x20101000 + n * 0x40`, request routing at
`0x20102000 + (request - 1) * 4` (value = channel + 1), masked interrupt
status at `0x20100014`. Stock's interrupt handler is `0x812a975a` on
interrupt 50.

| Step | Write | Stock code |
|---|---|---|
| DMA clock | `0x20e01000 = 0x20` | `0x812aa02a` |
| route | request 30 -> first channel, 29 -> second | `0x812a99ee` |
| interrupts | channel +0x0c: clear with `0x1f000000`, enable `0x14` (transaction done, config error) | `0x812a9698`, `0x812a9c06` |

Per transaction (`0x81813694` -> `0x812a9c82`, start `0x812a9b7e`):

| Register | Value |
|---|---|
| +0x08 CFG | 0, then `0x3000` |
| +0x10 SRC | buffer address |
| +0x14 DES | `0x40021004` or `0x40021000` |
| +0x18 FRG_LEN | `0x51300140`: 16-bit both sides, block request, destination fixed, 320 bytes |
| +0x1c BLK_LEN | `0x140` |
| +0x20 TRSC_LEN | bytes of this transaction, a multiple of 320 (stock asserts it) |
| +0x24 TRSF_STEP | 2 |
| +0x34, +0x38, +0x3c | 0 |
| +0x0c | clear pending |
| +0x08 CFG | \|= `0x01000001` (run) |

At the first start stock also writes 10 zero pairs into the FIFOs and sets
VBC+0x18 bits 8 and 9 (DMA requests) after each channel (`0x81808dd4`).
Stop is: channel +0x00 \|= 1, wait for bit 2, CFG &= ~1, +0x00 &= ~1
(`0x812a9b7e`).

### Codec (codec open `0x812c2cbc`, state machine table `0x819aa700`)

| Step | Write | Stock code |
|---|---|---|
| audio module | ADI `0x40608c08` \|= 0x10 | `0x81745590` |
| codec reset | ADI `0x40608c14` \|= 0x3100, then clear; `0x402e1008 = 0x80000, 0x40000`; `0x402e2008` the same; 5 ms | `0x81745514` |
| digital clock | `0x402e1000 = 0x60000` | `0x8184efd6` |
| rate | AUD+0x0c bits 3:0 = code (table below) | `0x8184f1f0` |
| digital set-up | AUD+0x14 \|= 8; +0x00 clear 7:6; +0x08 clear 10:9; +0x0c bits 9:4 = 11, 13:10 = 0; +0x10 = 0x100; +0x14 = 8 | `0x8184f09a` |
| analog on | ANA+0x18 \|= 0x4000, 0x1000, pulse 0x400, \|= 0x200, 0x100 | `0x81782b7e` ("__sprd_codec2720_ap_en 1") |
| | ANA+0x3c \|= 0x40, pulse 0x20, pulse 0x01; ANA+0x7c low byte = 0x0d | |
| | CFGA+0x38 \|= 0x10, 0x02, 0x01 | |
| | ANA+0x00 \|= 0x1000, 0x800, 0x400; clear 0x4; ANA+0x20 clear 13:12; ANA+0x00 \|= 0x2000; 5 ms | |
| all outputs off | ANA+0x2c = all gain fields 15; ANA+0x24 clear 0x2000, 1, 0x280, 0x18, 4, 2, 0x20; ANA+0x08 2:1 = 1; ANA+0x28 clear 0x80 | `0x8181511e` |
| interface clocks | ADI `0x40608c0c` \|= 3 | `0x81745568` |
| DAC on | AUD+0x38 = 0x9999; +0x3c = 1; +0x00 \|= 1, \|= 4 | `0x8184f0c8` |
| | ANA+0x18 \|= 0x200, 0x100; ANA+0x20 5:3 = 2; ANA+0x28 \|= 0x1000; CFGA+0x30 \|= 4, 0x10 | `0x8178302e` ("__sprd_codec_ap_dac 1") |
| gains | ANA+0x2c: 15:12 speaker, 11:8 earpiece, 7:4 and 3:0 headphone | `0x812c2b24` |
| mic bias off | ANA+0x04 2:0 = 2; ANA+0x00 \|= 4, clear 0x400 | `0x8178250c` |
| speaker on | ANA+0x24 \|= 0x2000, \|= 1 | `0x8178317e` ("__sprd_codec_ap_lout 1") |
| PA | ANA+0x20 2:0 = 2; ANA+0x28 \|= 0x800; ANA+0x0c clear 9:7; PA byte into ANA+0x10 / +0x14 (below); 20 ms; ANA+0x24 \|= 0x2001; 10 ms; ANA+0x28 \|= 0x40 | `0x812c3450` |
| unmute at start | AUD+0x0c \|= 0x8000, clear 0x4000 | state 13 `0x81814bb2` |

Rate codes (`0x8184f14c`): 48000 = 1, 44100 = 2, 32000 = 3, 24000 = 4,
22050 = 5, 16000 = 6, 12000 = 7, 11025 = 8, 9600 = 9, 8000 = 10.

Closing runs the same steps backwards (trace with `close`): ANA+0x28 clear
0x40, 10 ms, speaker gain 15, ANA+0x24 clear 0x2001; AUD+0x0c \|= 0x4000
and wait for the mute-done interrupt 20 (600 ms at most); DAC off; clocks
off; analog off; `0x402e2000 = 0x60000`; then the VBC close `0x81813474`.

## Not proven

- **Speaker gain.** ANA+0x2c bits 15:12 come from calibration data (codec
  ioctl 1, `0x812c3184`: level 0..3 gives 0, 5, 10, 15). Stock writes 15
  when it mutes the speaker, and for the headphone and earpiece fields 15
  is the quietest step, so the driver takes 15 as quiet and uses 5. Which
  end is loud is a guess. `echo N > /sys/devices/platform/40020000.audio/spk_gain`
  (the path may differ; `find /sys -name spk_gain`) changes it while playing.
- **Speaker PA set-up byte** (codec ioctl 8, `0x812c350c`): bits 2:0 ->
  ANA+0x14 11:9, bit 3 -> ANA+0x10 bit 7 (then bits 7:5 -> ANA+0x10 10:8),
  bit 4 -> ANA+0x14 bit 14. The phone's value is not known. The driver
  leaves these fields as the stock system set them before Linux started;
  `ums9117_audio.pa_cfg=N` on the kernel command line applies a byte.
- **One buffer for both FIFOs.** Stock keeps a buffer per channel. The
  driver points both DMA channels at the same mono buffer.
- **Re-arming from Linux's interrupt handler** is the stock scheme, but its
  latency under Linux is not measured. The FIFO holds at least 160
  samples (7 ms at 22050 Hz) between a transaction's end and the next.
- The meaning of most bits is known only by the stock function that sets
  them (names such as "lout", "ap_dac", "ap_en" are from stock log strings).

## Linux driver

`os/linux/kernel/drivers/itel/ums9117-audio.c`, compatible
`itel,ums9117-audio`, config `ITEL_UMS9117_AUDIO` (needs `SOUND`, `SND`).
One ALSA card "IT9220" with one playback PCM (`/dev/snd/pcmC0D0p`):
S16_LE, mono, the ten codec rates, periods that are multiples of 320 bytes.

- `prepare` sets up the VBC, the DMA routing and the codec, with the
  speaker on (about 50 ms of sleeps, as stock). `trigger` starts and stops
  the DMA. `close` powers everything down.
- The interrupt handler re-arms each channel for the next period and
  reports the period to ALSA. It also masks every other AP DMA channel's
  interrupt at probe, since nothing else in this Linux uses that DMA.
- A PCM, not a raw character device: the PCM core gives the buffer, the
  blocking write, the underrun handling and a device node that standard
  tools understand, for 30 KB of zImage (1 399 616 -> 1 429 544 bytes).
- No mixer controls, no capture, no headphone or earpiece route yet.
- FM radio path (2026-11-15): sysfs `fm` sets the VBC up for the Marlin2's
  digital FM input instead of the DMA and plays it on the speaker; the PCM
  is busy meanwhile. Stock sequence and test: docs/58.
- `/sys/devices/platform/.../regs` prints the codec, PMIC, APB, DMA, VBC
  registers and the interrupt counters.

## The interface

`os/linux/gui/src/audio.rs`: a sound thread mixes the shell's synthesized
sounds (one alert plus one key tone, like the simulator), doubles them
(the shell leaves headroom) and writes 480-frame periods to the PCM with
plain ioctls and `write`. `Platform::play_sound` only sends the thread a
message. It returns false when there is no PCM device, when the device
does not accept the format (checked once at start without powering the
codec), or after a failed write. The device is closed after 2 s of silence.

## Microphone (documented, not implemented)

From the `rec` trace (flags `0x30001000`):

- VBC: the same open, then +0x18 \|= 0x10, 0x20 (AD FIFOs). AD FIFOs are at
  `0x40021014` and `0x40021010`, DMA requests 32 and 31
  (`0x81813646`, `0x812a99ee`); levels in +0xec.
- Codec digital: ADC rate in AUD+0x18 bits 3:0 = rate / 4000 rounded
  (`0x8184f0f6`); AUD+0x00 \|= 2, \|= 8 (ADC left, right).
- Codec analog ("__sprd_codec_ap_adc 1", `0x81783230`): ANA+0x1c \|=
  0x8000, 0x4000, 0x2000, 0x1000, 0x80, 0x20, then pulses of 0x40 and 0x10
  (1 ms each); ANA+0x18 \|= 0x800; CFGA+0x30 \|= 8, 0x20.
- Main microphone ("__sprd_codec_ap_main_mic 1", `0x8178250c`): ANA+0x00
  clear 4, \|= 0x400 (bias); ANA+0x08 8:5 = 15; ANA+0x28 \|= 8.
- PGA gain: ANA+0x20 bits 11:9 and 8:6 (`0x81782280`), from calibration.

Missing before it can be written: the capture DMA parameters were not
traced end to end (the start `0x81809f6c` needs the buffers the upper
layer sets), and which of the two AD channels carries the main microphone.

## Phone test

1. Boot the Linux image; `dmesg | grep -i audio` should say
   "speaker PCM ready".
2. Settings > Hardware test > Sound. Listen; then
   `cat /sys/devices/platform/*audio/regs` and `tail /tmp/weaveros.log`.
3. Silent: check `irqs` in `regs` (0 = the DMA never finished a period:
   request routing or clocks), try `spk_gain` 0 and 15.
4. Distorted or wrong pitch: note it with the rate; clicks every period
   point at the re-arm gap.
