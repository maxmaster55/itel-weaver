# 62. OTA: Linux reads (and later rewrites) its own UserImg

Goal: WeaverOS updates itself. Linux on the phone reads the UserImg
partition from the SPI NAND, and later writes a new image there, without
USB download mode. This page has what the NAND looks like, how the driver
is kept from damaging anything else, and the test plan.

State (2026-11-15): read path phone-tested (image d158ca3f: `wota verify`
MATCH). The spare/ECC format on the chip is now modelled exactly (section 7).
The next image (write build, section 8) has the program/erase ioctls
compiled in, still off until `allow_write=1`; **no write has run yet**.

| Piece | File |
|---|---|
| kernel driver, `/dev/userimg` | `os/linux/kernel/drivers/itel/ums9117-nand.c` |
| register sequences (shared with the PC check) | `os/linux/kernel/drivers/itel/ums9117-nand-seq.h` |
| user API | `os/linux/kernel/drivers/itel/ums9117-nand-uapi.h` |
| tool `wota` (card: `/sdcard/.weaveros/bin/wota`) | `os/linux/rootfs/src/wota.c` |
| stock FDL2 NAND code in Unicorn | `src/re/nand_ota_emu.py` |
| driver vs stock, write for write | `src/re/nand_ota_check.py` + `.c` |
| the chip's BCH and spare, as stored | `src/re/nand_bch.py` (section 7) |
| config | `CONFIG_ITEL_UMS9117_NAND=y`, `CONFIG_ITEL_UMS9117_NAND_WRITE=y` (since ae88e47; runtime gate `allow_write` default 0) |
| DT | `nand@21a00000` in `os/linux/kernel/it9220.dts` |

## 1. Where the facts come from

- **FDL2** (`work/loaders/fdl2.bin`, payload at `0x80100200`) is the loader
  that wrote, and read back, every UserImg so far. It carries the whole NAND
  stack: controller driver, chip table, bad-block layer, FTL. Its code is the
  reference for every register write the driver makes.
- **BOOT1** and the **stock kernel** (`nfc_drv`, Thumb, same sequences;
  `[_NandcEnable]` at `0x80eb2bc6`) confirm the clock gate and the layout.
- Read-backs of UserImg over USB (`/mnt/data/agent-scratch/userimg-verify-*.bin`)
  confirm the partition sizes.

Verified (by emulation or read-back): everything in sections 2-4 unless
marked *inferred*.

## 2. Controller and chip

SPI-NAND controller at `0x21a00000`, AHB clock gate bit 9 of
`0x20e00000` (stock: `0x20e01000 = 0x200` before, `0x20e02000 = 0x200`
after; set/clear aliases).

| Register | Use |
|---|---|
| `0x000` | START: ECC code (`0x2000` = 12-bit BCH) \| 1 = go; 2 = abort |
| `0x004` / `0x008` / `0x00c` | per-op configuration (values in `ums9117-nand-seq.h`) |
| `0x010` | bit 24 done, bit 27 error; `\|= 0xf00` clears |
| `0x0f8`, `0x190` | mode (`2` / `0x3a`), chip select (bit 30) |
| `0x19c`/`0x19d` | bytes read by micro-op `0x1000` (id, feature value) |
| `0x200..0x214` | DMA: main, spare, ECC status (hi word, address) |
| `0x220..` | micro-program: 16-bit ops, two per word, at most 32 |

Micro-ops: `0x00xx` send byte, `0x1000` receive byte, `0xe000` end of SPI
transaction, `0xe001` repeat until ready, `0xe201` same after program,
`0x6000` dummy, `0x3200`/`0x5200` main/spare read x4, `0x2200`/`0x4200`
main/spare write x4, `0xf000` done. Wait: poll `0x010` up to 5 s.

Chip table: FDL2 `0x80110940`, 14 SPI entries keyed MID/DID (`c8c1 c821
c841 c881 c8f4 efba e521 ba21 c290 c811 a1a5 a1c1 cd61 cd60`). All have the
same geometry: page 2048 + 64 as 2 x (1024 + 32), 64 pages/block (128 KiB),
12-bit BCH (21 parity bytes/sector), 43 reserved top blocks, refresh at 4
corrected bits; 0x400 blocks (0x3ff for `c8c1`, 0x200 for `cd60`). The
phone's actual chip id is **not known yet**: `wota info` prints it. The
driver refuses any id outside this list.

Spare layout per 32-byte sector: `[0]` bad-block marker, `[1..2]` software
ECC of the info bytes, `[3]` info, `[4..24]` BCH parity (controller),
`[25..31]` info. For a raw partition like UserImg the stock HAL writes no
info, so the spare it hands the controller is `ff d4 40 ff ff..` per sector.

## 3. Layout

FDL2 partition table (`0x80111070`, 128 KiB blocks), on the chip as the
`VBM_BOOT` record:

| Partition | id | blocks (first..last, or first + count) |
|---|---|---|
| BOOT0 / BOOT1 | 1 / 2 | 0-1 / 2-3 |
| NV (IMEI, calibration) | 0x10000001 | 4-11 |
| gsmdsp | 0x10000006 | 0x15 + 0x19 |
| ltedsp | 0x10000005 | 0x2e + 0x3e |
| KernelImg (hold-key recovery) | 3 | 0xf0 + 0x70 |
| **UserImg** | **4, attr 0x100 (raw)** | **0x160..0x1eb (140 blocks, 0x1180000 bytes)** |
| MMIRes | 0x10000004 | 0x1ec + 0xc0 |
| file system | 8 | 0x2ee.. |

`VBM_BOOT` (in one page of one of the top 43 blocks): `"VBM_BOOT"`, u32
version 258 at +8, u16 boot count 43 at +12, map blocks at +18/+20, part
count at +22, entries of 10 bytes from +24 (u32 id, u16 attr, u16 start,
u16 end). Bad blocks: `"_MAP"` pages in the two map blocks (u32 258, u16
sequence number, u16 count, pairs bad -> replacement), newest page wins.
A raw partition reads physical `start + n`, through that map. FDL2 erases
the whole partition before a download and pads it with 0xff pages, so every
UserImg page is programmed.

*Inferred*: whether `end` is inclusive (the driver accepts 0x1eb or 0x1ec).

## 4. The driver's sequences = stock's

`ums9117-nand-seq.h` mirrors FDL2 function by function: read id
(`0x80100c60`), get/set feature (`0x80100d3c`/`0x80100df0`), status
(`0x80100bbc`), page read with and without ECC (`0x80101918`), the HAL page
write the FTL uses for UserImg (`0x8010cd08`), block erase (`0x80100fe0`).

```
.tools/uv/bin/uv run -q --no-project --with unicorn python3 src/re/nand_ota_check.py work/loaders/fdl2.bin
```

runs FDL2 in Unicorn and the driver's header on the PC and compares: 16/16
pass. It emulates the phone's own chip id `C881` (an optional second argument
picks another); FDL2's sequences for C881 and C8C1 differ only in the chip
record's block count. Register writes are equal in order and value, the micro-program at
every start is equal, the spare buffer equals the stock HAL's, and the range
lock refuses every row/block outside UserImg without a single register
access.

One deliberate difference: before a read, stock sends "set feature A0 = 0"
(block protection off). The driver's read skips it (checked: the rest is
equal), so a read-only kernel never changes the chip's protection. It still
sends "B0 = 9" (configuration: controller ECC, quad), as stock does before
every read.

The controller's timings and clocks are left as the stock kernel set them
(*inferred* to still be valid after the hand-off to Linux: the stock kernel
paged code from this partition through the same controller until the
launcher ran). The driver never runs the controller init.

## 5. Safety design

Layers, outer to inner:

1. **Probe touches nothing.** It maps the registers and allocates DMA
   memory. The first hardware access is the first open of `/dev/userimg`. A
   hang there costs one `wota` run, not the boot.
2. **No write(2).** `/dev/userimg` is mode 0400, open needs
   `CAP_SYS_RAWIO` and refuses a writable fd.
3. **Write code compiled only on purpose.** Program/erase ioctls exist only
   with `CONFIG_ITEL_UMS9117_NAND_WRITE` (Kconfig default n). Image d158ca3f
   had it off (no program/erase code in the object); `itel.config` turns it
   on from the write build (section 8) on.
4. **Write gate at run time** (write builds): parameter
   `ums9117_nand.allow_write` (default 0) must be 1, the chip id must be in
   the stock table, `VBM_BOOT` must say UserImg is id 4, 0x160..0x1eb, attr
   0x100, version 258, 43 boot blocks, and no bad-block replacement may touch
   0x160..0x1eb. Erase also needs the block's bad-block marker to say good.
5. **Range lock at the lowest level.** `un_program_page()` and
   `un_erase_block()` check the block against the compiled constants
   0x160..0x1eb before they touch a register. Nothing else in the driver
   sends a program (`0x10`) or erase (`0xd8`) command. BOOT0, BOOT1,
   KernelImg, NV, FDL areas, DSP images, MMIRes and the file system cannot be
   written through this driver, whatever user space does.
6. **Read-back.** Every programmed page is read back with ECC and compared
   in the driver; `wota write` rewrites only the blocks that differ and
   compares the whole partition again at the end.

What stays a risk with writes (later):

- Power loss or a crash during `wota write`: UserImg is half old, half new;
  the stock kernel's pager then faults. Recovery is the usual one: hold key +
  USB, flash with `itel-flash` (KernelImg, BOOT, FDL are untouched).
- A wrong spare/ECC layout would make pages the stock kernel cannot read.
  Mitigation: `wota rawdump` on the current partition first, check that the
  spare bytes are `ff d4 40 ff` + parity, as the driver writes.

## 6. Test plan

Image: `/mnt/data/agent-scratch/nand-ota-out/user-linux.bin`, sha256
`d158ca3f71b4edfb27ddf4fc5ac39db12743968d726a4ba53a7c92e0db87aab5`
(current tree incl. `/dev/wcn`; read-only NAND driver). Already on the card:
`/sdcard/.weaveros/bin/wota` and `/sdcard/ota/user-linux-d158ca3f.bin`.

After the owner flashes it:

1. `dmesg | grep -i nand` - expect `/dev/userimg: UserImg blocks 0x160..0x1eb, read only; hardware untouched until first open`.
2. `wota info` - chip id (must be in the stock table), features, `VBM_BOOT`
   found, `UserImg id 4: 0x160..0x1eb(0x1ec) attr 0x100 -> as expected`,
   bad-block map. Write: `not built`.
3. `wota verify /sdcard/ota/user-linux-d158ca3f.bin` - expect `MATCH` and
   partition sha256 `d158ca3f...`. Zero uncorrectable sectors.
4. `wota read /sdcard/ota/readback.bin` - the same sha256 (a second pass).
5. `wota page 0x160 0` and `wota page 0x160 0 raw` - spare bytes for the
   write design; `wota rawdump 0x160 0x161 /sdcard/ota/raw.bin` for the PC.

If step 2 or 3 fails: nothing was written (the image cannot write); report
the `wota info` output and `dmesg`. If the phone hangs at the first open,
power-cycle; the next boot is unaffected (probe does not touch the
hardware).

Only after step 3 matches: build with `CONFIG_ITEL_UMS9117_NAND_WRITE=y`,
flash that once over USB, then test `wota write` with an image that differs
in one block (for example a rebuilt image with one changed card-independent
file), `echo 1 > /sys/module/ums9117_nand/parameters/allow_write` first.

## On-phone results, 2026-11-15 (image d158ca3f, first boot after the owner's flash)

- Probe: "/dev/userimg: UserImg blocks 0x160..0x1eb, read only; hardware untouched until first open".
- `wota info`: chip id **c8 81** (GigaDevice, in the stock table), 1024 blocks of 128 KiB; features a0=00 b0=7f c0=00;
  VBM_BOOT block 0x3ff page 0, version 258, 43 boot blocks, 22 partitions; UserImg id 4 0x160..0x1eb attr 0x100 as
  expected; bad-block map 0x3fd/0x3fc, 0 replaced, none touch UserImg.
- `wota verify /sdcard/ota/user-linux-d158ca3f.bin`: **MATCH**, all 0x1180000 bytes, partition sha256 d158ca3f...,
  0 uncorrectable sectors, 5.9 s. The controller state left by the stock kernel works without re-init.
- Spare of block 0x160 page 0 (raw): per 512-byte sector `ff d4 40 ff` + 21 bytes BCH parity + `ff` padding, as
  predicted. Raw dump of blocks 0x160..0x161 (ECC off, 2112-byte pages): PC copy
  `/mnt/data/agent-scratch/nand-ota-out/phone/raw-0x160.bin`, sha256 78d61556...
- Next: write build (`CONFIG_ITEL_UMS9117_NAND_WRITE`), checked against this raw dump (the driver's BCH output for
  these pages must equal the parity bytes stored on the chip) before the first `wota write`.

## 7. The spare and ECC on the chip, modelled exactly (2026-11-15)

The controller computes the BCH parity in hardware, so the emulator cannot
show it. Instead the code was recovered from the phone's raw dump
(`raw-0x160.bin`, blocks 0x160..0x161, ECC off): the GCD of the differences of
stored code words gave the generator; `src/re/nand_bch.py` has it.

- one code word per 1024-byte sector; BCH over GF(2^14), field polynomial
  0x6111 (x^14+x^13+x^8+x^4+1), t = 12, g = lcm(m1..m24), 168 bits
  (`nand_bch.py selftest` derives g from 0x6111 and gets the constant)
- message = the sector's bytes from last to first, each MSB first; parity =
  message * x^168 mod g, 21 bytes MSB first at spare bytes 4..24
- no mask or scrambler; spare bytes 0..3 (`ff d4 40 ff`) and 25..31 (ff) are
  not covered

Verified:

- PC: `python3 src/re/nand_bch.py expect user-linux.bin 0 128 X` (built from
  the image alone) equals `raw-0x160.bin` **byte for byte** (270336 bytes,
  256/256 sectors).
- Phone (read-only, kernel d158ca3f, new `wota`): `wota rawcheck 0x160 0x1eb`
  = the C copy of the model against the raw spare of all 140 blocks: **every
  sector matches**, including the 0xff padding pages past the payload (stock
  programmed them too, with parity). 6 blocks (0x163, 0x170, 0x199, 0x1ae,
  0x1bd, 0x1e1) have one raw data byte with a bit error the ECC corrects.
- The driver hands the controller the same spare buffer as the stock HAL and
  the same register/micro-program sequence for program and erase
  (`nand_ota_check.py`, 16/16, chip C881).

*Inferred*: that the controller, driven with that identical sequence from
Linux, writes this same parity. It is the only part not seen yet; the first
on-phone write test (`wota rewrite-block`, section 8) checks it on the chip.

`wota` now checks the model on the phone: `rawcheck` (read only),
`checkdump FILE`, the pre/post checks of `rewrite-block`, and after every
block `wota write` programs (stops if a block's spare is systematically not
the model's; single bit errors are reported, the ECC handles them).

## 8. Write build (ready, not flashed)

Built from commit ae88e47 in a clean worktree (another agent's uncommitted
`wcnctl.c` is not in it):

```
OUT=/mnt/data/agent-scratch/nand-ota-write LINUX_SRC=../linux-rt nix develop .#linux -c scripts/build-linux.sh
```

- `/mnt/data/agent-scratch/nand-ota-write/user-linux.bin`, 18350080 bytes,
  sha256 `2a06375434e1c0574fd1f3f2b8284ec70032d40681762530ae23645b27364725`
  (payload 0x1136904, ends in UserImg block 137; blocks 0x1ea/0x1eb are 0xff)
- `.config`: `CONFIG_ITEL_UMS9117_NAND_WRITE=y`; vmlinux has
  `ums9117_nand.allow_write` (bss, default 0) and the erase/program paths
- `userimg_image.py check`: DHTB v1 ok; `linux_loader_emu.py --decompress`:
  4/4 PASS
- on the card: `/sdcard/ota/user-linux-2a063754.bin` (sha checked on the
  phone) and the new `wota` (sha256 d25449c1..., works with both kernels)

### Test steps after the owner flashes 2a063754

Nothing writes until step 4. Stop at the first surprise and keep the output.

1. `dmesg | grep -i userimg` - expect `read only (write ioctls built, allow_write=0)`.
2. `wota info` - chip c8 81, UserImg as expected, 0 replaced blocks,
   `write  built, not allowed`.
3. `wota verify /sdcard/ota/user-linux-2a063754.bin` - MATCH, sha 2a063754...;
   `wota rawcheck 0x160 0x1eb` - every block `spare = model`.
4. First write, one block whose content does not change, in the padding past
   the payload (a failure there cannot stop the boot):
   ```
   echo 1 > /sys/module/ums9117_nand/parameters/allow_write
   wota rewrite-block 0x1eb
   echo 0 > /sys/module/ums9117_nand/parameters/allow_write
   ```
   It refuses unless the stored spare equals the model, saves
   `/sdcard/ota/block-0x1eb-{ecc,raw-before}.bin`, erases, programs the same
   64 pages, then expects `ECC read after: MATCH`, `raw after vs model: spare =
   model, 0 ...`, `raw after vs raw before: IDENTICAL` and `PASS`. It saves
   `block-0x1eb-raw-after.bin`; on the PC
   `python3 src/re/nand_bch.py check block-0x1eb-raw-after.bin` must say all match.
5. Only after a PASS: the same for a payload block, e.g.
   `wota rewrite-block 0x1e0`, then `wota verify` again (MATCH).
6. Then a real OTA: `wota write IMAGE SHA256` with an image that differs in a
   few blocks; it rewrites only those and compares the whole partition.

If step 4 or 5 fails mid-way: Linux runs from RAM, keep the phone on and run
`wota write /sdcard/ota/user-linux-2a063754.bin 2a063754...(full sha) repair`
(rewrites just the broken block, even if it no longer reads), or reflash
UserImg over USB. BOOT0/BOOT1/KernelImg/NV are never touched, so the hold-key
USB recovery always stays.

## First on-phone writes, 2026-11-15 (image 2a063754, write build)

After the owner flashed 2a063754: `wota verify` MATCH (partition sha256 2a063754...), `wota rawcheck 0x160 0x1eb`
all 140 blocks "spare = model". Then, with `allow_write=1` only for the duration of each command:
- `wota rewrite-block 0x1eb` (padding): erase ok, 64 pages programmed, ECC read MATCH, raw vs model 0 differ,
  raw after vs raw before IDENTICAL -> **PASS**.
- `wota rewrite-block 0x1e0` (image payload): same, **PASS**.
- `wota verify` of the whole partition afterwards: MATCH, 0 uncorrectable.
The Linux write path writes exactly what stock FDL2 writes, parity included. The next step is a real OTA:
`wota write IMAGE SHA256` with a new image (rewrites only blocks that differ).
