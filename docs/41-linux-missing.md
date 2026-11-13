# Linux image: what is missing and where to start (2026-11-13)

> Update (later on 2026-11-13): SD card, persistence, RTC, battery,
> flashlight, vibrator, keypad light, power off and restart are written and
> build; see docs/40 "SD card and PMIC". The sections below keep the
> original analysis.

State of `user-linux-2a007b69.bin`. On the phone it boots to the WeaverOS
interface, keys work, and the terminal works (owner, 2026-11-13). Below is
everything the interface asks the hardware for that the Linux build cannot
do yet. For each item: what it needs, what we already know, and where to
start. docs/40-linux.md has the boot chain and the build.

The Linux side of the interface is `os/linux/gui/src/main.rs`
(`impl Platform for LinuxPhone`). Every missing feature there returns
`false`, `None` or "Not in the Linux build yet". Wiring a feature in means:
1. a kernel driver (or a userspace one) gives a Linux interface;
2. that `LinuxPhone` method uses it.

## Quick reference

| Feature | Possible on Linux? | Size | Start from |
|---|---|---|---|
| Animation hitch | yes | small | below |
| SD card | **written** (ums9117-mmc.c), not phone-tested | done | docs/40 |
| Persistence (prefs, files, contacts) | **written**: /sdcard/.weaveros | done | docs/40 |
| Clock that survives reboot (RTC) | **written** (ums9117-pmic.c) | done | docs/40 |
| Battery level and charging | **written** (ums9117-pmic.c) | done | docs/40 |
| Vibration, keypad light, flashlight | **written** (ums9117-pmic.c) | done | docs/40 |
| Backlight and brightness, screen off | yes | small | stock LCD code |
| USB (serial console, network over USB) | yes | medium to large | docs/38 |
| Power off and restart | **written** (ums9117-pmic.c) | done | docs/40 |
| Sound and microphone | speaker written, untested; microphone open | medium | docs/42 |
| Wi-Fi and Bluetooth | research | very large | WCN core |
| Calls, SMS, mobile data | **no, not under Linux** | out of reach | see below |
| More RAM (22 MB now) | yes | medium | docs/40 |

## Animation hitch

The owner saw the boot animation stop for a split second while it plays.
Not measured yet. Suspects, in the order I would check them:

1. **The keypad poll's ADI busy-wait.** `ums9117-keypad.c` reads the red
   key over ADI every 20 ms. Each failed read can spin up to 5 x 5 ms, and
   the CPU is single-core. Check it with
   `dmesg | grep -i keypad`: the line "keypad ready (N ADI timeouts)" or
   "ADI not answering" tells you.
2. **The panel push.** The LCD thread (`ums9117-lcd.c`, `ulcd_thread`)
   pushes the whole 150 KB frame and sleeps 20 ms between checks. A push
   that times out costs 150 ms. Run
   `cat /sys/bus/platform/devices/20800000.lcd/stats` before and after the
   animation; a growing `timeouts` count is the sign.
3. **Kernel messages.** `getty-loop` sets `dmesg -n 1` before starting the
   interface, but the `itellcd` console still pushes frames synchronously.
   Try `loglevel=1` on the command line (`os/linux/loader`, bootargs).
4. **The frame loop.** `main.rs` waits up to 250 ms when the shell says
   nothing is moving (same as the bare-metal build). If an animation starts
   on its own without a key, its first frame can be up to 250 ms late.
   Waiting 1000/fps when not asleep is the quick test.

A cheap first step: log every frame that took more than 50 ms, with a
timestamp, to stderr (it goes to `/tmp/weaveros.log`).

## SD card and persistence

Today `/sdcard` and `/root/weaveros.prefs` live in RAM and are lost at
power off.

- Controller: SDIO0 at `0x20300000`, SPI 57. The register layout in
  `os/vendor/fpdoom/ums9117/sdio.c` is the Spreadtrum "R11" SDHCI:
  32-bit block count at 0x00, block size at 0x04, and so on. Mainline
  `drivers/mmc/host/sdhci-sprd.c` (`sprd,sdhci-r11`) drives that layout.
- The mainline driver wants these clocks: `sdio`, `enable`, and optionally
  `2x_enable`. Use `fixed-clock` nodes, with 26 MHz for `sdio`. It has
  `SDHCI_QUIRK_BROKEN_CARD_DETECTION`, so the card is polled. Add
  `bus-width = <4>; no-1-8-v; no-sdio; no-mmc;`.
- Set-up the stock kernel has probably already done (repeat it if the card
  does not answer). From fpdoom's `sdio_init`:
  1. AHB enable: `0x20e01000 = 0x80`.
  2. Pins: `0x402a0120..` = 0, `0x402a0520..` = `0x100080`, last one
     `0x180000`.
  3. SD power over ADI: clear bit 0 of `0x40608d00` and of `0x40608d0c`.
  4. Base clock select: `0x2150006c`, low 3 bits = 1 (26 MHz).

  The loader (`os/linux/loader/loader.c`) already does ADI writes for the
  watchdog, so it can do this before Linux starts.
- Kernel config: `MMC`, `MMC_BLOCK`, `MMC_SDHCI`, `MMC_SDHCI_PLTFM`,
  `MMC_SDHCI_SPRD` (needs `COMPILE_TEST`), `VFAT_FS`, `EXFAT_FS`,
  `NLS_CODEPAGE_437`, `NLS_ISO8859_1`, `MSDOS_PARTITION`, `EFI_PARTITION`
  (GPT cards, see docs/30).
- Then in `getty-loop` or `init`: mount `/dev/mmcblk0p1` (or
  `/dev/mmcblk0`) on `/sdcard`, falling back to tmpfs. Start the interface
  with `--prefs /sdcard/.weaveros/prefs`.
- Contacts are kept in memory in `LinuxPhone`. Save them to
  `/sdcard/.weaveros/contacts` the same way as prefs.
- Do not write the phone's internal flash: AGENTS.md forbids touching
  BOOT0, BOOT1 and KernelImg, and the other partitions are untested.

## RTC, battery, vibration, keypad light

These are all in the PMIC behind the ADI bus, at
`0x40608000 + the offset Linux uses`. The register maps are in docs/30
(RTC, ADC, charger bit) and docs/36 (vibrator, keypad light).

Two ways to drive them:

- **Mainline stack.** `spi-sprd-adi.c` is the ADI bus, `sprd-sc27xx-spi.c`
  the PMIC, then `rtc-sc27xx`, `sc27xx_adc`, `sc27xx-vibra`. Its PMIC MFD
  only knows sc2730 and sc2731, and the ADI driver only knows sc9860, sc9863
  and ums512. Which PMIC this phone has is not proven: the RTC offsets match
  `rtc-sc27xx.c`.
- **Small own driver.** Recommended first. `ums9117-keypad.c` already has
  working `adi_read` and `adi_write`. Move them into a shared helper and
  add:
  - an RTC driver (`rtc_class_ops` read/set_time; the epoch question is in
    docs/30);
  - a `power_supply` for the battery (ADC channel 5, the calibration
    formula from docs/30, charger present at `0x40608e14` bit 3);
  - an input FF or LED device for the vibrator and keypad light.

  Then `LinuxPhone::battery`, `vibrate`, `set_key_light` and `wall` read
  `/sys/class/power_supply`, `/sys/class/leds` and `/dev/rtc0`.

## Backlight, brightness, screen off

`ulcd_blank` does nothing, so the backlight stays as the stock kernel left
it, and the interface's sleep only draws black. The stock backlight
register is not traced yet. Find the stock set-brightness function the same
way docs/36 found the keypad light. Then add a `backlight_device` to
`ums9117-lcd.c`, and have `set_brightness` in `main.rs` write
`/sys/class/backlight/*/brightness`.

## USB

Written on 2026-11-13, not phone-tested: `ums9117-musb.c` with `g_cdc`
(serial console and network), see docs/40 "USB device port". The notes
below are the starting point it was written from.

The MUSB controller is at `0x20200000`, OTG on SPI 55. docs/38 has what
the WeaverOS-only build learned: reading DEVCTL with no cable probably
crashed the 2026-11-11 images, so check the clock gate first. In mainline,
`musb` has no Unisoc glue; an own glue (`musb_platform_ops`) plus the PHY
power bits is needed. Payoff: a USB serial console (`g_serial`) and USB
networking (`g_ether`). Then the PC is a real terminal, and the phone can
get internet through the PC.

## Power off and restart

The interface already asks the platform: `power_off` and `restart` in
`main.rs` return false. Restart: arm the AP watchdog (`0x40310000`, the
loader stops it, so the registers are known) with a short timeout. Power
off: the PMIC power-down bit (not traced; stock `POWER_PowerOff`). Register
both with the kernel's `register_restart_handler` and `pm_power_off`, so
`reboot` and `poweroff` work from the terminal too.

## Sound and microphone

The PMIC audio codec, the VBC (voice band codec) and DMA. docs/39 drove
them through the stock audio service, which does not exist under Linux.
docs/42 has the stock register sequence, the ALSA driver written from it
(`ums9117-audio.c`, loudspeaker playback) and the interface's sound output.
Not yet played on a phone. Open: the microphone, headphone and earpiece
routes, a volume control.

## Wi-Fi and Bluetooth

These run on a separate Cortex-M4 core (the `WCNCODE` partition, docs/01).
The stock AP kernel talks to it over SIPC (shared memory and mailbox). The
Bluetooth host stack and the Wi-Fi control code are in the stock AP kernel,
which Linux replaces. Linux would need:

1. the M4 firmware to keep running after the hand-off, or a way to start it
   again;
2. a SIPC and mailbox driver (mainline has `sprd-mailbox`; Unisoc's
   out-of-tree `sipc`, `sbuf` and `sblock` drivers are on GitHub in their
   Android kernel trees, see the `ums9117-public-references` notes);
3. the protocol the M4 firmware speaks, which comes from the stock
   kernel's WCN code.

docs/01 lists Wi-Fi as a hotspot feature; whether the chip can join a
network as a client is not known yet. This is research: weeks, with no
guarantee.

## Calls, SMS, mobile data: not possible under Linux

docs/29 (and the memory note `calls-sms-radio-stack`) found that the whole
2G/3G/4G protocol stack runs inside the stock AP KernelImg on ThreadX. The
DSPs only do the physical layer, and there is no separate modem core
speaking AT commands. Linux replaces that kernel, so the stack is gone.
Porting it is not realistic.

The routes that keep calls:

- **Hosted WeaverOS** (docs/27 to docs/39). The stock kernel stays, and
  WeaverOS runs on top. Calls, SMS, mobile data, sound and SD are coded
  there; the last images crashed on 2026-11-11, and the cause is open
  (docs/38, USB poll suspect).
- **Dual-boot by key.** Keep stock for calls and Linux for everything
  else, chosen at boot. `launch.c` could pick on a held key.

## More RAM

Linux only uses `0x81000000..0x82600000` (22 MB) of 64 MB, because the
modem side's RAM is not mapped out (docs/40). Under Linux the stock radio
stack is dead anyway (see above). So the next step is to find which DRAM
the DSPs and the M4 still use: watch which areas change over time. Then
hand the rest to Linux in `it9220.dts` and the loader.
