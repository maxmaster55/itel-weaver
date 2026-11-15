# 42. Sound under Linux (2026-11-13)

Status: the stock register sequences for loudspeaker playback and for
microphone recording are reconstructed, and the Linux driver implements
both (playback 2026-11-13, capture 2026-11-15). Recording has **not been
tried on a phone yet**: first image with it **8bcdc4da**
(`/sdcard/ota/user-linux-8bcdc4da.bin`, NAND write build kept); its wtui
with the Recorder backend is staged as `/sdcard/ota/wtui-3547d3eb` (the
card's `.weaveros/bin/wtui` is what runs); `wrec` is on the card.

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
nix develop .#kernel -c python3 src/re/audio_trace_emu.py dump/hello-*/kernel.bin rec close 16000
```

`rec` now also runs one capture DMA transaction per AD channel through the
stock code (`0x81808fb2(1, side, 0)`) with a test ring, and `close` the
stock record close (codec ioctl 4 off, codec close, dai close).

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
- Capture `/dev/snd/pcmC0D0c` (2026-11-15): section "Microphone" below.
- No mixer controls, no headphone or earpiece route yet.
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

## Microphone (2026-11-15)

### Stock record sequence

From the `rec close` trace (kernel dump `hello-20261106-092734`, flags
`0x30001000`: DAI table -> both AD channels, codec path "main mic"):

| Step | Write | Stock code |
|---|---|---|
| VBC | the same dai init and open as playback (clock, reset, `+0xc8`, `+0x00`, AD path `+0x80` = 0, `+0x38` &= ~0x30, `+0x3c` &= ~0x40000, AD levels `+0xec` = 80 << 9 \| 160) | `0x81809ab4`, `0x81809b18` |
| DMA routing | request 32 -> channel 2 (`0x2010207c` = 3), request 31 -> channel 3 (`0x20102078` = 4); channel `+0x0c` interrupts `0x14` | `0x812a99ee` (`_VBC_DMA_Open` `0x81809592`) |
| codec common | the same state 1 as playback (module, reset, digital set-up with DAC rate 0, "ap_en 1"), interface clocks `0x40608c0c` \|= 3 | `0x81813ed0`, `0x818143bc` |
| ADC analog ("__sprd_codec_ap_adc 1") | ANA+0x1c \|= 0x8000, 0x4000, 0x2000 (L), 0x1000 (R), 0x80 (L), 0x20 (R); pulse 0x40 (L), 1 ms, pulse 0x10 (R), 1 ms; ANA+0x18 \|= 0x800 (ADC clock); CFGA+0x30 \|= 8 (L), 0x20 (R) | `0x81783230` |
| ADC digital (state 6) | AUD+0x00 \|= 2, \|= 8 (ADC L, R); the two reset pulses again | `0x8181442c` |
| ADC rate (state 3) | AUD+0x18 bits 3:0 = round(rate / 4000) (8000 -> 2, 16000 -> 4; the ADC runs at 4000 Hz x code) | `0x8184f122`, `0x8184f0f6` |
| PGA gain | ANA+0x20 bits 11:9 (L), 8:6 (R) = calibration level & 7 | `0x812c2b24` -> `0x81782280` |
| main mic ("__sprd_codec_ap_main_mic 1", codec ioctl 4) | ANA+0x04 2:0 = 2; ANA+0x00 clear 4, \|= 0x400 (bias); ANA+0x08 8:5 = 15; ANA+0x28 \|= 8 (main mic; the aux mic uses the same bit, the headset mic bit 2) | `0x8178250c` |
| capture start | AD levels; per channel: the transaction, VBC+0x18 \|= 0x1000 / 0x2000 (AD DMA requests), \|= 0x10 / 0x20 (AD FIFOs) | `0x81809f6c`, `0x81808f14`, `0x818131b6`, `0x81813074` |

Capture transaction (`0x818136dc` -> `0x812a9c82`, channel 2 shown; 3 is
the same with `0x40021010`):

| Register | Value |
|---|---|
| +0x08 CFG | 0, then `0x3000` |
| +0x10 SRC | `0x40021014` (AD0; AD1 is `0x40021010`) |
| +0x14 DES | buffer |
| +0x18 FRG_LEN | `0x51100140`: 16-bit, block request, **source** fixed, 320 bytes |
| +0x1c BLK_LEN | `0x140` |
| +0x20 TRSC_LEN | bytes, a multiple of 320 |
| +0x24 TRSF_STEP | `0x20000` (destination +2) |
| +0x08 CFG | \|= `0x01000001` |

Stock re-arms from the DMA-done handlers `0x8180935a` (AD0) and
`0x81809384` (AD1). Close (codec ioctl 4 off, then states 5, 2, 1): main
mic off (ANA+0x04 = 2, ANA+0x00 \|= 4, clear 0x400, ANA+0x28 clear 8),
"ap_adc 0" (ANA+0x1c bits cleared in the same order, the two pulses,
ANA+0x18 clear 0x800, CFGA+0x30 clear 8, 0x20), interface clocks off,
"ap_en 0", `0x402e2000 = 0x60000`; dai close stops channels 2, 3, clears
the routing and VBC+0x18.

### Linux driver

`/dev/snd/pcmC0D0c` on the same card and PCM as the speaker: S16_LE, mono,
8000, 12000, 16000, 24000, 32000, 48000 Hz, periods of whole 320-byte
blocks (frames a multiple of 160).

- Both AD channels run, as in stock. `mic_side` (module parameter, default
  0 = AD0, request 32, stock "left") picks the one that goes to the PCM;
  the other is written to a scratch buffer.
- Playback and capture share the VBC and the codec's common part (full
  duplex): the first user powers it, the last turns it off. A key sound
  while recording only adds the DAC and speaker (the speaker path leaves
  the mic bias on while recording). The FM path and capture exclude each
  other (`EBUSY`).
- **Calls.** In a call stock's audio stack in mocord owns the codec.
  PREPARE gives `EBUSY` (dmesg "microphone busy: ...") when the VBC owner
  bits (APB +0x20 19:18, cleared = AP, stock `0x81812e50`) are set, or the
  ADC (ANA+0x1c `0xf0a0`) or the main mic switch (ANA+0x28 bit 3) is on
  while the driver's own mic part is off. `ums9117_audio.call_check=0`
  turns the check off. If the VBC owner bits are set when a recording is
  closed, the driver leaves the codec alone. A call that starts while
  recording is **not** detected (the app should stop first).
- **Restore.** When capture powers the codec it first reads every ADI
  register the driver writes (ANA 0x00..0x2c, 0x3c, 0x7c, CFGA 0x30, 0x38,
  PMIC 0x0c, 0x08 as it was before the module bit), and after the last
  user turns the codec off it writes back each one that differs (module
  enable last). The mic part also puts back its own fields (ANA+0x00
  0x404, +0x04 2:0, +0x08 8:5, +0x18 0x800, +0x1c, +0x20 11:6, +0x28
  bit 3, CFGA+0x30 0x28) when it stops while the speaker still plays.
- sysfs (`/sys/bus/platform/devices/40020000.audio/`): `mic` (reads only
  RAM: state, periods, and the peak and mean |sample| of the last period
  of **both** AD channels), `mic_gain` 0..7 (live). Do not read `regs`
  (it has frozen the phone).
- wtui Recorder (`os/linux/tui/src/apps/recorder.rs`): `AlsaMic` records
  16 kHz mono WAV through the PCM on its own thread when the device
  exists, with a level meter; "Microphone busy (call?)" on `EBUSY`.

### Not proven

1. Which AD channel carries the main microphone (stock enables both;
   `mic` shows both levels).
2. The PGA gain (calibration value; 4 is a guess; which end is loud).
3. That ANA+0x18 0x200/0x100 must stay on for the ADC when playback stops
   during a recording (kept on; stock was not traced in full duplex).
4. That the VBC owner bits are set during a call (inferred from the bit
   names and the 0x81812e50 modes 1 and 3).

### Phone test (after installing the image)

`wrec` (`os/linux/rootfs/src/wrec.c`, a static test tool on the card at
`/sdcard/.weaveros/bin/wrec`; build: `nix develop .#linux -c
armv7l-unknown-linux-gnueabihf-gcc -static -Os -o wrec
os/linux/rootfs/src/wrec.c`) records without alsa-utils and prints the
peak and mean |sample| every 250 ms.

```sh
dmesg | grep -i "PCM ready"     # ... microphone PCM ready (AD0, PGA 4)
ls /dev/snd                     # controlC0 pcmC0D0c pcmC0D0p
W=/sdcard/.weaveros/bin/wrec
$W -r 16000 -s 6 /tmp/m.wav     # quiet 2 s, then tap/speak at the mic: numbers must jump
$W -r 8000 -s 3                 # 8 kHz, levels only
D=/sys/bus/platform/devices/40020000.audio
$W -s 20 >/dev/null & sleep 3; cat $D/mic; sleep 3; cat $D/mic   # 2nd while tapping
```

- Exit 2 / "PREPARE: Device or resource busy": the call check refused
  (dmesg says why).
- Flat numbers on the PCM but `mic` shows AD1 jumping: `echo 1 >
  /sys/module/ums9117_audio/parameters/mic_side`, record again.
- Too quiet or clipping: `echo N > $D/mic_gain` (0..7) during a recording.
- Listen: play `/tmp/m.wav` on the PC (`scripts/phone-sh.py` can cat it
  base64) or copy it to `<card>/Recordings` and play it in the Recorder.
- wtui: Menu > Recorder, OK starts and stops; the meter must move.
- A key sound during a recording still plays; after recording, the next
  call's microphone still works (owner's test call).

## Phone test

1. Boot the Linux image; `dmesg | grep -i audio` should say
   "speaker PCM ready".
2. Settings > Hardware test > Sound. Listen; then
   `cat /sys/devices/platform/*audio/regs` and `tail /tmp/weaveros.log`.
3. Silent: check `irqs` in `regs` (0 = the DMA never finished a period:
   request routing or clocks), try `spk_gain` 0 and 15.
4. Distorted or wrong pitch: note it with the rate; clicks every period
   point at the re-arm gap.
