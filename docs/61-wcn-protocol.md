# 61. Marlin2 (Wi-Fi / Bluetooth / FM): the protocol after the firmware start (2026-11-15)

Status: **read from the stock code, never run against the chip.** Everything
below comes from the phone's own images (UserImg
`dump/backup-20261106-093440/user.bin`, base `0x88000000`; kernel
`dump/hello-20261106-092734/kernel.bin`, base `0x80E65E00`) decompiled with
IDA (databases and listings in `/mnt/data/agent-scratch/wcn-re`, earlier
work in `/mnt/data/agent-scratch/net-re`). Addresses in `[]` are stock
functions. "Verified" in this page means "read from the stock code", not
"seen on the chip". Section 9 lists what is guessed. Companion pages:
docs/45 (power-up, firmware download, stage 1 driver), docs/58 (FM plan).

The user-space side is `os/linux/rootfs/src/wcnctl.c` on top of `/dev/wcn`
(section 10). After one kernel flash with `/dev/wcn`, every further step
(calibration, packets, FM, BT, Wi-Fi commands) is user-space code.

## 1. The layers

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

## 2. After the start: calibration block and "ready" (marlin_write_cali_data, marlin_read_cali_data)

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
| 6 | the chip calibrates, then raises its interrupt: function 0 `0x1F0` bit 0 | slp_mgr task `0x8845a4f2` |
| 7 | read 3292 bytes at `0x70040010` (the calibration results; stock saves them to NV 417 if byte `0xd7 & 0x10` of the config says so and `is_calibrated` byte 1 of the data is 0), write `0xBBBBBBBB` to `0x70040000` ("marlin_read_cali_data: completed"), post the "cp2 notify" event | `0x883a5cfe` |

The calibration data of this phone is already in NV: item 417 in
`dump/backup-20261106-093440/nv.trimmed.bin` at file offset `0x2183c` (+4 for
the item header {u16 id, u16 length}) has `is_calibrated` = 1 and 2446
non-zero bytes; item 409 (config) at `0x214ac`. `scripts/build-linux.sh`
cuts the two blobs into `/lib/firmware/itel/wcn-cal.bin` (616 + 3292 bytes,
never in the repo: it is the phone's own calibration). An all-zero block
may also make the chip calibrate from scratch (not checked; stock sends
whatever NV holds, after a factory reset it would hold defaults).

Before step 2 the stock code also reads the 616-byte config for a version
check ("conf ver"); the layout of the config is not decoded and is not needed
to forward it.

## 3. The chip interrupt and sleep handshake (slp_mgr)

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

## 4. SDIO transfer modes

Function 1, 512-byte blocks (stage 1 sets this):

- **Direct transfer** (`sdiom_dt_write 0x8869579e`, `sdiom_dt_read
  0x88695b58`): 32-bit chip address into function 0 `0x15C..0x15F`, data
  through function 1 address `0x0F`, incrementing CMD53. Chip RAM, registers,
  the calibration block, **and the Bluetooth transmit window** (section 6).
- **Packet mode** (`sdiom_sdio_pt_write 0x88694f1c`, `_write_raw 0x88694f9e`,
  `_pt_read 0x88695024`): CMD53 on function 1 address `0x20`, fixed address.
  A write is rounded up to a multiple of 512: `(len + 511) & ~511`.
- After a failed packet transfer stock reads `0x184`, `0x1BC..0x1BF`, writes
  function 0 register 6 = 1 (abort) and runs a "dummy data read"
  (`0x886963ee`).

## 5. Packet format (type, subtype, length)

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

## 6. Bluetooth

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

## 7. FM (all facts from kernel.bin `0x811c7xxx`)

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
docs/58 steps 4 and 5. The headset cable is the antenna.

FM also reads NV parameters in `FM_Init` (`0x811c76a8`, log lines
`seek_ch_th`, `mono_pwr_th1`, ... at `0x811c78f4`); how and whether they are sent
to the chip is not decoded. A first test of open / tune does not need them
(not proven).

## 8. Wi-Fi (sprdwl, the Unisoc "uwe5622 / sc2342" host protocol)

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
3 of the Wi-Fi work. The firmware does the WPA handshake (docs/45).

## 9. What is guessed, or not known (the first test decides)

1. Whether the chip accepts the calibration block while the firmware sits at
   the same point as after stock's start (the first bytes are written before the
   firmware says it is ready: the alive tag `0xCCCCCCCC` decides, section 2).
2. GPIO 18: level high? Is the pad muxed as GPIO already? `wcnctl pin` shows the
   level, the raw and masked status; `wcnctl irq 5000` counts events. If the
   interrupt never arrives `wcnctl` falls back to polling function 0 `0x1F0`.
3. Whether the function 0 CCCR interrupt-pending bit (0x05, bit 1) works
   without the interrupt enable (0x04) being set.
4. The Wi-Fi command subtype (0 guessed) and the 8-byte BT alignment rule (from
   the stock copy loop, not checked on the wire).
5. FM seek direction byte (`up` = 0 is a guess), and whether FM needs the NV
   parameters first.
6. Wake handshake details when the chip has gone to sleep: the stock code is
   read, the timing (1000 ms ack wait) is taken from it.
7. `is_calibrated` handling: the host saves calibration results to NV; this
   page does not write NV.

## 10. `/dev/wcn` (kernel `ums9117-wcn.c`, header `ums9117-wcn-uapi.h`)

Misc device, mode 0600, one reader at a time is not enforced; every ioctl takes
one mutex shared with the start-up worker. All transfers are at most 8192 bytes.

| Call | Does |
|---|---|
| `WCN_IOC_CMD52` {addr, func 0/1, write, val} | one byte |
| `WCN_IOC_CMD53` {buf, addr, len, func 0/1, write, incr} | raw CMD53. Function 0: byte mode, up to 512 bytes, through the MMC core (`mmc_io_rw_extended`); function 1: incrementing or fixed address |
| `WCN_IOC_DT` {buf, addr, len, write} | direct transfer to chip memory (sets `0x15C`, moves through `0x0F`) |
| `WCN_IOC_PT` {buf, len, write} | packet mode on function 1 address `0x20`; a write is zero padded to 512; a read is `len` (multiple of 512) |
| `WCN_IOC_IRQ` mode | GPIO 18 interrupt: off, level high (default), level low, rising, falling. First use requests the GPIO block's interrupt (the second `interrupts` entry of the `mmc@20400000` node, SPI 35), shared |
| `WCN_IOC_IRQ_ARM` | re-enable after an event (the line is masked in the handler) |
| `WCN_IOC_PIN` | GPIO 18 data / raw / masked / enable bit, "other lines pending" (a warning if the shared interrupt is held by something else), event count |
| `WCN_IOC_CPU` 0/1 | hold / release the chip CPU (bit 0 of `0x40060288`) |
| `WCN_IOC_RELOAD` flags | hold the CPU, download `/lib/firmware/itel/wcn.bin`, optionally start it |
| `WCN_IOC_POWER` 0/1 | chip off (enable and reset low), or the stock power-up pulses plus a new SDIO card start (`mmc_hw_reset`) and function 1 set-up. Best effort, untested |
| `WCN_IOC_INFO` | chip id, firmware size, CPU state, driver state text |
| `read()` / `poll()` | u32 event count / POLLIN on a GPIO 18 event |

Firmware does not have to be in the image: `wcnctl load FILE run` writes it from
any file (the SD card) with the same direct-transfer code. The kernel's own
start-up (`start=1`, default) only runs when `/lib/firmware/itel/wcn.bin` exists.

## 11. Module support cost

Measured on the same 6.12.16 RT tree, kernel only (no initramfs), with and
without `CONFIG_MODULES=y` + `CONFIG_MODULE_UNLOAD=y`: zImage 1,772,088 vs
1,842,984 bytes (+70,896, +4%); vmlinux text +220 KB, data +9.4 KB, so about
230 KB more resident RAM. With roughly 7 MB free that is not small, so modules
were not enabled. A
module could not replace `/dev/wcn` anyway: the transfer code, the interrupt
and the MMC glue are what the module would contain, and the kernel with
`/dev/wcn` already makes the protocol work user space.
