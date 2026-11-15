# 45. Internet under Linux: Wi-Fi hardware, first driver stage, mobile data (2026-11-13)

Three ways the Linux image (os/linux, docs/40) could get online:

| Way | State |
|---|---|
| USB cable to a PC that shares its connection | written and checked on the PC, see docs/40 "Internet over the USB cable" |
| Wi-Fi | **the phone has the hardware.** Stage 1 of a driver is written (chip power, SDIO link, chip id, firmware load). No network interface yet |
| Mobile data (GPRS, LTE) | analysis only, at the end of this page |

Nothing here ran on the phone and nothing was written to it. Addresses are
in the phone's own images: kernel `dump/hello-20261106-092734/kernel.bin`
(file offset 0 = `0x80E65E00`) and UserImg
`dump/backup-20261106-093440/user.bin` (file offset 0 = `0x88000000`).

## Does the phone have Wi-Fi? Yes

The chip is a Unisoc **Marlin2** combo (the SC2342 family): Wi-Fi 2.4 GHz,
Bluetooth and FM in one chip with its own Cortex-M4. Evidence:

| Evidence | Where |
|---|---|
| The `WCNCODE` partition is the chip's firmware: "Platform Version:Marlin2_20B_W21.05.3", "Project Version:marlin2_cm4", built 2024-08-08. 592 489 bytes used, vector table at 0 (stack `0x78340`, reset `0x1315`) | `wcn.bin` |
| Its source names cover Wi-Fi station and access point (`WIFI_CMD_SCAN`, `WIFI_CMD_CONNECT`, `WIFI_CMD_START_AP`, `wifi_bt_coexist.c`, WPA and SAE text), Bluetooth (`sdio_bt.c`) and FM (`marlin_fm_ctrl.c`, `marlin_fm_rds.c`). No GNSS code | `strings wcn.bin`: about 90 Wi-Fi, 21 Bluetooth, 14 FM, 0 GNSS names |
| The stock system holds the whole host side: SDIO card stack ("[SCM: Card_SDIO] SDIO CMD5 SUCCESS!"), Unisoc's `sdiom` transport, the `marlin` power and download code, and a Wi-Fi driver with scan, connect, hotspot | UserImg `0x8818d000`, `0x88694000`, `0x883a5500`, `0x880f5b00`; kernel `0x811ee000` |
| Board wiring in the product's GPIO table: ids `0x5e..0x61` = GPIO 13, 14, 17, 18 | kernel `0x8194c620` |
| The stock menus have WLAN entries | `mmires.bin`: "WLAN" 17 times, "WiFi", "WIFI" |
| Bluetooth and FM, which the phone has, go through the same chip and the same SDIO link ("QBT marlin is NOT ready", "FM marlin is NOT ready") | kernel `0x80f3bb53`, `0x811c7f28` |

What is **not** proven without the phone: that the Wi-Fi antenna and
power amplifier are fitted. The supply `vddwifipa` exists in the PMIC table
and the stock Wi-Fi code is complete, so it is very likely. The stage 1
driver answers "is the chip there" on the first boot; "does it see
networks" needs stage 2.

docs/41 said the chip is reached over SIPC shared memory. That was wrong:
it is an SDIO device on the SoC's second SD controller.

## How stock powers it up and talks to it

All read from the stock code with IDA (databases rebuilt from the phone's
own images; scripts in `/mnt/data/agent-scratch/net-re`).

**Wiring**

| Thing | Value | Stock code |
|---|---|---|
| SDIO host | SDIO1, `0x20400000`, the same "R11" controller as the microSD slot. Interrupt 58 | `MEMORY[0x20400028] & 2` in UserImg `0x886b7c92`; "SDIO1_IRP", `0x88c1608a` |
| Host clock gate / reset | `0x20e00000` bit 8 / `0x20e00004` bit 12 (SDIO0: bit 7 / bit 11) | kernel `0x80eb2b8a`, `0x80eb2bb0` |
| Host clock source | `0x21500074` low 3 bits (SDIO0: `0x2150006c`): 0 = 1 MHz, 1 = 26 MHz, 2 = 307.2, 3 = 384, 4 = 390, 5 = 409.6 MHz. Stock asks for 384 MHz and starts at 400 kHz | kernel `0x80eb2aea`; UserImg `0x88c1600c` |
| Chip enable | GPIO 14 (product GPIO id `0x5f`) | UserImg `0x883a7f8e`, kernel table `0x8194c620` |
| Reset | GPIO 17 (id `0x60`) | same |
| Chip's interrupt line to the AP ("pub_int") | GPIO 18 (id `0x61`) | same |
| AP's wake line to the chip ("tx_req") | GPIO 13 (id `0x5e`) | same |
| GPIO block | `0x40280000`, 128 lines, 16 per `0x80` bank, interrupt 35. Registers as in mainline `gpio-sprd.c`: data 0, mask 4, direction 8, interrupt enable `0x18`, clear `0x24`, input enable `0x28` | kernel `0x81757798`, config `0x81a560b0` |
| Supply | LDO id 27 = `vddwcn`: on = clear bit 0 of ADI `0x40608cac`; voltage = low 6 bits of `0x40608cb0`, 800 mV + 12.5 mV per step | kernel `0x8107a25e`, `0x8107a4f4`, table `0x81c36c84` entry 3 |
| 32 kHz clock to the chip | `0x402e0004` bit 2 (set through `0x402e1004`, cleared through `0x402e2004`) | UserImg `0x883a8a04` |
| Other supplies the code only reports | LDO ids 3, 2 and 34 (`vddwifipa`) | UserImg `0x883a8032` |

**Power-up** (`0x883a7748`, first subsystem to open):

1. 32 kHz clock on.
2. `vddwcn` to level 3 (1600 mV; the trim clamps to `0x3f` = 1587.5 mV), then on.
3. Chip enable low, 100 ms, high. Reset low, chip enable low, 100 ms, chip
   enable high, 2 ms. Reset low, 2 ms, reset high, 2 ms. Then 20 ms.
4. SDIO card start: CMD0, CMD8, CMD5 and the usual SDIO attach
   (`0x886b7b50`), function 1 on, 512-byte blocks on functions 0 and 1,
   function 0 register `0x1ca` |= 3 (`0x886968b2`, `0x88694694`).
5. Read the chip id at `0x603003fc` (`0x883a55bc`).
6. Download: `0x90c00` bytes of the `WCNCODE` partition to chip address 0,
   16 flash sectors at a time (`0x883a5622`).
7. Start: `0x60300150` |= `0x80000000` ("SDIO priority"), then clear bit 0
   of the reset register `0x40060288` (`0x883a6aa2`).
8. Write the calibration block (`0x883a6370`, not decoded), then wait up to
   30 s for the chip's "download done" notification (`0x883a702e`).
9. Later, once: read 3292 bytes of calibration results from `0x70040010`,
   save them, write `0xBBBBBBBB` to `0x70040000` (`0x883a5cfe`).

**The SDIO protocol (`sdiom`)**

| Operation | How |
|---|---|
| Byte registers | CMD52 on function 0 |
| Direct transfer (chip memory and registers) | 4-byte address to function 0 `0x15c` (one CMD53), then data through function 1 address `0x0f`, CMD53 with incrementing address (`0x8869579e` write, `0x88695b58` read) |
| Packet mode (Wi-Fi, Bluetooth, FM traffic) | CMD53 with fixed address on function 1 address `0x20`; writes are padded to 512 bytes (`0x88694f9e`, `0x88695024`) |
| Length of the waiting packet | function 0 `0x1bc..0x1bf`, after status `0x184` (`0x88694e3a`) |
| After an error | function 0 register 6 = 1 (abort) and a self-test on `0xf0` (`0x8869475e`, `0x8869477e`) |
| Block transfers | up to 511 blocks of 512, the rest in byte mode, all to the same SDIO address (`0x886b7d94`). Linux's `sdio_memcpy_toio` moves the address of the tail forward, which misses the direct-transfer port (docs/61 section 4) |

Above `sdiom` the stock Wi-Fi driver uses Unisoc's `sprdwl` message types
(`SPRDWL_TYPE_CMD`, `_EVENT`, `_DATA`, UserImg `0x880f6bf8`). The firmware
does the WPA handshake itself: the connect command carries the passphrase
key ("psk_len", "set sae ie", kernel `0x811f0b28` and on). That is good
news for stage 2: no `wpa_supplicant` is needed on a 64 MB phone.

## The Linux driver, stage 1

| File | What |
|---|---|
| `os/linux/kernel/drivers/itel/ums9117-mmc.c` | a second variant, `itel,ums9117-sdio-wcn`, for SDIO1: its clock gate, reset and clock source, and the chip's power-up (steps 1 to 3) before the first scan. The microSD variant is unchanged in behaviour |
| `os/linux/kernel/drivers/itel/ums9117-wcn.c` | SDIO function driver: steps 4 to 7. Logs the chip id; `chip_id` and `state` in sysfs under `/sys/bus/sdio/devices/` |
| `os/linux/kernel/it9220.dts` | node `mmc@20400000` |
| `scripts/build-linux.sh` | puts the phone's own firmware in the image as `/lib/firmware/itel/wcn.bin` (from the backup, first `0x90c00` bytes; never in the repo). `WCN_FW=none` leaves it out |

Linux's own SDIO core does the card start, so no stock card code is copied.
The image has **no Wi-Fi interface**: after stage 1 the chip runs its
firmware and nothing talks to it.

**Different from stock, on purpose:**

- 26 MHz source clock, as the microSD driver uses (stock: 384 MHz source).
  The bus runs at 25 MHz at most. Slower, fewer unknowns.
- The direct-transfer address is written with four CMD52 byte writes:
  Linux has no CMD53 for function 0. Unisoc's own Linux driver for this
  chip family does the same, as far as I remember; I could not check that
  here, so count it as a guess.
- The first 64 bytes are read back after the download, so a dead link
  cannot look like a successful load.
- Download chunks of 8 KiB (stock: 16 flash sectors).

**Guessed or left as stock's boot set them:**

- The pads (SDIO1 lines, GPIO 13/14/17/18) are not configured: the stock
  boot's pin table has already run when Linux starts. Which pin registers
  they are is not mapped.
- The chip's I/O voltage is not switched; the host offers every range.
- Step 8's calibration block is not written. Whether the firmware comes up
  without it is not known.
- The chip's SDIO vendor and device ids are not known, so the driver takes
  any SDIO function on that one host and logs the ids.

**Built and checked:** kernel 6.12.16 with `W=1`, no warnings in
`drivers/itel`; `CONFIG_ITEL_UMS9117_WCN=y` and `CONFIG_FW_LOADER=y` survive
in the final config; the `mmc@20400000` node is in the device tree. Full
image (`scripts/build-linux.sh`) with the 592 896-byte firmware inside:
zImage 3.29 MB, **`0x17db3c` (1.49 MB) free in the partition**. There is no
model of this chip to run against, so the register sequences are checked by
reading them against the decompiled stock code only.

**First phone test (owner):**

```sh
dmesg | grep -i "wcn\|marlin\|mmc1\|sdio"
cat /sys/bus/sdio/devices/*/state /sys/bus/sdio/devices/*/chip_id
```

| Result | Means |
|---|---|
| "Marlin2 power on: vddwcn pd ... vol ..." then nothing from mmc1 | the chip does not answer CMD5: power, pins or clock. Send the line |
| "SDIO function 1, vendor ... device ..." and "Marlin2 chip id ..." | the chip is there and the direct-transfer path works |
| "firmware: N bytes written and the start read back" | download works |
| `state` = "firmware started (no packet layer yet)" | stage 1 complete |

If the phone hangs or resets with this in the image, set
`status = "disabled"` in the `mmc@20400000` node (or build with
`CONFIG_ITEL_UMS9117_WCN=n`): nothing else depends on it.

## Stage 2: what is left for a working Wi-Fi

| Part | What | Size |
|---|---|---|
| 2a | Calibration write (`0x883a6370`) and the "download done" wait: the chip's interrupt line (GPIO 18), the sleep manager's registers (`0x8845ae42` "REG_AP_INT_EN0", `0x88459ed4` wake-up), `tx_req` (GPIO 13) | small, the code is located |
| 2b | Packet mode: the `sdiom` packet header (type, subtype, length; `0x8818d652` pack, `0x8818d81c` parse), the receive loop on the interrupt, transmit with retries | medium |
| 2c | Wi-Fi commands: get info (firmware version, MAC), open, scan, connect with the passphrase, disconnect, the data frame header, events (scan result, connected, disconnected). Structures from the stock driver (`0x880f5b00`, kernel `0x811ee000..0x811f4000`) | medium to large |
| 2d | A network interface. The lean choice for this phone: a plain `wlan0` with scan and connect through sysfs or a small tool, not cfg80211 (cfg80211 adds a few hundred KB of kernel and needs `iw` and friends). The firmware handles WPA2 | medium |
| 2e | `vddwifipa`, the Wi-Fi MAC address (stock keeps it in NV), regulatory domain | small |
| 2f | `net` script and the interface: DHCP (`udhcpc` is in busybox; the kernel then needs `CONFIG_PACKET`), a Wi-Fi page in Settings | small |

Each part needs the phone in the loop; 2a decides whether the rest is worth
starting. A rough size with the phone at hand: two to four weeks to an
associated link.

## Mobile data under Linux: what it would need (analysis only)

Under Linux the stock protocol stack is gone (docs/29, docs/41), so mobile
data depends on the custom radio route of docs/44. In layers:

| Layer | GPRS/EDGE | LTE |
|---|---|---|
| Physical layer | the GSM DSP that docs/44 starts (`/dev/gsmdsp`); packet channels need multi-slot frame instructions, the coding schemes, USF detection, timing advance and power control on top of docs/44's part 3a | a different DSP (`ltedsp.bin`), its own queues (docs/44, last section). Nothing decoded |
| Layer 2 | RLC/MAC (TBF set-up, acknowledged mode), LLC | MAC, RLC, PDCP |
| Layer 3 | GMM (attach, routing area update), SM (PDP context), SNDCP | RRC, NAS (EMM attach, ESM bearer), with integrity and ciphering (SNOW 3G / AES / ZUC) |
| Open code that exists | Osmocom's `libosmo-gprs` (MS-side RLC/MAC, LLC, SNDCP, GMM, SM) and the OsmocomBB `modem` program, which gives Linux a `tun` interface. Experimental, but real | srsRAN's UE upper layers exist, but they expect their own PHY and a PC-class CPU. Not a fit for one Cortex-A7 and 64 MB |
| SIM | needed for both: the SIM controller driver (docs/44 part 3f), and the authentication (GSM: RUN GSM ALGORITHM for Kc; LTE: USIM AKA) | same |
| Linux side | a `tun` or `rmnet`-like interface, `CONFIG_TUN`, the default route and DNS from the PDP context; `os/linux/rootfs/net` and the interface's Internet screen already work with any interface that has a default route, with small changes (`IF=` is fixed to `usb0` today) | same |

Order and size:

1. docs/44 part 3a to 3f first: a location update on GSM. GPRS cannot start
   before a cell is camped on and the SIM answers.
2. GPRS attach and one PDP context: the packet-channel frame kinds (new
   reverse engineering in the stock layer 1: "WriteTxGprsBuffer",
   "tbf_params_ptr"), an L1 adapter for `libosmo-gprs`, then the `modem`
   program. About as much again as voice (docs/44 says the same). The result
   is 2G data: tens of kbit/s, enough for the Agent and text pages.
3. LTE: a full LTE UE stack against an undocumented DSP interface. Not a
   realistic project here. Whether Egyptian networks still carry GPRS for
   this SIM should be checked before step 2 is started.

Two more facts that matter:

- Transmitting needs the RF calibration path (docs/44 part 3b). No data
  test before that is understood.
- If the aim is "this phone online without a PC", Wi-Fi (stage 2 above) is
  much nearer than mobile data: weeks, not months, and it sends nothing on
  licensed bands.

The route that already has mobile data is the hosted build (docs/35): the
stock kernel stays and WeaverOS uses its PDP and HTTP services.

## Files

- `os/linux/kernel/drivers/itel/ums9117-wcn.c`, `ums9117-mmc.c`, `it9220.dts`,
  `itel.config`, `scripts/build-linux.sh`
- Reverse-engineering scratch (not in the repo): `/mnt/data/agent-scratch/net-re`
  (`k/phonek.i64`, `u/phoneu.i64`, `decr.py`, `dec.py`, `refs2.py`, and the
  decompiled `marlin.c`, `sdiom.c`, `glue.c`, `slp.c`, `wlintf.c`)
- Disassembly helpers: `/mnt/data/agent-scratch/re-tools/udis.py` (UserImg,
  or the kernel with `K=1`), `kdisa.py` (ARM mode), `kx2.py` (find a word)
