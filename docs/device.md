# Device and hardware

Facts about the itel IT9220 / UMS9117 and the stock MOCOR firmware that every route depends on.

## Contents

- [itel IT9220 — device facts](#01-device-facts)
- [Hardware map — Unisoc UMS9117 (itel IT9220)](#04-hardware-map)
- [MOCOR KernelImg ↔ UserImg interface](#05-mocor-interface)
- [Startup sequence & the addresses WeaverOS depends on](#21-startup-and-addresses)
- [SD card, RTC and battery in the WeaverOS-only build (2026-11-09)](#30-pmic-rtc-battery-sd)
- [Vibration motor and keypad light](#36-vibration-keypad-light)
- [IT9220 native flashlight](#10-torch)
- [Headset jack, headphone output, FM sound check, camera, other hardware](#64-headset-fm-camera)
- [Porting WeaverOS to another firmware build or phone](#25-porting)

<a id="01-device-facts"></a>

## itel IT9220 — device facts

Everything here was derived from the stock firmware package in `firmware/`, not from
vendor marketing pages (those disagree with each other — several list the IT9220
as an Android phone with a 6.5" display; it is not).

### Identity

| Property | Value |
|---|---|
| Marketing name | itel Neo X10+ 4G |
| Model code | `it9220` |
| Firmware family | `LS2404` (build `MOCOR_MOCOR_20A_MP_W24.28.3`) |
| SoC | Unisoc **UMS9117** (= T117 = SC6531E class) |
| CPU | ARM **Cortex-A7**, 22 nm, ~1.0 GHz |
| RAM | 64 MB |
| NAND flash | 64 MB, **NAND** (not NOR) |
| Display | 240 × 320 TFT, bar/feature-phone form factor (`240X320BAR`) |
| Radios | LTE Cat.1 (T117), GSM, BT, Wi-Fi hotspot, FM, GPS |
| USB | Type-C, charge + data |

Firmware filenames encode this: `UMS9117_LS2404_it9220_240X320BAR_64MB_EnFrArFa_EG.pac`
→ platform / OS version / model / form factor+RAM / languages / region.

### Operating system

**Not Android.** Not KaiOS either — it is Unisoc's proprietary **MOCOR** feature-phone
stack (the same family as the `ragnaroek` KaiOS-adjacent work in `../kiaos_stuff`, but
a different OS: closed RTOS, not Gecko).

Boot chain, in order:

```
SoC boot ROM (immutable, in silicon)
  └─ FDL1      (first-stage loader, NAND partition type 0x6200)
       └─ FDL2 (second-stage loader, NAND partition type 0x80100000)
            └─ BOOT0 / BOOT1  (partition types 0x80000001 / 0x80000002)
                 └─ TF_LOAD  (TrustZone / secure world, 0x90000024)
                 └─ KERNEL_IMG (0x80000003)  ← the RTOS kernel
                 └─ USER_IMG  (0x80000004)  ← the phone application (MMI)
                 └─ MMIRES    (0x90000004)  ← UI resources ("SmartUI")
                 └─ ... DSP / GPS / WCN / CM4 code partitions
```

There is **no fastboot**, **no bootloader unlock**, and no `fastboot flashing unlock`
— that concept does not exist on this class of device. Flashing goes through Unisoc's
BSL ("Boot Serial Loader") protocol over plain USB.

### The OS stack, file by file

From the `.pac` (see `src/tools/pac_extract.py`):

| PAC File-ID | File | Size | What it is |
|---|---|---:|---|
| `FDL` | `fdl1.bin` | 22 KB | 1st-stage loader |
| `FDL2` | `fdl2.bin` | 71 KB | 2nd-stage loader (does the actual NAND writes) |
| `NV` | `..._nvitem.bin` | 707 KB | NV/calibration blob — **contains IMEI + RF cal** |
| `BOOT0` | `boot0.bin` | 26 KB | Boot block |
| `BOOT1` | `boot1.bin` | 58 KB | Boot |
| `TF_LOAD` | `tfboot.bin` | 159 KB | TrustZone firmware |
| **`KernelImg`** | `EXEC_KERNEL_IMAGE.bin` | **12.2 MB** | **The RTOS kernel (the "OS")** |
| **`UserImg`** | `EXEC_USER_IMAGE.bin` | **12.9 MB** | **The MMI application (UI, phone app)** |
| **`MMIRes`** | `mmi_res_240x320_mini_SmartUI.bin` | **3.2 MB** | **UI resources: images, strings, themes** |
| `GSMDSPCODE` | `NEMOL_DM_DSP.bin` | 2.5 MB | GSM DSP |
| `LTEDSPCODE` | `Nemol_mem_cut_LTEA_DSP.bin` | 3.0 MB | LTE DSP |
| `WCNCODE` | `EXEC_KERNEL_IMAGE.bin` | 579 KB | Wi-Fi/BT kernel (Cortex-M4) |
| `CM4CODE` | `PM_nemol_cm4.bin` | 54 KB | CM4 firmware |
| `GPS_GL`/`GPS_BD` | `gnssmodem.bin` | 587 KB | GNSS modems |
| `GPS_FDL` | `gnssfdl.bin` | 2.6 KB | GNSS loader |
| `DeltaNV` | `..._deltanv.bin` | 84 B | NV delta |
| — | `UMS9117.xml` | 18 KB | Partition map / flash config |

`KernelImg` and `WCNCODE` share the file name `EXEC_KERNEL_IMAGE.bin`; the extractor
prefixes the File-ID to keep them apart.

#### Image container format

Both `KernelImg` and `UserImg` are wrapped in a **DHTB** container:

```
0x000  magic  "DHTB"
0x004  u32    version (= 1)
0x030  u32    payload length
0x100  ...    payload
```

Header is 256 bytes; the rest is payload. `MMIRes` instead starts with the
magic `sres0001` (SmartUI resource container).

### Flash partition map (from `UMS9117.xml`)

`<Base>` values are Unisoc **partition-type codes**, not addresses.

| File-ID | Alias | Type | Base | In PAC? | CheckFlag |
|---|---|---|---|---|---|
| `FDL` | FDL1 | FDL | 0x6200 | yes | 1 (required) |
| `FDL2` | FDL2 | NAND_FDL | 0x80100000 | yes | 1 (required) |
| `NV` | NV | NV_NAND | 0x90000001, 0x9000000C | yes | 0 |
| `BOOT0` | BOOT0 | BOOT_LOADER | 0x80000001 | yes | 0 |
| `BOOT1` | BOOT1 | BOOT_LOADER | 0x80000002 | yes | 0 |
| `TF_LOAD` | TF_LOAD | CODE | 0x90000024 | yes | 0 |
| **`KernelImg`** | KERNEL_IMG | CODE | **0x80000003** | yes | 0 |
| **`UserImg`** | USER_IMG | CODE | **0x80000004** | yes | 0 |
| **`MMIRes`** | MMIRES | CODE | **0x90000004** | yes | 2 |
| `GSMDSPCODE` | G_DSPCODE | CODE | 0x90000006 | yes | 0 |
| `LTEDSPCODE` | LTE_DSPCODE | CODE | 0x90000005 | yes | 2 |
| `OmadmFota` | OMADM_FOTA | CODE | 0x90000008 | yes | 2 |
| `Preload_Hidden` | PRELOAD_HIDDEN | CODE | 0x90000007 | yes | 2 |
| `PreloadUdisk` | PRELOAD_UDISK | CODE | 0x80000008 | yes | 2 |
| `RomDisk` | ROM_DISK | CODE | 0x9000000E | yes | 2 |
| `CM4CODE` | CM4CODE | CODE | 0x90000013 | yes | 2 |
| `CM4CODE_AB` | CM4CODE_AB | CODE | 0x90000018 | yes | 2 |
| `WCNCODE` | WCNCODE | CODE | 0x90000014 | yes | 2 |
| `GPS_GL`/`GPS_BD`/`GPS_FDL` | | CODE | 0x9000001e/f/21 | yes | 2 |
| `DeltaNV` | DeltaNV | CODE | 0x90000019 | yes | 2 |
| `APN` | APN | CODE | 0x9000001b | yes | 2 |
| `HYP` / `TOS` | | CODE | 0x90000022 / 0x90000023 | no | 2 |
| `XFILE`, `AUTOSMS` | | EraseFlash | 0x90000016/17 | no | 2 |
| `Erase *` | | EraseFlash | various | no | 0 |

`CheckFlag`: 0 = present, 1 = must be selected, 2 = optional / not checked.

### NV items that must survive a flash

`UMS9117.xml` lists these as backed up and restored around a download. Losing them
means losing IMEI (no network) or RF calibration (bad signal):

- `IMEI` (both slots)
- `Calibration`
- `LTE_gain_table`, `LTE_gain_table_flag`
- `LTE_Calibration` and `LTE_Cali_Band1..10`
- `EraseUserNV` / `EraseRunNV` are explicit erase operations

If you flash with a tool that does not implement NV backup/restore, write the IMEI
back with the `WriteIMEI Tool` shipped inside the firmware package.

### Tooling

Nix flake at the repo root provides the whole environment: `nix develop`.

- `src/tools/pac_extract.py` — .pac → individual partition images (this repo).
- `tools/uniflash` — Luxferre's open-source Unisoc feature-phone reader/writer.
  Ships `ums9117_generic_0x00006200_fdl1.bin` and `ums9117_generic_0x80100000_fdl2.bin`,
  whose base addresses match this device's FDL1/FDL2 partition types exactly.
- `tools/spreadtrum_flash` — C firmware dumper (emtee40 / eurekaP).
- `tools/spd-tool-bun` — cross-platform PAC extractor/flasher (TypeScript). Runs
  under Bun and has `backup-nv`, `read-imei`, `flash --only <FileID>`.
- Ghidra 12, RetDec 5, radare2 6, binwalk, Unicorn, QEMU, gcc-arm-embedded.

#### Cross-check against the vendor tool

`firmware/SPD_Upgrade_Tool_R27.24.2301.zip` is Unisoc's official
**UpgradeDownload** tool (Windows only: `UpgradeDownload.exe` plus the Unisoc
USB driver).  Its `App/BMFileType.ini` confirms the platform independently:

```ini
[UMS9117]
CODE=0xb000
NAND_FDL=0x2200
```

Those are the per-file-type flag values, and they line up with the `nFileFlag`
values in our `.pac` file table (`0x101` for FDL/FDL2, `0x1` for the code
partitions, `0x2` for the embedded XML) — so our `.pac` parser is reading the
vendor's format the way the vendor's own tool does.

See `docs/boot-flash-recovery.md` for how the device is flashed, and
`docs/history.md` for the plan to actually change the OS.

<a id="04-hardware-map"></a>

## Hardware map — Unisoc UMS9117 (itel IT9220)

All addresses were recovered from the stock firmware by reverse engineering
BOOT0, BOOT1, FDL1 and the stock kernel (`KERNEL_IMG`, 67,424 functions
analysed in IDA 9.5).  "confirmed" means a real code reference was found, not
a guess.

### CPU and memory

| Property | Value | Source |
|---|---|---|
| Core | ARM Cortex-A7 (ARMv7-A) | `KERNEL_IMG` |
| RAM base | `0x80000000` | BOOT0/BOOT1 code and data |
| Stack at kernel entry | `0x800A0000` | BOOT1 `MOV SP, R2` |
| Kernel load address | `0x80E65E00` | BOOT1 `sub_80001D7E` |
| Kernel entry | `0x80E66000` | BOOT1 `sub_80000070(0x80E66000)` |

### UART — confirmed

| Register | Offset | Meaning |
|---|---|---|
| DATA | `+0x00` | write a byte to transmit |
| STATUS | `+0x0C` | bit `0xFF00` = transmitter busy |

Base addresses (kernel `sub_200D0CC8` in `sio.c`):

| Port | Base | Notes |
|---|---|---|
| UART0 | `0x70000000` | used by BOOT1 via its HAL table |
| UART1 | `0x70100000` | **FDL1 console** — confirmed by `sub_8DE8` |
| UART2 | `0x70200000` | referenced by FDL1 |

Confirmed reference (FDL1 `sub_8DE8`):

```c
while (*s != 0) {
    while ((MEMORY[0x7010000C] & 0xFF00) != 0)
        ;
    MEMORY[0x70100000] = (u8)*s++;
}
```

Clock gate: `0x71300000` — UART0 enable bits `0x2000` / `0x4000`
(kernel `sub_2004D868`, `sub_2004DB18`).

### LCD controller (LCDC) — confirmed

| Register | Address |
|---|---|
| LCDC block base | `0x20800000` |
| (register) | `0x20800110`, `0x20800114`, `0x20800118`, `0x2080011C` |

Driver file: `lcdc_drv_ums9117.c` — the LCD controller is specific to this
chip, and the kernel has `lcd_if_spi.c`, so the **panel is driven over SPI**,
not RGB.  That is good news: SPI panels need far less setup than an RGB
framebuffer pipeline.

The kernel's LCDC layer has named concepts we can reuse:

- layers with a framebuffer (`layer_ptr->alpha_base_addr`, 4-byte aligned)
- an OSD1 layer
- capture / trim rectangles
- `LCDC_DrvSetEndian`, `LCDC_AppSetCSPin` (chip-select pin for SPI)
- `LCDC_IRQ_NUM` interrupt types

Panel resolution on this model: **240 × 320**.

Backlight: `lcd_backlight.c`, `LCMBackLight value is %d, ON/OFF`.

### Keypad — confirmed

Driver file: `kpd_phy.c`.  Key-to-GPIO mapping is **read from the strap
register `0x4025002C`**, not hardcoded:

```c
case 1u:
    return ((MEMORY[0x4025002C] & 0x70) >> 4) | (8 * (MEMORY[0x4025002C] & 7));
case 2u:
    v4 = (MEMORY[0x4025002C] & 0x7000) >> 12;
    v5 = (MEMORY[0x4025002C] & 0x700) >> 8;
    return v4 | (8 * v5);
```

So each key number maps to a (row, col) style GPIO pair encoded in the strap
bits.  `keypad.c` is the higher-level driver.  `GPIO_TOTAL_CNT` bounds the
GPIO index space.

This means the keypad matrix is described by the SoC's pin straps — we do not
need a board-specific key table, we read the same register the vendor driver
reads.

### ADI — the slow register bus

Used by all three bootloaders for pins, clocks and straps.

| Register | Address |
|---|---|
| ADI base | `0x40600000` |
| ADI address (target register) | `0x40600028` |
| ADI data / read result | `0x4060002C` |
| ADI status | `0x40600030` (bit `0x800` = busy) |

Protocol (BOOT0 `sub_800019C8`, FDL1 `sub_6F8E` / `sub_6FB4`):

```c
ADI_ADDR = target;
do {
    data = ADI_DATA;          // negative => error
} while (data < 0);           // with a timeout

while (ADI_STATUS & 0x800) ;  // wait for not busy
*addr = value;                // write
```

### Pin / strap / clock blocks

| Block | Address | Contents |
|---|---|---|
| Pin & strap | `0x40250000` | `+0x04` `+0x08` (strap mask), `+0x10`, `+0x18`, `+0x1C`, `+0x28`, `+0x2C` (strap values / keypad map) |
| Clock + pinmux | `0x402E0000` | enable bits (`0x100`, `0x1000`, `0x20000`, `0x100000`) |
| Pinmux | `0x402A0000` | `+0x18` UART/JTAG mode select, `+0x488`, `+0x48C`, `+0x49C..` |
| Other | `0x40230000`, `0x402B0000`, `0x402D0000`, `0x403F0000`, `0x40410000`, `0x40600000` | |

UART/JTAG mode is selected by `0x402A0018` bits `0x40000000` / `0x80000000` /
`0x20000000` (BOOT0 `sub_8000193E`), and the mode is *detected* by reading
`0x1034` (mask) and `0x1038` (values, 4 bytes) — a strapped value of `16`
means UART, `17` means JTAG.

### Other peripherals present in the stock kernel

| Subsystem | Driver file | Notes |
|---|---|---|
| GPIO | `gpio_ext_drv.c` | `GPIO_TOTAL_CNT`, interrupt de-bounce |
| Timers | `timer_phy.c`, `timer_hal.c` | |
| RTC | `rtc_phy.c` | 32 kHz counter present |
| I2C | `_I2C0SrcSet`, `_I2C0Enable`, `_I2C1*` | |
| SPI | `spi_hal.c`, `lcd_if_spi.c` | used for the LCD panel |
| PWM | `_Pwm0/1/2Enable` | backlight / audio |
| ADC | `ReadADC` | headset button detection via GPIO+ADC |
| NAND | `_NandcEnable`, `NANDCTL_SetParam` | |
| USB | `usbservice_main.c`, `usbservice_isr.c` | |
| Backlight | `lcd_backlight.c` | |
| Audio | `layer1_audio.c` | |
| GNSS | `gnssmodem.bin` / `gnssbdmodem.bin` | separate modem images |

### What is still unknown

- The exact LCD panel controller part number and its SPI init sequence — the
  vendor's `lcd_if_spi.c` has it, it just needs reading.
- The framebuffer address the stock OS allocates for the UI.
- The DDR size/geometry (BOOT0's `dmc_*` init parses it; the part is 64 MB
  physical but the usable region needs confirming).
- Keypad debounce and the exact GPIO numbers for this board variant.
- Which of UART0 / UART1 is wired to the phone's external debug connector.

### How to use this file

Everything above is what our own kernel needs to talk to the hardware.  The
working copy lives in `src/kernel/include/board.h`.

<a id="05-mocor-interface"></a>

## MOCOR KernelImg ↔ UserImg interface

Findings from the phone's own dumps (`dump/hello-20261106-092734/kernel.bin`,
`dump/backup-20261106-093440/user.bin`), 2026-11-06. Scripts in `src/re/`.

### Load addresses (proved)

| Image | Address of file offset 0 (DHTB header) | First code | Evidence |
|---|---|---|---|
| KernelImg | `0x80E65E00` | `0x80E66000` (ARM vectors, reset → `0x80E6624C`) | 1257 of 2003 UserImg import veneers land on function prologues at this base; the next best base scores 36 (`imports.py`) |
| UserImg | `0x88000000` | `0x88000200` (Thumb) | 5907 of 10965 in-range code pointers land on prologues; ±0x200 scores ≤129 (`verify.py`) |

### UserImg → kernel: an import veneer table (proved)

UserImg never branches into the kernel directly (`blscan.py`: no consistent
out-of-image BL targets). It calls 2003 ARM veneers between file offsets
`0xd9194` and `0xb4a70c`:

```
ldr pc, [pc, #-4]
.word <absolute kernel address>     ; e.g. 0x81523069 (Thumb)
```

The most called veneers (16k, 10k, 9k call sites) sit at `0xda250`–`0xda288`;
they are almost certainly trace/assert/memory helpers.

### Kernel → UserImg (observed, not yet decoded)

The kernel holds absolute pointers into `0x88xxxxxx` (`kentry.py` style scan),
including runs of function pointers around `0x81a8f08c` — likely the table
through which the kernel starts the MMI and delivers callbacks.

### What this means for WeaverOS

- Our layer can call the stock kernel (calls, SMS, data, battery, RTC) the
  same way the stock MMI does: through absolute addresses, valid for this
  exact kernel build (phone build Aug 15 2024). A different kernel build
  needs a new address map, so the map must be generated, not hand-written.
- Next: name the veneers (IDA with both images at these bases; trace
  strings next to each call site), then find the MMI entry and the
  registration table.

<a id="21-startup-and-addresses"></a>

## Startup sequence & the addresses WeaverOS depends on

One consolidated reference for how the stock kernel and WeaverOS come up, and
every stock address WeaverOS reaches into. Consolidated 2026-11-06 from the
documents and source listed below. Read-only desk work: nothing was run on the
phone, no IDA database was opened, and no address here is new — each is quoted
from material already in the repo.

**Sources.** `docs/history.md` (authoritative boot/startup/patch
writeup), `docs/history.md`, `docs/modem.md`,
`docs/modem.md`, `docs/handoff.md`, `docs/history.md`,
`docs/history.md`, `os/userimg/src/host.c`, `os/userimg/src/glue.c`,
and the fpdoom RAM layer `os/vendor/fpdoom/ums9117/{entry.c,syscode.c}` with
`os/userimg/src/launch.c`. Image bases: KernelImg `0x80E65E00` (payload
`0x80E66000`), UserImg `0x88000000` (payload `0x88000200`) — docs/modem.md, docs/modem.md.

**A note on odd vs even addresses.** The kernel is Thumb. The `.c` glue tables
hold call pointers with the Thumb bit set (odd, = base + 1); the docs usually
quote the even instruction address. `0x882ce7fb` (glue) and `0x882ce7fa` (docs)
are the **same** function. Below, the even base is canonical and the code's
odd value is noted; only genuinely conflicting addresses are flagged ⚠.

---

### 1. Two ways WeaverOS can run

| | **RAM mode (fpdoom)** | **Hosted UserImg mode** |
|---|---|---|
| How it loads | spd_dump pushes the image into RAM at `0x80100000`, ARM entry `0x80100200` (after the 0x200 DHTB header) | 7 `BL` instructions in the stock UserImg are redirected into a blob appended at `0x88cdb000`; WeaverOS runs as a guest inside the already-booted stock OS |
| Watchdog | **Stopped** first thing — `sys_wdg_stop()` before anything slow (syscode.c) | **Keeps running** (stock owns it) |
| MMU / memory | Builds its **own** flat 1 MB-granule table over RAM, enables it itself (entry.c `INIT_MMU`); whole image + BSS sit in RAM, **no demand paging** | Stock's MMU; WeaverOS code is **demand-paged from read-only flash** (~247 shared 4 KB frames), can be evicted and re-read from NAND at any time (docs/history.md) |
| CPU | **Sole user** of the CPU; masks interrupts, owns the hardware | Shares the CPU inside the stock `T_P_APP` task, alongside the ThreadX scheduler and the radio |
| Calls / SMS / FM | **None** — the stock radio stack isn't running | The **only** way to get them: stock MOCOR still runs the modem, SIM, calls, SMS, PDP and audio (docs/modem.md, docs/modem.md) |
| Stability | Rock-solid; "works great" | Fragile — a bad guest makes the stock OS reboot silently |

#### Why the first never reboots

In RAM mode WeaverOS *is* the phone. Its start code calls `sys_wdg_stop()`
before anything slow can run, so the PMIC watchdog that would reset the phone
"a few seconds in" is disarmed (syscode.c comment + `sys_wdg_stop`). It then
builds its own MMU table and enables it (entry.c), so every address it needs is
already mapped RW in RAM — there is no pager, no NAND read that can fail, and
nothing to evict. It is the only code executing, so no scheduler, task or ISR
can preempt it, corrupt its state, or starve a shared resource. Nothing outside
WeaverOS is alive to reset it. The cost is that the stock kernel is gone, so
there is no radio: calls, SMS, 4G and FM are impossible in RAM mode (AGENTS.md;
docs/modem.md "the current fpdoom RAM boot does not retain that runtime").

#### Why the second is fragile

Hosted mode keeps the stock kernel, radio and watchdog alive and inserts
WeaverOS into the running `T_P_APP` task. That buys calls/SMS/FM but makes
WeaverOS a guest with three standing hazards:

- **The watchdog and the silent reset.** Stock is still watching. A release
  build has no assert screen: a release-mode SCI assertion, or a CPU fault
  (which ends in the same assert), writes a reset-reason code and the PMIC
  watchdog reboots the phone in about half a second showing nothing — exactly
  the "repeating itel logo" the owner saw (docs/history.md). So any misstep looks like
  a mystery reboot.
- **Demand paging from read-only flash.** WeaverOS code and constants live in
  ~247 shared 4 KB frames paged in from NAND and mapped **read-only**
  (`APX:AP = 111`). It may hold **no** `.data`/`.bss` — a write to a static
  faults (docs/history.md, docs/history.md). Pages can be evicted and re-read mid-run, and a
  deeper code path touches pages a small C stub never does (docs/19-heap).
- **Sharing one high-priority task.** The hooks run on the P_APP stack (51200
  bytes, shared with deep MMI call chains), so a single pass must stay shallow
  and return fast, must keep calling the stock screen update so stock's own
  state keeps ticking, must not hog the heap, and must not break stock's LCD
  flush serialisation (see §3). The device history is a catalogue of guests
  that weren't polite enough and got reset (docs/history.md). The guiding rule from
  host.c: WeaverOS must be a polite guest or the stock OS silently reboots.

---

### 2. Stock boot & startup sequence

```
power-on
  → BOOT0 → BOOT1
  → KernelImg: loaded at 0x80E65E00, entry 0x80E66000 (ARM vectors)   [docs/modem.md,17]
      reset path enables the FPU:
        0x80E66290  write CPACR = 0x00f00000   (cp10/cp11 full access)
        0x80E66298  write FPEXC = 0x40000000   (FP enable)            [docs/history.md,19]
  → ThreadX scheduler starts
      context switch saves S0–S31 + FPSCR only (D0–D15), at
        0x80E66824 / 0x80E6A5DC (save), 0x80E69628 (restore)          [docs/19-heap]
  → os_cfg.c thread creation at 0x80F473F8                            [docs/history.md Q1]
      SCI_CreateThread (0x8151A974) builds the static threads:
        T_CM, T_DIAG, T_KPDSVR(id 2), T_AUDIO, T_TIMESVR(id 9), then:
      SCI_CreateThread(21, "T_P_APP", 0x88A5FDEF, 0, 0, stack, 51200,
                       prio 228, 1, "Q_P_APP", queue, 500, 1)
        → T_P_APP: id 21, entry 0x88A5FDEF (Thumb), 51200-byte stack
          (stack allocated with tag 0x22222222); queue depth 500
  → T_P_APP runs APP_Task (0x88A5FDEE, mmimain.c)                     [docs/history.md Q1]
```

The FP context fact is load-bearing: ThreadX saves only D0–D15, so the blob
must avoid D16–D31/NEON or a task switch can corrupt a live high register
(docs/19-heap; this is why the build forces `vfpv3-d16` and the failed image
had 917 D16–D31 instructions).

(Naming note: `SCI_CreateThread` is quoted as `0x8151A974` as the API at
os_cfg, and as `0x8151A528` for its "implementation" in docs/19-heap — the
same name at two addresses; WeaverOS calls neither.)

#### APP_Task init order (before the loop), from docs/history.md "Q1"

All of this must keep running untouched; WeaverOS's patch does not touch init.

1. Trace/setup: `0x880D9D50`, `0x88A5F858(4096)`.
2. Module/resource setup: `0x882B4020`, `0x88A600B4`, `0x88391ABC` (user NV
   registration), `0x88A61A54` (module info), `0x88AF83C2`/`0x88AF937E`
   (resources, "nand res"), `0x88A5FBE6` (MMK message queue),
   **MMI_UPDATE_MUTEX**, `UILAYER_InitSystem`, `0x88A9A898`.
3. `restart = 0x880D9FB8()` (power-on reason). Normal path (1/4) calls
   `0x88A5FBB0`, **`0x88A5F8D0` APP_RegisterPsService**, `0x880D28B4`,
   `0x88B30AAE`, `0x88A9A8B4`, **`0x88A5FC1C` app/service init** (SRV manager,
   PDP `MMIAPIPDP_AppInit`, settings, call log…), `0x88A9EFD0`/`0x88A9EDD2`,
   `0x880552E2(26,1)`.
4. `0x88B2FD1A(1)` start LCD-backlight timer, `0x880F26D6`, the watchdog
   register `0x88B49924("…", 0x2BF20)`, `0x8845E3E8`.
5. **Main loop** (below).

#### The main loop — exact pseudocode from docs/history.md "Q4"

Proved over `0x88A5FFD0..0x88A6008E`:

```
loop:
  while (0x88b0a30a(&msg))            // MMK internal queue
      0x88b0a52a(msg); 0x882ce7fa(); /*P2*/ 0x88a5fda8(); 0x88b0a544(msg)
  watchdog off; 0x88064f2e(21, &sig)  // blocks: SCI_GetSignal(P_APP)
  watchdog on
  0x88b0a778(&sig)                    // P1: external dispatch
  0x882ce7fa()                        // P3: screen update
  0x88a5fda8(); 0x88064f66(&sig)      // free signal; 0x88b0b424()
```

- The loop **blocks** in `SCI_GetSignal` (`0x88064F2E`). WeaverOS wakes it with
  a self-posted tick (code `0x7E57`, sender 21) via `SCI_SendSignal`
  (`0x8151AD71`), scheduled by `SCI_CreatePeriodTimer` (`0x8151CFAF`) in the
  host.c variant (docs/history.md Q4).
- The loop frees the dispatched signal itself (`0x88064F66` → SCI_FREE), so a
  hook must **not** free it.

#### Where WeaverOS's three hooks are reached

Seven stock `BL` instructions are repointed into the blob at `0x88cdb000`
(entries `+0x00` ext_signal, `+0x10` mmi_update, `+0x20` lcd_gate). VA =
`0x88000000` + file offset (docs/history.md patch plan, docs/history.md §3):

| Hook (blob entry) | Patched call site(s) | Stock callee it replaces | When in the loop |
|---|---|---|---|
| **ext_signal** `0x88cdb000` | `0x88A6004E` (1) | `0x88B0A778` APP_Task external-signal dispatch | **P1** — every signal P_APP receives (keys, modem `APP_MN_*`, charger, the tick) |
| **mmi_update** `0x88cdb010` | `0x88A5FFFE`, `0x88A60064` (2) | `0x882CE7FA` MMI screen update | **P2** (internal-queue update) and **P3** (post-signal update) |
| **lcd_gate** `0x88cdb020` | `0x882BAE1C`, `0x882BAE30`, `0x882BAE86`, `0x882BAE9C` (4) | `0x882BAA14` GUILCD invalidate core | whenever stock tries to paint; WeaverOS returns 0 to drop the stock flush while it owns the screen |

So WeaverOS sees every signal before stock does (ext_signal/P1), runs its frame
and present after the stock update has run (mmi_update/P2,P3), and suppresses
stock's own painting at the GUILCD core (lcd_gate). The images that survived on
the device always ran the stock update **first** on every pass and only took
the screen after stock had finished booting (host.c header; docs/history.md).

---

### 3. Display & LCD buffer

- **`LCD_GetMainBuffer` at `0x81010608` (Thumb call `0x81010609`).** It reads
  the raw cached LCD block at **`*(0x81C20038)`**. If that word is **0**, it
  **allocates 153856 bytes** (= 240×320×2 + 256, 256-aligned) from pool
  **`0x44444444`** — stock does `SCI_MallocZeroed(153856, 0x44444444,
  "mem_prod.c", 181)` — then returns `(raw + 255) & ~255`, the 256-aligned
  scan-out pointer (docs/history.md Q2, docs/19-heap, host.c comment). This is the same
  buffer `LCD_GetInfo(0).info[6]` returns; the GUI main layer is that buffer.
- **The boot-loop trap.** Calling `LCD_GetMainBuffer` *before* stock has set up
  the buffer triggers that 150 KB allocation early and boot-loops. **The safe
  gate** is to wait until `*(0x81C20038) != 0` (stock has allocated it) and then
  only **read it back** — reading the cached word allocates nothing. host.c:
  `#define LCD_RAW_SLOT (*(uint32_t volatile *)0x81c20038u)`; the hook returns
  until `LCD_RAW_SLOT != 0`, then reads it rather than calling the getter
  (host.c `present()`; glue.c reads `*(uint16_t* volatile*)0x81c20038u`
  directly).
- **`LCD_InvalidateRect` at `0x80EAA149`** flushes the buffer to the panel
  (`(lcd, l, t, r, b)`; asserts `l<r && t<b`). It is **synchronous** and blocks
  on a shared LCD-done event flag with an infinite wait; stock serialises every
  flush under **MMI_UPDATE_MUTEX**, and an invalidate issued outside that mutex
  is unserialised — the prime suspect for the takeover resets (docs/history.md). The
  fix is to present only after the stock update returned (its mutex free) and to
  keep lcd_gate a pure pass-through, mirroring the bisect image that stayed up.
  - **Verified in IDA (kernel-exact, 2026-11-06):** `LCD_InvalidateRect`
    (0x80eaa148) itself does `if (*(0x81C22108) != 0) SCI_GetMutex(*(0x81C22108), 0, 2)`
    before flushing, i.e. the LCD driver has its own mutex whose handle lives
    at `0x81C22108` (distinct from the UserImg-level MMI_UPDATE_MUTEX). Both
    serialise flushes; a mutex failure asserts (threadx_os.c:539) -> reset.

---

### 4. Consolidated address table

Every kernel/user entry WeaverOS calls (or is built to call), from the
`#define` tables at the top of `host.c`/`glue.c` and from docs/history.md & 17.
Addresses are the canonical base; where the `.c` code uses a Thumb pointer it is
base + 1 (noted). ⚠ marks a symbol that appears at **different** addresses in
different places.

#### 4a. Hosted-runtime core — what the current image actually calls

| Address | Name | Purpose | Source |
|---|---|---|---|
| `0x88B0A778` (call `…779`) | APP_Task external-signal dispatch | stock callee behind the **ext_signal** hook; forward to it to pass a signal through | docs/history.md; host.c, glue.c |
| `0x882CE7FA` (call `…7FB`) | MMI screen update | stock callee behind the **mmi_update** hook; called first every pass | docs/history.md; host.c, glue.c |
| `0x882BAA14` (call `…AA15`) | GUILCD invalidate core | stock callee behind the **lcd_gate** hook; drop stock paint by returning 0 | docs/history.md; host.c, glue.c |
| `0x81010608` (call `…0609`) | LCD_GetMainBuffer | get 240×320 RGB565 scan-out buffer; allocates 153856 B from `0x44444444` if `*(0x81C20038)==0` | docs/history.md,19; host.c, glue.c |
| `0x80EAA149` | LCD_InvalidateRect | flush `(lcd,l,t,r,b)` to panel; synchronous | docs/history.md,16,19; host.c, glue.c |
| `0x8151E878` (call `…E879`) | SCI_ALLOC_APP | `(size, pool, file, line)`; WeaverOS passes pool `0x44444444` | docs/history.md,19; host.c, glue.c |
| `0x8151EBE2` (call `…EBE3`) | SCI_FREE | `(ptr, file, line)`; requires release-cb `0x8151E410` at ptr−4 | docs/history.md; glue.c |
| `0x8151E24E` (call `…E24F`) | SCI_GetTickCount | ms tick for timing / long-press | docs/history.md; host.c, glue.c |
| `0x8151CFAF` | SCI_CreatePeriodTimer | `(name, cb, param, ms, auto)`; drives the 40 ms tick (host.c variant) | docs/history.md; host.c |
| `0x8151AD71` | SCI_SendSignal | `(sig, 21)`; posts the WeaverOS tick (code `0x7E57`) to P_APP | docs/history.md; host.c |
| `0x88064F2E` | SCI_GetSignal | the loop's blocking wait (context only) | docs/history.md |
| `0x88064F66` | free-signal (→ SCI_FREE) | the loop frees the dispatched signal; a hook must not | docs/history.md |
| `0x81C21F78` | `_tx_thread_current_ptr` | current ThreadX thread; `[+100]` (word 25) = entry-parameter slot holding the WeaverOS state pointer | docs/history.md; host.c, glue.c |
| `0x81C20038` | raw LCD block cache | non-zero once stock allocated the framebuffer; the safe gate | docs/history.md; host.c, glue.c |
| magic `0x20021201` | MOCOR thread-wrapper magic | at `cur_thread[-2]`; with id `21` at `[-1]`, confirms the thread is P_APP before using its slot | docs/history.md; host.c, glue.c |

#### 4b. Stage-2 services defined in glue.c (calls / audio / FM — bindings exist, not device-verified)

| Address | Name | Purpose | Source |
|---|---|---|---|
| `0x880E1D24` (call `…1D25`) | MMIAPICC_MakeCall | dial `(sim, ascii#, len, 0,0, sim, 0,0)` | docs/modem.md; glue.c |
| `0x880E5506` (call `…5507`) | MMIAPICC_HangUpCall | hang up `(cause)`; 16=normal, 17=reject | docs/modem.md; glue.c |
| `0x880E6190` (call `…6191`) | MMICC_AnswerCall | answer the ringing call | docs/modem.md; glue.c |
| `0x8804BB3E` (call `…BB3F`) | MMIAPICC_SetCallVolume | in-call volume 1..7 | docs/modem.md; glue.c |
| `0x8804C054` (call `…C055`) | MMICC_EnableMute | mic mute `(1/0)` | docs/modem.md; glue.c |
| `0x8867FAEE` (call `…FAEF`) | ARMVB_SetDownlinkMute | speaker/receiver mute `(1/0)` | docs/modem.md; glue.c |
| `0x8838BE84` | FM_Open (ARM veneer) | power on FM chip | docs/modem.md; glue.c |
| `0x8838BE94` | FM_ManualSeek (veneer) | tune `(freq_100kHz,1,0,0)`, 875..1080 | docs/modem.md; glue.c |
| `0x8838B6CC` | FM_PlayStop (veneer) | stop FM stream | docs/modem.md; glue.c |
| `0x8838BE8C` | FM_Close (veneer) | power off FM chip | docs/modem.md; glue.c |
| `0x8868252E` (call `…252F`) | ARMVB_FM_SetVolume | FM volume 0..7 | docs/modem.md; glue.c |
| `0x886820F2` (call `…20F3`) | ARMVB_FM_SetMute | FM mute `(1/0)` | docs/modem.md; glue.c |

#### 4c. Stage-2 services documented in docs/modem.md & 11 (not yet wired into the blob)

| Address | Name | Purpose | Source |
|---|---|---|---|
| ⚠ `0x880E1678` | CC_ConnectCallReq (UserImg mid-level) | docs/history.md's recommended answer entry — **same name**, different address from the kernel import below | docs/modem.md,15,17 |
| ⚠ `0x8174CE43` (via veneer `0x880DA008`) | CC_ConnectCallReq (kernel import) | low-level answer; queues modem req `0x2004` | docs/modem.md,17 |
| `0x8174C635` (via veneer `0x880D9C20`) | CC_MakeCallReq (kernel import) | low-level originate; queues `0x2002` | docs/modem.md,17 |
| `0x8174CE89` (via veneer `0x880DA0A8`) | CC_ReleaseCallReq (kernel import) | low-level release `(sim,id,cause,0)`; queues `0x2005` | docs/modem.md,17 |
| `0x88089D24` | MMISMSAPP_SendSmsWithData | high-level SMS send | docs/modem.md |
| `0x88B5C630` / `0x88B5C624` | MMISMS_AddRecipient / ClearRecipients | SMS recipient list | docs/modem.md |
| `0x88089240` | MMISMSAPP_ReadSms | high-level SMS read | docs/modem.md |
| `0x8119662D` (veneer `0x8838A9F4`) | MNSMS_SendSmsEx | low-level TPDU send | docs/modem.md,17 |
| `0x81195FCD` (veneer `0x8838B98C`) | MNSMS_SendSms | low-level native-struct send | docs/modem.md,17 |
| `0x81195CFD` (veneer `0x880D9AAC`) | MNSMS_ReadSms | low-level read; `(sim,storage,id)` | docs/modem.md |
| `0x81195F89` (veneer `0x880D9AA4`) | read cached SMSC | `(sim, address180_out)` | docs/modem.md |
| `0x88166976` / `0x881667C8` | AUD_GenericTonePlay / ToneStop | tones | docs/modem.md |
| `0x88B79262` | MMISRVAUD_Play | play ring/audio file | docs/modem.md |
| `0x8837DD02` | SetEnvSetOptValue | profile volumes (ring/SMS/key/FM/media) | docs/modem.md |
| `0x80EA8073` (veneer `0x8838BB44`) | CHGMNG_GetModuleInfo | battery/charger info struct | docs/modem.md |
| `0x8127E5CF` / `0x8127E54F` (veneers `0x880DA1B8` / `0x880DA1C0`) | TM_GetSysTime / GetSysDate | RTC read | docs/modem.md |

#### Signal codes WeaverOS watches (arrive at ext_signal / P1)

| Code | Name | Status | Source |
|---|---|---|---|
| key down/up | sender 2, code `0x201`/`0x202`, raw key at sig+16 (`*`=0x2a, `#`=0x23) | proved | docs/history.md,18 |
| `0x7E57` | WeaverOS tick (self-posted, sender 21) | WeaverOS choice | host.c |
| `41311` `0xA15F` | APP_MN_CALL_START_IND | proved | docs/history.md,17 |
| `41312`–`41316` | ALERTING / SETUP_COMPLETE / CNF / DISCONNECTED / CALL_ERR | inferred (enum order) | docs/history.md,17 |
| `41317` `0xA165` | APP_MN_SETUP_IND (incoming call) — glue.c hands the screen to stock | inferred-strong | docs/history.md,17; glue.c |
| `41416` `0xA1C8` | APP_MN_SMS_IND (incoming SMS) | proved | docs/modem.md,17 |
| `41413` / `41414` / `41417` | SEND_SMS_CNF / WRITE_SMS_CNF / STATUS_REPORT_IND | proved (41414 is **write** cnf, not incoming) | docs/modem.md,17 |

#### Discrepancies & conventions (the ⚠ list)

1. ⚠ **CC_ConnectCallReq** names two different addresses: the UserImg
   mid-level `0x880E1678` (docs/history.md's recommended answer path) and the kernel
   import `0x8174CE43` reached via veneer `0x880DA008` (docs/modem.md, docs/modem.md). They
   are different layers that share the trace name; use `0x880E1678` to keep the
   stock state machine consistent (docs/history.md).
2. ⚠ **SCI_CreateThread** is quoted as `0x8151A974` (API at os_cfg, docs/history.md)
   and `0x8151A528` ("implementation", docs/19-heap). WeaverOS calls neither;
   noted so the two are not confused.
3. **LCD mutex handle `0x81C22108`**: not in older docs, but verified directly
   in the kernel (see §3) -- `LCD_InvalidateRect` takes the mutex stored there.
4. **Thumb-bit pairs** (`…7FA`/`…7FB`, `…0608`/`…0609`, `E878`/`E879`, etc.) are
   the same function; the `.c` tables set bit 0 for Thumb call pointers. ARM
   veneers (FM_*) keep bit 0 clear (docs/modem.md §10.3). These are **not** conflicts.

---

### 5. Heap / pools

`SCI_ALLOC_APP` (`0x8151E878`) selects one of three byte pools by tag
(docs/19-heap, exact config records decoded from the kernel):

| Tag | Heap name | Configured size | Notes |
|---|---|---|---|
| `0x22222222` | First/system dynamic heap | `0x1E5800` ≈ 1.99 MB | T_P_APP's 51200-byte stack is allocated here (docs/history.md Q1) |
| `0x33333333` | Dynamic Base Heap | `0x19000` = **102,400 B (100 KiB)** | **too small for a framebuffer** (needs 153600 B); using it was the first confirmed boot-loop defect | 
| `0x44444444` | Dynamic App Heap | `0xB7B590` = 12,039,568 B ≈ **11.48 MiB** | the stock application heap; what the LCD framebuffer allocator itself uses |

**Which WeaverOS uses: `0x44444444`.** The state block and the Rust allocator
both allocate from it (glue.c `WEAVER_ALLOC_POOL 0x44444444`; host.c tick and
state allocations pass `0x44444444`), matching the stock LCD getter. Commit
`ebceba9` had switched to `0x33333333`; its 100 KiB cannot hold even one 153600-
byte framebuffer (WeaverOS builds two), a deterministic allocation failure that
asserts and reboots — corrected back to `0x44444444` (docs/history.md, docs/19-heap).

Allocator caveats that constrain WeaverOS (docs/19-heap):
- Fixed-block pools top out at 1600-byte blocks, so a framebuffer always falls
  back to the byte pool.
- `SCI_ALLOC_APP` guarantees only **4-byte** alignment; Rust layouts needing
  8-byte alignment must be shimmed (the wrapper keeps the original pointer so
  `SCI_FREE` still works).
- `SCI_FREE` (`0x8151EBE2`) asserts unless the release callback `0x8151E410`
  sits at `ptr−4`, so a raw ThreadX allocation cannot be freed through it.
- "Configured capacity" is not "free right now" — the ~11.5 MiB is the App
  Heap's total, not headroom after stock has initialised; preflight must check
  free space separately and fail closed before Rust init.

---

*Consolidated from docs/modem.md, 15, 16, 17, 18, 19, 19-heap and os/userimg/src/{host,glue}.c,
os/vendor/fpdoom/ums9117/{entry,syscode}.c, os/userimg/src/launch.c. No device,
no IDA, no new addresses.*

<a id="30-pmic-rtc-battery-sd"></a>

## SD card, RTC and battery in the WeaverOS-only build (2026-11-09)

The standalone build (docs/boot-flash-recovery.md) runs with the stock kernel stopped, so the SD
card, the clock and the battery are driven bare-metal. Nothing here was
tested on the phone yet; every wait is bounded and failures show as "--" or
as an on-screen reason.

### SD card: "card does not contain a supported filesystem"

That text is FatFs `FR_NO_FILESYSTEM`: the card answered and sectors were
read, but no FAT/exFAT volume was found. Changes:

- `FF_LBA64 = 1` (os/vendor/fatfs/ffconf.h): GPT-partitioned cards (what
  Linux disk tools often make) are now read. Before, the protective MBR
  (type 0xEE) made every GPT card fail with exactly this error.
- SDIO DMA (os/vendor/fpdoom/ums9117/sdio.c): the buffer's cache lines are
  dropped again after the transfer (the A7 can refill them speculatively),
  and the bounce buffer is 512-aligned (no shared cache line, never across
  the 4 KiB SDMA boundary).
- If the card answers but will not mount, os/phone/storage.c sets it up
  again at 12 MHz without high speed, then on the 1-bit bus.
- The Files error now carries what the reader saw, e.g.
  `OCR c0ff8000 4-bit HS, fast; sector 0 55aa, part type 0c at 8192, oem '...'; vbr 55aa 'MSDOS5.0'`.
  `part type ee` = GPT; `no sig` = data read is not a disk; `stage N` = the
  SD command N failed.
- Opening /sdcard re-probes an unmounted card (at most every 3 s).
- Host test (os/phone/tests/test-storage.sh) now also runs FAT16, FAT32
  and exFAT behind a GPT.

### RTC (os/phone/pmic.c)

From the stock KernelImg (RTC_GetTime at 0x80f4ee02) and Linux
rtc-sc27xx.c; ADI address = 0x40608000 + Linux offset.

| Register | Address | Use |
|---|---|---|
| SEC, MIN, HOUR, DAY | 0x40608200/04/08/0c | counters (masks 0x3f, 0x3f, 0x1f, 0xffff) |
| *_UPD | 0x40608210/14/18/1c | new value |
| INT_RAW / INT_CLR | 0x40608234 / 0x40608238 | bits 8..11 = update done |

Reads are taken twice and must match. The day counter's epoch is not
proven: the stock date check works from 1980, Linux from 1970. WeaverOS
tries 1980, 1970, 2000 and takes the one that gives a year in 2024..2033,
then keeps writing in that epoch. If none fits, the build time is used.
The window is 10 years because the candidates are at least 10 years apart:
the earlier 2024..2040 window read a 1970 counter as 1980 and gave a date
10 years ahead (Codex review, 2026-11-13). The Linux driver
(ums9117-pmic.c) uses the same window.
Setting the time in Settings writes the RTC.

### Battery (os/phone/pmic.c)

- ADC: CTL 0x40608404, CH_CFG 0x40608408 (channel 5 = VBAT, scale 3 in
  bits 10:9), DATA 0x40608450, INT_CLR 0x40608458, INT_RAW 0x40608460.
  Stock read routine 0x81042ae6.
- Calibration: PMIC efuse block 0x12 (stock 0x81042a0e): raw at 4200 mV =
  (b0+728)*4, at 3600 mV = (b1+605)*4.
- Charger present: 0x40608e14 bit 3 (stock 0x80ea0070, "ANA_CHGR_STATUS").
- Median of three conversions, sampled every 10 s, smoothed; a generic
  Li-ion curve gives the percentage. Readings outside 2800..4600 mV are
  treated as unreadable.

Open questions for the device: the ADC scale (stock sets it by a table
we did not trace; Linux uses 3 for channel 5) and the CTL mode bits (stock
left the ADC initialised, we only set enable). If the percentage is wrong,
these are the first suspects.

### Other changes

- The bottom-left counters overlay in the standalone build is now only in
  a `-DWOS_DIAG` build; without it the panel refreshes only on changes.

### Still missing (hardware audit)

Audio (tones, ringtone, media), vibration motor, keypad backlight, FM and
headset detect have no bare-metal driver yet. Audio is the largest job
(PMIC codec + VBC + DMA). Calls/SMS need the hosted build (docs/calls-and-sms.md).

<a id="36-vibration-keypad-light"></a>

## Vibration motor and keypad light

Both are current drivers inside the PMIC (SC2720), reached over ADI like the
flashlight (docs/device.md). No radio and no stock code is needed, so they
work in both builds: WeaverOS-only (`os/phone/haptics.c`) and hosted
(`os/userimg/src/glue.c`, through the stock ADI read/write in the firmware
map).

### Where it comes from

Stock kernel `analog_phy.c` (the same file as the flashlight):

| Stock function | What it does |
|---|---|
| `0x80f46e4c` analog init | `0x40608c08 \|= 0x200` (module enable), `0x40608c10 \|= 0x80` and `\|= 0x1000` (clocks) |
| `0x80f46f50` keypad light(level) | `0x40608df8 = (reg & 0x0fff) \| level << 12`, then clear bit 11 (power down). Off: set bit 11. Level 1..15 |
| `0x80f46f98` vibrator(level) | `0x40608e00 \|= level` (1..7), then clear bits 8 and 9 (power down). Off: set bits 8 and 9. The trace string prints level + 28 as tenths of a volt (level 1 = 2.9 V, 7 = 3.5 V) |

### In WeaverOS

- `Platform::vibrate(ms) -> bool` and `Platform::set_key_light(level) -> bool`
  (`os/shell/src/platform.rs`). The default returns false: a build without the
  driver says so and nothing pretends.
- The platform bounds every vibration in time: `vibrate(ms)` stores a
  deadline and the frame loop switches the motor off (`vibrate_poll`).
  `vibrate(0)` stops at once. The motor is also switched off on exit, on
  sleep, and in the hosted build on hand-back and on the fault screen.
- Key light: on (level 8 of 15) while awake, off when the screen sleeps.
- An arriving SMS vibrates for 400 ms when "vibrate on ring" is set.
- Settings > Hardware test: Vibrate, Key light on / dim / off. A row says
  "Not in this build." when the driver is missing or the register did not
  read back as written.

### Status

Checked in firmware and by host tests only. Not device-tested: the motor and
the LEDs need the owner's check on the phone. If the key light is too bright
or too dim, change `KEY_LIGHT` in `os/shell/src/lib.rs`.

Not done yet: sound output and the microphone (VBC at 0x40020000, codec in
the same PMIC; stock `audio_hal.c`, `audio_dai_vbc.c`, `sprd_codec_state_v0.c`).

<a id="10-torch"></a>

## IT9220 native flashlight

Recovered on 2026-11-06 from the phone's own stock dump. This is a native
PMIC driver for the existing RAM build; it does not need a running MOCOR
kernel. The control is verified in firmware. Light output still needs a
physical RAM-run test on the phone.

### Evidence and address discipline

Source: `dump/hello-20261106-092734/kernel.bin`, DHTB header at file offset
zero, ARM vectors at file offset `0x200`, payload runtime base `0x80e66000`.
SHA-256 of the payload (`file[0x200:]`):
`5bd156e6684fe7be69f8a9ddcff39cda3275d19339b49b5bb67187ec8d7e7a02`.

The older `/mnt/data/agent-scratch/itel-ida/KERNEL_IMG.i64` analyzes the
firmware package's payload at artificial base `0x20000000`. Its data offsets
differ from the phone dump. It was useful for decompilation, but its table
addresses must not be copied into the phone map. Every address below is a
runtime address checked against the phone dump.

The call chain is:

| Address | Verified meaning |
| --- | --- |
| UserImg `0x880d935c`, `0x880d9f98` | Veneers target Thumb `0x80eb5823` |
| `0x80eb5822` | `GPIO_SetTorch(on)`: calls generic product output with logical ID 9 |
| `0x80eb4c86` | Generic product output dispatcher; honors polarity and callback |
| `0x80eafd08` | Returns product configuration table `0x8194c510` |
| `0x8194c540` | Logical ID 9 record: `{9, 4, 1, 0xffff, 0x80eafcdd}` |
| `0x80eafcdc` | Callback calls analog device 5 with `on ? 90 : 0` |
| `0x8103f83a` | Analog dispatcher, selects device callback from initialized RAM |
| `0x80f471ac` | Returns analog table `0x81c221d8` |
| `0x81c22250` | Device 5 record: `{5, 100, 0, 0, 10, 0x80f47173}` |
| `0x80f47172` | Physical flashlight callback: enables/disables bit 15 of ADI `0x40608df4` |

The UserImg traces alongside those call sites explicitly say
`GPIO_SetTorch(FALSE)` and `GPIO_SetTorch(TRUE)`. The physical callback's
trace strings explicitly say `FLASHLIGHT open` and `FLASHLIGHT close`.
Logical GPIO 9 is a callback-backed product function; it is **not physical
GPIO 9**.

### Compressed initialized data

The analog table is in initialized RAM, not a direct file-backed segment.
The exact dump scatter header is at `0x8191d890` (file `0xab7a90`), and
the table begins at file `0xbcb558`. Its first record is:

```
source = 0x81a590ac
destination = 0x81c20000
output bytes = 0x6e884
decompressor = 0x8191d898
```

`src/re/scatter.py` transcribes that decompressor's literal/back-reference
routine. Its output ends at `0x81c8e884`, exactly matching the next RAM
region in the scatter table. The consumed compressed source ends at
`0x81a8f8b4`, four bytes before the next scatter source. This independently
recovers the analog device 5 record above.

Reproduce the table without modifying the input:

```sh
python3 src/re/scatter.py dump/hello-20261106-092734/kernel.bin
```

The decoder deliberately checks the exact phone-dump layout rather than
silently accepting another firmware version.

### Native implementation

Stock analog initialization at `0x80f46e4c` sets the shared LED module gate
(`0x40608c08 |= 0x200`), flashlight RTC clock (`0x40608c10 |= 0x1000`),
and the flashlight current-select low nibble (`0x40608df4 = (old & ~15) | 7`).
The physical callback then sets or clears bit 15 of `0x40608df4`.
The apparent analog value 90 is not 90% PWM: this callback treats any
nonzero argument as enabled and leaves the fixed current selection at 7.

`os/phone/torch.c` uses the existing fpdoom `adi_read`/`adi_write` transport.
Turning on applies those stock gates/current and enables bit 15. Turning
off clears only bit 15. Other PMIC bits are preserved. Existing fpdoom
backlight initialization already performs the stock shared LED setup;
this driver does not rerun it or alter the LCD current settings.

Bindings:

```c
int weaver_torch_set(int on); /* 1 if enable-bit readback matches request */
int weaver_torch_get(void);   /* current hardware enable bit */
```

Link `torch.o` into the phone target with normal C build flags. Call after
system initialization. The driver has no OS scheduler dependency, no
absolute calls into stock code, no flash writes and no GPIO guesses.
Register readback confirms the controller setting; it cannot confirm
optical output or current at the LED.

### Host checks

Run the production C driver against mock ADI registers using an available
host C compiler:

```sh
os/phone/tests/test-torch.sh
```

The test passes with `-std=c99 -Wall -Wextra -Werror` on 2026-11-06. It
checks enabling/disabling, repeated requests, preservation of unrelated
register bits, the stock current selection, clock gates, and failed enable
readback. Unexpected register accesses fail the test. The binary is written
to `/mnt/data/agent-scratch/itel-torch-check`; the test never accesses USB or
hardware. Optical output remains to be checked in a physical RAM run.

<a id="64-headset-fm-camera"></a>

## Headset jack, headphone output, FM sound check, camera, other hardware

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

### Headset jack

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

### Headphone output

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

### FM sound without ears

Stock's FM **recording** device `ARMVB_FMAd_Play` (UserImg 0x88682f10)
opens the audio device with **0x30000080**. Traced (`audio_trace_emu.py
fmrec`): the VBC set-up and the AD DMA are exactly the microphone's
(0x30001000), and **no codec input is opened**. So with the FM path on, the
VBC's AD FIFOs carry the radio itself. Linux now allows that: while sysfs
`fm` is on, opening the capture PCM records the FM input (`mic` shows
"source FM input"). `wrec -r 48000 -s 10 /sdcard/fm.wav` gives a WAV of
what the radio sends, which can be checked for structure (and the DAC rate:
a WAV recorded at the VBC rate with the right pitch tells the rate).

### Camera

The phone has a camera stack in stock: `dcamera_app.c`, `DCAMERA_*`,
`ISP_*`, `_DcamEnable`, and five sensor drivers, probed in turn at start
(`Sensor_Init`, "the index of sensor"): **BF30A2, BF3903, GC0310, GC032A,
GC6133** (VGA/QVGA parts typical of feature phones; GC6133/BF30A2 are SPI
sensors, GC0310/GC032A parallel/SPI). Which one is fitted is not known: stock
keeps the identified index (`Sensor_SetIdentifiedState`), and nothing
under Linux has talked to it. The torch is the PMIC flash LED (docs/device.md).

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

### Other hardware

| Part | Under Linux |
| --- | --- |
| Vibration motor | yes: PMIC VIBR (`leds/vibrator`, docs/device.md); stock analog device 3 |
| Keypad light | yes: `leds/white:kbd_backlight`; stock analog device 2 |
| LCD backlight | yes: PMIC WLED 0x40608180; stock analog device 0 |
| Torch (camera flash) | yes: `leds/white:flash`; stock analog device 5 |
| Notification LED | none: the product table's callback ids are backlight, keypad light, vibrator, torch, the speaker PA and two callbacks without a function |
| Proximity / light / motion sensors | none in stock (no driver strings) |
| Side keys | all keys are the matrix keypad (`ums9117-keypad.c`) |
| Headset 3/4-pole type, mic on the headset | not done (stock ADC + codec head-detect block) |
| Camera | not done (above) |

### Phone test for the owner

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

<a id="25-porting"></a>

## Porting WeaverOS to another firmware build or phone

WeaverOS has three layers, and only the bottom one knows about a particular
firmware:

| Layer | Files | Firmware-specific? |
| --- | --- | --- |
| Shell (all screens, settings, motion) | `os/shell`, `os/living` | No. It only talks to hardware through the `Platform` trait (`os/shell/src/platform.rs`). |
| Platform glue (Rust) | `os/userimg/src/lib.rs`, `services.rs` | Only the MOCOR signal layouts (`APP_MN_*` structs and codes). No addresses. |
| Host and stock calls (C) | `os/userimg/src/host.c`, `glue.c` | Yes, but every address comes from the firmware map. |

### The firmware map

`os/userimg/src/fw.h` selects one file from `os/userimg/src/fw/`. That file
holds every stock address and constant the hosted build uses (`FW_*` names):
kernel services, LCD and backlight, the stock MMI functions the hooks wrap,
call/audio/FM entries, the P_APP task id and signal codes. `fw.h` refuses to
compile if a map leaves any name out.

The only map today is `fw/it9220-ls2404-20240815.h`, the phone's own build.
Moving the addresses into it did not change the compiled code: `host.c` and
`glue.c` produce byte-identical objects before and after (checked with clang
for Thumb-2, cortex-a7, `-mno-unaligned-access`).

**The stock PAC `Itel_IT9220_UMS9117_LS2404_EG_20240919` is not this build.**
Its UserImg and parts of its kernel are at other addresses (docs/history.md). A phone
flashed with that PAC, or any other phone, needs its own map.

### Steps for a new build

1. Back up the target's UserImg and KernelImg (`scripts/phone-backup.sh`).
2. Copy `fw/it9220-ls2404-20240815.h` to `fw/<phone>-<build>.h` and find each
   entry again in the new images (strings next to call sites, the veneer table,
   docs/device.md and docs/history.md methods). Keep the Thumb bit on function addresses.
3. Check it:
   `python3 src/re/fw_map_check.py os/userimg/src/fw/<name>.h --userimg user.bin --kernel kernel.bin`.
   It checks that every name is present, that the hook targets agree with the
   patch plan, and that each function address lands on a Thumb function entry
   (a leaf function can fail that last test; check those by hand).
4. Update the patch sites and blob address. These are still separate:
   `SITES`, `ENTRIES`, `BLOB_OFF` and `BACKUP` in `src/re/userimg_patch_plan.py`,
   and the link address in `os/userimg/userimg.ld` (it must equal the blob's
   load address). `fw_map_check.py` cross-checks the hook targets.
5. Build with `FW_CFLAGS='-DWOS_FW_MAP="fw/<name>.h"' scripts/build-weaveros-host.sh`,
   then run the FP/alignment verifiers as for any image.

A different screen size needs `FW_LCD_W`/`FW_LCD_H` and the shell's
`wp_living::fb::{W, H}` to change together; the shell layout assumes 240x320.

### Not covered by the map

The RAM-mode experiments (`os/phone`, `os/ramtest`) and the older
diagnostic images (`diag.c`, `stable.c`, `launch.c`, `boot_animation.c`)
still carry their own addresses. They are not part of the product image.
