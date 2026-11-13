# Linux on the IT9220 (2026-11-13)

The owner asked for Linux on the phone. This replaces the desk study in
docs/26 with hardware facts taken from the stock firmware and a first
bootable image. Nothing here has run on the phone yet.

## Verdict

Linux fits. The AP is a single Cortex-A7 with an MMU (normal ARMv7 Linux, not
uClinux), the interrupt controller is a plain ARM GICv2, and the system timer
is the Unisoc timer block that mainline already drives (`timer-sprd.c`). The
two phone-specific pieces, the LCD and the keypad, are small drivers ported
from code that already works on the phone (WeaverOS). Like the WeaverOS-only
build, Linux runs alone after the stock kernel has set up the hardware, so
there are no calls, SMS or mobile data in it.

## Hardware facts (from the stock KernelImg)

Source: `KernelImg` from the stock .pac (`Itel_IT9220_UMS9117_LS2404_EG_20240919_FSPD.zip`),
file offset 0 = VA `0x80E65E00`. The initialised RAM is lzdec2-compressed:
scatter table at file `0xbcb560`, `0x81a59254` -> `0x81c20000`, length
`0x6e8e0` (same decoder as docs/19's `src/re/scatter.py`).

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

## How it boots

```
stock BOOT0/BOOT1/KernelImg (unchanged)
  -> UserImg launcher (os/userimg/src/launch.c, same as WeaverOS-only, docs/28)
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

## The interface (os/linux/gui)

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

## Backlight, screen off and the animation hitch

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

## Pieces

| Path | What |
|---|---|
| `os/linux/kernel/it9220.dts` | device tree (built twice: `-DTIMER_SPRD`, `-DTIMER_ARCH`) |
| `os/linux/kernel/itel.config` | config fragment over `allnoconfig` |
| `os/linux/kernel/drivers/itel/ums9117-lcd.c` | backlight class device `ums9117-bl` (PMIC white LED, see "Backlight") and real `fb_blank`; fbdev: dma-coherent RGB565 buffer pushed by a kthread when fbcon draws (and every 200 ms for mmap users); sets the panel up itself if the loader's marker is missing; `/sys/bus/platform/devices/20800000.lcd/stats` |
| `os/linux/kernel/drivers/itel/ums9117-adi.h` | shared polled ADI helper (read/write/update) used by the LCD backlight; same file the keypad/PMIC work uses |
| `os/linux/kernel/drivers/itel/ums9117-audio.c` | ALSA PCM for the loudspeaker: VBC, AP DMA, SC2720 codec (docs/42; untested on the phone) |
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

## Keys (t9keys)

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

## Build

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

## Not done yet / next

- Phone test of the first image.
- Phone test of the SD card and PMIC drivers (below).
- Backlight control and screen off (stock register not traced yet).
- Phone test of the USB device port (below): the PC's terminal and network.
- More RAM once the modem's region is known; or stop the modem.
- Radio is out of reach without the stock kernel (docs/26).

## SD card and PMIC (2026-11-13, not phone-tested)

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

## USB device port (2026-11-13, not phone-tested)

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
is touched with the clock off (docs/38). The clock, PHY and `vddusb` stay on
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
  This is the main risk, the same one docs/38 lists.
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

## Internet over the USB cable (2026-11-13, not phone-tested)

The quickest way online: the PC shares its connection through the cable.
Wi-Fi and mobile data are separate work, see docs/45.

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

## Device log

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
