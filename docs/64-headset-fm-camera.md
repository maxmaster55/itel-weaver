# 64. Headset jack, headphone output, FM sound check, camera, other hardware

Status 2026-11-15. Kernel: `ums9117-pmic.c` (jack), `ums9117-audio.c`
(route, headphone, FM recording). wtui: `src/headset.rs`, status bar,
Music/FM follow the jack. Apps: `dev_headset_i32` (perm `audio`), SDK
`weaver_phone::headset`, devlink `GET /headset`.

**Not run on the phone yet:** the owner held all OTAs and reboots when this
was written, so the kernel side (jack, headphone, FM recording) is built
but untested, and wtui without that kernel only shows nothing (no
`headset` file: the jack code stays idle). First steps after the OTA:
"Phone test" below, and the FM recording check. Image built from this
tree: `/mnt/data/agent-scratch/hw/user-linux-1ab140e1.bin` (sha256
1ab140e1a82ab96334beed915bc6cc5a26c3487ab2bf7868e118597e423f9db4); rebuild
from the branch head before flashing so other agents' kernel work is in.

FM recording check (after the OTA, headset in as the antenna):

```sh
wcnctl fm play 100.6          # a strong local station
wrec -r 48000 -s 10 /sdcard/fm.wav   # levels must move with the audio
cat /sys/bus/platform/devices/40020000.audio/mic   # "source FM input"
wcnctl fm stop
```

Then on the PC: `python3 scripts/wavstat.py fm.wav`: silence or
a constant = the chip-to-VBC link carries nothing (pins or the chip's
audio output not set up); flat spectrum = noise; speech/music shows energy
variation and low spectral flatness, and the right pitch tells the rate.

## Headset jack

Stock (`dump/hello-20261106-092734/kernel.bin`):

- `_GPIO_HeadsetDetectIntHandler_GPIO` (0x80eb5018) asks the product GPIO
  table for id **0x11**; the button handler `GPIO_HeadsetButtonIntHandler`
  (0x80eb5128) for id **0x12**. The table (ROM 0x8194c510, 16-byte records
  `{id, type, valid level, number, callback}`, copied to RAM 0x81ce5b58 by
  id): `0x11 = {type 3, level 1, number 12}`, `0x12 = {type 3, level 1,
  number 3}`.
- Type 3 is the **PMIC EIC** (getter 0x80eb4ccc -> 0x80f3f5f2 ->
  0x80f511c0). Its base is in RAM 0x81c36af0 = **0x40608280** (scatter
  data, `src/re/scatter.py`), the Linux sc27xx-eic layout: data +0x00, data
  mask +0x04, IEV +0x14, IE +0x18, MIS +0x20, IC +0x24, TRIG +0x28,
  debounce +0x40 + 4n. A read sets the mask bit and reads the data bit
  (0x80f51234, 0x80f513da). The EIC init (0x80f5136e) enables the module
  and its clock: 0x40608c08 and 0x40608c10 bit 3.
- So: **jack = PMIC EIC 12, button = PMIC EIC 3, both active high.** Stock
  also measures the headset type (3/4 pole) with the ADC and the codec's
  head-detect block (`_sprd_codec_headset_detect_reg_init`, ANA +0x34..+0x3c,
  "HEADSET_4POLE_NORMAL", ...); Linux does not.

Linux (`ums9117-pmic.c`): a 150 ms poll of the EIC data register (one ADI
read). The jack must read the same twice (300 ms); the button counts 1 s
after plug-in, and a button held 5 s is taken as a 3-pole plug (that
contact tied) and ignored until the next plug-in. Reported as

- input device "itel headset": `SW_HEADPHONE_INSERT`, `KEY_MEDIA`;
- sysfs `/sys/bus/platform/devices/40600000.pmic/headset`:
  `plugged button presses raw[ nomic]`, e.g. `1 0 3 0x1000`; poll() wakes
  on plug/unplug, and the device sends a KOBJ_CHANGE uevent.

## Headphone output

`ums9117-audio.c`, sysfs `/sys/bus/platform/devices/40020000.audio/route`:
`speaker` (default) or `headphone`, for the PCM and the FM path, switched
at once while something plays. `hp_gain` (0..15, default 8; 15 is stock's
mute value, so taken as quiet; not proven) sets ANA_CDC4 7:0.

The sequence is stock route 4 (`audio_trace_emu.py ... hp 48000 close -r`):
"__sprd_codec_ap_hp 1" (0x817830ac: ANA_CDC2 bits 0x10, 0x8, 0x4, pulse
0x400/0x100, then 0x200, 0x80, 0x1000, 0x800; ANA_CDC3 0x200, 0x100), the
"hp_depop_en" pulses, then the depop start 0x8178286a: outputs off, fast
charge (0x817827dc: ANA+0x64 bit 13, a pulse of ANA+0x5c bit 0, 65 ms), DC
calibration (ANA+0x4c = 0xffff, +0x54 = 0x4cd8, +0x58 = 0x2e6c, +0x5c =
0xa820, ANA+0x64 = 0xe000, wait for ANA+0x64 bits 12 and 10, 20 x 15 ms),
output capacitor charge (0x817829f8: bit 10, then +0x64 bits 8, 7, 6, 9,
wait for bits 5 and 4, 30 x 20 ms), the output registers back. Off is
"__sprd_codec_ap_hp 0". The speaker stays muted while the headphone plays.
dmesg prints `headphone on (DC calibration N ms, depop M ms)`; a timeout
there means the analog part did not answer as stock expects.

wtui (`src/headset.rs`, polled every 250 ms): plug-in sets the route to the
headphone ("Headset in" toast), pull-out back to the speaker and pauses
music; the button plays/pauses music; a headphones icon in the status bar;
the FM radio shows "plug in the headset: it is the antenna" when it is out.
Ringtones follow the route too (stock plays them on both; not done).

## FM sound without ears

Stock's FM **recording** device `ARMVB_FMAd_Play` (UserImg 0x88682f10)
opens the audio device with **0x30000080**. Traced (`audio_trace_emu.py
fmrec`): the VBC set-up and the AD DMA are exactly the microphone's
(0x30001000), and **no codec input is opened**. So with the FM path on, the
VBC's AD FIFOs carry the radio itself. Linux now allows that: while sysfs
`fm` is on, opening the capture PCM records the FM input (`mic` shows
"source FM input"). `wrec -r 48000 -s 10 /sdcard/fm.wav` gives a WAV of
what the radio sends, which can be checked for structure (and the DAC rate:
a WAV recorded at the VBC rate with the right pitch tells the rate).

## Camera

The phone has a camera stack in stock: `dcamera_app.c`, `DCAMERA_*`,
`ISP_*`, `_DcamEnable`, and five sensor drivers, probed in turn at start
(`Sensor_Init`, "the index of sensor"): **BF30A2, BF3903, GC0310, GC032A,
GC6133** (VGA/QVGA parts typical of feature phones; GC6133/BF30A2 are SPI
sensors, GC0310/GC032A parallel/SPI). Which one is fitted is not known: stock
keeps the identified index (`Sensor_SetIdentifiedState`), and nothing
under Linux has talked to it. The torch is the PMIC flash LED (docs/10).

What a minimal capture needs under Linux, none of which exists yet:

1. Sensor power: the PMIC camera LDOs (CAMA/CAMD/CAMIO) and the sensor's
   PWDN/RESET (stock product GPIO ids for the sensor; not mapped).
2. MCLK from the camera clock (DCAM/CCIR clock block on the AP APB).
3. SCCB/I2C to read the chip id (BF: 0x6e/0xdc, GC: 0x42/0x21 class
   addresses) - the AP I2C controller has no Linux driver here; bit-banged
   GPIO is an option if the pins are known.
4. Frame capture: the DCAM/CCIR (or SPI-sensor) interface into memory,
   YUV422 -> RGB565 for preview, JPEG in software for /sdcard/DCIM.
5. A Camera app and `dev_camera_*` with a prompted `camera` permission.

Estimate: identifying the sensor (power + clock + I2C id read, from stock's
`Sensor_Init` sequence traced in the emulator like audio) is 1-2 sessions;
a working preview through DCAM 3-5 more; snapshot + app 1 more. Not started
in this session: the jack, headphone and FM checks came first.

## Other hardware

| Part | Under Linux |
| --- | --- |
| Vibration motor | yes: PMIC VIBR (`leds/vibrator`, docs/36); stock analog device 3 |
| Keypad light | yes: `leds/white:kbd_backlight`; stock analog device 2 |
| LCD backlight | yes: PMIC WLED 0x40608180; stock analog device 0 |
| Torch (camera flash) | yes: `leds/white:flash`; stock analog device 5 |
| Notification LED | none: the product table's callback ids are backlight, keypad light, vibrator, torch, the speaker PA and two callbacks without a function |
| Proximity / light / motion sensors | none in stock (no driver strings) |
| Side keys | all keys are the matrix keypad (`ums9117-keypad.c`) |
| Headset 3/4-pole type, mic on the headset | not done (stock ADC + codec head-detect block) |
| Camera | not done (above) |

## Phone test for the owner

1. Plug in the headset: within half a second a headphones icon appears in
   the status bar and "Headset in" shows. `cat
   /sys/bus/platform/devices/40600000.pmic/headset` starts with `1`.
2. Menu > FM radio: the hint says "playing on the headset"; after the first
   start (~12 s) a station plays **in the headset**. Left/right tune.
3. Pull the headset out: the icon goes, the radio moves to the speaker (and
   loses its antenna: noise), music would pause.
4. Press the headset button while music plays: it pauses / resumes.
5. Too loud or too quiet in the ears: `echo 4 > .../40020000.audio/hp_gain`
   (lower = louder is a guess; 15 = mute). Report which value is right.
6. No sound in the headset: `cat .../40020000.audio/route` and `dmesg |
   grep headphone` (the DC calibration line), and send both.
