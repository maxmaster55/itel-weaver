# Linux for the itel IT9220

Linux 6.12 on the Unisoc UMS9117, started from the WeaverOS launcher in the
UserImg partition. The stock kernel's boot partitions are never changed.
Design and hardware facts: [docs/40-linux.md](../../docs/40-linux.md).

## Build and install

    nix develop .#linux -c scripts/build-linux.sh      # -> out/user-linux.bin + card files
    scripts/userimg-write.sh out/user-linux.bin        # USB download mode, UserImg only

Or without USB, on the running phone (docs/62): copy the image to
`/sdcard/ota/`, then

    echo 1 > /sys/module/ums9117_nand/parameters/allow_write
    wota write /sdcard/ota/user-linux.bin <sha256>
    echo 0 > /sys/module/ums9117_nand/parameters/allow_write
    wota verify /sdcard/ota/user-linux.bin              # then reboot

Card files (tools too big for the image) go to `/sdcard/.weaveros/` with
`scripts/phone-push.py`. Shell access: `scripts/phone-sh.py` over the USB
network (192.168.7.2), always through `scripts/with-phone.sh`.

## Layout

| Path | What |
| --- | --- |
| `loader/` | UserImg launcher: takes over from the stock kernel, sets up the panel, boots Linux |
| `kernel/drivers/itel/` | the board drivers (table below), Kconfig, Makefile |
| `rootfs/` | init, profile, network and USB mode scripts; `src/` holds the C tools |
| `modem/` | `phoned`, the modem service (starts and watches mocord) |
| `tui/` | `wtui`, the phone interface (Rust, framebuffer) |
| `wapps/` | WeaverOS apps as wasm, run inside wtui |

## Drivers (`kernel/drivers/itel/`)

| Driver | Gives you | Status | Doc |
| --- | --- | --- | --- |
| `ums9117-lcd.c` | `/dev/fb0`, ST7789 240x320 | works | 40 |
| `ums9117-keypad.c` | `/dev/input/event0`, keypad + red key | works | 40 |
| `ums9117-mmc.c` | `mmcblk0`, microSD | works | 40 |
| `ums9117-musb.c` | USB device port (network, serial, HID gadgets) | works | 40, 45 |
| `ums9117-pmic.c` | RTC, battery/charger, flash + keypad LEDs, poweroff/reboot, watchdog | works (no vibration motor fitted) | 40 |
| `ums9117-audio.c` | ALSA card "IT9220", speaker playback | works | 42 |
| `ums9117-irqfwd.c` | `/dev/mocirq`, modem interrupts to mocord | works | 47, 48 |
| `ums9117-gsmdsp.c` | `/dev/gsmdsp`, GSM DSP firmware and queues | works (bring-up tool) | 44, 46 |
| `ums9117-wcn.c` | `/dev/wcn`, raw access to the Wi-Fi/BT/FM chip | works: firmware load and handshake; BT, FM and Wi-Fi answer commands (via `wcnctl`); no Wi-Fi/BT network interface yet | 61 |
| `ums9117-nand.c` | `/dev/userimg`, read and rewrite UserImg only (OTA) | works: verify MATCH, writes checked against the stock BCH parity; writes need `allow_write=1` | 62 |

## Programs

| Program | Source | Does |
| --- | --- | --- |
| `mocord` | `rootfs/src/mocord.c` | runs the stock MOCOR modem stack (GSM/GPRS/SMS/calls) as a Linux process |
| `phoned` | `modem/phoned` | starts mocord, restarts it, brings up data |
| `atc` | `rootfs/src/atc.c` | AT commands and mocord `!` commands from the shell |
| `wtui` | `tui/` | the phone interface: calls, messages, terminal with T9, apps |
| `t9keys` | `rootfs/src/t9keys.c` | keypad typing on the plain Linux console |
| `wsay` | `rootfs/src/wsay.c` | text to speech into a call (docs/59) |
| `wcnd` | `rootfs/src/wcnd.c` | Wi-Fi daemon: TAP `wlan0`, scan/connect (open, WPA2-PSK), udhcpc, Wi-Fi-first routes; wtui Settings > Wi-Fi (docs/63) |
| `wcnctl` | `rootfs/src/wcnctl.c` | Wi-Fi/BT/FM chip: `power cycle`, `probe`, `fm open/tune`, `bt reset`, `info`, `dump` |
| `wota` | `rootfs/src/wota.c` | updates without USB: `wota write IMAGE SHA256` (only changed blocks), `verify`, `rawcheck`, `info` |
| `gsmdspd` | `rootfs/src/gsmdspd.c` | GSM DSP and memory access from the PC (bring-up) |

## Typing

- In wtui's Terminal, `#` switches between T9 (with suggestions from commands, files and history), multi-tap and digits. `*` gives symbols. The left soft key (Quick) lists recent commands and saved ones from `/sdcard/.weaveros/term_snippets.txt`: OK puts one on the line to edit, green runs it.
- From a computer: `scripts/phone-sh.py` over USB, or set USB mode to `keyboard` so the phone types into the computer.

## Safety

Never write BOOT0, BOOT1, KernelImg or NV. Some register reads freeze the
phone (docs/41 and the project notes). The NAND driver can only ever write
UserImg, and only in a build with `CONFIG_ITEL_UMS9117_NAND_WRITE`.
