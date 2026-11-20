# Mobile data, Wi-Fi and Bluetooth

Getting the phone online: GPRS data through mocord, the Marlin2 Wi-Fi/BT chip, HTTP(S).

## Contents

- [Internet under Linux: Wi-Fi hardware, first driver stage, mobile data (2026-11-13)](#45-linux-wifi-and-data)
- [Mobile data to Linux, and call audio: two designs](#54-data-and-audio)
- [Wi-Fi and Bluetooth under Linux (2026-11-15)](#63-wifi-bt)
- [Marlin2 (Wi-Fi / Bluetooth / FM): the protocol after the firmware start (2026-11-15)](#61-wcn-protocol)
- [Mobile data and HTTP(S) in WeaverOS](#35-mobile-data-http)
- [Internet and a web browser: what exists (research, 2026-11-09)](#32-internet-and-browser)

<a id="45-linux-wifi-and-data"></a>

## Internet under Linux: Wi-Fi hardware, first driver stage, mobile data (2026-11-13)

Three ways the Linux image (os/linux, docs/linux.md) could get online:

| Way | State |
|---|---|
| USB cable to a PC that shares its connection | written and checked on the PC, see docs/linux.md "Internet over the USB cable" |
| Wi-Fi | **the phone has the hardware.** Stage 1 of a driver is written (chip power, SDIO link, chip id, firmware load). No network interface yet |
| Mobile data (GPRS, LTE) | analysis only, at the end of this page |

Nothing here ran on the phone and nothing was written to it. Addresses are
in the phone's own images: kernel `dump/hello-20261106-092734/kernel.bin`
(file offset 0 = `0x80E65E00`) and UserImg
`dump/backup-20261106-093440/user.bin` (file offset 0 = `0x88000000`).

### Does the phone have Wi-Fi? Yes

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

docs/linux.md said the chip is reached over SIPC shared memory. That was wrong:
it is an SDIO device on the SoC's second SD controller.

### How stock powers it up and talks to it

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
| Block transfers | up to 511 blocks of 512, the rest in byte mode, all to the same SDIO address (`0x886b7d94`). Linux's `sdio_memcpy_toio` moves the address of the tail forward, which misses the direct-transfer port (docs/connectivity.md section 4) |

Above `sdiom` the stock Wi-Fi driver uses Unisoc's `sprdwl` message types
(`SPRDWL_TYPE_CMD`, `_EVENT`, `_DATA`, UserImg `0x880f6bf8`). The firmware
does the WPA handshake itself: the connect command carries the passphrase
key ("psk_len", "set sae ie", kernel `0x811f0b28` and on). That is good
news for stage 2: no `wpa_supplicant` is needed on a 64 MB phone.

### The Linux driver, stage 1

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

### Stage 2: what is left for a working Wi-Fi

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

### Mobile data under Linux: what it would need (analysis only)

Under Linux the stock protocol stack is gone (docs/calls-and-sms.md, docs/linux.md), so mobile
data depends on the custom radio route of docs/gsm-dsp.md. In layers:

| Layer | GPRS/EDGE | LTE |
|---|---|---|
| Physical layer | the GSM DSP that docs/gsm-dsp.md starts (`/dev/gsmdsp`); packet channels need multi-slot frame instructions, the coding schemes, USF detection, timing advance and power control on top of docs/gsm-dsp.md's part 3a | a different DSP (`ltedsp.bin`), its own queues (docs/gsm-dsp.md, last section). Nothing decoded |
| Layer 2 | RLC/MAC (TBF set-up, acknowledged mode), LLC | MAC, RLC, PDCP |
| Layer 3 | GMM (attach, routing area update), SM (PDP context), SNDCP | RRC, NAS (EMM attach, ESM bearer), with integrity and ciphering (SNOW 3G / AES / ZUC) |
| Open code that exists | Osmocom's `libosmo-gprs` (MS-side RLC/MAC, LLC, SNDCP, GMM, SM) and the OsmocomBB `modem` program, which gives Linux a `tun` interface. Experimental, but real | srsRAN's UE upper layers exist, but they expect their own PHY and a PC-class CPU. Not a fit for one Cortex-A7 and 64 MB |
| SIM | needed for both: the SIM controller driver (docs/gsm-dsp.md part 3f), and the authentication (GSM: RUN GSM ALGORITHM for Kc; LTE: USIM AKA) | same |
| Linux side | a `tun` or `rmnet`-like interface, `CONFIG_TUN`, the default route and DNS from the PDP context; `os/linux/rootfs/net` and the interface's Internet screen already work with any interface that has a default route, with small changes (`IF=` is fixed to `usb0` today) | same |

Order and size:

1. docs/gsm-dsp.md part 3a to 3f first: a location update on GSM. GPRS cannot start
   before a cell is camped on and the SIM answers.
2. GPRS attach and one PDP context: the packet-channel frame kinds (new
   reverse engineering in the stock layer 1: "WriteTxGprsBuffer",
   "tbf_params_ptr"), an L1 adapter for `libosmo-gprs`, then the `modem`
   program. About as much again as voice (docs/gsm-dsp.md says the same). The result
   is 2G data: tens of kbit/s, enough for the Agent and text pages.
3. LTE: a full LTE UE stack against an undocumented DSP interface. Not a
   realistic project here. Whether Egyptian networks still carry GPRS for
   this SIM should be checked before step 2 is started.

Two more facts that matter:

- Transmitting needs the RF calibration path (docs/gsm-dsp.md part 3b). No data
  test before that is understood.
- If the aim is "this phone online without a PC", Wi-Fi (stage 2 above) is
  much nearer than mobile data: weeks, not months, and it sends nothing on
  licensed bands.

The route that already has mobile data is the hosted build (docs/connectivity.md): the
stock kernel stays and WeaverOS uses its PDP and HTTP services.

### Files

- `os/linux/kernel/drivers/itel/ums9117-wcn.c`, `ums9117-mmc.c`, `it9220.dts`,
  `itel.config`, `scripts/build-linux.sh`
- Reverse-engineering scratch (not in the repo): `/mnt/data/agent-scratch/net-re`
  (`k/phonek.i64`, `u/phoneu.i64`, `decr.py`, `dec.py`, `refs2.py`, and the
  decompiled `marlin.c`, `sdiom.c`, `glue.c`, `slp.c`, `wlintf.c`)
- Disassembly helpers: `/mnt/data/agent-scratch/re-tools/udis.py` (UserImg,
  or the kernel with `K=1`), `kdisa.py` (ARM mode), `kx2.py` (find a word)

<a id="54-data-and-audio"></a>

## Mobile data to Linux, and call audio: two designs

Offline study of the stock kernel (`code.bin`, base 0x80E65000), the decompile and the user image. Nothing was run on the phone.
Marks: **[V]** verified by reading code/data, **[I]** inference, **[?]** not determined.
Thumb entries are given as even addresses (call with +1). "Kernel veneer" = 8-byte `ldr pc,[pc,#-4]` stub in the user image.

---------------------------------------------------------------------
## PART 1. Mobile data (IP packets between the PDP context and Linux)

### 1.1 How stock does it (facts)

The user-image TCP/IP glue ("tcpip ps", user 0x882B6038..0x882B6E00, log prefix `[tcpip] tcpip ps:`) talks to the kernel through the **MNGPRS data API in `mngprs_data.c`** and the **DSM (data service module, `PS/dsm/source/src/Dsm*.c`)**.

#### Uplink (stock tcpip -> modem) [V]
- User `RawSendToPs` = **0x882B63C8**(pkt*) with pkt: `+0` data ptr, `+4` length, `+0xC` netid. It maps netid -> nsapi with 0x882B61D2 (nsapi = table index + 5, i.e. 5..15) and calls kernel veneer **0x8838A87C -> 0x80FABB5A** = `MNGPRS_SendDataReq(data*, len, nsapi)` (error log "MNGPRS_SendDataReq() failed!").
- `0x80FABB5A(data, len, nsapi)`: copies the first 0xA3 bytes into a debug buffer (0x81C3AF64), then `sim = *(0x81C49CE0)` (0x811D3778), `cid = 0x80F784D0(sim, nsapi)` (walks the 11 PDP slots of the sim, slot field `+2 == nsapi`, state 0/2/4, returns slot+1), then tail-jumps to **`0x80FAAE24(sim, buf, len, cid)`**.
- `0x80FAAE24`: needs `sim < 2`; `pkt = 0x812D4914(0 /*UL*/, len, "mngprs_data.c", line)` (DSM packet alloc, falls back to type 1), `0x812D4DAC(pkt, buf, len)` (copies the bytes, sets `+0xC` = `+0x10` = len), then **`0x80FA8F8C(sim, cid)`** -> `0x80FA609A(sim,cid)`: DSM context array at **0x81E70340 + 30592*sim + 1912*cid**, byte `+0 == 1` valid; needs byte `+1 == 2` (active), then `0x80FA7DAA(sim, cid, pkt)` (queues/sends). Not active -> packet freed (`0x812D4C0E`).
- Payload is a **raw IP packet** (no link header): InterNiche passes its IP datagram straight in.
- The UL queue is drained by a per-RAT handler table (`0x80FA8FFA` stores a function pointer per type 1..5 at 12*type+0x81C38EA4; installed by `0x80FABFA8`, caller 0x80F6BCF4). The handler is **`0x80FABF2A(sim, ?, pkt)`**, which selects by RAT (`0x80F712B0(0x81509C20(sim))`: 1 = LTE, 2 = WCDMA, 3 = TD, 4 = GSM) [V for the table, RAT names I]:
  - LTE: `0x81214CC8` (traffic classifier `external_traffic_class_if.c`, then PDCP)
  - UMTS: `0x816DB9A6` / `0x816DB954` (RABM)
  - GSM: `0x80FABE72` -> `0x80FAB662` / `0x80FAB768` build an SDL message (module 0x4D, code 0x294) carrying the packet pointer and nsapi (to SNDCP/LLC side) [V that the message is sent; receiver I].
  So **below IP the uplink entry for all RATs is `0x80FAAE24` / `0x80FABB5A`**; SNDCP and PDCP are reached only through DSM.

#### Downlink (modem -> stock tcpip) [V up to the DSM, partly V after]
- All RATs converge on **`0x80FA8FCE(msg*)`** (DsmDsb.c): msg `+4` u16 sim, `+6` u16 cid, `+8` pointer to a **linked list of DSM packets** (`pkt+0` next, `+8` data ptr, `+0xC` length). Feeders:
  - GSM/GPRS: `0x80FAB158` case 0x429 (SNDCP indication): allocates a DL DSM packet (`0x80F785B0`), copies the data, builds msg on the stack, calls `0x80FA8FCE`.
  - LTE/UMTS: `0x80FABDF0(sim, nsapi, pktchain)` (callers 0x8121505E traffic classifier, 0x816DBA1C RABM via thunk 0x80FABE70): cid = `0x80F784D0(sim,nsapi)`, same msg, `0x80FA8FCE`.
- `0x80FA8FCE` -> `0x810F533A` (optional dump/trace per cid) -> **`0x80FA89B4(msg)`**. That function requires DSM ctx valid and `+1 == 2`, optionally runs the "UNet" bridge filters (`0x80FB6394/6402/646C`, only when ctx flags `+21/+22` are set, used for USB-RNDIS tethering, `DsmUnet.c` "UNet" netif, `0x80FB62B4`), then **`0x81063566(sim, cid, pktchain)`** (DsmDsc.c: look up the DSM client of that cid with `0x810620A8`; if it has an RX callback `client[8]`, calls `client[8](*client, pktchain)`; if no client, parses ICMPv6 and frees; always ends with `0x812D4C0E(pktchain)`, which frees the whole chain). `0x81063566` is also called directly from `0x80FA8044`.
- Which stock function is the client callback of the normal tcpip netif: **[?]**. The user glue registers four callbacks with kernel veneers: 0x8838A894 -> `0x80FABCC6` (slot 0x81C3AF50 := user 0x882B6154), 0x8838A89C -> `0x80FABCF8` (0x81C3AF54 := 0x882B6142), 0x8838A884 -> `0x80FABC94` (0x81C3AF4C := 0x882B613E, posts {data,len,1,netid} to tcpip through user 0x885939B6 = "packet in"), 0x8838A874 -> `0x80FAB3D8` (0x81C3AF5C := ~0x882B60E6, "tx check"). **No kernel code reads slots 0x81C3AF4C/50/54/5C** (only literal base 0x81C3AF3C appears, in the registration functions and `0x80FABB5A`), so those registrations look unused in this build [V for "no reader found by literal and movw/movt search", conclusion I]. The real stock DL delivery therefore goes through DsmDsc/`0x813EF...` user hooks; I did not trace which one. This does not matter for the recommended design, because we cut at `0x80FA89B4` / `0x81063566`, above all of it.
- Kernel -> user hooks seen in the DSM DL path (kernel veneers in 0x813EF9xx..0x813EFBxx): `0x813EF9CC` -> user 0x88595D40 (IPv4/IPv6 "is this a UDP packet from port 0x43" filter, returns 1 to swallow), `0x813EF9AC` -> 0x88595E3C, `0x813EFB98` -> user 0x885939B6 (tcpip packet-in `{data,len,type 1|4,netif}`), `0x813EFBA8` -> 0x885924E4 (create netif: used by DsmUnet with name "UNet", MTU 1500), `0x813EFBA0` -> 0x88592C04 (destroy netif).

### 1.2 Where the IP configuration comes from [mostly I/?]
- AT: `+CGPADDR` (record 0x88C50A80, handler format string at 0x88BD4F28 `+CGPADDR: %d,<addr>`, handler code ~0x88BD4A1E..0x88BD4B80) [V that it exists and prints the address; output form for IPv6/dual not checked]. `+CGCONTRDP` and `+CGTFTRDP` exist as keywords (user string table at 0x88A45E81) [V]; its output layout was not decoded [?]: if it follows 3GPP, it prints `cid,bearer,apn,ip.mask,gateway,dns1,dns2`; MTU is not in it (3GPP uses `+CGCONTRDP` only for address/DNS; MTU would come from PCO/`ia`; stock tcpip sets 1500 itself, string "Set Net Interface mtu: %d" at 0x88592317, and UNet uses 1500). **Recommendation: use 1500 or lower (e.g. 1400) for TUN MTU.**
- Kernel: `GetPdpContext 0x815E0E3C(sim, kind, handle<9, out44*)` -> `0x80F6B3A6` copies one 44-byte block per cid (a different block per sim: 352*sim + 44*cid + 4 at 0x81EA02D4+..., used with `a2 = 0` for the requested context, `a2 = 1` for the active one) [V for the copy; the field layout of the 44 bytes (IP, DNS) was not decoded [?]]. The PDP slot table `*(0x81C3B04C+4*sim)+16`, 11 slots of 1384 bytes (+2 nsapi, +0x298 state 0/2/4) holds the nsapi.
- Cleanest from Linux: run `AT+CGPADDR=<cid>` and `AT+CGCONTRDP=<cid>` through the already working ATC injection (0x88B3E52E, output captured at MUX_Write 0x81790360) and parse the text. Needs a test on a real attach.
- Stock's own tcpip also receives the address (`TCPIPPS_...` "set net interface for nsapi %d" 0x882B6678, `TCPIP_SetNetInterfaceExt` log with dns). Reading its netif struct is possible but unmapped [?].

### 1.3 The AT data-mode alternative (PPP) [mostly I]
- `+CGDATA` is a keyword (0x88C50A88) and its test string lists `"PPP","M-IP","M-ETHER"` (user strings at 0x88A45B8D / 0x88BD53DA), plus a dial path for `*99` (user 0x88507F38 string `*998*3#`, 0x886A7D54 `*99`,`*98`) [V that they exist; ATD*99# handler not traced [?]].
- Stock user tcpip has a PPP-over-MUX engine: `UARTMUX_PutChar / UARTMUX_SendBuffData / MuxDataRecvUpcall - no pppif matched with link_id %d` (strings 0x882844E8.., 0x88A65xxx), `MPPP_SetPPPInterface` 0x88512C90 `(nsapi, link_id, cid)`, open modem path `0x882B69EE` with packet type 3 = PPP (calls 0x88A653CC) [V]. But the same code prints `no ppp supported` (strings 0x882B6D50, 0x882B6DC4, 0x885934CC, referenced at 0x882B6A58 and elsewhere); the condition was not analysed [?]. DsmPpp.c (0x812372BA..) is a DSM-level PPP bridge; it calls user hooks 0x813EF4E8, 0x813EF518, 0x813EFB98, 0x813EFBA0, 0x813EFBA8 (so it uses stock tcpip as well), probably unreachable from AT [I].
- If someone wants it: link table 0x81E97CD0, 60 bytes/entry: `+0` dlci, `+1` type (2 = DTI/data), `+4` state (2 open, 5 flow stopped), `+0x30` "+++" timer, `+0x34` ATC callback, `+0x38` DTI callback (docs/modem.md). Mocord would have to create a type-2 entry (MUX_DTI_Create 0x8179030C(link, cb), veneer 0x88B4A250), hook MUX_Write 0x81790360 for that link to the pty, feed the pty bytes into MUX_Forward_Up 0x80F65C0C(link, len, data), and handle the "+++" escape guard timer itself. It also keeps stock's TCP/IP in the loop and depends on the unexplained "no ppp supported" flag. **Not recommended.**

### 1.4 Recommended route: TUN device, cut at DSM, bypassing stock tcpip

Keep stock's attach/PDP signalling (that already runs in ATC and the MN layer). Replace only the packet transport:

1. Bring-up (existing machinery): `AT+CGDCONT=<cid>,"IP","<apn>"`, `AT+CGATT=1`, `AT+CGACT=1,<cid>` through the injected ATC (0x88B3E52E). Success = `OK`, and URC/`AT+CGACT?` shows `<cid>,1`. (Kernel alternative: `0x815DF838` set context, `0x815DFFE8(sim, 0, pdp_id[], handle<9, cb, flag)` activate; ATC already wraps them.)
2. Read the configuration: `AT+CGPADDR=<cid>`, `AT+CGCONTRDP=<cid>`; configure the TUN (`ip addr add <ip>/32 dev tun0`, point-to-point, route default, resolv.conf from DNS, MTU 1400..1500). If stock's own tcpip is also configured with the address (it is, through the ATC callback 0x88BD527E -> 0x882B6xxx "set net interface"), nothing breaks as long as no stock app sends data.
3. Opening TUN is Linux-only. No stock call.
4. **Uplink**: reader thread of mocord reads IP packets from `/dev/net/tun` (IFF_TUN|IFF_NO_PI) into a Linux buffer, and from **a stock thread** (it takes DSM semaphores `0x8151D932` with infinite wait, so not from a signal handler or a non-stock thread) calls **`0x80FAAE24(sim, buf, len, cid)`** (cleaner: no 0xA3-byte debug copy, no nsapi lookup) or `0x80FABB5A(buf, len, nsapi)` (needs the nsapi; 0x80F784D0(sim,nsapi) walks slots). `sim` is 0 or 1 (the SIM that has the context), `cid` 1..11. Return 0 = queued; 9437185 = bad arg; 9437187 = DSM alloc failed. mocord's existing "call a stock function from a stock thread" (`later:`-style) is the mechanism; a real queue (one packet per call, or a worker stock thread) is needed. The packet must be a complete IPv4/IPv6 datagram, len <= MTU, buffer may be freed after return (it is copied).
5. **Downlink**: replace kernel function **`0x80FA89B4`** (Thumb, arg r0 = msg*; return value unused) with a mocord function: `sim = *(u16*)(msg+4)`, `cid = *(u16*)(msg+6)`, `for (p = *(pkt**)(msg+8); p; p = p->next /*[0]*/) write(tun, p->data /*[+8]*/, p->len /*[+0xC]*/);` then `0x812D4C0E(first)` frees the whole chain (it loops until NULL, each element via `0x812D48B2`). Ctx validity check `0x80FA60BE(sim,cid)` if you want to keep it. Replace `0x81063566(sim,cid,chain)` as well (same semantics, reached from `0x80FA8044` too). Both are in the kernel image, so patchable. Run the hook in the stock context it is called from (it is called from the DSM/GSNDCP stock thread): `write()` on a TUN fd blocks little; or enqueue into a mocord ring and free after the copy.
   Optionally filter: drop packets whose first nibble is not 4 or 6.
6. Teardown: `AT+CGACT=0,<cid>`; close TUN. On `+CGEV: ME PDN DEACT` or `0x815DFB6C` deactivate ind, the DSM ctx `+1` leaves 2 and uplink returns the packet-freed path.
7. Flow control: nothing stock reads (callbacks 0x81C3AF5C etc. not read), but `0x80FAB00E/0x80FAB0CC` raise "flow control" messages to the DSM task (code 0x2190/0x2191 messages, 0x80FAFxx); not needed for first tests. If the UL queue fills (`0x80FA7DAA` frees on overflow), throttle the TUN reader.

What this does not need: the user-image TCP/IP (InterNiche, `tcpip_main`, T_P_APP). Whether `tcpip_main`/the tcpip glue must still be created for the PDP context to reach state 2 (the ATC activate callback calls into it, user 0x88BD527E) is unknown [?]: ATC's `+CGACT` handler may wait for the TCPIPPS netif setup before answering OK. Test first with activation only and check `AT+CGACT?`.

**Why not the stock netif/"UNet" path**: it runs inside the user stack and needs its netif objects; DSM level is smaller and the same for GSM, UMTS and LTE.

#### Risks / unknowns for Part 1
- DSM ctx +1 == 2 depends on stock marking the context active; if ATC activation waits for the user glue, tcpip_main must run (it is created: docs/modem.md lists it among the 109 threads).
- `0x80FA89B4` replacement: the decompile of the real function has two shared tails (`JUMPOUT`s), confirm with `armdis` that no other caller jumps into its middle (callers: only 0x80FA8FCE per xrefs).
- Layout of `pkt`: `+0` next, `+8` data, `+0xC` length (used identically by `0x80FB6394`, `0x80FABE72`, `0x80FAAE24`) [V]; `+0x10` is the chain's accumulated length, `+0x1C..` tags. Packets in a chain are separate IP datagrams (`0x80FB6394` tests each head byte) [V].

---------------------------------------------------------------------
## PART 2. Call audio

### 2.1 What stock does at a call (facts)

Two layers, both started by the stock **call app** (user image, ccapp.c, runs in T_P_APP which mocord parks):

#### A. ARM side "PS call: enable codec" [V]
User strings: `ccapp.c: CC_ConnectCallReq() PScall Enable codec: %d` (0x880E1A80, code 0x880E168E), `ccapp.c: APP_MN_SETUP_COMPLETE_CNF  PS call Enable codec` (0x880E3FEC, code 0x880E3D34), `ccapp.c: CC_CallStartInd() PS call Enable codec` (0x880E45D4, code 0x880E443E), `CC_OpenAudioTunnel ps=%d ,state=%d , flag=%d` (0x880E1634, function **0x880E13B8(open)**), and `ccapp_a MMICC_ConstructVoiceCodec on =%d` (0x8850A5AC). `CC_OpenAudioTunnel(1)` (user 0x880E1678 path) calls kernel veneer 0x880D99C4 -> **0x8174EA48(dual_sys)**; closing calls 0x880D99BC -> **0x8174EA6A(dual_sys)**.
- `0x8174EA48` -> thunk `0x81791088` -> `0x817574B0`: if `*(0x81C7E74C)` (the CC voice context, set up with the call) is non-NULL -> **`0x817805D8`**: sets `ctx[9] = 1`, `0x817C52C8(ctx[32])`: picks the negotiated speech codec of the call (byte `bearer+368`: 3 = FR?, 8 = ?, 14 = AMR, 15 = AMR-WB by `0x817ABA04`) and calls `0x817AC034` -> `0x817ABD2A`, which builds a 136-byte request {cmd = 1 "open", +0x14 = 2, +0x18 = name code `0x817ABA30(codec, sub)`, +0x1C codec type, +0x20/+0x24 rate fields, +0x28 sub-flag, +0x2C = 8} and calls kernel veneer **`0x813EF9E0` -> user `0x88427138`** (the "voice codec manager", a mutex-protected dispatcher for cmds 0..5). Disable: `0x8174EA6A` -> `0x817574D0` -> `0x81780618` -> `0x817C539E`/`0x817ABF7A` (command 4/stop through the same hook).
- User `0x88427138` calls the kernel audio API (`0x816CC42A`, `0x816CC4A6`, `0x816CC5BC`, `0x816CD0DA`, `0x816CD2E0` = AUDIO_* service calls) and `0x81799676` (admm.c). Those API calls are **blocking messages to thread id 4 = T_AUDIO**: they allocate a signal (`0xA6xx`, e.g. -22978 = 0xA63E), put the caller's result pointer into it, `SCI_SendSignal 0x8151AD70(sig, 4)` and then wait forever on a per-thread semaphore (`0x8151CAF8(.., -1)`).
  **=> With T_AUDIO parked, the calling thread blocks forever. T_AUDIO must run for the stock voice enable path to work.**
- T_AUDIO is created by `0x80F473F8` (os_cfg.c): `SCI_CreateThread(4, "T_AUDIO", entry 0x8174933A, stack 4096, prio 200, queue "Q_AUDIO" 100 deep)` [V]. Entry `0x8174933A` (asm_main.c "audio service manager") is a pure message loop (`SCI_GetSignal 0x8151A402(4)` + a big switch on codes 0xA658.., 0xA6xx) calling the audio objects' callbacks through the handle table. It needs the audio service to have been initialised first (below).
- The "VOICE" audio object's callbacks (registered by `0x81799F44`, user caller 0x88B73724; object name L"VOICE", buffer 800, rate 8000 from `0x81799E98`) are: **Play = `0x81799EFC`**, **Stop = `0x81799EBE`**. They only call `0x80FC2548(1|0)` (layer1_audio.c, "voice enable") [V].

#### B. DSP-side voice start [V]
- `0x80FC2548(enable)` sets `0x81C277B8 = enable` and queues an audio command to the DSP: if `*(0x81C277AC) == 1` directly `0x810108FA(cmd 1, enable, 0,0,0)` (+ `0x81556ECA(enable)`), else an SDL signal (code 0x3CF = 975, 20 bytes, byte `+0x10` = enable) to the layer-1 task (module 93/112). **`0x810108FA(cmd, a, b, c, d)`** is the actual DSP command writer: slot of 12 bytes in the 20-entry **AudCmdQ** at `*(0x81C3C30C) + 7076 + 12*i` (`+0` cmd, `+4` b, `+6` a, `+8` d, `+10` c; write index `*(base+4096+3220)`, read index `+3224`). The other writer, used from the L1 task, is `0x81478F66(cmd*)` into the same queue at `*(0x81C3BFDC)+7076`, indices `+7316/+7320` ("L1 writeAudCmd buffer full!") [V]. The DSP consumes it. Trace names "L1:CmdCodecEnable %d,%d", "L1:CmdVoiceUL %d,%d,%d,%d", "L1:CmdVoiceDL %d,%d,%d", "L1:CmdVoiceLB" (strings at 0x80EB07B0, 0x80EB132C, 0x80EB1348, 0x80EB12E4) belong to the L1 command builders at 0x80EB05A0..0x80EB10A6 (callers of `0x81478F66`).
- User-callable DSP voice entries (veneer -> kernel): `0x80FC1CB8` (VoiceUL, cmd 4: a1,a2,a3), `0x80FC1DEC` (VoiceDL, cmd 5: 4 args), `0x80FC1F2C` (cmd 6, stop/reset; also `0x80FB9DE4(1)`), `0x80FC22BC` (3 args, code 974), `0x80FC2C26` (cmd 10, 4 args + `0x81556EBE`, code 985 = codec enable), `0x80FC2C1E/22` small, `0x80FC3C8C`, `0x80FC49B2`. These come in two forms (direct write if `0x81C277AC == 1`, else signal 977/981/980/974/985 to the L1 task) [V].
- Speech itself: the GSM DSP does the speech codec. docs/gsm-dsp.md found PCM rings in DSP shared block B (`sharedmem_proc.c 0x8147C31C`, 7 buffers of 0x500 at `+0x45B4`) and the voice_process.c / vbc_process.c / "VOICE_PROCESS" object (0x817B07E4; `downlink_data`, `voice_delay`) on the ARM side. **Whether the speech PCM crosses the ARM (voice_process + AUDIO_HAL/VBC AP DMA plays and records it) or goes DSP <-> VBC in hardware is not settled [?].** Evidence for ARM in the path: shared PCM rings, 800-byte VOICE object, the VOICE_PROCESS plugin, "vbc_process_init", `AUDIO_HAL_TASK`. Evidence for hardware path: DAI table 0x8196B75C maps flags `0xC0008000/0x30008000` to DAI id 0x80000000 and codec table 0x8196B6E4 to path 1/2 (docs/linux.md: "the VBC is handed over, no AP DMA"), and `audio_dai_vbc.c` open (`0x81809B18`) takes a different branch when `flags & 0x80` is set. I could not find which flags the VOICE object opens with.

#### C. ARM-side audio plumbing that must exist (T_AUDIO's init) [V list, order I]
`0x80F4E31C` itself contains **no audio call**: the audio service is initialised from the **user image** by a long function at **0x88B72FBE..0x88B73F72** (called by an unresolved path), which calls in this order: `AUDIO_Init 0x816CBD18` (-> `0x81745BFC`: registers MSG service 2 `0x8110DDC0(2,2,0x81745BF4)`, `AUDIO_CM_Init 0x817AD238`, codec plugger manager `0x817AD6E0`, express plugger `0x817C832C`, ARM NV mode manager `0x817BEA68`, DSP NV `0x817D98A0`, voice `0x81799D4E`), then ~60 calls of `acm_main.c 0x817AD2C8/0x817AD31A/0x817AD23C` and `asm_hc.c 0x817C6FDA` (audio device/mode tables), then `0x81799F44` (VOICE object), `0x817B07E4` (VOICE_PROCESS), `0x817ADC54` (apm codec registration x3, 0x88B738A6..), `0x81744B68` (AUDIO_HAL_Init: creates `AUDIO_HAL_MUTEX` and the thread **`AUDIO_HAL_TASK` (queue Q_AUDIO_HAL_TASK, entry 0x81744AA0, prio 199)**; user call 0x88B738C6), `0x80FC2C1E/22/26`, a few `AUDIO_*` calls (0x816CD0DA etc., which block on T_AUDIO). T_AUDIO also uses the NV audio parameter sets (audio_nv_arm/dsp) and `NV` is available in mocord.
Hardware these touch: audio codec digital block, VBC, ADI analog codec (below); AP DMA channels for the VBC FIFOs only when the ARM plays/records PCM.

### 2.2 Hardware (all documented in docs/linux.md; the Linux driver `ums9117-audio.c` uses the same)
| Block | Base | Used by stock | Used by Linux driver |
|---|---|---|---|
| APB regs (EB/RST, `VBC_CTL` +0x20 bits 19:18 "who drives the VBC") | 0x402E0000 (+0x1000 set, +0x2000 clear) | yes (clock enable bits 0x60000 codec, 0x80000 VBC; resets) | yes (clears 19:18 = "AP drives"; **I**: setting them is the DSP handover) |
| VBC (DA/AD FIFOs 0x40021000..0x40021014, levels +0xE4/+0xEC, FIFO ctl +0x18) | 0x40020000 | yes | yes (playback only) |
| Codec digital part ("AUD") | 0x40000000 | yes | yes |
| SC2720 analog codec ANA / CFGA / global (module en 0x40608C08, clk 0x40608C0C, reset 0x40608C14) over ADI | 0x40608700 / 0x40608800 / 0x40608C00 | yes (`sprd_codec_state_v0.c`, SC2720 PA `0x812C3450`, headset detect through ADC) | yes (DAC, lout, PA) |
| AP DMA | 0x20100000 (requests 29/30 DA, 31/32 AD) | yes when the ARM plays/records | yes |
Not in the Linux driver: ADC/microphone path, earpiece route, headset detect, sidetone, volume curves from NV. Stock's earpiece/main-mic/hp-mic functions: `__sprd_codec_ap_main_mic 0x8178250C`, `_ap_adc 0x81783230`, `_ap_lout`, `_ap_hp 0x817834..`, `_ap_hp_depop`, headset `__sprd_codec_headset_*` (0x812AA..), `AUDIO_DM_HwCodec_SetSamplerate` (0x81783B04). Gains, PA byte and ADC gains come from the audio calibration NV via the user image (audio_nv_*).
The call path needs the DAC/earpiece/lout, the ADC with mic bias and PGA, the interface clocks, and (if hardware path) the VBC in DSP mode; if the ARM is in the path also both VBC DA and AD FIFOs with DMA and 8 kHz.

### 2.3 Does T_AUDIO have to run? Smallest set-up
- For the **stock path** (ccapp "PS call Enable codec" chain -> user 0x88427138 -> AUDIO_* calls): **yes**, T_AUDIO (thread 4, entry 0x8174933A) must run, `AUDIO_Init` (0x816CBD18 and the audio table init 0x88B72FBE..) must have run first, and `AUDIO_HAL_TASK` must be alive. T_AUDIO is parked in mocord, and every AUDIO_* call would block (V from the code above). The 109 threads include AUDIO_HAL_TASK only if audio init ran [?].
- **What the call itself needs** (the stock call app is not running, so you must do its job): the kernel side of the call (CC) does not touch audio. The sequence the app does at connect/start is exactly: (1) `0x8174EA48(dual_sys)` (PS call enable codec; needs `*(0x81C7E74C) != 0`, i.e. the call exists) and on end (2) `0x8174EA6A(dual_sys)`; (3) the user-side tunnel/route (`MMICC_ConstructVoiceCodec` 0x8850A5AC -> audio device switch 0x8804B978(0, device) per docs/calls-and-sms.md: 0 earpiece, 2 loudspeaker, 0x11 BT) that opens the VOICE audio handle (the "audio handle" at 0x81E3AD58+0x14).
- **Smallest working set I can justify from the code** (all "stock owns the codec"):
  1. Run T_AUDIO (remove `park:T_AUDIO`) and the user-image audio init function 0x88B72FBE (with AUDIO_HAL_TASK) from a stock thread after the modem init (needs NV audio data; it may call the SPI/ADI codec via drivers). Possible traps: it also touches DMA, ADI, VBC, LCD-less; unknown what else it pulls in.
  2. On call start (`+CLCC` state / CC signal 0xA15F START_IND or 0xA161/0xA162 SETUP_COMPLETE): call `0x8174EA48(sim)`; on release `0x8174EA6A(sim)`.
  3. Open the VOICE handle and select the route: `AUDIO_*` calls the app makes (`MMICC_ConstructVoiceCodec`, `0x8804B978(0, dev)`): addresses in docs/calls-and-sms.md. [?: exact argument list not decoded.]
  **Alternative, smaller and not needing T_AUDIO**: skip the audio manager and do its DSP effect directly: `0x80FC2548(1)` (VOICE_Play) at connect and `0x80FC2548(0)` (VOICE_Stop) at release, plus the VoiceUL/DL parameter commands `0x80FC1CB8`, `0x80FC1DEC` and codec enable `0x80FC2C26` with the values the stock call passes (not captured [?]). Linux then drives the codec, mic and earpiece itself (extend ums9117-audio.c), and Linux or stock moves the PCM. This works only if the speech path is DSP<->VBC in hardware (then Linux needs the VBC handover and the analog routes) or Linux implements the PCM ring transport to block B (docs/gsm-dsp.md, `0x8147C31C`...), which is "3g" in docs/gsm-dsp.md (medium to large, unproven).
- Each variant is **unverified on the phone**. The stock variant needs no register knowledge but pulls the whole audio stack (and DMA/ADI use that must not clash with the Linux driver, which has to be closed during calls: the DMA channels 0/1 interrupt masking in `ums9117-audio.c` probe, the codec reset in `prepare`, the VBC reset in dai init, would fight stock).

### 2.4 Ring tone
Not needed from stock. Stock plays the ringtone from the call app (MMISRVAUD tone handle, `CreateToneHandle ... is_incall` 0x8879B9E8) in T_P_APP; mocord does not run it. The incoming `CALL_SETUP_IND` (0xA165) is visible to ATC (`RING`/`+CRING: VOICE` 0x886AF470 on the AT side), Linux can ring through its own ALSA path using the existing driver (loudspeaker). One caveat from docs/calls-and-sms.md: a CALL_START_IND with `s_dial_method == 0` is treated as an AT call by the call app and ignored; this does not apply when T_P_APP is parked, but then `CC_CallStartInd -> PS call Enable codec (0x880E443E)` also never runs, so step 2 above has to be done by mocord on incoming call too if early media or network announcements matter.

### 2.5 Recommendation
**Preferred (works with least new RE): let stock own the codec during calls.** Linux's `ums9117-audio.c` is closed (no PCM open, DMA irq masks released, a `/dev/` handshake or sysfs "release") while a call is up; mocord runs T_AUDIO + the audio init (0x88B72FBE with AUDIO_HAL_TASK), then at call connect invokes the same kernel entries the call app uses (`0x8174EA48`, handle/route calls), and at hang-up `0x8174EA6A` and the route close. Ring tone and all other sounds stay in Linux. This needs a PC test with the audio init in the emulator and then one phone call to a test number.
**Fallback / second step: drive the codec from Linux** and start only the DSP voice path with `0x80FC2548(1)` + VoiceUL/DL/codec-enable commands; requires deciding whether the PCM crosses the ARM (read `voice_process.c` 0x817AE482..0x817B0B34, `sharedmem_proc.c 0x8147C31C` and L1 consumer at 0x80EB05A0..0x80EB10A6) and adds microphone/earpiece to the Linux driver. Do not start this before the first variant fails.

---------------------------------------------------------------------
## Not determined (summary)
- Who is the normal DL client of stock's tcpip netif and where the four registered MNGPRS callbacks are read (probably nowhere).
- Output layout of `AT+CGCONTRDP`; field layout of the 44-byte PDP info (`0x80F6B3A6`); MTU source.
- Whether `AT+CGACT` completes without the user glue / `tcpip_main`, and whether stock PPP over MUX is enabled ("no ppp supported").
- Who calls the audio init function at 0x88B72FBE; the argument lists of the AUDIO_* calls inside user 0x88427138; flags the VOICE object opens the AUDIO_HAL with; whether speech PCM crosses the ARM; the DSP command values stock sends at connect (cmd ids 1/4/5/6/10 args); who sets `*(0x81C7E74C)`; what `*(0x81C277AC)` (the direct/signal selector) is at call time.
- No phone test of anything above. All addresses are from the kernel image dump (`code.bin`) and `user.bin`; names such as "RAT 1..4" are my inference.

<a id="63-wifi-bt"></a>

## Wi-Fi and Bluetooth under Linux (2026-11-15)

Follows docs/connectivity.md (the Marlin2 transport). The first steps need no kernel
change. CONFIG_TUN is already in the kernel, so Wi-Fi is a user-space
daemon, `wcnd` (`os/linux/rootfs/src/wcnd.c`), with a TAP device as `wlan0`.
The daemon lives on the card (`/sdcard/.weaveros/bin/wcnd`). The image only
gets a `/bin/wcnd` link.

### State

| Step | State |
|---|---|
| Chip up, GET_INFO, `WIFI_CMD_OPEN` (station, our MAC) | **seen on the phone** 2026-11-15: open answered status 0, first credit event `20 4 4` |
| Scan | **works on the phone** 2026-11-15: 3-4 WPA2 networks nearby with SSID, channel and signal (e.g. -35 dBm); the results come up the data path, not as event 0x83 (section 3) |
| Connect (open / WPA2-PSK CCMP), data path, DHCP, routes | written from the stock code; **not yet run**: every network nearby is WPA2 and no test password was given |
| Crypto (SHA-1, PBKDF2 PMK, 802.11 PRF, AES key unwrap) | checked on the PC against the IEEE 802.11 / RFC 3394 test vectors |
| wtui Settings > Network > Wi-Fi (on/off, scan list, password typing, connect, disconnect, forget), status-bar bars, start at launch when left on | built (ARM), not run on the phone |
| Apps: `dev_wifi_*` / `dev_bt_*` (perms `wifi`, `bluetooth`, owner asked), SDK `weaver_phone::{wifi, bt}`, PROMPT.md, docs/phone-agent.md | built; the PROMPT.md example compiles |
| Bluetooth HCI | not started (section 6) |

### 1. Where the stock code is

The stock Wi-Fi host is Unisoc's "uwp" port of sprdwl. The command layer
is in UserImg `0x885e0170..0x885e2d34` (builders, event dispatch). The
SDIO glue is at `0x880f5c04..0x880f76bc`. The `uwp_mgmt_*` callers are in
the kernel image at `0x811f0534..0x811f3626`, and they reach UserImg
through veneers at `0x813ef5xx`. On top of that, stock runs a full
**wpa_supplicant** (UserImg strings `[wpa_supplicant]EAPOL: ...`, driver
`wpa_driver_uwp_*` at `0x8808e25a`). The EAPOL 4-way handshake is done on
the host, and the keys go to the chip with `WIFI_CMD_KEY`. The connect
command has a `psk` field, but stock fills it only from a rarely set
association parameter. wcnd therefore does the handshake itself and sends
`psk_len` 0 (docs/connectivity.md guessed that the firmware does it; that is not how
stock works).

IDA scripts: `xd.py` (decompile every function that references a string or
lies in a range) in the session scratch. The databases are copies of
`/mnt/data/agent-scratch/net-re/{k,u}/*.i64`.

### 2. Commands (packet type 2, subtype 0)

Header (`0x885e0170`): byte 0 = `0x10 | mode << 5` (sync, mode 0 for
GET_INFO, 1 = station for everything else), byte 1 = id, u16 total length,
u32 tick, s8 status (answer), 3 bytes 0, payload. The answer has the same
id and `byte0 & 7 == 0`.

| Id | Name | Payload (stock builder) |
|---|---|---|
| 3 | OPEN | mode, `MEMORY[0x81c5c4a0]` (0 seen), MAC[6] (`0x885e0f9c`) |
| 4 | CLOSE | mode (`0x885e1024`) |
| 10 | CONNECT | 82 bytes (`0x885e09b6`): u32 wpa_versions (2 = RSN), bssid[6], channel, auth (0 open system), pairwise\|0x80, group\|0x80, akm\|0x80, mfp, psk_len, ssid_len, psk[32], ssid[32]. Cipher = suite type (CCMP 4, TKIP 3 from the supplicant bit), AKM 2 PSK, 4 FT-PSK, 6 PSK-SHA256, 8 SAE; open = 0x80 everywhere |
| 11 | SCAN | u32 channel bits (bit n-1 = channel n), u32 0, u16 ssid bytes (+ u8 len, ssid) (`0x885e093e`); answer 4 bytes |
| 13 | DISCONNECT | u16 reason (`0x885e0c70`) |
| 14 | KEY | sub 3 add: idx, pairwise, mac[6], seq[8], cipher, len, key (`0x885e13f2`); sub 4 delete; sub 2 default |
| 16 | GET_STATION | answer 18 bytes, byte 1 = signal dBm (`0x885e105e`, kernel `0x811f21c0`) |
| 25 | SET_IE | type (3 = association request, 8 = SAE), u16 len, IE (`0x885e109a`) |
| 26 | NOTIFY_IP | 4 (or 16) bytes address (`0x885e1976`) |

### 3. Events (`0x885e2140`)

`byte0 & 7 == 1`. Byte 1 is the event and the payload starts at +12:

| Event | Payload |
|---|---|
| 0x80 CONNECT | status (0 ok, 2 roamed, 1/3 failed), bssid, channel, s8 signal, u16+req IE, u16+resp IE, u16+beacon IE |
| 0x81 DISCONNECT | u16 reason |
| 0x82 SCAN_DONE | 1 done, 2/4 other, else aborted |
| 0x83 MGMT_FRAME | type (4 = scan result), channel, s8 signal, ?, bssid[6], u16 len, then the 802.11 frame (IEs at +36) (`0x885e1b36`) |

On the phone this firmware never sent 0x83 during a scan. The beacons and
probe answers come as data packets of type 0x40 (byte 1 bits 7..5 = 2):
8-byte data header, the 802.11 frame, then a trailer whose length is the
low 5 bits of byte 1 (12). The trailer starts like 0x83: `04` (scan),
channel, s8 signal, e.g. `04 01 b4 00 .. eb 00` = channel 1, -76 dBm.
wcnd reads both forms.
| 0xb3 FLOWCON | credits: shared, data list 1, data list 2 (`0x880f6bf8`) |

### 4. Data (packet type 2, subtype 1)

TX (`0x885df3d8`, called by kernel `0x811f05c4` with offset 2, type 0):
byte 0 = `0x02 | mode << 5`, byte 1 = offset 2, u16 total length (10 +
frame), bytes 4..6 0, byte 7 = which credit paid (0 shared, 1 the list's
own), 2 pad bytes, then the Ethernet frame. Every frame costs one credit
(shared first, `0x880f5e02`). RX (`0x885df4dc`): byte 1 bits 7..5 = kind
(0 normal), bits 4..0 = offset. The frame is at `8 + offset`. With byte 0
bit 4 set, a data frame also carries credits at +4..+6.

### 5. wcnd

- `wcnd daemon` (log `/tmp/wcnd.log`): chip up (`wcnctl up` steps),
  GET_INFO, OPEN, TAP `wlan0` (carrier off until associated). Control:
  `/run/wcnd.sock`, one line per connection, SSID and password in hex.
  The status text is also kept in `/run/wcnd.state`.
- Networks: `/sdcard/.weaveros/wcn/networks`, one line per network,
  `SSIDHEX PMKHEX` or `SSIDHEX open`. Only the PMK is stored, never the
  passphrase. The MAC is random and locally administered, kept in
  `/sdcard/.weaveros/wcn/mac`.
- Auto-connect: while idle with saved networks, it scans every 60 s and
  joins the strongest saved one.
- Supported: open networks and WPA2-PSK with CCMP pairwise (group CCMP or
  TKIP), plus group rekeys. Not supported: WPA1/TKIP pairwise, WEP,
  WPA3-SAE, 802.1X, hidden SSIDs, 5 GHz (the chip is 2.4 GHz only).
- DHCP: busybox `udhcpc -f -i wlan0 -s /sdcard/.weaveros/bin/wcnd`, so
  the same binary is the script. On `bound` it sets the address, runs
  `ip route replace default via GW dev wlan0` (this replaces mdm0's
  default) and writes `/etc/resolv.conf` (the mobile one is kept in
  `/run/resolv.mobile`). On disconnect, the mdm0 default and DNS are put
  back. If phoned later puts mdm0 back, a 15 s check routes through Wi-Fi
  again. **Wi-Fi is preferred over mobile data** without touching phoned.
- Chip sleep: wcnd wakes the chip once and never grants sleep. The chip
  stays awake while Wi-Fi is on, which costs battery. Stock's
  sleep/wake handshake (docs/connectivity.md section 3) is a later step.
- No interrupt: CCCR 0x05 is polled every 3 ms while traffic flows, 25 ms
  when connected and idle, and 150 ms when disconnected.
- FM and Bluetooth while wcnd runs: `wcnctl fm|bt ...` sends its command
  line to wcnd, which runs it with the same code and returns the output
  and exit code. Wi-Fi packets that arrive meanwhile still reach Wi-Fi.

### 6. Bluetooth (not started)

The kernel has no `CONFIG_BT`. BlueZ in the kernel (bluetooth core, HCI
vhci, L2CAP, RFCOMM) adds roughly 300 to 400 KB of RAM plus an OTA, and
userspace BlueZ (`bluetoothd`, D-Bus) does not fit in ~11 MB free. The
achievable plan is a small user-space host in wcnd on the BT channel
(docs/connectivity.md section 6: commands by direct transfer to `0x51004000`, events
on packet 0/0), with HCI reset, NV 401 address, inquiry (scan), SSP
just-works pairing and a stored link key. A profile such as OBEX push or
HID keyboard needs L2CAP (+ RFCOMM/OBEX or HID) on top: about 1500 lines
of C. A2DP needs SBC encoding and the audio path, which is out of reach
for now.

### 7. wtui and apps

- `os/linux/tui/src/wifi.rs` is the client: socket requests, the state file
  for the status bar (read at most every 2 s), and `/sdcard/.weaveros/wcn/on`
  (Wi-Fi left on, so `wifi::boot()` starts wcnd when wtui starts).
- `apps/wifi.rs`: the Settings screen. Every socket call runs on a thread.
- `devapi/wifi.rs`: imports for apps, platform caps 38 (Wi-Fi) and 39
  (Bluetooth, always 0 for now).
- Not wired yet: a devlink/MCP endpoint (`wifi status/scan/connect` over
  devlink would be thin wrappers around `crate::wifi`).

### 8. To test when the phone is free (in this order)

1. Done: `wcnd -v daemon; wcnd scan` shows networks.
2. `wcnd connect SSID` on an open network: CONNECT event, then
   `ip addr show wlan0` and `ping -I wlan0`. This checks the data header
   (offset 2, credits).
3. `wcnd connect SSID PASSWORD` on WPA2: `/tmp/wcnd.log` should show
   "eapol 1/4 -> 2/4" and "3/4 -> 4/4", then DHCP. A "bad MIC" on message
   3 means a wrong password or a wrong PTK input order.
4. Settings > Wi-Fi with the same steps; the status-bar bars.

<a id="61-wcn-protocol"></a>

## Marlin2 (Wi-Fi / Bluetooth / FM): the protocol after the firmware start (2026-11-15)

Status (2026-11-15, image d158ca3f, `wcnctl` sha256 `584ae89d...`): **works on
the chip.** From a cold chip (`wcnctl power cycle`) `wcnctl probe` loads the
firmware, completes the calibration handshake, and Bluetooth, FM and Wi-Fi all
answer a command. Section 12 has what was run, what came back, and the four
fixes that made it work. Sections 1 to 9 were read from the stock code first;
each one now says what the chip confirmed. Everything
below comes from the phone's own images (UserImg
`dump/backup-20261106-093440/user.bin`, base `0x88000000`; kernel
`dump/hello-20261106-092734/kernel.bin`, base `0x80E65E00`) decompiled with
IDA (databases and listings in `/mnt/data/agent-scratch/wcn-re`, earlier
work in `/mnt/data/agent-scratch/net-re`). Addresses in `[]` are stock
functions. "Verified" in this page means "read from the stock code", not
"seen on the chip". Section 9 lists what is guessed. Companion pages:
docs/connectivity.md (power-up, firmware download, stage 1 driver), docs/linux.md (FM plan).

The user-space side is `os/linux/rootfs/src/wcnctl.c` on top of `/dev/wcn`
(section 10). After one kernel flash with `/dev/wcn`, every further step
(calibration, packets, FM, BT, Wi-Fi commands) is user-space code.

### 1. The layers

```
Wi-Fi sprdwl cmd/event/data   BT H4 (HCI)    FM = HCI vendor cmd 0xFC8C
          \                      |                  /
           packet header (type, subtype, length)  "sdiom" mux
                        |
        SDIO function 1: packet mode (addr 0x20) and direct transfer (addr 0x0f)
        function 0 vendor registers: interrupt, sleep/wake
        chip interrupt line GPIO 18 ("pub_int")
```

Not SIPC and not shared memory: the kernel strings `fm_sipc_thread` and the
`spipe` names are only the stock kernel's local naming for the FM and log
byte streams. On the wire there are only SDIO and the header below.

### 2. After the start: calibration block and "ready" (marlin_write_cali_data, marlin_read_cali_data)

Stock `0x883a702e` (called from the power-up `0x883a7748` after the firmware
download and `marlin_start_run`): download, start, `0x883a6370` (write
calibration), `slp_mrg_enable_irq` (`0x8845a226`), then wait up to 30 s on an
event ("wait cp2 notify"), then log "cp2 is running".

All memory accesses are direct transfer (section 4). Chip addresses:

| Step | Access | Stock |
|---|---|---|
| 1 | read `0x60300004` ("ahb0"), OR `0x20`, write it back | `0x883a6370` |
| 2 | write **3908 bytes** at `0x70040010`: 616 bytes WiFi config then 3292 bytes WiFi calibration data. Source in stock: NV items 409 (first 616 of 888 bytes) and 417 (3292 bytes), read by `0x88c1518c` / `0x88c1526a`; written, read back and compared ("verify data... Pass") | `0x883a6370` |
| 3 | up to 20 times: read `0x70040004`; it must be `0xCCCCCCCC` ("[alive]"), else wait 100 ms. Stock goes on after 20 tries anyway | `0x883a6370` |
| 4 | write `0xAAAAAAAA` to `0x70040000` ("Notify cp to start cali") | `0x883a6370` |
| 5 | function 0 register `0x1C0` (REG_AP_INT_EN0) |= `0x07`; enable the GPIO 18 interrupt | `0x8845ae42` |
| 6 | the chip calibrates, then raises its interrupt: function 0 `0x1F0` bit 0 (seen on the chip within a second; polling `0x1F0` is enough) | slp_mgr task `0x8845a4f2` |
| 7 | read 3292 bytes at `0x70040010` (the calibration results; stock saves them to NV 417 if byte `0xd7 & 0x10` of the config says so and `is_calibrated` byte 1 of the data is 0), write `0xBBBBBBBB` to `0x70040000` ("marlin_read_cali_data: completed"), post the "cp2 notify" event | `0x883a5cfe` |

The calibration data of this phone is already in NV: item 417 in
`dump/backup-20261106-093440/nv.trimmed.bin` at file offset `0x2183c` (+4 for
the item header {u16 id, u16 length}) has `is_calibrated` = 1 and 2446
non-zero bytes; item 409 (config) at `0x214ac`. `scripts/build-linux.sh`
cuts the two blobs into `/lib/firmware/itel/wcn-cal.bin` (616 + 3292 bytes,
never in the repo: it is the phone's own calibration). An all-zero block
may also make the chip calibrate from scratch (not checked; stock sends
whatever NV holds, after a factory reset it would hold defaults).

On the chip: the alive tag at step 3 was `0xCCCCCCCC` once (the firmware had
been restarted without a power cycle) and was **not** set after a cold power
cycle, but calibration still finished, as stock's "go on after 20 tries"
allows. Step 1's `0x60300004` read `0x73` after a run (bit 5 already set).

Before step 2 the stock code also reads the 616-byte config for a version
check ("conf ver"); the layout of the config is not decoded and is not needed
to forward it.

### 3. The chip interrupt and sleep handshake (slp_mgr)

Registers on **function 0** of the chip (CMD52 with the 17-bit address; Linux
needs `MMC_QUIRK_LENIENT_FN0`, which `ums9117-wcn.c` sets):

| Reg | Name (stock log text) | Use |
|---|---|---|
| `0x1C0` | REG_AP_INT_EN0 | `|= 7`: enable status bits 0..2 towards the AP |
| `0x1F0` | pub status (`pub-sts`) | read on every GPIO 18 interrupt. Bit 0 = calibration finished, bit 1 = "cp2 ack" of a wake request, bit 2 = "cp2 allows sleep" |
| `0x1D0` | clear | stock reads it, ORs the status it saw and writes it back (acknowledge) |
| `0x1A2` | wake | AP wakes the chip: write 0 (then wait for status bit 1 up to 1000 ms; retry once with a write of 1, 100 ms, write 0). Write 1 = let it sleep |
| `0x1B0` | sleep request | `|= 2` together with 0x1A2 = 1 when the AP allows sleep |
| `0x184` | cp2 status | read for the "cp2 status" log; `1` = answering |
| `0x1BC..0x1BF` | stbba | 32-bit value read with the status in error paths; meaning unknown |
| `0x05` (CCCR) | SDIO interrupt pending | bit 1 = function 1 has data (see section 5) |
| `0x1CA` | vendor | `|= 3` at attach (already in stage 1) |

`slp_mgr` (stock task `0x8845a4f2`): on a GPIO 18 event read `0x1F0`,
acknowledge, bit 0 runs the calibration read-back of section 2, bit 1
releases the wake wait, bit 2 allows the chip to sleep only when no
subsystem has forbidden sleep (Wi-Fi forbids it while it has traffic, BT
holds a 500 ms timer `g_bt_sdio_delay_sleep_timer`). Before every host
access the stock code calls `slp_mgr` wake (`0x88459ed4`) if the chip may be
asleep. A host that never acknowledges "allow sleep" keeps the chip awake;
that is the simplest first-test behaviour and is what `wcnctl` does.

GPIO 18 (bank 1, bit 2 of the GPIO block `0x40280000`, registers as in
mainline `gpio-sprd`: IS `0x0c`, IBE `0x10`, IEV `0x14`, IE `0x18`, RIS `0x1c`,
MIS `0x20`, IC `0x24`, INEN `0x28`) is enabled through `0x8838a79c`. The
trigger type is not decoded (Unisoc's open driver uses a high level; the
driver defaults to that and `/dev/wcn` can change it).

### 4. SDIO transfer modes

Function 1, 512-byte blocks (stage 1 sets this):

- **Direct transfer** (`sdiom_dt_write 0x8869579e`, `sdiom_dt_read
  0x88695b58`): 32-bit chip address into function 0 `0x15C..0x15F`, data
  through function 1 address `0x0F`, incrementing CMD53. Chip RAM, registers,
  the calibration block, **and the Bluetooth transmit window** (section 6).
- **Packet mode** (`sdiom_sdio_pt_write 0x88694f1c`, `_write_raw 0x88694f9e`,
  `_pt_read 0x88695024`): CMD53 on function 1 address `0x20`, fixed address.
  A write is rounded up to a multiple of 512: `(len + 511) & ~511`.
- **Lengths that are not a multiple of 512 (seen on the chip).** Stock's host
  helper (`0x886b7d94`) sends whole 512-byte blocks (block mode, up to 511
  per command), then the rest in byte mode, **both to the same SDIO address**
  (`0x0f` or `0x20`). Linux's `sdio_memcpy_toio/fromio` moves the address
  forward for the tail of an incrementing transfer (`0x0f + 3584 = 0xe0f` for
  the 3908-byte calibration block), which is not the direct-transfer port: the
  first run died there with `ETIMEDOUT`. `wcnctl` splits such transfers in
  two, each with the chip address set again. Also: Linux sends a write of
  exactly 512 bytes in byte mode (count 0), stock as one block; an FM packet
  sent that way crashed the firmware once ("Mpufault"), so `wcnctl` pads
  packet writes to 1024 bytes (block mode) on such a kernel.
- **Kernel uapi version 2** (`wcn_info.version`, image after 2a063754): the
  driver's own transfer helper `wcn_rw()` does it the stock way for
  `WCN_IOC_DT`, `WCN_IOC_PT`, function-1 `WCN_IOC_CMD53` and its own firmware
  download: whole 512-byte blocks in block mode (at most 511 per command)
  through `mmc_io_rw_extended`, then the rest in byte mode, every command to
  the same SDIO address; 512 bytes go as one block. `wcnctl` reads the
  version and sends one ioctl (no split, no 1024 padding) on version 2, and
  keeps both workarounds on version 1.
- After a failed packet transfer stock reads `0x184`, `0x1BC..0x1BF`, writes
  function 0 register 6 = 1 (abort) and runs a "dummy data read"
  (`0x886963ee`).

### 5. Packet format (type, subtype, length)

Every message on packet mode is a 32-bit little-endian header followed by the
payload padded to 4 bytes (sdiom `tx_pack` log `0x8818d652`, parser
`0x8818d81c`, `0x8818d936`, `0x8818d9c4`, TX copy `0x887b7564`):

```
bit 31..28  type     0..3 (15 = padding packet, skipped)
bit 27..24  subtype  0..3
bit 23      end marker (header word 0x00800000 = no more packets in this buffer)
bit 22..7   payload length in bytes (1..0x2800), not padded
bit 6..0    zero
```

**TX buffer**: one or more `[header][payload padded to 4]`, then the word
`0x00800000`, zeros up to a multiple of 512, one fixed-address CMD53 write to
function 1 address `0x20` (`sprdwl_send_packet 0x880f5c04`: `(used + 515) &
0xFE00`).

**RX read**: when the chip has data stock reads **N bytes** (multiple of 512)
from function 1 address `0x20` (`0x886b85b8`):

- N starts at 2048.
- The **last 8 bytes** of the buffer are a trailer: `u32 used_len` (sum of the
  payload lengths in this buffer) and `u32 next` (queued bytes still waiting,
  0 = none).
- The next N = `(next + 8 * ((next >> 10) + 1) + 575) & ~511`, at most
  `0x2800` (10240); 2048 again when `next` is 0 (`0x88457a8e`).
- The buffer is parsed header by header while the parsed length is below
  `used_len` and the end marker is not set. A header is valid when type < 4,
  subtype < 4, length <= `0x2800` and the 15 bits of length are not all zero.

How the host learns that data is waiting: stock uses the **in-band SDIO
interrupt** of function 1 (SDIO1 interrupt 58, "SDIO1_IRP"), not GPIO 18. The
Linux host driver `ums9117-mmc.c` has no SDIO interrupt support. Two ways
without it: read function 0 CCCR `0x05` and test bit 1 (`wcnctl` does this
every 10 ms while waiting) or, if that bit proves unusable, read a 2048-byte
packet blindly. CCCR `0x04` (interrupt enable) may have to be set to `3` for
the pending bit to appear; `wcnctl r0 0x05` / `w0 0x04 3` tests this.

**Seen on the chip:**

- CCCR `0x05` bit 1 shows queued data **only after CCCR `0x04` = 3** (master
  + function 1 interrupt enable). With `0x04` = 0 answers sat in the chip and
  `0x05` stayed 0. `wcnctl` sets it before the first read.
- The low 7 bits of a received header are 1s (`0x000003ff` = type 0, sub 0,
  length 7); stock ignores them (`(u16)(h >> 7)`), so does `wcnctl`.
- A buffer usually **starts with a type-15 padding packet** of length 60
  (`7f 1e 00 ff`), and the area after the last packet is `0xff`. Stock skips
  type 15 without counting it (`0x8818d936`); the trailer's `used` counts only
  real payload bytes (7 for one 7-byte event).
- One answer per read in practice (`next` = 0).
- Type 3 carries the firmware's text log (type 3 sub 3 for asserts, e.g.
  "WCN Assert in nvic_fault.c line 132 ... [Mpufault!]") and type 3 sub 1/2
  binary log records; `wcnctl` prints and ignores them.

**Channel map** (the host side handler table `0x81e9c7c0`, 4 x 4 entries,
filled by `0x886b86b0`; the defaults `0x8818d0ca...` just drop the packet):

| type, subtype | Used for | Evidence |
|---|---|---|
| 0, 0 | Bluetooth: HCI events and ACL data **from** the chip (H4 framed). BT commands go **to** the chip by direct transfer, not by this channel | handler registered by the BT driver `0x80f3ba60` -> `0x881641a8(0,0,cb)`, rx callback `0x80f3b9ec` copies the payload into a ring |
| 0, 1..3 | log / "mdbg" and AT text (at+loopcheck, at+getchipversion, at+spatgetcp2info, at+armlog, startwcn, dumpmem); `mdbg_comm_write` sends channel 3 | `0x886b5f84`, `0x88457dcc` |
| 1, 0 | FM: commands in, events out | `fm_send_cmd 0x811c750e` -> `0x886b8a22(buf, len, 1, 0)`; FM rx handler `0x811c74f6` |
| 2, 0 and 2, 1 | Wi-Fi (sprdwl): both go to `sprdwl_sdio_rx_handle 0x880f6bf8`, which looks at the first payload byte | `0x880f76bc` registers `(2,0)` and `(2,1)` |
| 3, x | not used by any host handler found | |

For TX the Wi-Fi side puts type 2 and `subtype = byte 20 & 0xF` of its message
descriptor (`sprdwl_packet_txinfo 0x880f5d4a`); which subtype a command uses
is **not** decoded (0 for commands and 1 for data is the guess; the rx
registration suggests that).

### 6. Bluetooth

- Host enables it with module id 0 (`marlin_open 0x883a7e42(0)`: pure host
  bookkeeping when the chip already runs, no packet is sent).
- **TX** (`0x80f3b98c`, `0x80f3bac0`): the H4 packet (indicator byte, 01
  command, 02 ACL) is copied to a buffer, **padded with zeros to a multiple of
  8 bytes**, the BT sleep timer (500 ms) is armed, sleep forbidden, and the
  buffer is written by **direct transfer to chip address `0x51004000`**
  (`sdiom_dt_write_bt 0x886963ee`).
- **RX**: packets with type 0, subtype 0; the payload is the raw H4 bytes
  (`04 0e ...` events, `02 ...` ACL).
- Config: the BT driver reads NV 401 (8 bytes: `3e 62 93 1e a3 6c 25 00` on
  this phone, a 6-byte BD address and two more) and NV 409 (888 bytes RF
  config, `bt_prod.c` `0x80f3af4e`; defaults built in when NV 409 is missing)
  and the BT stack sends them to the chip with vendor commands
  (`HCI_MARLIN_WRITE_PSKEY`, `HCI_MARLIN_WRITE_RF`, strings at `0x8829d714`).
  Their opcodes are not decoded yet. A bare HCI Reset / Read Local Version /
  Read BD_ADDR should already answer without them.
- A Linux HCI later: `/dev/vhci` with a user-space daemon that moves H4
  packets: commands -> direct transfer to `0x51004000` (pad to 8), events/ACL
  <- packet (0,0), ACL out the same way as commands (the stock code uses the
  one write path for all H4 types).

### 7. FM (all facts from kernel.bin `0x811c7xxx`)

FM commands are **HCI vendor commands** carried on packet (1, 0):

```
TX payload: 01 8C FC (len+1) CMD  P0 P1 ...        (H4 command, opcode 0xFC8C)
RX payload: 04 0E len ncmds 8C FC  STATUS DATA...  (command complete)
            04 FF len 30 00 ?? ?? FREQ_LO FREQ_HI  (vendor event: seek result)
```

`fm_send_cmd 0x811c750e` waits up to 50 x 20 ms = 1 s for the answer;
`fm_recv_and_dispatch_data 0x811c7376` takes events of H4 type 4 only.
The command byte is `CMD`; payload bytes `P`:

| API (stock) | CMD | Payload | Answer data (after the 6 header bytes) |
|---|---|---|---|
| FM_Open `0x811c7ca6` | 0 | `00 01` | status |
| FM_Close `0x811c7cfc` | 18 | `00` | |
| mute / unmute `0x811c7c2c` | 2 | `01` / `00` | |
| tune (FM_ManualSeek) `0x811c7d20` | 1 | u16 LE = frequency in 10 kHz units (101.1 MHz = 10110); stock mutes first and unmutes after | status, RSSI, SNR, u16 LE frequency (10 kHz units) |
| auto seek `0x811c7db2` | 4 | u16 LE frequency (10 kHz), byte direction | status; the result comes later as the vendor event `04 FF .. 30 00 .. .. f_lo f_hi`, stock waits up to 300 x 50 ms = 15 s |
| antenna `0x811c7bda` | 27 | `00` long (headset cable), `01` short | |
| scan level `0x811c8020` | 11 | level byte | |
| register write/read `0x811c804c` / `0x811c80b2` | 34 | 10 bytes: `00`, u32 address, u32 value, ... (write); read answer bytes 6..9 = value | |
| noise scan, tune-mode and audio-mode parameters, data capture | 23, 24, 25, 26, 28 | see the `FM_OPERATION_*` functions `0x811c8274..0x811c85d2` | |
| info (RSSI, pilot, AGC, frequency offset, seek count, ...) | 48 | one byte: info number 1..12 | 4 data bytes |

Open sequence in stock (`0x811c7ca6`): wait for "marlin ready", register the
(1,0) handler, open module id 1, send CMD 0 with `00 01`. Close: CMD 18, close
module 1. Volume is **not** a chip command: it is `ARMVB_FM_SetVolume`
(`0x88682518`, 0..7) in the audio part of the SoC (codec line input), see
docs/linux.md steps 4 and 5. The headset cable is the antenna.

FM also reads NV parameters in `FM_Init` (`0x811c76a8`, log lines
`seek_ch_th`, `mono_pwr_th1`, ... at `0x811c78f4`); how and whether they are sent
to the chip is not decoded. A first test of open / tune does not need them
(not proven).

### 8. Wi-Fi (sprdwl, the Unisoc "uwe5622 / sc2342" host protocol)

Frames arrive on packet type 2, either subtype. Only the first byte decides
(`0x880f6bf8`):

```
byte 0   bits 2..0 type: 0 command response, 1 event, 2 data (3 unused)
         bit 3 direction, bit 4 "has credit block" (data: credits at +4),
         bits 7..5 mode / interface (station = 0)
```

Commands (`sprdwl_cmd_getbuf 0x885e0170`, `sprdwl_cmd_lock 0x885e06d4`),
12-byte header then the payload:

```
byte 0   (sync & 1) << 4 | (mode & 7) << 5        sync = 1: the host waits
byte 1   command id
byte 2,3 u16 LE total length = 12 + payload length
byte 4..7 u32 (stock: a millisecond tick; echoed in the response)
byte 8   status (in the response, signed; -30 = failure)
byte 9..11 zero
byte 12... payload
```

The response uses the same header; its payload starts at +12. Stock waits up to
3 s for GET_INFO. Event/credit frame: `byte 1 == 0xB3` carries the transmit
credits for the three queues (command list of 128, two data lists of 512);
the host must not send data frames without credits.

Command ids (`0x885dfb28`): 1 GET_INFO, 2 SET_REGDOM, 3 OPEN, 4 CLOSE,
5 POWER_SAVE, 6 SET_PARAM, 7 SET_CHANNEL, 10 CONNECT, 11 SCAN, 12 SCHED_SCAN,
13 DISCONNECT, 14 KEY, 15 SET_PMKSA, 16 GET_STATION, 17 START_AP,
18 DEL_STATION, 19 SET_BLACKLIST, 21 TX_MGMT, 22 REGISTER_FRAME, 25 SET_IE,
26 NOTIFY_IP_ACQUIRED, 27 SET_CQM, 28 SET_ROAM_OFFLOAD, 33 NPI_MSG, 34 NPI_GET,
35 ASSERT, 36 FLUSH_SDIO, 39 MULTICAST_FILTER, 56 LLSTAT, 57 GSCAN,
58 PRE_CLOSE, 67 NOTIFY_STATCK_TYPE.

GET_INFO answer (24 bytes, `0x885e0cb2`): u32 chip model, u32 chip version,
u32 firmware version, u32 firmware standard, u32 capabilities, 4 bytes of
flags. The MAC address comes from NV 416 (6 bytes) at the host (the driver
makes one up from the tick when it is empty), and is sent in OPEN. The
payload layouts of OPEN, SCAN, CONNECT are in the stock driver (`0x885e0c70`
...) and in the open uwe5622 sources and are not decoded here: that is stage
3 of the Wi-Fi work. The firmware does the WPA handshake (docs/connectivity.md).

### 9. What is guessed, or not known

Settled on the chip (section 12): the calibration block is accepted right after
the start; polling `0x1F0` works; CCCR `0x05` needs `0x04` = 3; Wi-Fi commands
on subtype 0 are answered; BT commands padded to 8 bytes are answered.

Still open:

1. GPIO 18 as an interrupt: never needed. Level-high mode on the GPIO block's
   shared line once stormed (100000 interrupts with no GPIO 18 status; another
   GPIO line with nothing in Linux handling it, `others` 0x2000 was seen) and
   the kernel disabled the line ("irq 26: nobody cared"; only `wcn` uses it).
   `wcnctl` polls and only `wcnctl irq` turns the interrupt on. Uapi version
   2 (section 10): nothing is requested at boot (the probe also masks GPIO
   18, which stock leaves enabled: `ie 1` was read after a boot), the line
   is requested only by `WCN_IOC_IRQ` and given back by mode 0 or the close
   of the file that set it, and a hit without GPIO 18 status no longer
   returns IRQ_NONE: it parks the GIC line for 20 ms (a timer re-enables it),
   so a stuck foreign GPIO line costs at most ~50 interrupts a second
   instead of a storm. Other GPIO lines' registers are not touched (mocord
   may use them). Counts: `/sys/bus/sdio/devices/*/irq`. Not yet run on
   the phone.
2. Why the alive tag is not set after a cold start (harmless so far).
3. The Wi-Fi response byte 0 is `0x20` for a command sent with `0x10`; what
   bit 5 means is not decoded.
4. Whether the FM crash was really the byte-mode 512 write (the only
   difference found; same bytes worked in block mode three times since).
5. FM seek direction byte (`up` = 0 is a guess), and whether FM needs the NV
   parameters first.
6. Wake handshake details when the chip has gone to sleep: the stock code is
   read, the timing (1000 ms ack wait) is taken from it.
7. `is_calibrated` handling: the host saves calibration results to NV; this
   page does not write NV.

### 10. `/dev/wcn` (kernel `ums9117-wcn.c`, header `ums9117-wcn-uapi.h`)

Misc device, mode 0600, one reader at a time is not enforced; every ioctl takes
one mutex shared with the start-up worker. All transfers are at most 8192 bytes.

| Call | Does |
|---|---|
| `WCN_IOC_CMD52` {addr, func 0/1, write, val} | one byte |
| `WCN_IOC_CMD53` {buf, addr, len, func 0/1, write, incr} | raw CMD53. Function 0: byte mode, up to 512 bytes, through the MMC core (`mmc_io_rw_extended`); function 1: incrementing or fixed address |
| `WCN_IOC_DT` {buf, addr, len, write} | direct transfer to chip memory (sets `0x15C`, moves through `0x0F`); version 2: blocks + byte tail, all to `0x0F` (section 4) |
| `WCN_IOC_PT` {buf, len, write} | packet mode on function 1 address `0x20`; a write is zero padded to 512 (version 2: block mode, 512 = one block); a read is `len` (multiple of 512) |
| `WCN_IOC_IRQ` mode | GPIO 18 interrupt: off, level high (default), level low, rising, falling. A mode requests the GPIO block's interrupt (the second `interrupts` entry of the `mmc@20400000` node, SPI 35), shared; off (or closing the file that set it) frees it. Hits that are not GPIO 18 park the line for 20 ms (section 9) |
| `WCN_IOC_IRQ_ARM` | re-enable after an event (the line is masked in the handler) |
| `WCN_IOC_PIN` | GPIO 18 data / raw / masked / enable bit, "other lines pending" (a warning if the shared interrupt is held by something else), event count |
| `WCN_IOC_CPU` 0/1 | hold / release the chip CPU (bit 0 of `0x40060288`) |
| `WCN_IOC_RELOAD` flags | hold the CPU, download `/lib/firmware/itel/wcn.bin`, optionally start it |
| `WCN_IOC_POWER` 0/1 | chip off (enable and reset low), or the stock power-up pulses plus a new SDIO card start (`mmc_hw_reset`) and function 1 set-up. Cycle **works** (2026-11-15): it is the only way back after a firmware assert; holding the CPU and reloading is not enough then |
| `WCN_IOC_INFO` | chip id, firmware size, CPU state, uapi version (`WCN_UAPI_VERSION`, 2), driver state text |
| `read()` / `poll()` | u32 event count / POLLIN on a GPIO 18 event |

Firmware does not have to be in the image: `wcnctl load FILE run` writes it from
any file (the SD card) with the same direct-transfer code. The kernel's own
start-up (`start=1`, default) only runs when `/lib/firmware/itel/wcn.bin` exists.

### 11. Module support cost

Measured on the same 6.12.16 RT tree, kernel only (no initramfs), with and
without `CONFIG_MODULES=y` + `CONFIG_MODULE_UNLOAD=y`: zImage 1,772,088 vs
1,842,984 bytes (+70,896, +4%); vmlinux text +220 KB, data +9.4 KB, so about
230 KB more resident RAM. With roughly 7 MB free that is not small, so modules
were not enabled. A
module could not replace `/dev/wcn` anyway: the transfer code, the interrupt
and the MMC glue are what the module would contain, and the kernel with
`/dev/wcn` already makes the protocol work user space.

### 12. On the chip (2026-11-15)

Image d158ca3f (`/dev/wcn`), no firmware in the image, files on the card from
`scripts/wcn-card-files.sh`. Run: `wcnctl power cycle; wcnctl probe`.

| Step | Result |
|---|---|
| CPU running after release? | yes: two RAM dumps of `0..0x90c00` (`wcnctl dump`) 1 s apart differ in ~950 bytes and differ from `wcn.bin` in 55k bytes (data/bss/stack) |
| order | as stock: hold CPU (`0x40060288` bit 0), download, `0x60300150` bit 31, release, then calibration block. Reset value of `0x40060288` after a power cycle is 1 (held) |
| calibration block | 3908 bytes at `0x70040010` (split 3584 + 324, section 4), start tag, `0x1F0` = 1 within a second, results read back, `0xBBBBBBBB` |
| wake | `0x1A2` = 0, status bit 1 every time; status 0x04 (allow sleep) also arrives and is acknowledged |
| BT HCI Reset | `04 0e 04 01 03 0c 00` (status 0) |
| BT Read Local Version | `04 0e 0c 01 01 10 00 0a 80 13 0a 00 00 80 13`: HCI 5.1 (0x0a), revision 0x1380, LMP 0x0a, manufacturer 0, subversion 0x1380 |
| BT Read BD_ADDR | `27:93:31:14:22:11`: the chip's default; NV 401 (`3e 62 93 1e a3 6c`) is not sent yet |
| BT vendor events | `04 ff 05 0a 00 ...` arrive unasked; `wcnctl` now waits for the Command Complete/Status of its own opcode |
| FM open (CMD 0) | `04 0e 04 01 8c fc 00` |
| FM tune 100.6 MHz (CMD 1, after mute) | `04 0e 08 01 8c fc 00 73 0b 4c 27`: status 0, RSSI 0x73, SNR 11, frequency 10060 (100.60 MHz). Mute/unmute echo their byte. FM close answers status 0 |
| Wi-Fi GET_INFO (type 2 sub 0) | 40 bytes `20 01 28 00 ..., status 0`: chip model 0x2332, chip version 0x01050000, firmware version 0xa0c5 (41157, the "Marlin2_20b" build the log names), standard 0x5f, capabilities 0x0f7e, then `08 08 08 00 03 00 00 00`; followed by the credit event `21 b3 10 00 ...` |

The four fixes in `wcnctl` (all user space; the kernel was not changed):

1. Direct transfers not a multiple of 512 go out as two transfers (section 4).
   This was the "write calibration block: Connection timed out".
2. CCCR `0x04` = 3 before reading packets (section 5).
3. Type-15 padding packets are skipped, as stock does (section 5).
4. Packet writes padded to 1024 bytes so Linux uses block mode (section 4).

After a firmware assert the chip stops acknowledging wake; a CPU hold + reload
is not enough (alive tag 0, no calibration interrupt); `wcnctl power cycle`
then load + handshake brings it back.

Next: a `/dev/vhci` bridge for BT (section 6) with NV 401 / 409 sent by the
`HCI_MARLIN_WRITE_PSKEY` / `_RF` vendor commands (opcodes still to find), and
the Wi-Fi OPEN / SCAN payloads (section 8). FM audio: docs/linux.md.

### 13. Kernel uapi 2 and `wcnctl up` / `fm play` (2026-11-15)

- The transfer fix of section 4 and the interrupt rework of section 9 are in
  the kernel (image e0c9a9ff, sha256 `e0c9a9ff196a2c6e...`, on the card as
  `/sdcard/ota/user-linux-e0c9a9ff.bin`; `wcnctl info` prints `uapi 2`). Built
  with W=1, no warnings; not yet run on the phone.
- `wcnctl up`: if the chip does not acknowledge a wake request, power cycle,
  firmware from the card, handshake. `wcnctl fm play MHZ [RATE]`: up, FM
  open, tune (muted while tuning), then `1` (or RATE) into the audio
  driver's sysfs `fm` (docs/linux.md). `wcnctl fm stop`: path off, FM close.
- **Seen on the phone (old kernel, uapi 1, the new `wcnctl`)**: from a cold
  boot (`chip found, no firmware file`) `wcnctl fm play 100.6` brought the
  chip up in 11.7 s (alive tag not set again, calibration interrupt in time),
  FM open answered, tune answered `status 0 rssi 115 snr 12 freq 100.60`; the
  route step failed as expected on that kernel (no sysfs `fm`). A second
  tune (95.0) answered `snr 10`. RSSI 115 on both stations, so RSSI is
  probably not on a useful scale or is saturated; `wtui` shows the SNR.

<a id="35-mobile-data-http"></a>

## Mobile data and HTTP(S) in WeaverOS

Status 2026-11-10: written, built, checked offline against the real stock
code. **Not device-tested.** Image and test list: project files
`weaveros-builds/README-internet.md`.

### Why this is in the build that keeps the stock kernel

The owner asked to "extract the internet and other drivers out of the main
OS". For the modem that is not possible, and it is worth being exact about
why. The IT9220 has no separate modem processor with its own firmware. The
whole 2G/3G/4G protocol stack (about 500 source files under `PS/`, layer-1
control, the RF drivers) is compiled into the stock **KernelImg** and runs as
ThreadX tasks on the one Cortex-A7 (docs/calls-and-sms.md). The DSPs only do signal
processing. TCP/IP, DNS, TLS and the HTTP client are in the stock UserImg and
sit on that kernel's tasks, timers and memory pools. There is no boundary to
cut along: "extracting" it means running the stock kernel.

So internet comes the way calls and SMS do (docs/calls-and-sms.md): the stock kernel stays
resident as the phone's radio firmware, and WeaverOS is the only thing on
screen and the only thing the keys reach. WeaverOS-only (docs/boot-flash-recovery.md) stays the
build without radio. Hardware that is plain SoC peripherals (audio codec,
vibrator, keypad light) can be ported bare-metal and is a separate job.

### What was found in the stock UserImg

Addresses are in `os/userimg/src/fw/it9220-ls2404-20240815.h`.

| Piece | Stock API | Template in the image |
|---|---|---|
| Data link | `MMIAPIPDP_Active(info)`, `MMIAPIPDP_Deactive(handler)`, answer by callback | sales client `0x882f0f3e`, callback `0x882f0e5c` |
| HTTP and HTTPS | DAPS `http2`: `HTTP_InitRequest`, `HTTP_GetRequest`, `HTTP_PostRequest`, `HTTP_HeaderResponse`, `HTTP_SslCertResponse`, `HTTP_CloseRequest` | TF upgrade client `0x8835fc20` (GET), sales client `0x882f1bc6` (POST) |
| Raw sockets, DNS | `sci_sock_*`, `sci_async_gethostbyname` | Puffin `pspi_socket.c` `0x8801cebc` |
| TLS | DAPS SSL (used by http2, has ECDHE) and mbedTLS 2.6.0 (Puffin: RSA/PSK only, weak entropy) | |

The HTTP client is used, not sockets plus our own TLS: it is what the stock
browser uses, and the stock browser already reaches the itel hub on Render
over https from this phone (phone-request issue #24 was filed that way).

#### The request life cycle

All in T_P_APP. The client answers with signals to the calling task; host.c
shows every P_APP signal to `wos_net_signal` before stock.

1. `MMIAPIPDP_Active` with a 0x6c-byte info block filled exactly like the
   sales client: `+0` app handler, `+4` APN (from the SIM's link setting
   `0x88393dbc(sim, 0)` at `+0xd7`), `+0x10` SIM, `+0x54 = 3`, `+0x5c`
   callback, `+0x64 = 2`. The callback gets a message with `+0xc` id
   (2 = ACTIVE_CNF, 5 = DEACTIVE_IND), `+0x14` result, `+4` net id.
2. `HTTP_InitRequest(module, param, init)`, init `+0x18` = net id.
   `INIT_CNF` (0xAD12) echoes module and param and brings the context id.
   The param carries a per-request number, so a late answer to a cancelled
   request is never taken for the next one.
3. `HTTP_GetRequest` (param `+0` URL, `+4` accept, `+8` charset, `+0xc`
   language, `+0x10 = 2`, `+0x14` user agent, `+0x40 = 1` "into a buffer")
   or `HTTP_PostRequest` (same head, `+0x44c` content type, `+0x450` body,
   `+0x454` length, `+0x458 = 1`). Stock deep-copies the block.
4. `HEADER_IND` (0xAD1D, `+0x1c` status). A POST has no preset transfer
   style, so it is answered with `HTTP_HeaderResponse(..., 1, 0, 0)` as the
   sales client does; a GET with style 1 needs no answer (http_hsm.c
   `0x88611404`).
5. `DATA_IND` (0xAD1F): data inside the signal at `+0x28`, pointer `+0x1c`,
   length `+0x20`. Copied out at once; the loop frees the signal.
6. `GET_CNF` / `POST_CNF` end it, `ERROR_IND` (0xAD1A, `+0x1c` code) fails
   it. Then `HTTP_CloseRequest`; the next request waits for `CLOSE_CNF`.
7. `SSL_CERT_UNTRUST_IND` (0xAD2C): the phone cannot verify the server's
   certificate. Refused unless the caller set `trust_any_cert`; when it did,
   the answer is flagged `untrusted`. The Internet screen asks first.

### What the shell gets

`Platform` (os/shell/src/platform.rs):

```rust
fn net_link(&self) -> NetLink;            // Unavailable | Off | Connecting | Online | Failed(why)
fn net_connect(&mut self) -> bool;
fn net_disconnect(&mut self);
fn http_start(&mut self, req: &HttpRequest) -> bool;   // HttpRequest::get(url) / ::post(url, type, body)
fn http_poll(&mut self) -> HttpState;     // Idle | Busy(bytes) | Done(HttpAnswer) | Failed(words)
fn http_cancel(&mut self);
```

One request at a time, nothing blocks, poll from `Screen::tick`. Limits for
now: no custom request headers (put tokens in the URL or the body), answer
kept up to 192 KB, POST body up to 64 KB, redirects are whatever stock does.

Builds: hosted = real (net.c). WeaverOS-only and the other images =
`Unavailable`, and the UI says "not in this build". Simulator: off by
default; `WOS_SIM_NET=1` runs requests through the host's `curl`, so the
Agent and other online screens can be developed on the desktop.

Settings > Internet is the test screen: link on/off, a plain-http test
(`http://example.com/`) and an https test (the itel hub).

### Checks

- `python3 src/re/fw_map_check.py --userimg user.bin`: every new address is
  a function entry in the phone's image.
- `python3 -I src/re/userimg_net_emu.py user-host.bin host.elf`: our compiled
  net.c runs in Unicorn and calls the **real** stock `HTTP_*` functions; the
  answers are built by the real stock sender functions (http_signal.c) and
  fed back. 33 checks: the request signals stock builds contain our URL,
  content type and body, the layouts we read are the ones stock writes,
  timeouts, cancel, late signals, certificate handling.
- `userimg_align_check.py --own-lcd --no-mem-hook`: no unaligned access.
- Shell tests for the screen logic (`cargo test -p wp-shell`).

Not provable offline: that the PDP manager brings the link up when called
from our hook, name lookup, TCP, TLS. That is the device test.

### Open

- Device test (README-internet.md).
- Custom headers (`extern_header` in the request block, offsets not mapped).
- The Agent screen uses this API to build and install apps (docs/ui-and-apps.md).
- Audio out, microphone, vibrator, keypad light bare-metal in WeaverOS-only:
  first notes in project memory (VBC `0x40020000`, SC2720 codec over ADI).

<a id="32-internet-and-browser"></a>

## Internet and a web browser: what exists (research, 2026-11-09)

Not a priority yet (owner, 2026-11-09). This page collects what was found
before writing any code. Nothing here has been tried on the phone.

### What the stock UserImg already has

Strings in the phone's own UserImg (`dump/backup-20261106-093440/user.bin`)
show a full data stack, all running in hosted mode (docs/calls-and-sms.md) because the
stock kernel and PS stay alive:

- PDP context set-up (`[socket] deactive pdp IND.`, `minimal_pdp_active_interval`).
- TCP/IP with DNS (`[tcpip] ... dns1/dns2`), BSD-like sockets (`sci_sock_send`,
  `sci_sock_recv`).
- TLS on top of the sockets (`internal_socket_tls_send_wrapper`).
- An HTTP client with auth and cache (`DAPS/source/http2/src/http_auth.c`,
  `http_cache_api.c`).
- A WAP/HTML browser: "Dorado WAP-Browser/1.0.0" (`mmibrowser_wintable.c`,
  `MMIBROWSER_*`).

So the radio-side work (attach, PDP, sockets) does not have to be written.
The WeaverOS-only boot (docs/boot-flash-recovery.md) has none of this and can never get it.

### Options, cheapest first

1. **Open the stock browser from WeaverOS.** A menu item hands the screen
   to stock (like the * + # hand-back) and opens the Dorado browser; on exit
   WeaverOS takes the screen again. Needs: the browser's entry function, and
   a clean "lend the screen to stock and take it back" (hand-back already
   restores stock's LCD registers since PR #19). Old WAP-era rendering;
   modern HTTPS sites may fail.
2. **WeaverOS's own text browser on stock sockets.** Rust, no_std: fetch over
   the stock HTTP client (or sockets + TLS), tokenise HTML, keep text,
   headings and links, reflow to 240 px, number the links for the keypad.
   Fits the RAM budget; works for text sites (news, Wikipedia, search
   results via lite pages). Needs the socket/HTTP API mapped (signatures from
   ATC/MMI callers, as was done for SMS).
3. **A rendering proxy for modern sites**, used together with option 2:
   - WRP, Web Rendering Proxy (tenox7): a headless Chrome on a server turns
     pages into simple HTML ("reader mode") or an image with a clickable map
     for old browsers. Its simple-HTML mode suits option 2 directly.
   - Browservice (ttalvitie): similar idea, page as images driven by a
     plain-HTML front end.
   - Commercial equivalents (Opera Mini style, CloudMosa Cloud Phone) do this
     server-side rendering on their own servers.
   The owner would need to run the proxy somewhere (a PC or small VPS).
4. **A full engine** (NetSurf, Dillo, the recent ESP32 HTML/CSS work): too
   big for this phone's RAM and CPU and needs a POSIX-ish port. Not worth it
   here.

### Suggested order

Option 1 first (small, shows whether data works on the SIM at all), then
option 2 with WRP's simple-HTML mode as an optional proxy for heavy sites.

### Sources

- WRP: https://virtuallyfun.com/2024/06/24/wrp-simple-html-reader-mode/
- Browservice: https://github.com/ttalvitie/browservice
- Cloud Phone: https://kaios.dev/2024/06/a-developers-introduction-to-cloudmosas-cloud-phone/
- ESP32 browser / HTML renderer: https://hackaday.com/2026/07/29/the-esp32-gets-a-web-browser/,
  https://hackaday.com/2022/03/18/render-html-and-css-on-an-esp32
- NetSurf / Dillo background: https://en.ubunlog.com/?p=27651,
  https://balug.sourceforge.net/soft/dillo/articulo.html
