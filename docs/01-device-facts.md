# itel IT9220 — device facts

Everything here was derived from the stock firmware package in `firmware/`, not from
vendor marketing pages (those disagree with each other — several list the IT9220
as an Android phone with a 6.5" display; it is not).

## Identity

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

## Operating system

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

## The OS stack, file by file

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

### Image container format

Both `KernelImg` and `UserImg` are wrapped in a **DHTB** container:

```
0x000  magic  "DHTB"
0x004  u32    version (= 1)
0x030  u32    payload length
0x100  ...    payload
```

Header is 256 bytes; the rest is payload. `MMIRes` instead starts with the
magic `sres0001` (SmartUI resource container).

## Flash partition map (from `UMS9117.xml`)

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

## NV items that must survive a flash

`UMS9117.xml` lists these as backed up and restored around a download. Losing them
means losing IMEI (no network) or RF calibration (bad signal):

- `IMEI` (both slots)
- `Calibration`
- `LTE_gain_table`, `LTE_gain_table_flag`
- `LTE_Calibration` and `LTE_Cali_Band1..10`
- `EraseUserNV` / `EraseRunNV` are explicit erase operations

If you flash with a tool that does not implement NV backup/restore, write the IMEI
back with the `WriteIMEI Tool` shipped inside the firmware package.

## Tooling

Nix flake at the repo root provides the whole environment: `nix develop`.

- `src/tools/pac_extract.py` — .pac → individual partition images (this repo).
- `tools/uniflash` — Luxferre's open-source Unisoc feature-phone reader/writer.
  Ships `ums9117_generic_0x00006200_fdl1.bin` and `ums9117_generic_0x80100000_fdl2.bin`,
  whose base addresses match this device's FDL1/FDL2 partition types exactly.
- `tools/spreadtrum_flash` — C firmware dumper (emtee40 / eurekaP).
- `tools/spd-tool-bun` — cross-platform PAC extractor/flasher (TypeScript). Runs
  under Bun and has `backup-nv`, `read-imei`, `flash --only <FileID>`.
- Ghidra 12, RetDec 5, radare2 6, binwalk, Unicorn, QEMU, gcc-arm-embedded.

### Cross-check against the vendor tool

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

See `docs/02-flashing-runbook.md` for how the device is flashed, and
`docs/03-modification-plan.md` for the plan to actually change the OS.

