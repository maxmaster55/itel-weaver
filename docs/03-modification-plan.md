# Modification plan — replacing the OS on the itel IT9220

## TL;DR

**The kernel image is not signed. We can replace the OS wholesale.**

BOOT1 loads `KERNEL_IMG` from NAND and checks exactly two things — the `DHTB`
container magic and its version field. There is no RSA, no hash, no CRC, and no
secure-boot chain in the path between NAND and the kernel entry point. A
purpose-built kernel of our own, wrapped in the right container, is loaded and
executed exactly like the stock one.

That is the difference between "I want to make my own OS" being a fantasy and
being a project.

## The evidence

Reverse engineering `BOOT1` (`work/BOOT1.elf`, IDA 9.5, Hex-Rays) gives the
kernel loader, `sub_80001D7E`:

```c
int sub_80001D7E()                     // 0x80001D7E
{
  if ( sub_8000365C(0, 3, &v2, 0) == 0        // open NAND partition type 3 = KERNEL_IMG
    && sub_80003742(v2, v3) == 0 )            // read the DHTB header
  {
    v0 = sub_800037AE(v2, 0, 1, 0x80145D70);  // read first block -> RAM 0x80145D70
    if ( v0 == 0 || v0 == 4 )
    {
      if ( MEMORY[0x80145D70] == 0x42544844    // magic == "DHTB"
        && MEMORY[0x80145D74] == 1 )           // version == 1
      {
        sub_80001FE4("kernel img size : %d\n", MEMORY[0x80145DA0]);   // payload_len
        if ( sub_80001D38(v2, 0x80E65E00, 0,
                          (MEMORY[0x80145DA0] + 511) / v4 + 1, v4) != 0 )
        {
          sub_80003960(v2);                    // close partition
          return 1;                            // -> "load kernel suc"
        }
        sub_80001FE4("copy_img failed\r\n");
      }
      else
      {
        sub_80001FE4("invalid kernel img magic\r\n");
      }
    }
  }
  return 0;
}
```

And the caller, `sub_80001B70`:

```c
v10 = sub_80001D7E();                 // load the kernel
sub_80003606(0);
if ( v10 == 1 )
{
  sub_80001FE4("load kernel suc\n");
  sub_80001FE4("run kernel:%x\n", sub_80002AFC(...));
  sub_80000070(0x80E66000);           // jump to the kernel
}
```

### What the loader does NOT do

A scan of the whole of BOOT1 for cryptographic constants came back empty:

| Primitive | Constants searched | Found |
|---|---|---|
| MD5 | `0x67452301`, `0xefcdab89`, `0x98badcfe`, `0x10325476` | none |
| SHA-1 | + `0xc3d2e1f0` | none |
| SHA-256 | `0x428a2f98`, `0x71374491`, `0xb5c0fbcf`, `0xe9b5dba5` | none |
| AES | `0x63636363`, `0x7c7c7c7c`, `0x77777777` (Te0/rcon) | none |
| CRC32 | `0xedb88320`, `0x04c11db7` | none |
| RSA | `65537` | none |

The image copy (`sub_80001D38`) is a plain block copy with no checksum:

```c
BOOL sub_80001D38(int part, int dst, int blk, int nblk, int blksize)
{
  if ( sub_800037AE(part, blk, 1, 0x80145D70) == 0 || ... == 4 )
  {
    memcpy(dst, 0x80145D70, blksize);
    if ( nblk == 1 ) return true;
    return sub_800037AE(part, blk + 1, nblk - 1, dst + blksize) == 0 || ... == 4;
  }
  return false;
}
```

### Addresses

| Symbol | Value | Meaning |
|---|---|---|
| DHTB header in RAM | `0x80145D70` | where BOOT1 stages the container header |
| Kernel load address | `0x80E65E00` | where the partition image is copied to |
| Kernel entry point | `0x80E66000` | load base + `0x200`, i.e. right after the DHTB header |
| Stack pointer at entry | `0x800A0000` | set by BOOT1 (`MOV SP, R2`, R2 = 0x800A0000) |
| UART handle | `0x8014120C` | function pointer, called first thing in BOOT1 |
| Boot1 UART base | `0x8014120C` → `+0x20` → device struct → reg block | DATA at +0x00, STATUS at +0x0C (bit 0xFF00 = TX busy) |

## The DHTB container (confirmed against the loader)

```
offset  size  field
0x000   4     magic      "DHTB"   (0x42544844)   <- the only thing that is checked
0x004   4     version    must be 1                <- the only other thing checked
0x008   0x28  reserved (zero)
0x030   4     payload_len
0x034   0xCC  reserved (zero)
0x100   0x100 reserved (zero)
0x200   N     payload    the actual code
```

Verified on all six code images in the firmware:
`payload_len == filesize - 0x200`, and the bytes at `0x100..0x200` are all zero.

Loader arithmetic: `nblocks = (payload_len + 511) / blksize + 1` — one extra block
for the 0x200-byte header, rounded up to the flash block size.

## Boot chain context

```
SoC boot ROM (in silicon, immutable)
  └─ FDL1   (NAND type 0x6200)          first-stage loader, trains DDR
       └─ FDL2 (NAND type 0x80100000)    second-stage loader, owns the NAND
            └─ BOOT0 (0x80000001) / BOOT1 (0x80000002)
                 └─ TF_LOAD  (0x90000024)   TrustZone
                 └─ KERNEL_IMG (0x80000003)  <-- we replace this
                      └─ USER_IMG (0x80000004)  the phone UI application
```

BOOT1 also does the clock setup, FTL/SCI load and NAND geometry parsing before
handing over, so by the time our kernel runs, DDR is already trained and the
flash translation layer is loaded.

## What we need to build

### Milestone 1 — a kernel that proves it runs

Bare-metal ARM (C or Rust) that:

1. Is entered at `0x80E66000` with SP = `0x800A0000`.
2. Writes a banner to the UART.
3. Reads the DHTB header it was launched from (to print its own size).
4. Spins.

Package it as DHTB, rebuild the `.pac`, flash, confirm the banner on the UART
(or on screen if we get the LCD up). **Keep the stock `KERNEL_IMG` safe so we can
always fall back.**

### Milestone 2 — peripherals

- UART: find the base address (BOOT0/FDL1 do raw MMIO; BOOT1 goes through a HAL)
- Timer (for a scheduler)
- GPIO (for the keypad matrix and LCD backlight)
- NAND (read the USER_IMG ourselves, or reuse the FTL the loader already set up)
- LCD (240×320 TFT — the controller type is still unknown; there may be a frame
  buffer at a fixed address)

### Milestone 3 — replace the phone application

Two options, in increasing order of ambition:

1. **Patch the existing USER_IMG/MMIRes.** The UI resources are a `sres0001`
   container; strings, images and themes can be edited directly. This gives a
   visibly "custom" phone quickly and safely.
2. **Write our own UI.** Once the kernel is ours, the phone application is just
   another thing we load and run.

## Where the register map comes from

The stock kernel (`KERNEL_IMG`, 12.2 MB) contains the full Unisoc driver set for
this SoC — LCD, keypad, audio, NAND, USB, the lot. Decompiling it is the fastest
route to a trustworthy register map, and it is also the "regenerate its code"
step: we get C-like pseudocode for the whole OS.

Practical order:

1. `BOOT0` / `FDL1` — small, raw MMIO, easiest to read → UART + clock + DDR base.
2. `KERNEL_IMG` — the big one. Load in IDA, let it auto-analyse, then work
   through the driver modules. This is where the LCD controller and the keypad
   matrix layout live.

## Rules for not bricking the phone

- Always keep the stock `.pac`. It is the only guaranteed recovery.
- Back up NV (IMEI + calibration) before the first flash. Losing IMEI means no
  network. `docs/02-flashing-runbook.md` has the commands.
- Develop the kernel as a **separate partition** if possible, so a bad kernel
  does not brick the phone. The XML has spare partition types
  (`HYP` 0x90000022, `TOS` 0x90000023, `APN` 0x9000001b) that the stock
  firmware does not use — but note BOOT1 hard-codes type 3, so testing a
  different partition means patching BOOT1 too.
- Never interrupt a flash.
- Expect a factory reset every time.
