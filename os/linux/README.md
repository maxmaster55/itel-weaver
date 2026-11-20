# Linux for the itel IT9220

Linux 6.12 on the Unisoc UMS9117, started from the WeaverOS launcher in the
UserImg partition. The stock kernel's boot partitions are never changed.
Design and hardware facts: [docs/linux.md](../../docs/linux.md). All
docs by topic: [docs/README.md](../../docs/README.md).

## Quick start

1. **Build** (needs Nix; uses the pinned flake):

       nix develop .#linux -c scripts/build-linux.sh      # -> out/user-linux.bin + card files

   Other builds: `scripts/build-mocord.sh` (modem stack), `scripts/build-wsay.sh`
   (speech), `scripts/build-tools.sh` (card tools, see below),
   `scripts/linux-rt-tree.sh` (the PREEMPT_RT kernel tree the build uses).

2. **Install**, UserImg only (never BOOT0, BOOT1, KernelImg or NV):
   - USB download mode: `scripts/userimg-write.sh out/user-linux.bin` (you
     type the image's sha256). Only the owner runs this.
   - Without USB, on the running phone (docs/boot-flash-recovery.md): copy the image to
     `/sdcard/ota/`, then

         echo 1 > /sys/module/ums9117_nand/parameters/allow_write
         wota write /sdcard/ota/user-linux.bin <sha256>
         echo 0 > /sys/module/ums9117_nand/parameters/allow_write
         wota verify /sdcard/ota/user-linux.bin      # then reboot

   - Card files (the modem stack, tools, apps: too big for the image) go to
     `/sdcard/.weaveros/`: `scripts/modem-install.sh`, `scripts/phone-tools-push.sh`,
     `scripts/phone-push.py`.

3. **First boot**: the launcher draws the boot picture, Linux starts, init
   mounts the card, starts `phoned` (the modem) and `wtui` (the interface).
   Calls and mobile data need the card files from step 2 and a SIM.
   The OS select app switches to the stock OS; dialling `*#932837#` in stock comes back (docs/boot-flash-recovery.md).

4. **Shell access**: plug in USB. The phone is `192.168.7.2` (usb0), your PC
   `192.168.7.1`. Run commands with `scripts/phone-sh.py 'uname -a'`, copy
   files with `scripts/phone-push.py`. Several agents share one phone, so
   always wrap them: `scripts/with-phone.sh scripts/phone-sh.py '...'`. Or
   open the Terminal app in wtui, or set USB mode `keyboard`.

5. **Logs** (in RAM, gone at reboot; copy them off first):

   | File | Is |
   | --- | --- |
   | `/tmp/phoned.log` | the modem supervisor: starts, restarts, data watcher |
   | `/tmp/mocord.log` | the stock modem stack's own output (asserts, registration) |
   | `/tmp/wtui.log` | the interface (panics, errors) |
   | `/sdcard/.weaveros/log/phoned.log` | phoned's long-term copy on the card |
   | `dmesg` | the kernel and the board drivers |

6. **Is it healthy?** `phoned status`, `atc AT+CREG?`, `atc '!calls'`;
   overnight: `scripts/soak.sh`. SD card went read-only: `scripts/fixcard.sh`.

## Layout

| Path | What |
| --- | --- |
| `loader/` | UserImg launcher: takes over from the stock kernel, sets up the panel, boots Linux |
| `kernel/drivers/itel/` | the board drivers; per-driver notes in its [README](kernel/drivers/itel/README.md) |
| `rootfs/` | init, getty-loop, profile, `net`, `usbmode`, `wtui-launch`; `src/` holds the C tools |
| `modem/` | `phoned`, the modem service, and remote-link helpers ([README](modem/README.md)) |
| `tui/` | `wtui`, the phone interface (Rust, framebuffer, Rune design) |
| `wapps/` | WeaverOS apps as wasm, run inside wtui ([README](wapps/README.md)) |
| `gui/` | the older framebuffer GUI (`ui=gui` on the kernel command line); wtui is the default |
| `rootfs/src/wtui/` | the first C version of wtui; kept as a small fallback and test bed |

## Drivers (`kernel/drivers/itel/`)

Device nodes and how to test each one: [drivers/itel/README.md](kernel/drivers/itel/README.md).

| Driver | Gives you | Status | Doc |
| --- | --- | --- | --- |
| `ums9117-lcd.c` | `/dev/fb0`, ST7789 240x320 | works | 40 |
| `ums9117-keypad.c` | `/dev/input/event0`, keypad + red key | works | 40 |
| `ums9117-mmc.c` | `mmcblk0`, microSD | works | 40 |
| `ums9117-musb.c` | USB device port (network, serial, HID gadgets) | works | 40, 45, 38 |
| `ums9117-pmic.c` | RTC, battery/charger, flash + keypad LEDs, headset jack and button, poweroff/reboot, watchdog | works (no vibration motor fitted) | 30, 36, 40, 64 |
| `ums9117-audio.c` | ALSA card "IT9220": speaker, microphone, headphone route, FM path | works | 42, 64 |
| `ums9117-irqfwd.c` | `/dev/mocirq`, modem interrupts to mocord | works | 47, 48 |
| `ums9117-gsmdsp.c` | `/dev/gsmdsp`, GSM DSP firmware and queues | works (used by mocord) | 44, 46 |
| `ums9117-wcn.c` | `/dev/wcn`, raw access to the Wi-Fi/BT/FM chip | works: firmware load and handshake; Wi-Fi network through `wcnd` (TAP); no kernel BT stack yet | 61, 63 |
| `ums9117-nand.c` | `/dev/userimg`, read and rewrite UserImg only (OTA) | works: verify MATCH, writes checked against the stock BCH parity; writes need `allow_write=1` | 62 |

Headers: `ums9117-adi.h` (ADI bus helpers), `ums9117-gsmdsp.h`,
`ums9117-gsmdsp-seq.h`, `ums9117-nand-seq.h`, `ums9117-nand-uapi.h`,
`ums9117-wcn-uapi.h` (shared with `rootfs/src`).

## Programs

### Phone side, in the image or on the card (`rootfs/src`, `modem/`)

| Program | Source | Does | Doc |
| --- | --- | --- | --- |
| `mocord` | `rootfs/src/mocord.c` (+ `mocord_at.h`, `mocord_trace.h`) | runs the stock MOCOR modem stack (GSM/GPRS/SMS/calls, dual SIM) as a Linux process; AT on TCP 4750 | 47, 48, 50, 69 |
| `mocord_at_test` | `rootfs/src/mocord_at_test.c` | PC test of who gets stock's AT answers (`scripts/test-mocord-at.sh`) | 50 |
| `phoned` | `modem/phoned` | starts mocord, restarts it, watches and re-attaches mobile data, SIM 2 | 54, 69 |
| `atc` | `rootfs/src/atc.c` | AT commands and mocord `!` commands from the shell | 50 |
| `gsmdspd` | `rootfs/src/gsmdspd.c` | GSM DSP and memory access (bring-up; also needed beside mocord) | 44 |
| `wtui` | `tui/` | the phone interface: calls, messages, terminal with T9, apps | 67 |
| `t9keys` | `rootfs/src/t9keys.c` | keypad typing on the plain Linux console | 40 |
| `wsay` | `rootfs/src/wsay.c` | text to speech into a call | 59 |
| `wrec` | `rootfs/src/wrec.c` | record from the microphone, print levels | 42 |
| `wcnd` | `rootfs/src/wcnd.c` (+ `wcn-crypto.h`) | Wi-Fi daemon: TAP `wlan0`, scan/connect (open, WPA2-PSK), udhcpc, Wi-Fi-first routes | 63 |
| `wcnctl` | `rootfs/src/wcnctl.c` | Wi-Fi/BT/FM chip: `power cycle`, `probe`, `fm open/tune`, `bt reset`, `info`, `dump` | 61, 58 |
| `wota` | `rootfs/src/wota.c` | updates without USB: `wota write IMAGE SHA256` (only changed blocks), `verify`, `rawcheck`, `info` | 62 |
| `net`, `usbmode` | `rootfs/net`, `rootfs/usbmode` | `net up/status/probe/time`; `usbmode net/charge/files/keyboard/...` | 40 |
| `lte-test.sh` | `modem/lte-test.sh` | one LTE-mode run of the stock stack (experiment, run by `scripts/phone-lte-test.sh`) | 55 |
| `remote-link.sh`, `tailscale.sh` | `modem/` | reverse SSH tunnel to a relay over mobile data (`scripts/phone-remote.sh`); Tailscale (too big: starves mocord, do not use) | 40 |

### Modem commands (`atc`, TCP 4750)

Plain AT commands, and mocord's live `!` commands. The ones for dual SIM
(docs/modem.md):

| Command | Does |
| --- | --- |
| `!sim:N` | this connection's AT commands go to SIM N (0 = SIM 1, 1 = SIM 2); each connection starts on SIM 1. `atc '!sim:1' 'AT+CPIN?' 'AT+CREG?'` |
| `!datasim:N` | SIM that carries mobile data (`mdm0` uplink). phoned sets it from `DATASIM=` in `modem.conf` |

Other `!` commands (`!calls`, `!get`, `!set`, `!call`, ...) are listed in the header of
`rootfs/src/mocord.c`. `phoned sim2 [on]` shows or starts SIM 2.

### Tools on the SD card (`/sdcard/.weaveros/tools`, docs/phone-agent.md)

Static armv7 musl builds from nixpkgs, nothing in the UserImg (it is full).
`scripts/build-tools.sh` builds them (`PUSH=1` also installs); install with
`scripts/with-phone.sh scripts/phone-tools-push.sh`. `os/tools/phone-tools/env.sh`
sets PATH and the CA bundle (`source /sdcard/.weaveros/tools/env`).

| Tool | For |
| --- | --- |
| `busybox-full` | all the applets the image's busybox lacks |
| `jq`, `sqlite3`, `curl`, `rsync`, `socat`, `file`, `bc` | data, network, files |
| `lua`, `nano`, `tmux`, `htop`, `strace` | scripting and debugging |
| `sox`, `lame` | audio conversion (docs/ui-and-apps.md) |
| `unzip`, `xz` | archives |

### Agent access (docs/phone-agent.md)

wtui's devlink server (`src/devlink.rs`, `devsvc.rs`, `devapi/`) lets a
computer or a cloud agent push apps, press keys and take screenshots.
`POST /run` (`src/devrun.rs`) runs one tool from the list above or a busybox
applet, with no shell, a 20 s limit, a 64 KB output cap and a deny list
(flash, raw memory, radio, reboot, `wota`, the phone itself). It is off
until the owner turns on Settings > Developer > "Agent: run tools". Client
side: `os/tools/devlink-mcp/devlink_mcp.py` (MCP server),
`os/tools/phone-agent/` (cloud routine), `scripts/wapp-new.sh`,
`wapp-build.sh`, `wapp-push.sh`, `phone-agent-deliver.sh`.

### wtui apps (`tui/src/apps`)

Home, All apps, Menu, Dial, Call, Call settings, Call log, Contacts,
Messages, SIM cards (dual SIM, docs/modem.md), SIM tools (STK, docs/modem.md), Music,
Audiobooks (docs/ui-and-apps.md, books in `/sdcard/Audiobooks`), Radio (FM, docs/linux.md),
Recorder, Files (+ viewers), Reader, Browser, Notes, Calendar, Clock, World
clock, Calculator, Units, Games, Torch, Wi-Fi, Mobile data, USB (HID),
Notifications, Lock, Power, OS select (docs/boot-flash-recovery.md), Appearance (Rune design,
docs/ui-and-apps.md), App permissions, Wapps (wasm apps), Agent (docs/phone-agent.md), Terminal,
Settings (incl. Developer). Docs: 67 for the look, 65 for in-call screens.

## PC helpers (`scripts/`)

| Script | Does |
| --- | --- |
| `soak.sh` | overnight health check, one log line every 10 min |
| `fixcard.sh` | repair the SD card's FAT after it went read-only (runs on the phone) |
| `fetch-audiobook.sh`, `convert-audiobook.sh` | download and convert an audiobook to `/sdcard/Audiobooks/<title>/book.mp3` (docs/ui-and-apps.md) |
| `wtui-pc.sh`, `wtui-shot.py` | run wtui on the PC with fake devices and screenshot screens (docs/ui-and-apps.md) |
| `phone-screenshot.py` | screenshot of the real phone's LCD |
| `with-phone.sh`, `phone-sh.py`, `phone-push.py`, `phone-at.py` | the phone lock, shell, file copy, AT over USB |
| `phone-notify.sh`, `alert-flash.sh` | the phone calls the owner; a loud alert on the PC |

## Typing

- In wtui's Terminal, `#` switches between T9 (with suggestions from commands, files and history), multi-tap and digits. `*` gives symbols. The left soft key (Quick) lists recent commands and saved ones from `/sdcard/.weaveros/term_snippets.txt`: OK puts one on the line to edit, green runs it.
- From a computer: `scripts/phone-sh.py` over USB, or set USB mode to `keyboard` so the phone types into the computer.

## Safety

Never write BOOT0, BOOT1, KernelImg or NV. Some register reads freeze the
phone (docs/linux.md and the project notes). The NAND driver can only ever write
UserImg, and only in a build with `CONFIG_ITEL_UMS9117_NAND_WRITE`. Use
`poweroff -f`, not `reboot -f`, while the modem is up (a slow reboot stalls mocord and the GSM side asserts).
