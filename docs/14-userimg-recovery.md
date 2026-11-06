# UserImg-only flash: can we always recover?

Static analysis of the phone's own images, 2026-11-06. Nothing was run on the
phone: no USB, no spd_dump, no writes. The restore commands below are
**written down only and have never been run**.

## Verdict

**Yes. A flash that changes only UserImg should be recoverable, through the
same hold-`*` path we already use. Confidence: high for the boot-order
evidence, medium-high overall** (see the risks at the end).

- The hold-`*` listener (`run_mode.c`) is **in KernelImg**. It runs in the
  kernel's single-threaded start-up code, **before the UserImg window
  (`0x88000000`) is even mapped**, and long before the scheduler starts the
  first UserImg task. A UserImg that crashes at its first instruction, has a
  bad DHTB header, or is fully erased cannot stop the listener from running.
- BOOT1's auto-download (reset mode `0x17`) runs **before BOOT1 reads any
  partition**. BOOT0 and BOOT1 never read UserImg at all.
- The restore is one stock-FDL2 `START_DATA/MIDST/END` write to partition ID
  `0x80000004` (spd_dump `write_data`). FDL2 erases the partition itself, so
  there is no separate erase step.
- Second path, independent of all firmware: the SoC boot ROM (boot key or
  boot cable). **Not tested on this phone** (see Q2).

What a WeaverOS UserImg must look like (Q3) matters more than recovery does.
The kernel and UserImg are **one linked program**: the kernel starts
`T_P_APP` at the fixed address `0x88A5FDEF`, and its initial RAM holds
thousands of absolute pointers into UserImg. A WeaverOS UserImg therefore
has to be the **stock `user.bin` with patches**, with every
kernel-referenced address kept. A freshly linked image would not work.

## Images analysed

| Image | Source | Base used | Notes |
|---|---|---|---|
| KernelImg | `dump/hello-20261106-092734/kernel.bin` (sha `de89d6c9…`) | file 0 = `0x80E65E00` | IDA: `/mnt/data/agent-scratch/itel-mocor/kernel-exact.elf.i64` |
| UserImg | `dump/backup-20261106-093440/user.bin` (sha `efb33902…`) | file 0 = `0x88000000` | |
| BOOT1 | `dump/hello-20261106-092734/boot1.bin` payload | payload = `0x80100200` | **Differs from `work/BOOT1.elf`** (the phone's payload is `0xe790` bytes, the .pac's is `0xe7a0`; they differ from byte 0). Raw IDA DB: `/mnt/data/agent-scratch/itel-recovery/boot1-phone.payload.bin.i64` |
| BOOT0 | `dump/hello-20261106-092734/boot0.bin` payload | payload = `0x6400` | Same bytes as the .pac's BOOT0 |
| FDL2 | `work/loaders/fdl2.bin` (sha `cac9bf2e…`) payload | payload = `0x80100200` | The FDL2 that did the backup |

The bases follow from each image's reset vector: BOOT1 `ldr pc,=0x80100220`,
BOOT0 `=0x6420`. All string cross-references resolve at these bases.

## Q1. Does the download trigger survive a bad UserImg?

**Yes. The listener is in KernelImg and runs before any UserImg page can be
mapped.**

The kernel's start-up path, all in the exact kernel:

```
0x80E6624C  reset (ARM)  -> stacks, then C start-up
0x80E67158  main-like:  sub_80E6610C, sub_80E68760,
            sub_8151D6F4 (veneer) -> 0x80F4E6E0 -> 0x80F4E31C  (system init)
            then 0x80E6955C = start the scheduler (first task switch)
```

Inside system init `0x80F4E31C`, in address and execution order:

| Call site | Callee | What it does |
|---|---|---|
| `0x80F4E36A` | `0x80E6A912` | Listener 1: polls a byte FIFO (register block whose pointer is at `0x81C25A00`, probably the UART diag port, **unverified**) for 500 ms (`0x1F4`), collects 10 bytes, calls the parser |
| `0x80F4E38E`–`0x80F4E3A2` | gate | Continue only if boot mode `sub_80F3402E()` is 0 or 3 **and** `sub_80EA7198()` → `0x80EA0100` returns 3 (ADI `0x40608E14` bits [7:5] = `0x80`, apparently a PC/SDP cable; the name is **unverified**) |
| `0x80F4E3A4` | `0x80E6A99C` | **Listener 2, the one we see as `1782:4d00` bcd 0x0001.** Brings up USB (`0x80F4000C`). Reads bytes for up to 15 s (`0x3A98`), or 5 s (`0x1388`) once the cable goes. Echoes the 10 bytes back, which is the "ten `7E` bytes" seen. Calls the parser `0x80E6A682` |
| `0x80F4E63E` | `0x80F3C5C8` → `0x811E41CE` | **MMU and virtual-memory set-up. The first and only place the UserImg window is created** (below) |
| `0x80F4E682` | `0x80F473F8` | Creates task `T_P_APP` with entry **`0x88A5FDEF`** (literal used at `0x80F4764A`, `BL` at `0x80F47652`). In UserImg that address is a Thumb prologue (`mov.w r8,#0; push {r1-r3,lr}`) |
| (after return) | `0x80E6955C` | Scheduler starts. Only now can UserImg code run |

Parser `0x80E6A682` (`run_mode.c`, assert line 424): the frame must start
and end with `0x7E`, and byte 7 must be `0xFE`. If the byte before the
final `7E` is `0x82`, it calls `0x80FD7F64(23)` → `0x80EAB36A(0, 23)`. That
clears and sets ADI `0x40608E24` bits [8:4] to `0x17` (`chip_phy.c`), then
calls `0x80EAB328`, which spins until the watchdog resets the chip
(noreturn). This matches the packet `7E 00 00 00 00 08 00 FE 82 7E`.

Boot mode (`0x80F4E210`, stored by `0x80F34044`): 2 = the power-key bit
(ADI `0x40608034` bit 4), 3 = charger present (`0x80E9FE70`, ADI
`0x40608E14` bit 3), otherwise 0, 1 or 4. In practice: **do not hold the
red key**, because mode 2 skips listener 2.

Why a bad UserImg cannot interfere:

- **BOOT1 loads only KernelImg** (Q3). Nothing reads UserImg before the
  kernel runs.
- **UserImg is demand-paged from NAND, not loaded.** `0x811E41CE` walks the
  region table at `0x81C201E0` (in the kernel's compressed initial RAM;
  decode it with `src/re/scatter.py`). That table has three 24-byte
  records:
  - `{0x00000000, 0x100000, 0, type 7}`
  - `{0x81B00000, 0x100000, 0x81B00000, type 3}`: the 1 MB physical page pool
  - `{0x88000000, 0x1200000, 0x81B00000, type 2}`: the UserImg window

  For type 2 it builds empty page tables (`0x811E3D80`) and installs the
  abort handler `0x80F37952` for both abort types (`0x811E3FC4(0/1, …)`).
  It then opens FTL partition **4** with `0x80F4C006(0, 4, &handle@0x81C23248)`
  at `0x80F3793A`, the same call shape BOOT1 uses for partition 3. On a fault
  in `[0x88000000, +0x1200000)`, `0x80F37952` takes a frame from the pool and
  reads 4 KiB at partition offset `va - 0x88000000` through `0x80F37A8A`.
  That function retries 3 times, then asserts `mmu_vm.c:361`. So file
  offset 0, the DHTB header, sits at `0x88000000`, which matches docs/05.
- That set-up happens at `0x80F4E63E`, **after** both listener calls
  (`0x80F4E36A`, `0x80F4E3A4`) in the same straight-line function. When the
  listener runs, `0x88000000` is not mapped at all, and the only RAM is
  `0x80000000`–`0x84000000`.
- The first UserImg instruction runs only when the scheduler dispatches
  `T_P_APP`, after init returns. Other tasks may call UserImg too. They are
  also created after the VM set-up.

So, for each case:

- **UserImg crashes at entry:** the crash comes after a complete listener
  window on that boot.
- **Corrupt or missing DHTB header:** nothing checks it (Q3).
- **Erased partition:** pages read as `0xFF` and the code faults, still
  after the listener.
- **Boot loop:** every watchdog reboot passes through the listener again.
  With USB in a PC, the boot mode is 3 (charger present), so the listener
  window opens on every cycle.

In calibration-style reset modes (1, 3, 5, 14), init creates a different
task set (`0x80F4765C` or `0x80F4779A`: `T_CM`, `T_DIAG`, `T_AUDIO`) and
**no `T_P_APP`**. This is a possible further fallback (listener mode bytes
other than `0x82`), but it is **not worked out and not needed**.

## Q2. Download paths that do not depend on UserImg

**BOOT1** (phone build, main `0x80101D74`):

- It reads ADI `0x40608E24` through `0x80102C7C` (`>>4 & 0x1F`) and prints
  `hw_flag`. If the value is `23` (`0x17`), it prints `boot1 enter auto
  download` (`0x80101DC2`), clears the field (`0x80102C8C(0)`), and enters
  `0x80102B48`. That function does USB init (`0x80102AF8`), waits for `7E`,
  answers `BSL_REP_VER "SPRD3"` (`0x801029D6`), and then runs the BSL
  command loop `0x8010299E`, which never returns. This is the bcd 0x0202
  device. **It runs before any NAND partition is read.**
- BOOT1 has **no keypad check**. Reset mode `0x17` is its only download
  trigger, and on this firmware only the kernel listener sets it.
- On failure it **hangs; it does not fall back to download**. If the FTL
  load fails (`SCI_FTL_Load failed`), the magic is wrong (`invalid kernel
  img magic`) or the copy fails (`copy_img failed`), it reaches
  `while(1);`. This is why KernelImg must stay stock: a bad KernelImg loses
  the listener and leaves only the ROM path.

**BOOT0** (`sub_731C`, base `0x6400`): no key check. It reads the NAND ID and
then reads BOOT1 raw from NAND block 2 onwards to `0x80100000`. It checks
only ECC, not the header. It jumps there through `0x6468` and returns 0 to
its caller (the ROM) on any failure. `sub_7D3E` prints `boot0 UART/JTAG
mode` (strap read) and only sets pin bits.

**Boot ROM** (in silicon, not in any dump): **not verified on this phone.**

- fphelper's "bootkey" is the code at keymap row 0, column 0
  (`fphelper_t117/main.c:487-491`). For this phone it is `0x08` = **LSOFT**,
  the left soft key (`dump/hello-20261106-092734/keymap.bin`, first word
  `0x0008`). On the SC6531E/T117 family, the ROM's USB download key is the
  key on that matrix position. That is the basis of the upstream README's
  boot-key advice. Holding **LSOFT** while plugging in should give the ROM's
  own download mode, which then needs FDL1/FDL2 exactly as now.
- The upstream README also documents a **boot cable** (micro-USB/OTG with
  ID pin 4 shorted to GND). On USB-C this needs an adapter that exposes ID.
  **Unverified.**
- How the ROM reacts when BOOT0 returns 0 is unknown.
- Neither path has been tried. They are the fallback if KernelImg is ever
  damaged. A UserImg-only flash should not need them.

## Q3. How UserImg is loaded and validated

- **BOOT1 never touches UserImg.** `0x80101F6E` opens FTL partition 3
  (KernelImg) and reads its first sector to `0x80145D70`. It checks only
  `magic == "DHTB"` and `version == 1`, then copies `(size@+0x30 + 511)` to
  `0x80E65E00` and jumps to `0x80E66000`. Before that, `0x80101FEC` loads
  TF_LOAD (`0x10000024`) only in reset mode 26. There is **no hash, CRC or
  signature check**; the header's hash/sign fields are all zero in both
  kernel and user.
- **The kernel never validates UserImg.** It only maps partition 4 as
  described in Q1. The only `"DHTB"` constant in the kernel is at
  `0x81A45194`, inside a NAND-programming helper (`0x81A449FC`, which
  *builds* a header). No load or verify path reads `0x88000000` as a header.
- **FDL2 does not check the content.** START_DATA (`0x8010E1C0` →
  `0x80103314`) checks only that the ID has bit 31 set and that the size
  fits the partition (otherwise error 6). It does not check DHTB.
- Partition: FTL partition ID 4 = .pac base `0x80000004` (`UserImg`). The
  readback stopped at `0x1180000` bytes (18,350,080), so that is the
  partition size. The kernel window is `0x1200000`. Stock payload size in
  the header: `0xCD9E20`; data ends at file offset `0xCDA018`, followed by
  `0xFF` to the end.

What a WeaverOS UserImg must keep:

1. **The whole stock link layout.** Kernel → UserImg entry points are
   absolute. `T_P_APP` = `0x88A5FDEF`, and the kernel's decompressed initial
   RAM (`0x81C20000`, `0x6E884` bytes) holds about 7,500 words in the
   UserImg range. UserImg → kernel goes through the 2003 veneers (docs/05).
   Patch the stock `user.bin`; do not relink.
2. **A DHTB header with the right size at `+0x30`.** Nothing on the device
   needs it, but spd_dump `read_flash … auto` and our tooling do. Keep it.
3. **Total size ≤ `0x1180000`** (FDL2 rejects anything larger).
4. **The same kernel build.** `firmware/stock.pac`'s UserImg is a different
   build (`0xCDAD80` bytes against the phone's `0xCDA020`). **Never flash
   the .pac's UserImg onto this phone's kernel.**

## Q4. Restore procedure (documented, NOT run)

Restore source: `dump/backup-20261106-093440/user.bin`, 18,350,080 bytes,
sha256 `efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf`
(also in that folder's `SHA256SUMS`). This is the whole partition, including
the `0xFF` tail.

What the stock FDL2 does (handlers registered in `0x8010DB70`: 1, 2, 3, 5,
6, 7, 10, 11, 23, 41; **no `0x2D` partition list and no name-based
commands**):

- **`write_part` / `partition_list` / `erase_part` will not work.** They use
  the name protocol. Use **`write_data <id> 0 0 <file>`**, which sends
  `START_DATA(id, size)`, `MIDST_DATA` in `blk_size` chunks, then `END_DATA`
  (spd_dump.c `send_file`, `end_data` defaults to 1).
- **START_DATA erases the partition itself.** `0x80103314` opens FTL
  partition `id & 0x7FFFFFFF` and checks `sectors*sectorsize >= size`. It
  then erases every erase unit (`0x8010479E` loop) and streams the data in
  128 KiB FTL writes (`0x801035DC`, flushed by `0x80103760` on END). **No
  separate erase step. The file does not have to equal the partition size;
  it must not be larger.** Writing the full `0x1180000` backup makes the
  partition byte-exact.
- The FDL2 frame limit is `0x4000` bytes (`0x8010DF54`, "size error"), so
  `blk_size 0x1000` is safe.
- **Danger:** `erase_flash` (cmd 10, `0x80103A88`) with an ID that has bit 31
  **clear** (for example `0`) loops over **every NAND block** and
  re-formats. Never use `erase_flash` here. IDs `0x80000001`/`0x80000002`
  also take raw-block paths. Never write them.
- No secure-boot path is involved: BROM answers `SPRD3`, and `fw_addr` is
  unset for UMS9117, so spd_dump's `CHECK_SECURE` does not trigger.

Commands. Same entry path as `scripts/phone-backup.sh`: start these, then
plug in holding `*` (not the red key).

```sh
cd /mnt/data/proj/itel
sha256sum dump/backup-20261106-093440/user.bin   # must be efb33902...cfe8cf

# step 1: listener -> reset mode 0x17 -> BOOT1 auto-download (bcd 0x0202)
nix develop .#kernel -c python3 -u src/tools/t117_probe.py --autodl --enter

# step 2: stock FDL1/FDL2 into RAM, write UserImg, read it back, reboot
tools/bin/spd_dump --wait 30 --verbose 1 \
    keep_charge 1 fdl work/loaders/fdl1.bin 0x6200 \
    blk_size 0x1000 fdl work/loaders/fdl2.bin 0x80100000 \
    timeout 30000 \
    write_data 0x80000004 0 0 dump/backup-20261106-093440/user.bin \
    timeout 1000 \
    read_flash 0x80000004 0 0x1180000 /mnt/data/agent-scratch/user-verify.bin \
    reset

sha256sum /mnt/data/agent-scratch/user-verify.bin  # must equal the backup
```

- `timeout 30000` covers the whole-partition erase inside START_DATA (its
  duration is unmeasured; the default ACK timeout is 1 s).
- If the write stops part way, the partition is partly erased. The kernel and
  listener are untouched, so repeat from step 1.
- `reset` sends `BSL_CMD_NORMAL_RESET` (handler 5). `power_off` (23) is the
  alternative.
- The WeaverOS flash itself uses the same command with the WeaverOS file in
  place of the backup. **It needs the owner's go-ahead.**

## Open risks and unknowns

1. **Getting the phone off after a crash: answered by the owner
   (2026-11-06).** The battery is removable, and the red key also shuts the
   phone down. If a bad UserImg hangs, pull the battery (works even from an
   assert screen), put it back, and plug in holding `*` (not red).
   Whether a long red press works from an assert screen is not yet tested;
   the battery always works.
2. **The backup was read once.** There is no second read and no checksum
   inside the image to check it against. Before flashing, the owner runs
   `scripts/userimg-readback.sh` (read-only). It must print MATCH.
3. **No write over USB has been tried yet.** The FDL2 write path above is
   static analysis (handler addresses, erase-then-write, the size check),
   not observed behaviour. The erase timing and spd_dump's `write_data`
   against this FDL2 are untested. The safest rehearsal is writing the
   identical backup back, but that is still a write and needs approval.
4. **FDL2 start-up side effects.** FDL2 init (`0x80102998`) formats the
   whole FTL if `SCI_FTL_Load` returns 3, and `0x8010E6E2` runs an NV
   backup/update. Both already ran without harm during every backup, but
   they are outside our control.
5. **Listener gate.** The USB listener needs boot mode 0 or 3 and ADI
   `0x40608E14` bits [7:5] = `0x80`. The meaning of those bits (PC host, not
   wall charger) is inferred; the mode-2 skip means the red key must not be
   held. The role of `*` is not visible in this code path; it works in
   practice. Use a PC port, not a charger or hub with charging detection.
6. **The ROM path is unverified.** LSOFT or the boot cable would be the
   last resort if KernelImg were ever damaged. Trying LSOFT is a read-only
   test the owner could do in advance.
7. **WeaverOS correctness.** Recovery does not depend on it, but a WeaverOS
   UserImg that breaks the kernel's fixed entry points will crash every
   boot. That is recoverable as above, but it cannot be tested from RAM in
   the current setup.

## Device log (2026-11-06)

- `scripts/userimg-readback.sh`: the first try dropped when FDL2 started
  (`LIBUSB_ERROR_IO`, the phone rebooted to the listener). The retry read
  the full partition and printed MATCH (`efb33902…cfe8cf`).
- `scripts/userimg-write.sh firmware/userimg-passthrough-v1.bin` (sha256
  `f67bb5d9…3f69`, the docs/15 pass-through): the write and read-back took
  about a minute and printed VERIFIED. The phone boots normally on it. This
  proves the patched UserImg path end to end: the 7 BLs, the appended page
  past the old DHTB size, the paging and the writer.
