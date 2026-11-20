# Linux on the phone

The current path: Linux 6.12 started from the UserImg launcher. Drivers, audio, FM, terminal.

## Contents

- [Linux on the IT9220 (2026-11-13)](#40-linux)
- [Linux image: what is missing and where to start (2026-11-13)](#41-linux-missing)
- [Linux readiness — 2026-11-13](#47-linux-readiness)
- [Sound under Linux (2026-11-13)](#42-linux-audio)
- [FM radio under Linux](#58-fm-radio)
- [Typing in the Terminal (2026-11-18)](#70-terminal-typing)
- [Could Linux run on the IT9220? (feasibility, 2026-11-07)](#26-linux-feasibility)

<a id="40-linux"></a>

## Linux on the IT9220 (2026-11-13)

The owner asked for Linux on the phone. This replaces the desk study in
docs/linux.md with hardware facts taken from the stock firmware and a first
bootable image. Nothing here has run on the phone yet.

### Verdict

Linux fits. The AP is a single Cortex-A7 with an MMU (normal ARMv7 Linux, not
uClinux), the interrupt controller is a plain ARM GICv2, and the system timer
is the Unisoc timer block that mainline already drives (`timer-sprd.c`). The
two phone-specific pieces, the LCD and the keypad, are small drivers ported
from code that already works on the phone (WeaverOS). Like the WeaverOS-only
build, Linux runs alone after the stock kernel has set up the hardware, so
there are no calls, SMS or mobile data in it.

### Hardware facts (from the stock KernelImg)

Source: `KernelImg` from the stock .pac (`Itel_IT9220_UMS9117_LS2404_EG_20240919_FSPD.zip`),
file offset 0 = VA `0x80E65E00`. The initialised RAM is lzdec2-compressed:
scatter table at file `0xbcb560`, `0x81a59254` -> `0x81c20000`, length
`0x6e8e0` (same decoder as docs/history.md's `src/re/scatter.py`).

| Thing | Value | Evidence |
|---|---|---|
| Interrupt controller | GICv2, GICD `0x12001000`, GICC `0x12002000` | `gic_phy.c`: base word `0x81c222d4` = `0x12000000` (+0x1000/+0x2000); enable writes GICD+0x100 bit n+32; crash-dump register list at `0x81a913c4` has `0x12002000/4` |
| GIC set-up by stock | targets, level/edge, priority 0xa0, all disabled, no IGROUPR writes | init at `0x80eab942` (same as Linux's `gic_dist_init`) |
| IRQ names | SPI table at `0x81c222dc`, 128 x 28 bytes | see below |
| AP timer | `0x40220000` (SPI 29), `0x40220020` (SPI 118) | timer_phy struct at `0x81c25930`; register use LOAD lo/hi 0/4, CTL 0x10, INT 0x14, shadow 0x18 = Linux `sprd,sc9860-timer` |
| 1 kHz counter | `0x4023000c` (AP syst, SPI 31) | fpdoom `sys_timer_ms` |
| Generic timer | never used by stock (no CNTFRQ/CNTPCT access anywhere) | instruction scan of KernelImg, BOOT0/1, TF_LOAD, FDL1/2 |
| Keypad map | u16[64] at file `0xaeb940` (VA `0x81951740`), index col*8+row | same table fphelper_t117 extracts |
| Stock AP RAM | code `0x80E66000..~0x81A92000`, page pool `0x81B00000` (1 MB), data `0x81C20000`, bss to `0x826B7340`; also zeroes `0x80000000+128K` and `0x83FE0000+128K` | scatter table zero entries |

Useful SPIs: UART1 3, SPI0 7, SPI1 8, I2C0 11, I2C1 12, UART2 17, UART0 18,
LCDC 19, AUD 20, ADI 25, AON_TMR 28, AP_TMR0 29, AP_SYST 31, GPIO 35, KPD 36,
EIC 37, ANA 38, DMA 50, OTG 55, SDIO0 57, SDIO1 58, NANDC 59, MBOX_TAR_AP 69,
AP_TMR1..4 118..121, AP_WDG 123, CA7_WDG 124. The A7's timer outputs are also
wired as SPIs (NCNTVIRQ 102, NCNTPNSIRQ 110, NCNTPSIRQ 114).

### How it boots

```
stock BOOT0/BOOT1/KernelImg (unchanged)
  -> UserImg launcher (os/userimg/src/launch.c, same as WeaverOS-only, docs/boot-flash-recovery.md)
     copies the embedded image to 0x81000000, MMU/caches off, jumps to +0x200
  -> os/linux/loader
     1 stops the PMIC and AP watchdogs
     2 resets and sets up the panel (lcd_own.c path), shows a boot screen
     3 measures the AP timer and the A7 generic timer against the 1 kHz counter,
       picks it9220-sprd.dtb (preferred) or it9220-arch.dtb, writes the rate
     4 copies zImage to 0x81c00000 and the tree to 0x82500000
     5 waits for the last LCD frame, jumps (r0 = 0, r1 = ~0, r2 = tree)
  -> zImage decompressor: AUTO_ZRELADDR gives 0x80000000, which is not in the
     tree's memory, so fdt_check_mem_start moves the kernel to 0x81008000
  -> Linux 6.12: GIC, sprd timer, ums9117-lcd (fbcon, Tux), ums9117-keypad
  -> /init (busybox) -> getty-loop: /bin/weaveros (the WeaverOS interface),
     and from its Power page > Terminal, t9keys + a shell on tty1
```

### The interface (os/linux/gui)

`/bin/weaveros` is the phone shell (os/shell, the same code as the
simulator and the bare-metal builds) as a static armhf Linux program. It
writes changed rows to `/dev/fb0` (the LCD driver pushes on write), grabs
`/dev/input/event0` and maps the keypad driver's keys back to shell keys,
and sets tty1 to KD_GRAPHICS so fbcon stays quiet. Files are under
`/sdcard` (RAM, seeded from os/sim/sdcard), prefs in `/root/weaveros.prefs`
(RAM). The clock starts at the build time (no RTC driver). No calls, sound,
media or battery yet: those Platform calls say "not in this build".

Power page (hold red in an app, or Settings > Power) > Terminal ends the
program (`Platform::open_terminal`, offered only after
`wp_shell::set_has_terminal(true)`); getty-loop then starts t9keys and the
shell, and `exit` comes back. `gui=0` on the kernel command line skips the
interface. Its stderr goes to `/tmp/weaveros.log`.

PC check: `python3 src/re/linux_gui_check.py <weaveros> OUT [--qemu
qemu-arm-static]` drives it with fake key events against a plain-file
screen (home, apps, Power, Terminal).

Linux gets only `0x81000000..0x82600000` (22 MB), the RAM the stock AP kernel
used for itself. The modem side keeps running after the hand-off and its RAM
is not mapped out yet, so the rest stays untouched until we know more.

The loader's boot screen numbers its steps. If the phone stops on
"5 starting Linux", the kernel hung before its framebuffer came up (most
likely the timer or the GIC); the screen shows which timer and rate it chose.

### Backlight, screen off and the animation hitch

**Backlight register** (stock `kernel.bin`, VA = `0x80E65E00` + file offset;
the analog-device table at `0x81c221d8` lists them as "LCMBackLight" index 0
and "LCMBrightness duty" index 1). The SC2720 white LED block, PMIC offsets
`0x180..0x1cc`, ADI alias `0x40608000 + offset`:

| Stock function | Does |
|---|---|
| `0x80f470fe` LCMBackLight(on) | on: OR `0x3000`, `3`, `0x30`, `0x300` into `0x40608180`; off: clear bit 12 |
| `0x80f471b2` is-on | reads `0x40608180` bit 12 (literal `0x80f47320`); fpdoom `is_whtled_on()` does the same |
| `0x80f4700c` LCMBrightness(duty 0..255) | bits 5:0 of `0x1b8 0x1bc 0x1c0 0x1c4` := `0x2d`, then `(duty << 8) \| 0xff` into `0x188 0x198 0x1a8 0x1cc`; duty 0 only clears bit 12 of `0x180` |

`ums9117-lcd.c` registers backlight device `ums9117-bl` (max 255) that
does exactly that through `ums9117-adi.h`; a failed ADI read writes
nothing. The registers are not touched at boot (the loader's state stays
until the first write). `ulcd_blank` stops the refresh thread while blanked
and pushes the current frame on unblank; the backlight core's fb-blank
notifier turns the light off and on. In `os/linux/gui` `set_brightness(pct)`
writes `/sys/class/backlight/*/brightness` (percent of `max_brightness`, at
least 1 unless 0), and the shell already calls `set_brightness(0)` when it
sleeps and the saved level on wake. With no backlight device it does nothing
(as before).

**Untested on the phone:** all of it. Check `cat /sys/class/backlight/*/max_brightness`,
then `echo 0 > .../brightness` (screen should go dark) and `echo 255`.
Open questions: whether the low duty values (1..10) are visible at all, and
whether the dimmest sensible level is much above 1.

**Animation hitch.** `main.rs` now logs to stderr (`/tmp/weaveros.log`)
"slow frame at T ms" (shell frame plus fb write over 50 ms) and "late frame"
(animation frame that came 50 ms later than asked). Read by code, not
measured: the keypad's ADI busy-wait only costs time when reads fail, and it
disables the red key after 5 failures in a row, so it cannot cause repeated
hitches on a healthy bus; the LCD thread sleeps while the DMA runs and only
waits in a spinlock for register writes. The idle 250 ms poll can delay the
first frame of an animation that starts without a key. No change made to
either; run the animation and read the log first.

### Pieces

| Path | What |
|---|---|
| `os/linux/kernel/it9220.dts` | device tree (built twice: `-DTIMER_SPRD`, `-DTIMER_ARCH`) |
| `os/linux/kernel/itel.config` | config fragment over `allnoconfig` |
| `os/linux/kernel/drivers/itel/ums9117-lcd.c` | backlight class device `ums9117-bl` (PMIC white LED, see "Backlight") and real `fb_blank`; fbdev: dma-coherent RGB565 buffer pushed by a kthread when fbcon draws (and every 200 ms for mmap users); sets the panel up itself if the loader's marker is missing; `/sys/bus/platform/devices/20800000.lcd/stats` |
| `os/linux/kernel/drivers/itel/ums9117-adi.h` | shared polled ADI helper (read/write/update) used by the LCD backlight; same file the keypad/PMIC work uses |
| `os/linux/kernel/drivers/itel/ums9117-audio.c` | ALSA PCM for the loudspeaker: VBC, AP DMA, SC2720 codec (docs/linux.md; untested on the phone) |
| `os/linux/kernel/drivers/itel/ums9117-keypad.c` | polled input device (20 ms), stock keymap, red key via EIC over ADI |
| `os/linux/kernel/drivers/itel/ums9117-mmc.c` | microSD on SDIO0: own R11 SDHCI host (fpdoom `sdio.c` sequence), polled, SDMA via a 64 KiB bounce buffer |
| `os/linux/kernel/drivers/itel/ums9117-pmic.c` | SC2720 PMIC: rtc0, battery + charger supplies, LEDs `white:flash` / `white:kbd_backlight` / `vibrator`, power off, restart |
| `os/linux/kernel/drivers/itel/ums9117-musb.c` | USB device port: glue for mainline `musb-hdrc` (clock, reset, PHY, `vddusb`), PIO; with `g_cdc` gives `ttyGS0` and `usb0` |
| `os/linux/kernel/drivers/itel/ums9117-adi.h` | shared polled ADI read/write (mmc and pmic; the keypad keeps its own copy) |
| `os/linux/loader/` | the loader above |
| `os/linux/rootfs/` | `/init`, `getty-loop` (interface then shell), `info`, motd, applet list, `src/t9keys.c` |
| `os/linux/gui/` | the WeaverOS interface as a Linux program (above) |
| `scripts/build-linux.sh` | builds everything into `user-linux.bin` |
| `src/re/linux_loader_emu.py` | Unicorn check of the loader, and with `--decompress` of the zImage decompressor |

### Keys (t9keys)

| Key | Does |
|---|---|
| 2..9, 0, 1 | multi-tap letters (`1` = `. , - / _ : = ~`), hold for the digit |
| `*` | multi-tap symbols `* \| > & ; $ " ' ( ) < ! ? # % + @ \ [ ] { } ^ \` ,` |
| `#` | mode abc -> ABC -> 123 (badge in the top-right corner) |
| OK | Enter |
| left soft / right soft | Backspace / Space |
| green | Tab (completion) |
| red | Ctrl-C |
| arrows | arrows (up/down = history) |

### Build

```sh
nix build --inputs-from . nixpkgs#gcc-arm-embedded --print-out-paths   # loader + launcher
apt install gcc-arm-linux-gnueabihf flex bison bc libssl-dev libelf-dev device-tree-compiler cpio
rustup target add armv7-unknown-linux-gnueabihf                          # the interface
# busybox: Ubuntu busybox-static_*_armhf.deb, usr/bin/busybox -> tools/busybox-armhf
ARM_EABI=<that path>/bin scripts/build-linux.sh
python3 src/re/userimg_launch_emu.py "$OUT/launcher.bin" "$OUT/linux-ram.bin"   # launcher hand-off
python3 src/re/linux_loader_emu.py "$OUT" --decompress                           # loader + decompressor
```

The loader image must start with `DHTB`: `launch.c` refuses anything else
and lets stock boot. The first image (`7ae83290`) did not, and the phone
booted stock (2026-11-13).

QEMU check of kernel + userland (same config plus `ARCH_VIRT` and PL011):
boots to the shell with `tty=ttyAMA0` on the command line, which moves the
shell to the serial port.

### Not done yet / next

- Phone test of the first image.
- Phone test of the SD card and PMIC drivers (below).
- Backlight control and screen off (stock register not traced yet).
- Phone test of the USB device port (below): the PC's terminal and network.
- More RAM once the modem's region is known; or stop the modem.
- Radio is out of reach without the stock kernel (docs/linux.md).

### SD card and PMIC (2026-11-13, not phone-tested)

**microSD** (`ums9117-mmc.c`, `mmc@20300000`). Probe repeats fpdoom
`sdio_init`: AHB enable `0x20e01000 = 0x80` + reset, pins
`0x402a0120..`/`0x402a0520..0x402a0534`, SD power over ADI (bit 0 of
`0x40608d00`/`0x40608d0c` cleared), 26 MHz base (`0x2150006c`). Commands are
fpdoom's `tr_mode` encoding; no IRQ, a workqueue polls. Over fpdoom it adds
multi-block (CMD18/25 + CMD12), the 4 KiB SDMA restart, inhibit waits,
CMD/DATA resets after errors, and the longest data timeout (the R11 counts SD
clocks; 8 was ~80 ms at 26 MHz). Actual SD clock is base / (2 * div): about
203 kHz, 13 MHz, 26 MHz. Card detect is polled (broken, as in fpdoom).
Fallbacks like `storage.c`: `ums9117_mmc.max_khz=12000`,
`ums9117_mmc.bus_width=1`; `ums9117_mmc.debug=1` logs every command.

`init` waits up to 5 s for `/dev/mmcblk0`, mounts p1 (or the whole disk)
on `/sdcard` (vfat `flush`, else exFAT) over the RAM seed and writes the
result to `/run/sdcard` and the kernel log. With a card, getty-loop starts
the interface with `--prefs /sdcard/.weaveros/prefs.txt` (the bare-metal
build's path) and `--contacts /sdcard/.weaveros/contacts.vcf`; both are
written atomically (temp file, fsync, rename).

**PMIC** (`ums9117-pmic.c`, `pmic@40600000`), sequences from os/phone:
- rtc0: counters at `0x40608200..`, local time like stock; epoch picked from
  1980/1970/2000 by plausibility (as os/phone), writes keep it.
  `RTC_HCTOSYS` is off: the interface reads `/dev/rtc0`, sets the kernel
  clock to RTC - time zone, and writes the RTC when the user sets the time.
- `battery` (capacity, voltage_now, status) from ADC channel 5 with the
  efuse block 0x12 calibration, os/phone's curve; `charger` online from
  `0x40608e14` bit 3. A bad ADC reading gives no capacity (shell shows "--").
- LEDs: `white:flash` (0/1), `white:kbd_backlight` (0..15), `vibrator`
  (0..7, auto-off after `vibra_max_ms`, 5 s).
- Power off: the end of stock `POWER_PowerOff` (`sub_8107a326`): ADI
  `0x40608c20 |= 1`. Restart: fpdoom `sys_wdg_reset` (PMIC watchdog, 0.5 s).
  The interface calls `reboot(2)` after `sync`.

Sizes: zImage (no initramfs) 1.19 MB before, 1.38 MB with SD, 1.40 MB with
the PMIC. Built against 6.12.16 with `W=1`: no warnings in `drivers/itel`.

First phone checks: `dmesg | grep -i "mmc\|sdcard\|PMIC"`, `cat /run/sdcard`,
`cat /sys/class/power_supply/battery/voltage_now`, `hwclock -r -u` (shows
the RTC's local time), `echo 1 > /sys/class/leds/white:flash/brightness`.

### USB device port (2026-11-13, not phone-tested)

`ums9117-musb.c` (`usb@20200000`, compatible `itel,ums9117-musb`) is a glue
driver for the mainline Mentor core driver (`drivers/usb/musb`, device mode
only, `MUSB_PIO_ONLY`). The gadget is the built-in `g_cdc`: one USB device
(`0525:a4aa`) with a serial port (CDC ACM, `/dev/ttyGS0`) and a network link
(CDC ECM, `usb0`).

**Read from the stock KernelImg** (file offset 0 = VA `0x80E65E00`):

| Step | Stock code |
|---|---|
| Plug-in entry: IRQ 55 off, bring-up, IRQ 55 on | `sub_80f416f8` (`811eab88(0x37)` / `811eab84(0x37)`) |
| AHB_EB bit 4 on: `0x20e01000 = 0x10`, wait 10 | `sub_80f4f082(1)`, called at `0x80f4f09e` |
| AHB_RST bits 4..6: `0x20e01004 = 0x70`, wait 10, `0x20e02004 = 0x70` | `0x80f4f0a8..0x80f4f0b6` |
| `0x402e10b0 = 0x800` (AON APB enable 2, bit 11) | `0x80f4f0b8` |
| `0x40431024 = 0x200`, `0x40431018 = 0x08000000` | `0x80f4f0c4..0x80f4f0ca` |
| `0x20e03024 \|= 0x01400000`, `0x20e03028 \|= 0x60000000`, `0x20e03030 = 0x17c0` (16 bit) | `0x80f4f0cc..0x80f4f0e2` |
| PHY out of power-down: `0x402e2024 = 0x30000`, `0x403e2010 = 1` | `sub_80f4f068(0)` |
| wait 5, `vddusb` off, wait 10, `vddusb` on | `sub_80f4f0ec`; `sub_80f4f048(n)` calls the regulator off/on (`0x8107a2c0`/`0x8107a25e`) with id 11 |
| `vddusb` = ADI `0x40608d30` bit 0 (set = off) | name table at `0x81079fb8`, regulator table at `0x81c36c84` (entry 9) |
| `POWER = 0x60`, `INTRUSBE = 0xf7`, `INTRTXE = 1` | `sub_80f4f058` |
| Unplug: PHY power-down, `INTRUSBE = 0`, clock off, `vddusb` off | `sub_80f40e82`; `sub_80f40146` also clears the `0x20e03024/28` bits |
| Endpoint set-up: FIFO size 512 (`TXFIFOSZ = 6`), TX at n * 1024, RX at n * 1024 + 512, endpoints up to 11, flat registers `0x100 + 16n` | `sub_80f40954` |
| EP0 data read by hand, one byte at a time from `0x20200020` | `sub_80f4090a` |
| Interrupt handler reads `INTRUSB & 0xf7`, `INTRTX`, then the DMA channels | `sub_80f40db6` |

The driver repeats the bring-up up to the `vddusb` step in probe, then the
musb core writes the last row itself when the gadget connects. It reads
AHB_EB back and refuses to start the core if bit 4 is clear, and it only
gates the clock after the `musb-hdrc` device is removed, so no MUSB register
is touched with the clock off (docs/boot-flash-recovery.md). The clock, PHY and `vddusb` stay on
while the driver is bound, cable or not.

**Guessed or chosen, not from stock:**
- The waits are taken as milliseconds (stock calls `0x8151ca76` with 10, 10,
  5, 10). One more 10 ms wait after `vddusb` on is ours.
- The register names for `0x20e03024/28/30` (OTG PHY tune/test, OTG control)
  and `0x402e0024`/`0x402e00b0` come from other Unisoc chips of this family.
  The blocks at `0x40430000` and `0x403e0000` have no name; only the values
  are known.
- **PIO on the bulk endpoints.** Stock moves bulk data with Unisoc's own DMA
  (`0x20201be0 + channel * 32`) and only uses the FIFO by hand on EP0. The
  driver reads and writes every FIFO byte by byte (the width stock uses).
  This is the main risk, the same one docs/boot-flash-recovery.md lists.
- `ram_bits = 13` (32 KiB FIFO RAM) and 16 endpoints: stock's highest FIFO
  ends at `0x5840`, so there is at least that much. The table uses
  endpoints 1..4, 512 bytes each way, packed from offset 64 (4.2 KiB).
- Dynamic FIFOs are forced on without asking CONFIGDATA, because stock
  programs the sizes itself.
- The handler only passes suspend, resume, reset, SOF and disconnect to the
  core, so it can never start a host session.
- Whether the PHY reports VBUS without more set-up (stock writes nothing to
  DEVCTL either), and whether a disconnect interrupt comes on unplug.
- Power: nothing is switched off when the cable is out. The cable bit
  (ADI `0x40608e14` bit 3) is only printed at boot.

**Userland** (`os/linux/rootfs/init`): a shell loop on `/dev/ttyGS0`, and
`usb0` gets `192.168.7.2/24` with `telnetd` (root shell, no password; only
the cable reaches it).

**Test from a PC (Linux)** with the phone booted into the Linux image and
the cable in:

```sh
lsusb -d 0525:a4aa                 # "Linux-USB CDC Composite Gadget"
sudo dmesg | tail                  # cdc_acm ttyACM0, cdc_ether usb0/enx...
picocom /dev/ttyACM0               # press Enter: it9220 shell (any baud rate)
sudo ip addr add 192.168.7.1/24 dev <new interface>; sudo ip link set <new interface> up
ping 192.168.7.2; telnet 192.168.7.2
```

The interface's MAC address is random on each boot. Windows has no CDC ECM
driver; the serial port works there (usbser).

On the phone: `dmesg | grep -i "musb\|usb\|g_cdc"`. The glue prints
`cable in/out (PMIC ...)` (or `cable state unknown`) and `MUSB on: AHB_EB ..., POWER ..., DEVCTL ...`.
If the phone hangs or resets while starting Linux with this driver, the
bring-up is wrong for a cold controller: remove the `usb@20200000` node to
get the old behaviour back. If the PC sees the device but the shell or
ping stalls, bulk PIO is the suspect.

Sizes: zImage (no initramfs) 1.40 MB before, 1.43 MB with MUSB + serial
only, 1.62 MB with `g_cdc` and the IPv4 stack (`CONFIG_INET`, which is
most of the growth). Built against 6.12.16 with `W=1`: no warnings in
`drivers/itel`. Checked by build and by reading the code against stock and
`os/usbdbg/usbdbg_musb.c` only: there is no MUSB model in the QEMU `virt`
machine.

### Internet over the USB cable (2026-11-13, not phone-tested)

The quickest way online: the PC shares its connection through the cable.
Wi-Fi and mobile data are separate work, see docs/connectivity.md.

```
phone usb0 192.168.7.2  <-- USB (CDC ECM) -->  PC 192.168.7.1  -- NAT -->  internet
```

**Phone side** (`os/linux/rootfs/net`, started by `init` as `net up`):

| Command | Does |
|---|---|
| `net up` | address on `usb0`, default route through the PC, `/etc/resolv.conf` |
| `net status` | address, gateway, name servers, then the checks below, then a name lookup |
| `net probe` | one line: `online`, or `offline: <why>` (cable out, PC silent, PC not sharing) |
| `net time` | sets the kernel clock (UTC) from a web server's `Date:` line |

Settings are in `/etc/net.conf` (`os/linux/rootfs/net.conf`): `USB_IP`,
`GATEWAY`, `DNS`, `PROBE`, `TIME_URL`. A file `/sdcard/.weaveros/net.conf` on
the memory card overrides them without a rebuild. The default name servers
are the PC first (`192.168.7.1`), then `1.1.1.1` and `8.8.8.8`.

**PC side** (`scripts/usb-share-internet.sh`):

```sh
scripts/usb-share-internet.sh             # prints what it would do, changes nothing
sudo scripts/usb-share-internet.sh up     # do it
sudo scripts/usb-share-internet.sh down   # undo it
scripts/usb-share-internet.sh status
```

`up` finds the phone's interface by its USB ID (`0525:a4aa`), gives it
`192.168.7.1/24`, turns on IPv4 forwarding, adds a NAT rule to the PC's
default-route interface and two forwarding rules, and redirects DNS
questions the phone sends to `192.168.7.1` to the PC's own resolver (the
first non-loopback `nameserver`, else `1.1.1.1`). It uses `iptables`
(this NixOS PC has `iptables` 1.8 on nf_tables and no `nft` command). Every
rule carries the comment `weaveros-usb`; `down` removes those rules, puts
`ip_forward` back to the saved value and removes the address. Nothing
survives a reboot. Overrides: `PHONE_IF`, `WAN_IF`, `DNS_TO` (`none` skips
the DNS redirect).

**In the interface** (`os/linux/gui/src/net.rs`): Settings, Internet shows
"USB internet" with the link state, and its two tests fetch
`http://example.com/` and the https hub. Settings, About shows an
"Internet" line (online, offline and why, or checking). The link is only
called online after `net probe` reached an internet address; the cable
alone is not enough. Requests run through busybox `wget` on a thread.

https: busybox's TLS (`ssl_client`) does not check certificates at all
("TLS certificate validation not implemented" is in the binary). So an
https request is refused until the user accepts "go on without checking
the certificate", and the answer is then marked "Certificate NOT
verified". Its TLS is also small (TLS 1.2, few ciphers), so some sites
will refuse it. A real TLS library is the fix; it is not in this image.

**Checked on the PC:** `sh os/linux/rootfs/net-test.sh` (the script with
stand-in `ifconfig`, `route`, `ping`, `wget`); the share script's dry run
against a made-up sysfs tree and against this PC (plan, `down` with and
without the saved state, refusal without root); 9 tests in `net.rs` with
stand-in `net` and `wget` programs. The share script was never run for
real.

**Not checked, needs the phone:** that busybox's resolver reads
`resolv.conf` as expected (it is a static glibc build), that `usb0`'s
`carrier` file follows the cable, the NAT rules on the owner's PC (a
distribution firewall may also need the phone's interface trusted;
NetworkManager may try DHCP on the new interface and should be told to
leave it alone), and `date -D` in this busybox build.

Test order: `sudo scripts/usb-share-internet.sh up` on the PC, then on the
phone `net status` (expect `online` and `names: ok`), `wget -O- http://example.com/`,
`net time`, and Settings, Internet in the interface.

### Device log

- 2026-11-13 `7ae83290`: booted stock (no DHTB header, see above).
- 2026-11-13 `1963049f`: boots to the shell on the phone. Keys all wrong: the
  keypad reports the transposed position (row * 8 + col) of the stock
  table's index; fixed in the keypad driver (`stock_key`). Key debugging:
  `echo 1 > /sys/module/ums9117_keypad/parameters/debug`, then `dmesg`.
- 2026-11-13 `bc9c8797`: keypad fix. `2a007b69`: WeaverOS interface on
  Linux (os/linux/gui), terminal from Power. Both untested on the phone.
- 2026-11-13: with the phone plugged in, the PC lists USB `0525:a4aa`
  "Linux 6.12.16-itel with musb-hdrc", a `cdc_ether` interface with carrier
  and `/dev/ttyACM0`. So the USB device port enumerates on the real phone.
  Seen from the PC's sysfs only; nothing was sent to the phone.

<a id="41-linux-missing"></a>

## Linux image: what is missing and where to start (2026-11-13)

> Update (later on 2026-11-13): SD card, persistence, RTC, battery,
> flashlight, vibrator, keypad light, power off and restart are written and
> build; see docs/linux.md "SD card and PMIC". The sections below keep the
> original analysis.

State of `user-linux-2a007b69.bin`. On the phone it boots to the WeaverOS
interface, keys work, and the terminal works (owner, 2026-11-13). Below is
everything the interface asks the hardware for that the Linux build cannot
do yet. For each item: what it needs, what we already know, and where to
start. docs/linux.md has the boot chain and the build.

The Linux side of the interface is `os/linux/gui/src/main.rs`
(`impl Platform for LinuxPhone`). Every missing feature there returns
`false`, `None` or "Not in the Linux build yet". Wiring a feature in means:
1. a kernel driver (or a userspace one) gives a Linux interface;
2. that `LinuxPhone` method uses it.

### Quick reference

| Feature | Possible on Linux? | Size | Start from |
|---|---|---|---|
| Animation hitch | yes | small | below |
| SD card | **written** (ums9117-mmc.c), not phone-tested | done | docs/linux.md |
| Persistence (prefs, files, contacts) | **written**: /sdcard/.weaveros | done | docs/linux.md |
| Clock that survives reboot (RTC) | **written** (ums9117-pmic.c) | done | docs/linux.md |
| Battery level and charging | **written** (ums9117-pmic.c) | done | docs/linux.md |
| Vibration, keypad light, flashlight | **written** (ums9117-pmic.c) | done | docs/linux.md |
| Backlight and brightness, screen off | yes | small | stock LCD code |
| USB (serial console, network over USB) | yes | medium to large | docs/boot-flash-recovery.md |
| Power off and restart | **written** (ums9117-pmic.c) | done | docs/linux.md |
| Sound and microphone | speaker written, untested; microphone open | medium | docs/linux.md |
| Wi-Fi and Bluetooth | stage 1 written (docs/connectivity.md) | large | Marlin2 on SDIO1 |
| Calls, SMS, mobile data | **no, not under Linux** | out of reach | see below |
| More RAM (22 MB now) | yes | medium | docs/linux.md |

### Animation hitch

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

### SD card and persistence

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
  (GPT cards, see docs/device.md).
- Then in `getty-loop` or `init`: mount `/dev/mmcblk0p1` (or
  `/dev/mmcblk0`) on `/sdcard`, falling back to tmpfs. Start the interface
  with `--prefs /sdcard/.weaveros/prefs`.
- Contacts are kept in memory in `LinuxPhone`. Save them to
  `/sdcard/.weaveros/contacts` the same way as prefs.
- Do not write the phone's internal flash: AGENTS.md forbids touching
  BOOT0, BOOT1 and KernelImg, and the other partitions are untested.

### RTC, battery, vibration, keypad light

These are all in the PMIC behind the ADI bus, at
`0x40608000 + the offset Linux uses`. The register maps are in docs/device.md
(RTC, ADC, charger bit) and docs/device.md (vibrator, keypad light).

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
    docs/device.md);
  - a `power_supply` for the battery (ADC channel 5, the calibration
    formula from docs/device.md, charger present at `0x40608e14` bit 3);
  - an input FF or LED device for the vibrator and keypad light.

  Then `LinuxPhone::battery`, `vibrate`, `set_key_light` and `wall` read
  `/sys/class/power_supply`, `/sys/class/leds` and `/dev/rtc0`.

### Backlight, brightness, screen off

`ulcd_blank` does nothing, so the backlight stays as the stock kernel left
it, and the interface's sleep only draws black. The stock backlight
register is not traced yet. Find the stock set-brightness function the same
way docs/device.md found the keypad light. Then add a `backlight_device` to
`ums9117-lcd.c`, and have `set_brightness` in `main.rs` write
`/sys/class/backlight/*/brightness`.

### USB

Written on 2026-11-13, not phone-tested: `ums9117-musb.c` with `g_cdc`
(serial console and network), see docs/linux.md "USB device port". The notes
below are the starting point it was written from.

The MUSB controller is at `0x20200000`, OTG on SPI 55. docs/boot-flash-recovery.md has what
the WeaverOS-only build learned: reading DEVCTL with no cable probably
crashed the 2026-11-11 images, so check the clock gate first. In mainline,
`musb` has no Unisoc glue; an own glue (`musb_platform_ops`) plus the PHY
power bits is needed. Payoff: a USB serial console (`g_serial`) and USB
networking (`g_ether`). Then the PC is a real terminal, and the phone can
get internet through the PC.

### Power off and restart

The interface already asks the platform: `power_off` and `restart` in
`main.rs` return false. Restart: arm the AP watchdog (`0x40310000`, the
loader stops it, so the registers are known) with a short timeout. Power
off: the PMIC power-down bit (not traced; stock `POWER_PowerOff`). Register
both with the kernel's `register_restart_handler` and `pm_power_off`, so
`reboot` and `poweroff` work from the terminal too.

### Sound and microphone

The PMIC audio codec, the VBC (voice band codec) and DMA. docs/history.md drove
them through the stock audio service, which does not exist under Linux.
docs/linux.md has the stock register sequence, the ALSA driver written from it
(`ums9117-audio.c`, loudspeaker playback) and the interface's sound output.
Not yet played on a phone. Open: the microphone, headphone and earpiece
routes, a volume control.

### Wi-Fi and Bluetooth

Corrected 2026-11-13 (docs/connectivity.md): the phone has a Unisoc Marlin2 chip (Wi-Fi,
Bluetooth, FM) with its own Cortex-M4 and the firmware in the `WCNCODE`
partition. It is an **SDIO device on SDIO1** (`0x20400000`), not a SIPC
shared-memory core as this page said before. docs/connectivity.md has the wiring, the
stock power-up and download sequence, and stage 1 of a Linux driver
(`ums9117-wcn.c`: chip id, firmware load, start; not phone-tested). There is
no Wi-Fi interface yet: the packet layer and the Wi-Fi commands are stage 2.
Bluetooth and FM would use the same link.

Internet over the USB cable already works without any of this: docs/linux.md.

### Calls, SMS, mobile data: not possible under Linux

docs/calls-and-sms.md (and the memory note `calls-sms-radio-stack`) found that the whole
2G/3G/4G protocol stack runs inside the stock AP KernelImg on ThreadX. The
DSPs only do the physical layer, and there is no separate modem core
speaking AT commands. Linux replaces that kernel, so the stack is gone.
Porting it is not realistic.

The routes that keep calls:

- **Hosted WeaverOS** (docs/boot-flash-recovery.md to docs/history.md). The stock kernel stays, and
  WeaverOS runs on top. Calls, SMS, mobile data, sound and SD are coded
  there; the last images crashed on 2026-11-11, and the cause is open
  (docs/boot-flash-recovery.md, USB poll suspect).
- **Dual-boot by key.** Keep stock for calls and Linux for everything
  else, chosen at boot. `launch.c` could pick on a held key.

### More RAM

Linux only uses `0x81000000..0x82600000` (22 MB) of 64 MB, because the
modem side's RAM is not mapped out (docs/linux.md). Under Linux the stock radio
stack is dead anyway (see above). So the next step is to find which DRAM
the DSPs and the M4 still use: watch which areas change over time. Then
hand the rest to Linux in `it9220.dts` and the loader.

<a id="47-linux-readiness"></a>

## Linux readiness — 2026-11-13

This is a tested development image, not a finished telephone OS. GSM DSP
execution remains blocked, and Linux calls/SMS/mobile data are unavailable.
Do not mark the whole driver or OS complete on the strength of boot tests.

### Prepared artifact

Source implementation: 4e4d929, branch claude/drivers-takeover.

Image: `/mnt/data/agent-scratch/linux/user-linux-5bdc8bd2.bin`

SHA256: `5bdc8bd2b68fa87f8067a1de14a6341a537da0827b129449f5b95f3cad5ab84d`

Includes the command-queue ioctl and USB FIFO tail fix. Neither change has
run in the installed phone kernel. No image was flashed by the agent.
The artifact includes local build time; rebuilding can change its hash.

Only the owner may run the exact write step, per AGENTS.md:

```sh
WEAVEROS_WRITE_SHA256=5bdc8bd2b68fa87f8067a1de14a6341a537da0827b129449f5b95f3cad5ab84d \
SPD_NOSUDO=1 scripts/userimg-write.sh /mnt/data/agent-scratch/linux/user-linux-5bdc8bd2.bin
```

The script writes UserImg only and verifies readback. Fully power off and
follow its hold-* connection instructions. Stock restore instructions are
in the script header and docs/boot-flash-recovery.md.

### Evidence

- Full Linux image build and UserImg structure/size checks pass.
- Loader and zImage decompression emulation reach the kernel with correct
  boot registers, device tree, and byte-exact image.
- Stock/driver comparison: 29 checks pass, including command payload from
  actual stock execution, queue capacity/wrap, corrupt-index refusal.
- ARM driver W=1 build and static gsmdspd compile pass. The kernel build
  tools emit existing kernel-doc Perl warnings; loader links with RWX warning.
- Linux GUI host tests: 23 pass. ARM GUI under qemu-arm: 4 checks pass
  (home, apps, power, terminal exit); home PNG visually inspected.
- Network shell tests pass. These do not establish USB/network operation
  with the new image on hardware.

On the currently installed phone kernel, serial health capture
`work/linux-health-20261113-160332.txt` shows SD mounted as FAT, RTC reads,
3975 mV / 76% and charging, ALSA playback device present, no interrupt
errors. Available memory about 5952 KiB; Linux MemTotal is 16632 KiB,
not the full physical 64 MB. No audio waveform was played by this audit.
RTC date read 2026-01-01, so responding does not establish correct wall time.
The absence of tail_mode confirms the running kernel lacks the USB tail fix.

### Required next milestones

1. Test the prepared image on the phone: serial lengths 2/3 modulo 4,
   USB network ARP/ping and sustained transfer, new command ioctl, SD
   persistence, audio output, display sleep/wake, keypad, power/restart.
2. DSP startup: establish what remains between ready=2 and run!=0. Stock
   parameters, clearing two shared regions, and parameter command alone
   did not unblock it. Recheck dependencies/timers against full stock init.
3. Demonstrate receive-only power measurements, FCCH/SCH sync, BCCH decoding.
4. Decode remaining frame operations; implement bounded kernel scheduling
   and L1CTL, build/integrate OsmocomBB, implement SIM APDUs.
5. Establish calibrated transmit, registration, call control, microphone /
   earpiece and DSP speech path, then calls and SMS with the expected test.
6. Wi-Fi/BT/FM and mobile data remain separate incomplete integrations.

No placeholder status should stand in for any of those hardware results.

### Installation result

Owner explicitly authorized agent execution of this exact flash afterward.
On 2026-11-13, UserImg was written and all 18350080 bytes read back with
matching SHA256. Readback: agent-scratch/userimg-verify-20261113-161025.bin.
No BOOT0/BOOT1/KernelImg write. Boot and peripheral tests remain pending.

### Initial hardware check after installation

New kernel #10 confirmed over USB telnet; GUI process running. tail_mode=1.
Standard ping 3/3 and sizes 6/7/10/11 each 2/2 pass. SD mounts, with an
unclean FAT shutdown warning; no repair attempted. Command ioctl recognizes
the request and returns ENXIO while stopped, as designed. No DSP start or
radio experiment in this check. Sustained networking, serial packet lengths,
active command queue operation and sound still need device validation.

<a id="42-linux-audio"></a>

## Sound under Linux (2026-11-13)

Status: the stock register sequences for loudspeaker playback and for
microphone recording are reconstructed, and the Linux driver implements
both (playback 2026-11-13, capture 2026-11-15). Recording has **not been
tried on a phone yet**: first image with it **8bcdc4da**
(`/sdcard/ota/user-linux-8bcdc4da.bin`, NAND write build kept); its wtui
with the Recorder backend is staged as `/sdcard/ota/wtui-3547d3eb` (the
card's `.weaveros/bin/wtui` was what ran then; since image d25077e2 the core `/bin/wtui` is in the image and the card holds `wtui-apps`); `wrec` is on the card.

### How the sequence was obtained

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

### The path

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

### Stock sequence, loudspeaker playback

APB set/clear aliases: `0x402e1000 + r` sets bits of `0x402e0000 + r`,
`0x402e2000 + r` clears them.

#### VBC (dai init `0x81809ab4`, dai open `0x81809b18`)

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

#### DMA (`_VBC_DMA_Open` `0x81809592`, dma_phy.c)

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

#### Codec (codec open `0x812c2cbc`, state machine table `0x819aa700`)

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

### Not proven

- **Playback has no call guard.** Only capture checks whether a call owns
  the codec (`uaud_foreign`). Opening playback resets the VBC and soft-resets
  the codec (`uaud_common_on` -> `uaud_vbc_open`); closing it resets the
  VBC, powers the codec off and restores the ADI snapshot
  (`uaud_pcm_close`). Under stock's voice path that may kill the call
  (2026-11-20, from reading the driver, not traced). wtui now keeps its own
  sounds off the device during calls (`audio::call_audio`, see
  calls-and-sms.md). The robust fix, not done: EBUSY in playback prepare
  when `uaud_foreign()` reports an owner, and leave the codec alone on close
  while `APB_VBC_AP` is set.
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

### Linux driver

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
  is busy meanwhile. Stock sequence and test: docs/linux.md.
- `/sys/devices/platform/.../regs` prints the codec, PMIC, APB, DMA, VBC
  registers and the interrupt counters.

### The interface

`os/linux/gui/src/audio.rs`: a sound thread mixes the shell's synthesized
sounds (one alert plus one key tone, like the simulator), doubles them
(the shell leaves headroom) and writes 480-frame periods to the PCM with
plain ioctls and `write`. `Platform::play_sound` only sends the thread a
message. It returns false when there is no PCM device, when the device
does not accept the format (checked once at start without powering the
codec), or after a failed write. The device is closed after 2 s of silence.

### Microphone (2026-11-15)

#### Stock record sequence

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

#### Linux driver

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

#### Not proven

1. Which AD channel carries the main microphone (stock enables both;
   `mic` shows both levels).
2. The PGA gain (calibration value; 4 is a guess; which end is loud).
3. That ANA+0x18 0x200/0x100 must stay on for the ADC when playback stops
   during a recording (kept on; stock was not traced in full duplex).
4. That the VBC owner bits are set during a call (inferred from the bit
   names and the 0x81812e50 modes 1 and 3).

#### Phone test (after installing the image)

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

### Phone test

1. Boot the Linux image; `dmesg | grep -i audio` should say
   "speaker PCM ready".
2. Settings > Hardware test > Sound. Listen; then
   `cat /sys/devices/platform/*audio/regs` and `tail /tmp/weaveros.log`.
3. Silent: check `irqs` in `regs` (0 = the DMA never finished a period:
   request routing or clocks), try `spk_gain` 0 and 15.
4. Distorted or wrong pitch: note it with the rate; clicks every period
   point at the re-arm gap.

<a id="58-fm-radio"></a>

## FM radio under Linux

Status (2026-11-15): **the chip side works, the sound path is written but
not yet heard.** `wcnctl fm play 100.6` brings the Marlin2 chip up, opens
FM and tunes it (seen on the phone, docs/connectivity.md section 13). The audio path
from the chip to the loudspeaker is reconstructed from the stock code and
implemented in `ums9117-audio.c` (sysfs `fm`); it needs image **e0c9a9ff** (`/sdcard/ota/user-linux-e0c9a9ff.bin`, the
first with it; NAND write build kept) and nobody has listened to it yet. The wtui FM radio
app plays through it when the kernel has the path.

### What the FM radio is

- Not a separate chip: a function of the Unisoc **Marlin2** Wi-Fi /
  Bluetooth / FM chip (WCN) on SDIO1. Linux powers it, loads its firmware
  and runs the handshake (`ums9117-wcn.c`, `/dev/wcn`, `wcnctl`; docs/connectivity.md,
  docs/connectivity.md).
- FM commands are HCI vendor commands (opcode `0xFC8C`) in SDIO packets of
  type 1 (docs/connectivity.md section 7). The `fm_sipc_thread` / "SIPC" names in the
  stock kernel are only local naming; there is no SIPC on the wire.
- The headset cable is the antenna (`FM_Switch_Antenna Long` / `Short`,
  FM command 27).

### How stock gets the sound to the speaker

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
  playback in docs/linux.md: DAC on, "lout", the PMIC's speaker PA.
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

### The Linux side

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

### Not known / guessed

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

### Phone test (after installing the image)

1. `wcnctl info` shows `uapi 2`.
2. Headset plugged in (antenna). `wcnctl fm play 100.6` (or a local
   station): expect `tuned: status 0 ...` and `fm route: 1`.
   `cat /sys/bus/platform/devices/40020000.audio/fm` -> `on 48000`.
3. Listen to the speaker. Silent: `echo 15 > .../spk_gain` then 0 (which
   end is loud is a guess, docs/linux.md). Wrong pitch or noise: try
   `wcnctl fm route 0; wcnctl fm route 44100`, then 32000, and report which
   sounds right.
4. `wcnctl fm stop`; a key sound in wtui must play again.
5. In wtui: Menu > FM radio, wait for the first start, tune with
   left/right, leave the app (the radio must stop).

<a id="70-terminal-typing"></a>

## Typing in the Terminal (2026-11-18)

The Terminal (home grid > Terminal; `os/linux/tui/src/apps/term.rs`) is a
shell on a pty with a line typed on the keypad. Typing real commands
(flags, paths, pipes, quotes) took many presses; this is what makes it
quicker. Everything is in wtui, no new dependency.

### Keys

| key | does |
| --- | --- |
| digits | T9: one press per letter (`#` cycles T9, abc multi-tap, 123) |
| `0` | takes the word and types a space |
| left soft key | **Take** the word alone (no space), or **Quick** with no word |
| `<` `>` | pick another word while one is offered; else **move the cursor** in the line (with no line: scroll the output) |
| `*` | symbols, tap again for the next: `\| > & ; $ " ' ( ) <` ... |
| hold `*` | **Pieces**: a keypad of common parts, one key each |
| green, empty line | **Ask the agent** for a command |
| OK / green | run the line (OK takes the word first) |
| right soft key | delete before the cursor; hold: clear |
| Up / Down | history |
| red | clear the line; on an empty line Ctrl-C; hold: leave |

### Words that know the command

After a known command its own flags and subcommands come first. `ls`
then `1` offers `-l -la -lh`; `phoned` then `7` offers `status`,
`restart`, `start`, `stop`. With no key typed yet, the candidates row
shows the command's flags as a reminder (`ls  -l -la -lh -a -R ...`).

The table (`ARGS` in `apps/term/args.rs`) covers the busybox applets in
daily use, the card tools of `scripts/build-tools.sh` (jq, sqlite3, curl,
rsync, tmux, nano, htop, strace, sox, xz, ...) and the phone's own
programs (phoned, atc, wota, wcnctl). The command is the first word after
the last `|`, `;`, `&`, `(` or backquote, so `dmesg | grep ` offers grep's
flags; `busybox X` counts as `X`.

### Paths

`1` on its own offers `/` first (`./`, `../` and `/sdcard` are in the
dictionary too). Once
the word on the line holds a `/`, the candidates are the names in that
folder (folders end in `/` and come first, dot names last; `cd` and
`rmdir` see folders only):

- with no key typed and the cursor at the end, the folder's names come up
  by themselves as a grey suggestion; `>` / `<` cycle them, Take goes into
  a folder (and its names come up next);
- keys typed narrow them: `cd /dev/` then `7` offers `pts/ serial/ shm/ snd/`;
- `<` on the first name closes them and moves the cursor.

The folder is read once per folder (cached until the next command runs).

### Pieces (hold `*`)

| 1 `\| grep ` | 2 `\| head -n 20` | 3 `\| tail -n 20` |
| --- | --- | --- |
| 4 ` > ` | 5 ` >> ` | 6 ` 2>&1` |
| 7 `"…"` | 8 `'…'` | 9 `$(…)` |
| * ` && ` | 0 `/sdcard/` | # ` \| wc -l` |

A piece goes in at the cursor; a pair (`"…"`, `'…'`, `$(…)`) leaves the
cursor inside. A leading space is dropped where one is already.

### Ask the agent for a command

Green on an empty line opens a sheet: type what the command should do
(multi-tap, as in the Agent screen), or press green / Speak and say it
(45 s at most; OK sends, red cancels). OK asks. The request goes through
the Agent's backend (`apps/agent/store.rs`, docs/phone-agent.md) as a chat whose text
starts with `Shell command:`; the cloud agent answers with one command
(`scripts/phone-agent-deliver.sh ID command "<command>"`, PROMPT.md
"Shell command requests"), and the phone puts it **on the line to check
and edit. It never runs by itself.** A line being typed when the answer
comes goes to the history (Up brings it back).

While it is out, a strip above the keys says where it is, in the colours
of the Agent's chips: `Agent  Sent · waiting for the agent`, the agent's
progress note, or `No data connection · again in 0:25` (amber). Without
data the request waits on the phone and goes by itself when data is back;
the sheet says so before sending. A refusal or failure stays on the strip
until red (on an empty line) or the next command. Leaving the Terminal
does not lose it: the chat is in the Agent screen (terminal icon), a
notification says when the command is ready ("Terminal > Quick"), the next visit to the
Terminal picks up a request still out, and Quick lists the agent's last
three commands first.

Not set up (no `agent.conf`): the sheet says `Can't ask: no agent.conf`.

Each request is a whole cloud session, so expect minutes rather than
seconds (a spoken one longer: Whisper runs in the session); not measured
on the phone yet. Requests count toward the routine's 30 fires per hour.

### Checking it on the PC

`x` is a test letter for `*`, so `X` holds it (`input::key_of_letter`).
The screenshots for this change were made with
`/mnt/data/agent-scratch/rune-ui/pc.sh` and, for the Ask flow, a local
stand-in for the GitHub API (`github_api=http://127.0.0.1:PORT` in a test
`agent.conf`) that opens an issue and answers `{"state":"command", ...}`.

<a id="26-linux-feasibility"></a>

## Could Linux run on the IT9220? (feasibility, 2026-11-07)

Desk research only: nothing was run on the phone. Facts from this repo are
marked (repo), outside claims carry a link, and the rest are guesses.

### Verdict

- **A Linux boot from RAM looks possible** but is a large reverse-engineering
  project, not a port. No existing Linux port of the UMS9117/T117 turned up.
- **Linux cannot replace MOCOR as the phone's OS.** Calls, SMS and LTE need
  the stock modem stack (repo: AGENTS.md, docs/modem.md). The modem firmware and
  its shared-memory interface are undocumented for this chip (guess), so
  Linux would be a RAM-only experiment or an apps host, with no radio.

### What we already have (repo)

- Cortex-A7, 64 MB RAM, ST7789 SPI panel, keypad matrix (docs/device.md, docs/device.md).
  The core count and the interrupt controller (GIC or a Unisoc-specific one)
  are not recorded anywhere yet.
- fpdoom already loads and runs our own code from RAM through BOOT1 download
  mode, with its own MMU setup, a 1 ms timer, SPI LCD, SDIO and USB code
  (`os/vendor/fpdoom`). The 3 MB image limit is the linker script's
  (`ums9117_fdl2.ld`), not the hardware's. The standalone build keeps to the
  first 28 MB, where the stock kernel lived (`entry.c`).
- No flashing is needed for any experiment: unplugging restores stock.

### Outside references

- barebox on an SC6531E feature phone (an ARM926 chip, so an older and
  different class), with only timer and USB debug output working; it points
  at `spi-sprd.c` and `sprd_keypad.c` as drivers to adapt:
  https://lists.infradead.org/pipermail/barebox/2023-July/043541.html
- Mainline Unisoc support covers smartphone SoCs (SC9863A, UMS512), not the
  feature-phone chips: https://tuxphones.com/unisoc-spreadtrum-tanggula-tiger-soc-mainline-linux-kernel-support/
- Unofficial mainline port for the Jolla C2 (UMS9230):
  https://fosdem.org/2026/schedule/event/jolla-c2
- Upstream Unisoc UART driver (`serial: sprd`); whether the T117 UART matches
  it is unverified: https://lkml.iu.edu/hypermail/linux/kernel/2501.1/06259.html

### A realistic path

1. **Host only (days):** a minimal ARMv7 kernel + DTB + initramfs (about
   6 MB, guess) booted in QEMU at the planned load address. Separately,
   find the interrupt controller and system timer in the kernel dump and
   record them in docs/device.md.
2. **RAM boot (weeks, guess):** an fpdoom-derived loader copies kernel, DTB
   and initramfs above the stock kernel's 28 MB, turns the MMU off and jumps.
   Paint LCD breadcrumbs before and after each step, since a silent hang is
   the usual failure. First console: LCD text, then USB.
3. **Drivers (months, guess):** irqchip and timer, ST7789 over the Unisoc
   SPI block (fbtft/DRM), keypad, SDIO, clocks/GPIO shims.
4. Audio and USB gadget later. The modem is out of scope.

### Open questions

T117 core count, interrupt controller, timer and SPI register layouts; any
downstream device tree for T117; where the modem's shared memory starts.
