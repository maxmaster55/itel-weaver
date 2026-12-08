# Board drivers for the itel IT9220 (UMS9117)

Out-of-tree drivers for Linux 6.12, one file per block. `scripts/build-linux.sh`
copies them into the kernel tree (`Kconfig` adds the `ITEL_UMS9117_*` options,
`Makefile` builds them). Header files (`*-uapi.h`, `*-seq.h`, `ums9117-adi.h`)
are shared register tables and user-space structs, not drivers.

Test everything over the USB shell (`scripts/with-phone.sh scripts/phone-sh.py '...'`).
Some register reads freeze the phone before the radio is on: see "Safety" in
`os/linux/README.md` before adding a read.

| Driver | Kconfig | Device node / interface | How to test | Doc |
| --- | --- | --- | --- | --- |
| `ums9117-lcd.c` | (board) | `/dev/fb0`, 240x320 RGB565, ST7789 on SPI1. Param `reinit=1` resets the panel itself | `cat /dev/urandom > /dev/fb0` shows noise | 40 |
| `ums9117-keypad.c` | (board) | `/dev/input/event0` keypad and red (power) key. Param `debug` | `cat /dev/input/event0 \| hexdump` while pressing keys | 40 |
| `ums9117-mmc.c` | `_MMC` | `/dev/mmcblk0`, microSD on SDIO0. Params `max_khz`, `bus_width`, `debug` | `mount \| grep sdcard`; `ls /sdcard` | 40 |
| `ums9117-musb.c` | `_MUSB` | USB device port: gadgets via configfs (network, serial, HID). Param `tail_mode` | plug in; `usbmode` (rootfs) then `ip addr show usb0` | 40, 45, 38 |
| `ums9117-pmic.c` | `_PMIC` | `rtc0`, `power_supply/battery` and `charger`, LEDs `white:flash`, `white:kbd_backlight`, `vibrator`, headset input and sysfs, poweroff, reboot, watchdog | `cat /sys/class/power_supply/battery/capacity`; `hwclock -r`; `echo 1 > /sys/class/leds/white:flash/brightness` | 30, 36, 40, 64 |
| `ums9117-audio.c` | `_AUDIO` | ALSA card "IT9220": playback `pcmC0D0p`, microphone `pcmC0D0c`, sysfs `route` (speaker or headphone). Params `spk_gain`, `pa_cfg`, `fm_rate` | `wsay` or play a raw file to `/dev/snd/pcmC0D0p`; `wrec -s 3` shows levels | 42, 64 |
| `ums9117-gsmdsp.c` | `_GSMDSP` | `/dev/gsmdsp`: GSM DSP firmware load, queues, mailbox. No policy; mocord drives it | `gsmdspd` (rootfs/src) from the PC; normally started with `phoned` | 44, 46 |
| `ums9117-irqfwd.c` | (with gsmdsp) | `/dev/mocirq`: hands modem interrupt lines to the mocord process (signal + read + unmask) | `phoned status` shows mocord up; `grep mocirq /proc/interrupts` | 47, 48 |
| `ums9117-wcn.c` | `_WCN` | `/dev/wcn`: raw access to the Marlin2 Wi-Fi/BT/FM chip on SDIO1 (firmware load, handshake). Param `start` | `wcnctl power cycle`, `wcnctl probe`, `wcnctl info` | 61, 63, 58 |
| `ums9117-nand.c` | `_NAND` (`_NAND_WRITE` for writes) | `/dev/userimg`: read and rewrite UserImg only. Param `allow_write` (default 0) | `wota verify /sdcard/ota/user-linux.bin` (read only); `wota info` | 62 |

Notes:

- **Wi-Fi network** is not in the kernel: `wcnd` (rootfs/src) makes a TAP
  interface `wlan0` on top of `/dev/wcn` (docs/connectivity.md).
- **Calls, SMS, mobile data** have no kernel driver of their own: they run
  in `mocord` on top of `gsmdsp` and `mocirq` (see `os/linux/modem/README.md`).
- **Vibration motor**: the PMIC driver has a `vibrator` LED, but this phone
  has no motor fitted (docs/device.md).
- The NAND driver can only ever write UserImg, and only when built with
  `CONFIG_ITEL_UMS9117_NAND_WRITE` and loaded with `allow_write=1`.
- Never read the ADI window, `0xE0020000`, or `0xE0101xxx`/`0xD15E` before the
  radio is powered on: the phone freezes (docs/linux.md).
