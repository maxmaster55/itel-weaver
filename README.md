# itel IT9220 — custom OS

Building our own operating system for an **itel IT9220** (Neo X10+ 4G) feature
phone — a Unisoc **UMS9117** (ARM Cortex-A7) running Unisoc's closed MOCOR
feature-phone OS.

**The headline finding: the OS can be replaced.** The stock bootloader loads
the kernel image with no signature verification whatsoever — it checks a
4-byte container magic and a version number, and nothing else. A kernel we
write ourselves, wrapped in the right container, is loaded and executed
exactly like the vendor's. See [docs/03-modification-plan.md](docs/03-modification-plan.md).

## The device

| | |
|---|---|
| Model | itel IT9220, "Neo X10+ 4G" |
| SoC | Unisoc UMS9117 (T117 / SC6531E class), ARM Cortex-A7, 22 nm |
| RAM / storage | 64 MB RAM, 64 MB NAND |
| Screen | 240 × 320 TFT, bar form factor, keypad |
| Radios | LTE Cat.1, GSM, Bluetooth, Wi-Fi hotspot, FM, GPS |
| OS | Unisoc MOCOR (closed RTOS). Not Android, not KaiOS. |
| Flashing | Unisoc BSL over USB (`1782:4d00`). No fastboot, no unlock. |

## Layout

```
docs/          device facts, runbooks, the plan, the hardware map
firmware/      the stock .pac (gitignored — large, device-identifying)
dump/          flash readback dumps (gitignored)
work/          extracted images, IDA databases (gitignored)
src/tools/     .pac and DHTB tooling (pure Python, no deps)
src/kernel/    our own kernel (C, bare metal, ARMv7-A)
tools/         vendored third-party flashing tools (gitignored)
```

## Documents

| File | What is in it |
|---|---|
| [docs/01-device-facts.md](docs/01-device-facts.md) | What the device actually is, the OS stack, the flash partition map |
| [docs/02-flashing-runbook.md](docs/02-flashing-runbook.md) | How to put the phone in download mode and flash it |
| [docs/03-modification-plan.md](docs/03-modification-plan.md) | **The key finding** — why we can replace the OS, and how |
| [docs/04-hardware-map.md](docs/04-hardware-map.md) | Peripheral register map recovered from the stock code |

## Tooling

Everything runs through one nix flake:

```sh
nix develop .#kernel   # ARM cross-compiler, python, qemu   (fast)
nix develop .#re       # full RE stack: Ghidra, RetDec, radare2, binwalk
```

`nix develop .#re` is a long first build (Ghidra). `.#kernel` is small.

### Unpack / repack the firmware

```sh
# .pac -> individual partition images
python3 src/tools/pac_extract.py firmware/Itel_IT9220_*.pac work/unpacked

# DHTB container  <-> raw payload
python3 src/tools/dhtb_strip.py work/unpacked/BOOT1_boot1.bin -o work/boot1.payload.bin
python3 src/tools/dhtb_pack.py  work/boot1.payload.bin -o work/boot1.dhtb.bin

# rebuild the .pac with a partition replaced
python3 src/tools/pac_repack.py firmware/stock.pac firmware/patched.pac \
    --replace KernelImg=work/kernel.payload.bin
```

`pac_repack.py` is verified byte-exact: repacking the stock firmware without
changes reproduces all 19 payloads with identical SHA-256.

### Reverse engineering

```sh
# wrap a raw payload so IDA picks up ARM vs Thumb and 32-bit correctly
python3 src/tools/elf_wrap.py work/payload/BOOT1_boot1.payload.bin \
    -o work/BOOT1.elf --base 0x80000000
```

Then open it with IDA Pro (or `analyzeHeadless` from Ghidra). Loading raw
binaries straight into IDA defaults to a 64-bit data segment and you get
zero functions — the ELF wrapper fixes that.

### Build our kernel

```sh
nix develop .#kernel -c bash -c 'cd src/kernel && make'
```

Produces `src/kernel/build/kernel.elf` and a flat `kernel.bin`, plus a
DHTB-wrapped payload.

### Talk to the phone

```sh
nix develop .#kernel -c python3 src/tools/spd_device.py --wait
```

Put the phone in download mode first: **power it off, hold Volume Down, plug
in USB**. It should enumerate as `1782:4d00`.

## The plan

1. **Boot our own kernel.** Bare-metal ARM linked at `0x80E66000`, print a
   banner on the UART, prove BOOT1 loaded *our* container.
2. **Add peripherals.** UART (known), then LCD over SPI (`LCDC` at
   `0x20800000`), then the keypad (pin map is read from the strap register
   `0x4025002C`, same as the vendor driver).
3. **Replace the phone application.** Either patch the stock `USER_IMG` /
   `MMIRES` (quick, visible, low risk) or write our own UI from scratch.
4. **Bring up the modem** over the CP interface (AT commands) for calls and
   SMS.

## Safety

- Keep the original `.pac`. It is the only guaranteed recovery.
- Back up NV (IMEI + RF calibration) before the first flash — losing the IMEI
  means losing network service.
- Never interrupt a write.
- Expect a factory reset every time.

See [docs/02-flashing-runbook.md](docs/02-flashing-runbook.md) for the details.
