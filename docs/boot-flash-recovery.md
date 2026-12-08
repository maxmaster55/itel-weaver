# Boot, flashing and recovery

How images get onto the phone, how to always get back, and how WeaverOS boots.

## Contents

- [Flashing runbook — itel IT9220 (Unisoc UMS9117)](#02-flashing-runbook)
- [UserImg-only flash: can we always recover?](#14-userimg-recovery)
- [WeaverOS-only boot: the launcher UserImg, version 2 (2026-11-09)](#28-weaveros-only-boot)
- [Booting straight into WeaverOS, without the stock OS (plan, 2026-11-09)](#27-stock-free-boot)
- [OTA: Linux reads (and later rewrites) its own UserImg](#62-nand-ota)
- [Switching between WeaverOS (Linux) and the stock OS](#66-stock-os-switch)
- [USB debug link (2026-11-10)](#38-usb-debug)

<a id="02-flashing-runbook"></a>

## Flashing runbook — itel IT9220 (Unisoc UMS9117)

### Verified procedure (2026-11-06) — read this first

Tested end to end on this phone from Linux. BOOT0/BOOT1/KernelImg read back,
BOOT0 identical to the stock .pac.

```sh
./scripts/setup-flasher.sh        # once: builds tools/bin/spd_dump
SPD_NOSUDO=1 ./scripts/phone-hello.sh   # then plug in holding *
```

What really happens (found by decompiling the stock kernel and BOOT1):

1. Holding `*` while plugging in gives `1782:4d00`, **bcdDevice 0x0001**. This
   is **not the boot ROM**. It is the stock OS's boot-mode listener
   (`KERNEL_IMG` `run_mode.c`, `sub_20004682`). It ignores the BSL 0x7E
   check-baud, sends ten `7E` bytes after 2–15 s and boots on. Every earlier
   "ver expected" failure was this.
2. Send it the diag "run mode" frame `7E 00 00 00 00 08 00 FE 82 7E`
   (type 0xFE, mode 0x82). It sets reset mode 0x17 in ADI register
   `0x40608E24` bits [8:4] and reboots.
3. BOOT1 reads mode 0x17, prints `boot1 enter auto download` and comes back as
   `1782:4d00`, **bcdDevice 0x0202**. That one answers `SPRD3` and stays on the
   bus. spd_dump with the stock FDL1 (0x6200) and FDL2 (0x80100000) works.

`src/tools/t117_probe.py --autodl --enter` does step 2. The phone's installed
build (kernel dated Aug 15 2024) is older than `firmware/stock.pac`
(Sep 19 2024). Keep the dump in `dump/hello-*` as the real backup.

---


### How this device is flashed

**There is no fastboot on this device.** No `fastboot flashing unlock`, no
`fastboot flash`, no partition unlock. Those are Android/Qualcomm/MediaTek concepts.

Unisoc feature phones use the **BSL (Boot Serial Loader)** protocol over plain USB:

```
1. Phone is in BROM/download mode  →  USB enumerates 1782:4d00
2. Host → phone: "connect" handshake
3. Host uploads FDL1 into RAM
4. FDL1 runs: initialises DDR (LPDDR training, board-specific timings)
5. Host uploads FDL2 into RAM
6. FDL2 talks to the NAND controller and writes each partition,
   addressed by the type-code in UMS9117.xml (0x6200 FDL1, 0x80000003 KERNEL_IMG, ...)
7. NV (IMEI + RF calibration) is read out before, and written back after
```

So "flashing" = *re-uploading the loaders, then streaming partition images to NAND*.
Recovery works even with a completely dead OS, because the loaders live in NAND
partitions and are reached from the immutable SoC boot ROM.

### Entering download mode

1. Power the phone **off** (not reboot). If the battery is removable, take it
   out and wait a few seconds so the SoC is fully powered down.
2. Hold the **boot key** while connecting USB (or hold it and re-insert the
   battery).
3. The phone enumerates as **USB VID `0x1782`**.

Which key is the boot key varies per device. On this phone there are no
volume buttons. **The best documented candidate for this exact chip platform
is ASTERISK `*`**, not the green Call key.

The evidence is `ilyakurdyukov/spreadtrum_flash` issue #44, for the Nokia
2660 Flip TA-1480 (UMS9117 / T107, the same family as the it9220):

> Boot Key: Remove the battery, hold **HANG UP + ASTERISK `*`** OR
> **ASTERISK `*`** while connecting the USB to your computer.

The same report notes that **HANG UP (the red End key) makes the USB
interface stop appearing altogether**, while **ASTERISK `*` prolongs it**.
That matches what we observed here: holding the red End key produced no
enumeration whatsoever, while the green Call key produced a short `4d00`
window.

`fpdoom`'s tested-model table also lists `*` as the boot key for many
UMS9117 devices (Nokia 110/106/3210 4G, Inoi 140 4G, IPRO K6, and others).

#### Recommended sequence

1. Remove the battery (if removable) and wait **3–10 seconds** so the SoC is
   fully powered down.
2. Put the battery back in.
3. **Hold ASTERISK `*` while plugging in USB.** Do not hold the red End key.
4. If `*` alone does not keep the phone present, hold **HANG UP + `*`**
   together while plugging in / reinserting the battery.
5. Keep the key held for several seconds after the cable goes in.

**Only `1782:4d00` (no product string) is download mode.** `4d01`
("Generic Disk1.0", picked up by `usb-storage`) and `000c` ("Unisoc Phone")
are the phone's *normal OS* USB modes — seeing them means the phone booted
instead of entering the boot ROM. Verified from this machine's kernel log on
2026-11-05: `4d01` appeared six times (all usb-storage), `4d00` once, for 5 s.

The important part is that the correct key keeps the
phone present for longer than the brief charge-mode timeout.

#### If you do not want to guess the boot key

The same `spreadtrum_flash` README gives a cable alternative: **an OTG
adapter with pins 4 (ID) and 5 (GND) shorted**, plus an AM-to-AM USB cable.
That is a boot cable which avoids needing the boot key at all on the
Unisoc feature-phone platforms.


> **Do not hold the red End key.** On the itel IT9220 the End key *is* the
> power key. Holding it while plugging in USB boots the phone into its normal
> operating system and its normal USB mode (charge-only / the Transsion PC
> suite protocol) instead of the preloader. The phone then never enumerates
> as `1782:4d00` at all — not even briefly. The boot key has to be a
> **non-power** key.

> **Reset the stored USB mode first.** If the phone has been connected to a PC
> with "Connect to PC" selected, it remembers that choice, and the preloader
> may then stay silent on the next power-up. In the phone's settings set the
> USB connection to **Charge only** (not file transfer / Connect to PC) before
> powering it down.

> **Cold boot it.** If the phone has been powered down but still refuses to
> enumerate, the SoC is not cold-booting into USB. Either hold the End key
> for 10 seconds to force a power-off, or — if the battery is removable —
> take it out and wait 20–30 seconds so the PMIC discharges, then plug in
> USB.

**This is not fatal if you get it wrong.** For SC6531E / UMS9117, plugging the
cable in with the phone off makes it appear as `1782:4d00` for a second or
two before it drops back to charge mode. Holding the right key keeps it in
download mode much longer. So:

* `scripts/watch-unisoc.sh` polls every 100 ms and logs to `/tmp/itel-unisoc.log`,
  so it will catch the brief window even without knowing the key.
* Just retry with a different key held while the cable goes in.

Observed PIDs:

| PID | Product string | Meaning |
|---|---|---|
| `1782:4d00` | *(none)* | **boot ROM download mode — the one we want** |
| `1782:4d01` | `Generic Disk1.0` | normal OS, USB mass storage (wrong key / booted) |
| `1782:000c` | `Unisoc Phone` | normal OS, PC-suite mode |
| `1782:5d00` | — | FDL2 running |
| `1782:1d00` | — | boot ROM (BROM) |

Check it from Linux:

```sh
lsusb | grep -i 1782              # expect "1782:4d00"
# or
for d in /sys/bus/usb/devices/*/; do
    [ -f "$d/idVendor" ] && echo "$(cat $d/idVendor):$(cat $d/idProduct) $(cat $d/product 2>/dev/null)"
done
```

Give the phone a moment — it takes several seconds to enumerate after the
cable goes in.

### udev rule (Linux, no sudo needed)

```sh
sudo tee /etc/udev/rules.d/80-spd-mtk.rules >/dev/null <<'EOF'
SUBSYSTEMS=="usb", ATTR{idVendor}=="1782", MODE="0666"
EOF
sudo udevadm control --reload && sudo udevadm trigger
```

### Tools

#### Windows (official, already in `firmware/`)

`firmware/SPD_Upgrade_Tool_R27.24.2301.zip` is Unisoc's own **SPD Upgrade Tool**
(`ResearchDownload` / `UpgradeDownload`).

1. Install the Unisoc USB driver (Windows only — in `firmware/.../Driver/`).
2. Power off the phone, hold the boot key, plug in USB.
3. Open the tool → **Load Packet** → pick
   `UMS9117_LS2404_it9220_240X320BAR_64MB_EnFrArFa_EG.pac`.
4. **Start Downloading**. The tool reads the partition map from the PAC's embedded
   `UMS9117.xml` and writes each partition by type-code.
5. It backs up and restores NV automatically.

The official tool is the reference implementation — good for a first, known-good flash
and for anything that touches NV/IMEI.

#### Linux (open source)

| Tool | Repo (cloned into `tools/`) | Notes |
|---|---|---|
| uniflash | `luxferre/uniflash` (GitHub mirror `aravindanve/uniflash`) | Python + PyUSB. Has `ums9117_generic` FDL blobs matching this device. Also `stone-unpack` for STONE images and LZMA-SPD (LZMA-B3). |
| spreadtrum_flash | `emtee40/spreadtrum_flash` | C. `read_flash`/`write_flash`/`erase`. Has `custom_fdl/` for building an FDL1 for the target. |
| uflash | `ersascape/uflash` | C++17, libusb. PAC flashing + `--dump-firmware` readback. |
| spd-tool-bun | `enigma550/spd-tool-bun` | TypeScript/Bun. `extract`, `flash`, `read-partition`, `write-imei`. |

Upstream `uniflash` notes that the `ums9117_generic` target's *handshake* was not
finished as of 2022, so expect to patch `unicmd.py`. `uflash` and `spd-tool-bun` both
explicitly list `UMS9117` among supported feature-phone platforms and are the more
likely-to-just-work options.

### Safety

- **Flash the exact `.pac` for your exact variant.** `240X320BAR_64MB` + the right
  language/region set (`EnFrArFa_EG`). A mismatched `Size`/`Type` pair can brick.
- **Never interrupt a write.** NAND writes are not transactional.
- **Expect a factory reset.** User data is wiped.
- **Protect the IMEI.** Back up NV first (see below) or you will need the
  `WriteIMEI Tool` from the firmware package to get network service back.
- **Keep the original `.pac`.** It is the only guaranteed recovery image.

### Backing up NV / IMEI before you touch anything

This is the single most important step. Read the NV partition out first.

With the official tool: the NV backup/restore is automatic, but confirm it in its log.

With `uniflash` (read the NV partition by its type-code):

```sh
python uniflash.py -l 0x90000001 read_flash 0x90000001 0 nv_backup.bin
```

With `spd-tool-bun`:

```sh
bun run spd-tool read-partition firmware.pac NV nv_backup.bin
```

Sanity-check the result before you rely on it: the backup should contain your IMEI
as readable text.

```sh
strings -n 10 nv_backup.bin | head -40
```

Also photograph/write down both IMEIs (dial `*#06#`) and the serial number.

### Full readback (recommended before any modification)

Dump the whole flash so you can diff your modified image against the original and
always get back to a known-good state:

```sh
spd-tool --dump-firmware ./backup        # spd-tool-bun
# or
uflash firmware.pac --dump-firmware ./backup
```

Keep that dump in `dump/` (gitignored — it is large and device-identifying).

### Recovering from a soft brick

Download mode does not depend on the OS, so the device still enumerates as
`1782:4d00` and you can simply re-flash the original `.pac`. If it will not enter
download mode at all, the boot ROM itself is the problem, which means the FDL/NAND
partition is damaged — that is the one failure mode the open-source tools handle
worst, because they need a working FDL1 to talk to the NAND at all.

### Flashing a modified image

The supported path is: modify a partition image → rebuild the `.pac` → flash the
`.pac`. Rebuilding the `.pac` means re-serialising the header, the file table and
the payload in the same layout the official tool expects — see
`src/tools/pac_extract.py` for the format, which is the inverse of what a builder
needs to do.

Do **not** try to flash a bare partition image with `fastboot` (does not exist) or
by dd-ing to a USB endpoint (not how BSL works).

<a id="14-userimg-recovery"></a>

## UserImg-only flash: can we always recover?

Static analysis of the phone's own images, 2026-11-06. Nothing was run on the
phone: no USB, no spd_dump, no writes. The restore commands below are
**written down only and have never been run**.

### Verdict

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

### Images analysed

| Image | Source | Base used | Notes |
|---|---|---|---|
| KernelImg | `dump/hello-20261106-092734/kernel.bin` (sha `de89d6c9…`) | file 0 = `0x80E65E00` | IDA: `/mnt/data/agent-scratch/itel-mocor/kernel-exact.elf.i64` |
| UserImg | `dump/backup-20261106-093440/user.bin` (sha `efb33902…`) | file 0 = `0x88000000` | |
| BOOT1 | `dump/hello-20261106-092734/boot1.bin` payload | payload = `0x80100200` | **Differs from `work/BOOT1.elf`** (the phone's payload is `0xe790` bytes, the .pac's is `0xe7a0`; they differ from byte 0). Raw IDA DB: `/mnt/data/agent-scratch/itel-recovery/boot1-phone.payload.bin.i64` |
| BOOT0 | `dump/hello-20261106-092734/boot0.bin` payload | payload = `0x6400` | Same bytes as the .pac's BOOT0 |
| FDL2 | `work/loaders/fdl2.bin` (sha `cac9bf2e…`) payload | payload = `0x80100200` | The FDL2 that did the backup |

The bases follow from each image's reset vector: BOOT1 `ldr pc,=0x80100220`,
BOOT0 `=0x6420`. All string cross-references resolve at these bases.

### Q1. Does the download trigger survive a bad UserImg?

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
  offset 0, the DHTB header, sits at `0x88000000`, which matches docs/device.md.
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

### Q2. Download paths that do not depend on UserImg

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

### Q3. How UserImg is loaded and validated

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
   UserImg range. UserImg → kernel goes through the 2003 veneers (docs/device.md).
   Patch the stock `user.bin`; do not relink.
2. **A DHTB header with the right size at `+0x30`.** Nothing on the device
   needs it, but spd_dump `read_flash … auto` and our tooling do. Keep it.
3. **Total size ≤ `0x1180000`** (FDL2 rejects anything larger).
4. **The same kernel build.** `firmware/stock.pac`'s UserImg is a different
   build (`0xCDAD80` bytes against the phone's `0xCDA020`). **Never flash
   the .pac's UserImg onto this phone's kernel.**

### Q4. Restore procedure (documented, NOT run)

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

### Open risks and unknowns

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

### Device log (2026-11-06)

- `scripts/userimg-readback.sh`: the first try dropped when FDL2 started
  (`LIBUSB_ERROR_IO`, the phone rebooted to the listener). The retry read
  the full partition and printed MATCH (`efb33902…cfe8cf`).
- `scripts/userimg-write.sh firmware/userimg-passthrough-v1.bin` (sha256
  `f67bb5d9…3f69`, the docs/history.md pass-through): the write and read-back took
  about a minute and printed VERIFIED. The phone boots normally on it. This
  proves the patched UserImg path end to end: the 7 BLs, the appended page
  past the old DHTB size, the paging and the writer.

<a id="28-weaveros-only-boot"></a>

## WeaverOS-only boot: the launcher UserImg, version 2 (2026-11-09)

### Why

The owner wants the phone to boot only WeaverOS. The hosted builds (docs/history.md,
docs/history.md, docs/boot-flash-recovery.md) keep the whole stock MOCOR OS running underneath and paint
over it. That was fragile: every hosted image after the census build
(`68d21f19`, `dbfbe489`, `e505947d`) showed the itel logo and then a blank
screen with the backlight on. The owner then reported that the known-good
`edc9189b` also failed when written with itel-flash (2026-11-09 12:23).

What was checked on 2026-11-09, by three read-only agent reviews:

- itel-flash vs spd_dump. The write is byte-identical on the wire: same
  framing, checksums, START/MIDST/END payloads, 4 KiB blocks, and no reset
  at the end. The only sequence difference is the backup read before the
  write in the same FDL2 session.
- The image code since `9a486aa`. There are no persistent writes (no NV, no
  files), so nothing a later image did can survive reflashing `edc9189b`.
- The flasher leaves the phone running FDL2 after it finishes, and itel-dump
  already tells the owner to pull the battery afterwards. A powered-on FDL2
  looks exactly like "blank, backlight on". itel-flash now says the same.

So the failure of `edc9189b` is still unexplained. A phone-state cause, such
as the power-on reason after download mode, is the leading guess. It is not
proven.

RAM mode is different. There, WeaverOS (`os/phone` on fpdoom's UMS9117 layer)
is the whole phone, and it has always worked (docs/device.md "Why the first never
reboots"). The owner asked for the flashed image to do the same.

### What the launcher does

The image is built by `scripts/build-weaveros-launcher.sh`:

1. Stock BOOT0, BOOT1 and KernelImg run unchanged. The kernel sets up DRAM,
   clocks, power and the panel, then starts `T_P_APP`.
2. The first stock UI update (`MMITHEME_UpdateRect` call, patched to blob
   entry 1) runs `wos_entry_mmi_update` in `os/userimg/src/launch.c`. The
   other hooks pass straight through to stock.
3. It waits until the app pool has room for the image plus 256 KiB. It then
   marks the attempt in `T_P_APP`'s entry-parameter word (one try per boot)
   and allocates two blocks: one for the image, one for the hand-off code.
4. It copies the embedded standalone image into the first block. Reading the
   blob demand-pages from NAND, which needs the live kernel. It copies the
   hand-off routine (`wos_handoff_code`, ARM, position independent, no stack)
   into the second block.
5. It checks with the CPU's own translation (`ATS1CPR`) that both blocks are
   identity mapped (VA == PA). If they are not, or any check fails, it returns
   to the stock update and the stock phone boots as normal.
6. The hand-off runs:
   - masks IRQ/FIQ/aborts;
   - cleans and invalidates all data caches by set/way;
   - turns off the MMU, the caches, branch prediction, TRE and AFE;
   - cleans the caches again;
   - invalidates the I-cache, branch predictor and TLB, and sets TTBCR = 0;
   - copies the image to `0x81000000`;
   - jumps to `0x81000200` in ARM state, the same entry FDL uses in RAM mode.
7. The image (`os/phone`, `STANDALONE=1`, linked at `0x81000000` by
   `os/phone/standalone.ld`) runs on its own:
   - it stops the watchdog;
   - it builds its own MMU table at `0x80F00000`;
   - it uses `0x80F00000..0x81B00000` for its MMU table, stack, image and
     heap (~11 MB of heap);
   - it sets up pins, the LCD and the keypad, then runs the shell.

#### Where in RAM, and why

- The stock AP kernel's code is at `0x80E66000..~0x81A92000`, and its page
  pool starts at `0x81B00000`. Once the hand-off starts, nothing stock runs
  again, so that code area is free.
- The modem (CP) keeps running. It is believed to use DRAM below the AP
  kernel. RAM mode's `0x80100000` is in that area, which is why the first
  launcher (`392cdcf`) froze: it copied there with the stock MMU still on.
  That first launcher also busy-waited on the kernel tick inside the first
  UI update, and it predates the strict-alignment rule.
- fpdoom's `start.s` now moves the stack with the image. Its `__stack_bottom`
  literal is absolute and was never relocated, which mattered only because
  nothing had ever been loaded away from its link address.

### What it gives up

There is no stock OS after the hand-off: no calls, SMS, radio, FM, charging
UI or alarms, the same as RAM mode. That is the owner's "only WeaverOS".
Hosted mode remains the way to keep calls (docs/boot-flash-recovery.md).

### Checks before flashing

`src/re/userimg_launch_emu.py launcher.bin weaveros-ram.bin <entry_main>`
runs in Unicorn, with the MMU off so everything is identity mapped. All four
checks pass:

1. The hook reaches `0x81000200` in SVC mode with IRQ/FIQ masked, MMU and
   caches off, and the image byte-exact at `0x81000000`.
2. A second call, with the mark set, goes straight to the stock update.
3. A pool that is too small allocates nothing, leaves the mark unset and
   returns to stock.
4. The image's own start code reaches `entry_main(0x81000000, size, bss)`
   with `sp = 0x81000000`.

What the emulator cannot check:

- the real stock MMU layout (step 5 decides that on the phone);
- the caches;
- the modem's reaction to the AP going away;
- whether the stock kernel's clock setup suits fpdoom's LCD SPI timing.

### Device fixes after v2 (2026-11-09)

The owner confirmed that `f1c9ee80` works. It took three fixes on top of the
launcher, all in the STANDALONE parts of fpdoom
(`os/vendor/fpdoom/ums9117/syscode.c`, `lcd_spi.h`).

1. **Stretched picture.** fpdoom resets the panel only when the backlight is
   off. After the stock kernel the backlight is on, so the panel kept the
   stock interface setup and the picture came out 2x. Fix: always call
   `lcm_reset(20, 0)`.
2. **Bus hangs.**
   - ADI reads retry up to 5 times, with a 5 ms timeout and the address echo
     check (bits 30:16 == (addr>>2)&0x7fff).
   - ADI writes time out after 10 ms.
   - The SPI and LCDC waits time out after 100 ms.
   - These are counted in `sys_adi_timeouts` and `sys_lcd_timeouts`.
3. **Freeze at ~14 s after power-on.** The stock kernel also starts the AP
   watchdog, which fpdoom did not know about:
   - it is at APB `0x40310000`;
   - registers: LOAD at 0/4, CTRL at 8, busy is bit 4 of 0x10, lock at
     0x20 (0xE551 unlocks, 0x1AAE locks);
   - it raises IRQ 0x7c at 3 s and resets the chip at 12 s;
   - only the stock idle path feeds it.

   `sys_wdg_stop` now stops it as well as the PMIC watchdog
   (ADI `0x40608040`). In a hosted build, where the kernel stays alive, do
   not stop it. Let the idle thread run instead.

The diag overlay shows five numbers along the bottom: frames, ms, LCD
timeouts, ADI timeouts and the WeaverOS start time.

### Reading the device result

The RAM build blinks the backlight at each start step (`sys_diag_blink`):

| Blinks | Meaning |
|---|---|
| 1 | RAM WeaverOS is running and the watchdog is stopped |
| 2 | its own MMU is on |
| 3 | pins are set |
| 4 | the LCD is set up |
| 5 | the LCD controller is set up |

After the blinks, the WeaverOS boot animation should appear.

| What the owner sees | Meaning |
|---|---|
| Stock boots normally | A launcher check refused (most likely the identity check), so nothing was risked |
| Logo, then frozen with no blinks | The hand-off itself failed |
| Blinks stop at N | That start step failed |
| Reboot loop | The modem or a watchdog reset the chip |

The keypad and LCD maps are taken from the stock .pac KernelImg (`fphelper_t117
unpack`), because the phone's own `dump/hello-*` is not in the cloud checkout.
Same hardware, kernel three weeks newer.

<a id="27-stock-free-boot"></a>

## Booting straight into WeaverOS, without the stock OS (plan, 2026-11-09)

Owner's goal: remove the old OS completely, keep only the kernel and what is
needed to talk to the hardware, and boot straight into WeaverOS.

This is a plan. Nothing here was run on the phone and nothing gets flashed
without the owner approving the exact image (AGENTS.md rules still apply).
It updates docs/history.md ("skip, don't delete"): the goal is now that **no stock UI
code ever runs**, not just that it stays hidden.

### The short answer

- WeaverOS stays a **UserImg-only** change. BOOT0, BOOT1 and KernelImg are
  never written. The kernel is where the radio, drivers and the hold-`*`
  recovery listener live, so keeping it keeps calls/SMS and keeps the phone
  recoverable.
- Inside UserImg, WeaverOS takes over the **`T_P_APP` task at its very start**
  instead of hooking the stock main loop later. The stock idle screen, menus,
  applets, widgets, key handler and screen drawing are never initialised and
  never called. Only the small set of UserImg service routines the kernel and
  modem need are still called (listed below).
- The stock UI **bytes stay in the image** but are dead. They cannot be cut
  out: the kernel and UserImg are one linked program, the kernel holds
  thousands of absolute pointers into UserImg (322 veneers plus initial RAM,
  docs/boot-flash-recovery.md Q3), and UserImg is demand-paged, so code that is never called is
  never even read from flash. Deleting it would free no RAM and break the
  links.
- A truly stock-free phone (our own kernel, like RAM mode, flashed
  permanently) is possible but has **no calls, SMS or 4G** and would mean
  writing KernelImg, which also replaces the hold-`*` recovery path. Not
  recommended; see "Option B" at the end.

### What stays, what goes

| Stays (runs) | Where | Why |
| --- | --- | --- |
| BOOT0, BOOT1 | flash, untouched | Boot chain; BOOT1 auto-download is a recovery path |
| KernelImg: ThreadX, MMU/pager, timers, watchdog | flash, untouched | The RTOS WeaverOS runs on |
| KernelImg drivers: LCD (ST7789/SPI), keypad server, ADI/PMIC, charger and fuel gauge, RTC, audio codec, NAND/FS, USB, SIM | flash, untouched | The hardware layer |
| KernelImg modem/PS stack (CC, SMS, PDP, network) | flash, untouched | Calls, SMS, data |
| Hold-`*` download listener (`run_mode.c`) | KernelImg | Main recovery path (docs/boot-flash-recovery.md) |
| UserImg service glue the kernel calls through its veneers (FS, PS adapter callbacks) | UserImg, unchanged bytes | Kernel jumps into them; must stay valid |
| UserImg init pieces WeaverOS needs: user NV registration, `APP_RegisterPsService`, the service manager parts that own SIM/PS/audio, the watchdog registration | UserImg, called by WeaverOS | Without them the modem has nobody to talk to and the watchdog fires |

| Goes (never runs) | Notes |
| --- | --- |
| Stock idle screen, main menu, all stock apps (settings, messages UI, call UI, camera UI, games, browser…) | Never initialised |
| Stock widget/layer drawing (`UILAYER`, `GUILCD`, `ui_layer.c` blits, string scrolling, list boxes) | Removes the flicker at the root: nothing stock draws at all |
| Stock key handler | WeaverOS reads keys itself |
| Stock idle/backlight timers and screen-saver | WeaverOS owns idle, backlight and battery saver |
| Stock boot animation after the kernel logo | WeaverOS boot animation instead (docs/history.md) |
| The `*`+`#` and incoming-call **hand-back to stock** | Kept until the last phase, then replaced (see Phase 5) |

### How WeaverOS takes over boot

Today (hosted image): the kernel starts `T_P_APP` at `0x88A5FDEF`
(`APP_Task`), stock runs its whole init (steps 1–4 in docs/device.md), then its main
loop, and seven patched `BL`s hand WeaverOS a slice of each pass. Stock keeps
drawing, so it shows through.

Target (revised after Phase 1, see "Phase 1 findings": the takeover point
moves from the top of `APP_Task` to its main loop). The original idea was one
patch at the top of `APP_Task` jumping into a WeaverOS entry that

1. runs **only the init calls classified "keep"** (Phase 1 builds that list
   from the phone's `user.bin`),
2. starts WeaverOS's own loop on the `T_P_APP` thread: block in
   `SCI_GetSignal(21)`, handle keys, timers and `APP_MN_*` modem signals
   itself, render, flush the LCD directly,
3. never returns into stock code.

Because the kernel still creates `T_P_APP` with the same entry, stack, queue
and priority, nothing in KernelImg notices the difference. Other UserImg tasks
that stock would have created (e.g. `T_P_APP_FILE_TASK`) are only started if
Phase 1 shows the kernel or modem depends on them.

Two power-on paths need their own handling, because stock decides them inside
`APP_Task` (`restart = 0x880d9fb8()`): **charger plugged in while off** and
**alarm power-on**. WeaverOS must show a charging screen and power back off
correctly, otherwise the phone would boot fully every time a charger is
plugged in.

### Phases

Each phase ends with one image the owner flashes and tests; the next phase
starts only after it works. Every image is built from the phone's own
`user.bin` (sha256 `efb33902…e8cf`, now in the project files and matching the
2026-11-06 backup) with `src/re/userimg_image.py`.

**Phase 0. Recovery baseline (no flashing).** Re-check the restore path with
the read-only tools: `scripts/userimg-readback.sh` matches the backup, the
`userimg-write.sh` restore command is ready with the stock sha, and the owner
has the backup file on the laptop. The itel-dump tool (PR #4) already proves
the hold-`*` route works on this phone.

**Phase 1. Map `APP_Task` (desk work, cloud).** From `user.bin`, disassemble
`APP_Task` init and the service init `0x88a5fc1c`, and classify every call as
keep (hardware, modem, NV, watchdog, kernel callbacks) or drop (UI). Record
which UserImg functions the kernel's 322 veneers reach and which tasks stock
starts. Output: a table in this doc plus the new addresses in the firmware map
(`os/userimg/src/fw/`, docs/device.md). Biggest unknown: how tangled the service
manager is with UI code.

**Phase 2. WeaverOS owns the screen and keys (first flash).** Stop calling
`STOCK_UPDATE` and every stock drawing path; WeaverOS initialises the LCD
path it needs and flushes directly. Keys come straight from the keypad
signals. Stock still inits underneath, so calls keep working through the
existing hand-back. This also ends the flicker for good. (Shares code with
the flicker fix; see "Coordination".)

**Phase 3. WeaverOS owns the services.** Battery and RTC through kernel APIs
(`CHGMNG_GetModuleInfo`, `TM_GetSysTime`), idle/backlight/battery saver,
calls and SMS through `CC_*` / `MNSMS_*` with a WeaverOS signal layer
(docs/modem.md, docs/calls-and-sms.md), audio and ringtones, NV storage for settings, charger-off
and alarm power-on. Each piece is tested while stock is still there as a
fallback.

**Phase 4. Boot straight into WeaverOS (second flash).** Replace the
`APP_Task` main loop with WeaverOS's own loop and signal filter (see
"Phase 1 findings"). Stock UI never gets a key or a frame on the panel. Test list: cold boot, charger-off boot, alarm,
incoming/outgoing call, emergency call, SMS in/out, low battery, a night idle
(watchdog), USB plug.

**Phase 5. Remove the stock hand-back.** Only after Phase 4 passes the whole
test list. The `*`+`#` escape becomes a WeaverOS safe mode (minimal dialler
and reboot) instead of stock, since stock is no longer initialised. Recovery
from anything worse is re-flashing the stock UserImg through hold-`*`.

### Phase 1 findings (2026-11-09, from the phone's `user.bin`)

Static reading of `user.bin` (sha256 `efb33902…e8cf`) with the new read-only
tool `src/re/userimg_map.py` (`callers`, `strings`, `kids`, `apptable`,
`apptask`). The kernel image was not available, so anything that needs
kernel RAM (which handler sits in each app struct) is still open. Names come
from assert file names and trace strings next to the code; "inferred" marks
guesses.

#### APP_Task (`0x88A5FDEE`, mmimain.c)

Common init, in order, before the power-on switch:
`0x88A5F858(0x1000)`, `0x882B4020`, `0x88A600B4` (module init: about 50
module register calls), `0x88391ABC` (user NV registration),
`0x88A61A54` (mmk_modinfo.c), `0x88AF83C2` + `0x88AF937E`
(mmi_resource.c), `0x88A5FBE6` (MMK queue and early services),
`0x88A9A898`. Then `restart = 0x880D9FB8()` (kernel power-on reason) picks
one of five paths through a `tbb` at `0x88A5FE80`:

| Reason | Case | Calls `APP_RegisterPsService` (radio)? | Meaning (inferred) |
| --- | --- | --- | --- |
| 1, 4 | `0x88A5FE8A` | yes | Normal power-on (power key / software restart) |
| 2 | `0x88A5FEBE` | no; calls `0x88A9A90E(2)` | Alarm power-on (radio off) |
| 3 | `0x88A5FEDC` | no; calls `0x88A9FCA0` | Charger plugged in while off (charging screen, radio off) |
| 5 | `0x88A5FF00` | yes; may call `0x883896F0(1,1)` (leads to `MMIAPIPHONE_PowerOnPs`) | Restart after a reset, powers the radio silently |
| 0, ≥6 | `0x88A5FF7A` | no; `0x88B2FF98` (mmi_default.c) then `0x880D9DC8` | Unknown/abnormal; looks like power-off |

All paths then run `0x88B2FD1A(1)` (backlight timer), `0x880F26D6`, the
watchdog registration `0x88B49924(…, 0x2BF20)`, `0x8845E3E8`, and the main
loop. The charger and alarm paths are real separate boots WeaverOS must
handle (Phase 3).

#### How the main loop routes signals (`0x88B0A778`)

It switches on the **sending task** at `sig+0x0C`:

| Sender | Goes to | What it is |
| --- | --- | --- |
| 2 (T_KPDSVR) | `0x8854BF04` `MMK_DispatchMSGKbd` (mmk_kbd.c) | Keys → stock windows. WeaverOS already swallows these. |
| 0x0B | dropped | — |
| 0x15 (P_APP itself), ids `0xE10C`, `0xE10D`, `0xE1xx` | `0x8838E290`, `0x880468D0`, `0x88B2FFF2` (mmi_default.c) | MMK timers and internal events |
| anything else | `0x88B0A668` | **Radio/system signals → stock "apps"** |

`0x88B0A668` walks a 228-entry table at `0x886E1D78` of
`{u16 first_id, u16 last_id, app*}` and calls `app->handler(app, id, sig)`
until one returns 1. The app structs are in RAM (filled in at init), so the
table says **which signals go to which app**, not yet the handler address.
The main ones:

| App struct | Signal ranges | Who (from ranges and nearby code) |
| --- | --- | --- |
| `0x81CEE328` | `0xA101–0xA148` (SIM, network), `0x901–0x905` (battery/charger), `0xA401–0xA40D`, `0xA501–0xA5FF`, `0xAF02–0xAF1A` and more (32 ranges) | Phone app: SIM, network registration, PS power-on, charger |
| `0x81E3AE68` | `0xA15D–0xA1A2`, `0xA136`, `0xA252` | Call control (41311 `0xA15F` … 41317 `0xA165` are in here) |
| `0x820046B8` | `0xA1BE–0xA1DE`, `0xA10F`, `0x10F`, `0x113`, `0x115` | SMS (41416 `0xA1C8` is in here) |
| `0x81E422A8` | `0x604–0x607`, `0x50A–0x514`, `0xA13C–0xA13E`, `0xA151–0xA153`, `0xAA11–0xAA13` | Phonebook (`HandlePBPsMsg`, mmipb_app.c) |
| `0x81E44764` | 39 ids in `0xA1EF–0xA222` | Not identified yet |
| `0x81E44E0C` | 89 ids in `0x97xx` | Bluetooth |
| `0x81E425C8` | `0xA1E4–0xA1F6`, `0xA260` | Network time / settings (`HandleReasonDescInd`, SNTP) |
| `0x8200F94C` | `0xB201–0xB204` | Audio service (`AP_DispatchSignalToAPSrv`) |

#### What this changes in the plan

- **Radio start-up lives in the stock phone app, not the kernel.** The
  PS power-on (`MMIAPIPHONE_BootPowerOnPs`, `MMIAPIPHONE_PowerOnPsOnSimCnf`)
  runs from the phone app's handlers when the SIM signals arrive. So
  "keep only the kernel" cannot mean dropping every stock app: the phone,
  call, SMS, phonebook and audio apps have to keep receiving their signals,
  because they hold the radio state machines.
- **But those apps also open stock windows** (the incoming-call screen, SMS
  pop-ups, SIM PIN prompt). That is the real work of Phase 3: for calls,
  SMS and PIN, WeaverOS answers the signal itself (kernel `CC_*` /
  `MNSMS_*`, docs/modem.md) and does not forward it, and forwards only the pure
  service signals (SIM ready, network, battery, phonebook, time).
- **The takeover point is the loop, not the top of APP_Task.** The init
  calls are shared by UI and services in ways a static read can't untangle
  safely (one module-init function registers ~50 modules). The lower-risk
  design for Phase 4 is: keep stock init as is, then replace the main loop
  with WeaverOS's own loop that
  - never calls `MMITHEME_UpdateRect` (`0x882CE7FA`, mmitheme_update.c, the
    stock screen flush) once WeaverOS owns the panel,
  - never forwards keypad signals (sender 2),
  - forwards radio signals to `0x88B0A668` through a WeaverOS filter
    (forward / handle / drop per range, from the table above),
  - still runs the MMK queue and timers, because the service apps use them.
  Stock windows that the startup opens then exist but never get a key, never
  get flushed, and can be closed once WeaverOS is up. Taking over the top of
  APP_Task stays a later option once the device census below shows which
  init calls are UI-only.
- **Why WeaverOS's flush only works after `MMITHEME_UpdateRect`** (docs/history.md)
  is still open. That function takes `MMI_UPDATE_MUTEX` (`0x882CE39C`),
  checks panel state (`0x88B2EE90`) and blends the layers
  (`0x882CE6E2`). Phase 2 has to find which part the panel path needs.

#### Next: a signal census on the phone

Static reading cannot say which MMK messages and timers the service apps
need, or which stock windows exist after boot. The next image is a
diagnostic build (on top of the flicker fix, PR #6) that counts, per signal
id and sender, what reaches `0x88B0A778` and `0x88B0A668` and which app
claimed it, and shows the counts on a WeaverOS debug screen. It changes no
behaviour. That gives the forward/handle/drop table for Phase 3 from real
traffic: boot, SIM, network, an incoming call, an SMS.

#### Census build (2026-11-09)

Implemented: `host.c` keeps a 96-entry `(code, sender) -> count` table in the
`Host` block (`census_note` on every signal reaching `wos_entry_ext_signal`
once the host exists, marked `W` when WeaverOS swallowed it). The shell shows
it under Settings -> Signal census through `Platform::signal_census`
(`wos_census_text`; `glue.c` has a weak empty version for builds without a
host). Routing is unchanged. Limit: counting starts when the host is claimed
(~12 s after boot), so the earliest SIM/network signals are not seen.

Image `68d21f19b260cdd3d58b9e7bb01c604840c23c134c6335956f07d6e48c1f43e2`,
built with `scripts/build-weaveros-host.sh` and the pinned flake toolchain
(cloud: rust-overlay overridden to a local git checkout of the locked rev,
because the tarball fetch is blocked). FP check: 75,699 instructions, 0
violations. Alignment verifier: 0 unaligned accesses, layer gate OK, stack
peak 2,056 bytes. **Not device-tested.**

The verifier still ends with `to_stock=1`: the shell "panics" in
`Framebuffer::add` (`fb.rs:152`) with a range that is in bounds. Traced in
Unicorn: at the loop's `cmp r1, r2` (`0x88ce2cfc` in this build) CPSR is
`0x20003df3`, i.e. the IT-state bits are set outside any IT block (stale from
the loop's `it cs`), so the compare is skipped as a failed condition and the
bounds branch is taken with valid values (start `0xfc35`, end `0xfc3c`, len
`0x12c00`). That is a Unicorn IT-state bug, not a code bug; `fb.rs` is
unchanged since the device-proven image `edc9189b`.

### Risks and recovery

| Risk | How likely | What protects us |
| --- | --- | --- |
| Hard brick | Very low | Only UserImg is written. The hold-`*` listener runs in KernelImg before UserImg is even mapped (docs/boot-flash-recovery.md Q1), and BOOT1 never reads UserImg. Restore = `scripts/userimg-write.sh` with the backup. Boot-ROM recovery exists too but is untested on this phone. |
| Boot loop (silent watchdog reset, repeating logo) | Likely during Phases 2 and 4 | Same restore path. Every image goes through the FP/alignment verifiers (docs/history.md) and is tested from RAM where possible first. |
| Calls or emergency calls stop working | Medium in Phase 4 | Stock hand-back stays until Phase 5; emergency call is on the Phase 4 test list. |
| Phone powers on fully whenever a charger is plugged in, or alarm boot breaks | Medium | Handled explicitly in Phase 3. |
| NV/settings damage | Low | WeaverOS never writes the calibration, IMEI or modem NV partitions; only UserImg is ever flashed. Settings writes go through the stock NV API only. |
| `user.bin` mismatch | Low | Every image is built from the phone's own dump; the stock PAC is a different build (docs/history.md, docs/device.md). |

Recovery in one line: hold `*`, plug in, run the restore with the backup
`user.bin` (sha `efb33902…e8cf`). The phone is back to stock in about a
minute.

### Option B, for the record: no stock kernel at all

Flash a standalone WeaverOS (the RAM-mode build, `os/phone`) as KernelImg.
It would boot fast and be fully ours, but: no calls, SMS, 4G or FM (the modem
stack is in the stock kernel, docs/modem.md, docs/linux.md); it removes the hold-`*`
listener, leaving only BOOT1 auto-download and the untested boot ROM for
recovery; and it breaks the AGENTS.md rule against writing KernelImg. Worth
revisiting only if the phone is ever meant to be a non-phone device.

### Coordination

The flicker fix (another thread) is gating the `ui_layer.c` blit path in the
hosted image. That fix ships first and stays useful until Phase 2 replaces
it. This plan only adds this doc for now; Phase 1 and 2 code will build on
the flicker branch once it lands, so the two do not edit `host.c` or
`userimg_patch_plan.py` at the same time.

<a id="62-nand-ota"></a>

## OTA: Linux reads (and later rewrites) its own UserImg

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

### 1. Where the facts come from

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

### 2. Controller and chip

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

### 3. Layout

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

### 4. The driver's sequences = stock's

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

### 5. Safety design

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

### 6. Test plan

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

### On-phone results, 2026-11-15 (image d158ca3f, first boot after the owner's flash)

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

### 7. The spare and ECC on the chip, modelled exactly (2026-11-15)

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

### 8. Write build (ready, not flashed)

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

#### Test steps after the owner flashes 2a063754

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

### First on-phone writes, 2026-11-15 (image 2a063754, write build)

After the owner flashed 2a063754: `wota verify` MATCH (partition sha256 2a063754...), `wota rawcheck 0x160 0x1eb`
all 140 blocks "spare = model". Then, with `allow_write=1` only for the duration of each command:
- `wota rewrite-block 0x1eb` (padding): erase ok, 64 pages programmed, ECC read MATCH, raw vs model 0 differ,
  raw after vs raw before IDENTICAL -> **PASS**.
- `wota rewrite-block 0x1e0` (image payload): same, **PASS**.
- `wota verify` of the whole partition afterwards: MATCH, 0 uncorrectable.
The Linux write path writes exactly what stock FDL2 writes, parity included. The next step is a real OTA:
`wota write IMAGE SHA256` with a new image (rewrites only blocks that differ).

### First full OTA, 2026-11-20 (image d25077e2 over 8bcdc4da)

From the running phone, battery 98%, `phoned stop` and mocord killed first (a DSP-assert
watchdog reset mid-write is the main risk), the image on the card with its sha256 checked:
`echo 1 > allow_write; wota write /sdcard/ota/user-linux-d25077e2.bin d25077e2...(full);
echo 0 > allow_write`, run detached (`setsid`) with the log on the card
(`/sdcard/ota/wota-write-20261120.log`). Result: **39 of 140 blocks differed and were rewritten**
(erase, program, read back ok, raw = model each), then the whole partition: sha256 d25077e2...,
**MATCH**, rc=0. `reboot` alone did not restart this image (its init ignores busybox's signal);
`sync; reboot -f` did, and the phone came up on the new kernel. OTA is now the normal way to
install an image; USB download mode stays the recovery path.

<a id="66-stock-os-switch"></a>

## Switching between WeaverOS (Linux) and the stock OS

Owner's request (2026-11-18): while Linux is not yet stable, keep the stock
OS on the phone; Settings in Linux switches to stock, and a setting in stock
switches back.

### Design: no install, one image, one choice file

The UserImg that the OTA writes is already **both systems**. It is the stock
UserImg, unchanged, plus the launcher blob that hands the phone to Linux
(docs/calls-and-sms.md route B, `os/userimg/src/launch.c`). The launcher runs in stock's
`T_P_APP` on its UI updates and decides once per boot. Switching therefore
never writes flash: it is a file on the SD card and a restart.

| Step | What decides |
|---|---|
| first 8 s of boot (`WOS_STOCK_KEY_WINDOW_MS`) | key **0** held: stock this boot; key **1** held: Linux, choice file ignored |
| after 8 s | `E:\.weaveros\boot-stock` (Linux: `/sdcard/.weaveros/boot-stock`) present: stock |
| card not mounted yet | the launcher asks again on later updates, up to 20 s (`CARD_WAIT_MS`) |
| no card, or no file | Linux |

- **Linux to stock:** Settings > Operating system > Switch (OK twice). wtui
  (`apps/ossel.rs`) writes the choice file, syncs and runs `reboot`.
- **Stock to Linux:** dial `*#932837#` ("WEAVER") anywhere in stock. The
  launcher's key hook (`wos_entry_ext_signal`, which sees every key-down
  stock's UI task gets) follows the code. On the last `#` it deletes the
  choice file with stock's `SFS_DeleteFile` and calls `FW_POWER_RESET`, so the
  `#` never reaches stock's own code handling.
- **Escape hatches**, if stock misbehaves: take out the SD card (no file:
  Linux), or hold 1 while the phone starts.

State lives in `T_P_APP`'s entry-parameter word, because the blob has no
writable data: `TRIED_MARK` (hand-off attempted), `FORCE_MARK` ('WOSL', key 1),
or `STAY_BASE | n` ('STK' + progress through the code).

### Why not install a separate stock image

Writing the pure stock UserImg (`dump/backup-20261106-093440/user.bin`, sha
`efb33902…`) with `wota` works from Linux, but the way back would need stock
to rewrite the partition it is running from: stock demand-pages its UserImg
from that partition, so it cannot overwrite it safely. The combined image
avoids the problem and also keeps the switch instant.

### Size

The launcher is now built with `-Os` (it was 68 bytes over the blob limit at
`-O2`). Room left in the UserImg after this change: about 1.4 KB. The next
real growth of the image needs space taken out first; the biggest item is
the 2.1 MB xz copy of wtui kept as the no-card fallback.

### Status (2026-11-18)

- Image `1a18b31b` written by OTA (`wota verify` MATCH). Without a choice file
  the phone boots Linux as before (checked: wtui up, data up).
- Settings > Operating system shows on the phone (screenshot checked).
- **Not yet run on the phone:** the switch to stock, the stock boot from this
  combined image, the `*#932837#` code and stock's `SFS_*` calls (used by the
  old hosted build, never device-tested). Testing needs the owner, because
  stock has no USB shell: once in stock, only the code, the 1 key or the card
  bring Linux back.
- Open risk: stock may cache the deletion of the choice file and lose it at
  `FW_POWER_RESET`. If the phone comes back in stock after the code, dial it
  again or use the 1 key.

<a id="38-usb-debug"></a>

## USB debug link (2026-11-10)

The phone's own USB cable, used as a live debug channel to WeaverOS. Until
now the only diagnostics were counters drawn on the screen and read from
photos. The link has two halves:

- phone: `os/usbdbg/` (one driver for both builds);
- PC: `src/dumper/itel_debug.py` (Linux one-file build:
  `python3 src/dumper/build.py --tool debug --no-loaders`).

### What the PC can do

| command | what it does |
|---|---|
| `itel-debug info` | protocol, build (hosted / weaveros-only), uptime, screen size |
| `itel-debug stats` | every counter once (`name value` lines) |
| `itel-debug watch [-i 1] [-o file]` | counters every second, changed ones marked `*`, plus new log lines |
| `itel-debug log [-f]` | the 16 KB log ring (tick-stamped lines) |
| `itel-debug peek ADDR [LEN] [-w 1/2/4]` | memory / register hex dump |
| `itel-debug poke ADDR VALUE [-w 4]` | write one value |
| `itel-debug screenshot [file.png]` | what the panel shows (hosted own path: the DMA buffer, strip included) |
| `itel-debug key ok up 5 ...` | press keys (stock key codes, as in `key_of`) |
| `itel-debug census` | the stock signal census (hosted) |
| `itel-debug udev` | prints the udev rule so no sudo is needed |

Peek/poke are limited to RAM (0x80000000-0x84000000) and the peripheral
windows 0x20xxxxxx, 0x40xxxxxx, 0x70xxxxxx. A read of a hole inside a window
can still fault: stay on known registers.

### Phone side

Feeding it:

- hosted C (UI task): `wos_log("fmt %u %08x %s", ...)`; Rust `log()` lines
  and panic text arrive automatically (`wos_c_log`, `wos_c_fault`);
- counters: add a `wos_dbg_put(o, end, "name", value)` line to
  `wos_dbg_port_stats` (host.c, or os/phone/usbdbg_link.c).

How it drives the controller (`usbdbg_musb.c`):

- The controller is a Mentor MUSB core at `0x20200000` (the registers
  fpdoom's `ums9117/usbio.c` uses; layout as in Linux `drivers/usb/musb`).
- **Polled, PIO only.** INTRUSBE/INTRTXE/INTRRXE stay 0, so the core never
  raises its IRQ and the stock USB ISR never runs (the lesson of the LCDC
  interrupt freeze). DMAREQENAB is cleared on every endpoint.
- It starts only while the charger bit says a cable is in
  (`0x40608e14` bit 3, docs/device.md). It then takes the port: interrupts off,
  soft-disconnect for 300 ms, reconnect as **1782:4d57 "WeaverOS USB
  debug"**, one vendor interface, bulk OUT 0x06 / IN 0x85 (fpdoom's endpoints
  and FIFO layout). High speed 512-byte packets, full speed 64.
- Every 500 ms it checks nobody re-enabled interrupts or dropped it off the
  bus (the stock USB service could, on a re-plug); if so it counts a steal
  (`usb.steals`) and takes the port again.
- Hosted: polled from its own 10 ms SCI period timer, so `stats`, `peek` and
  `log` keep answering when the UI task hangs. Keys are queued and handed to
  WeaverOS on the UI task. The link stays up after a hand-back to stock.
- WeaverOS-only: polled on every spin of the main loop, and after a panic or
  CPU exception from the halt loop, so the crash text and memory can still be
  read.

The diag strip shows `U<n>`: 0 no cable seen, 1 taking the port (off the
bus), 2 on the bus waiting for the PC, 3 configured, 4 talking. The
WeaverOS-only `-DWOS_DIAG` overlay shows the same digit bottom-right.

### Protocol

Request `'W' 'D' cmd seq len16 0 0 payload`, answer `'w' 'd' cmd seq len16
status 0 payload`, little endian, one request at a time (the phone NAKs the
next until the answer is out; an answer the PC never reads is dropped after
3 s). Commands and payloads are in `os/usbdbg/usbdbg.h`.

### Tests

`python3 -m unittest src/dumper/test_itel_debug.py` builds the real phone
code (`usbdbg_proto.c`, `usbdbg_musb.c`) against a register-level MUSB model
(`os/usbdbg/tests/musb_sim.c`) and runs the real host tool over it:
enumeration at both speeds, every command, log ring wrap, ZLP, a steal, cable
out and back. The model catches the SET_ADDRESS ordering bug a review found
(INTRTX bit 0 latches on SETUP; the driver now clears it first).

`python3 src/re/usbdbg_emu.py <host.elf>` (needs unicorn) runs the same
checks against the **compiled hosted blob**: the ARM Thumb-2 code clang made
for the phone, polled from its real `wos_usb_poll` entry, with the register
model behind the USB page. It also fails on any unaligned access (SCTLR.A),
any access outside blob/RAM/USB, and any call into stock code except
GET_TICK, and prints the cost of one poll. Result for the 5131ad4f code:
all pass, longest 10 ms poll 21.6k instructions at high speed (~0.1 ms).

### First device result (2026-11-10)

Hosted image `cd98d39e`, cable in: strip `... U0`, the PC found nothing. U0
means the link never left OFF: either the charger bit (`0x40608e14` bit 3,
docs/device.md, never verified on the phone) does not see the cable under stock, or
the poll timer never ran. Next image (`HOST_CFLAGS=-DWOS_USB_FORCE`) takes the
port regardless of the charger bit and draws a second strip line:
`C<charger register hex> V<cable> P<polls> S<steals> Q<requests>`. P rising
means the timer runs; C with and without the cable gives the real bit.

### Second device result (2026-11-10)

Force image `7516409a`: "the phone disconnects every time I connect the USB
cable". Best reading: a tug of war. On plug-in the stock USB service sets the
controller up again, our 500 ms check saw it as a steal and took the port
back (300 ms off the bus), stock reacted again, and so on. The link no longer fights:

- cable detection comes from the controller (DEVCTL VBUS level, or stock
  already has an address) when the charger bit says no;
- after the cable goes in we wait 4 s, so stock's plug-in handling finishes
  first;
- a steal backs off 2, 4, 8 s; after 4 steals the port is left to stock
  until the cable is re-plugged (`usb.gave_up`, strip `G1`);
- every take, steal (with the reason bits), bus reset and configuration is a
  line in the log ring, so `itel-debug log` shows the story;
- (review, PR #36) giving up or a cable-out hands the port back: stock's
  interrupt enables and connect bits from the last take are restored (only if
  stock has not set them up itself), so stock enumerates again;
- cable-out needs 1 s without VBUS, and is only believed from DEVCTL once
  DEVCTL has shown VBUS at all; if it never does on this core, the link keeps
  the port rather than flap;
- log lines reserve ring space with IRQs masked for a few instructions (not
  ldrex/strex), and long text is split into 200-byte lines (timer stack).

Strip line 2 is now `C<charger> D<DEVCTL> P<polls> S<steals>R<reason>
G<gave up> Q<requests>`. Reason bits: 1 interrupts re-enabled, 2 dropped off
the bus, 4 endpoint re-programmed, 8 DMA re-enabled.

### If the phone itself resets on plug-in (offline reading, 2026-11-10)

"Disconnects" can mean two things, and the next run should say which: the
PC sees the device come and go (the tug of war above, fixed by #35/#36), or
the phone reboots (boot logo again). Ways our takeover could crash stock's
plug-in path, most likely first:

1. **Stock's own DMA left waiting.** Stock's mass-storage service runs bulk
   transfers on the Unisoc USB DMA (0x20201be0 + ch*32). `take()` clears
   DMAREQENAB, so a channel stock started never completes; if stock waits on
   it with a timeout that asserts, the phone resets. The 4 s settle makes it
   unlikely that this happens mid-transfer on plug-in, but a PC that mounts
   the stock drive keeps transferring. Check: `usb.steals`/strip R in a run
   where the PC has no stock driver bound.
2. **Register access while the controller is in reset or unclocked.** On
   plug-in stock powers the PHY and may reset the core; an AHB read in that
   window can stall the bus until the watchdog fires. The cable check reads
   DEVCTL/FADDR/POWER every 10 ms. Not seen without a cable (the force image
   ran for minutes), so only the plug-in window is suspect.
3. **Stock's USB state machine asserting.** Reading INTRUSB/INTRTX/INTRRX
   clears events stock was about to handle (reset, connect); a stock driver
   that asserts on an impossible state would reset. Taking the port only
   after 4 s and backing off on steals keeps us out of that window.

What to send back if it resets: does it reach the WeaverOS screen again,
the strip line 2 values just before the plug-in (`D`, `S`, `R`, `G`), and
whether the PC had mounted the stock drive. If (1) or (2) turn out real,
the fix is to stay passive (never touch the core) until the PC has stopped
talking to stock for a few seconds, which `usb.steals` reason bits can tell.

### Unknowns (need the phone)

- Whether `POWER.SOFTCONN` really disconnects on this chip. If the PC still
  shows 1782:4d01 (stock mass storage) after ~20 s, unplug and replug.
- Whether the controller is clocked in the WeaverOS-only build when the
  cable was plugged in after boot (stock powers USB on plug-in). Plug the
  cable in before power-on there.
- Whether PIO through the endpoint FIFOs works on this Unisoc variant
  (fpdoom only uses PIO on EP0, DMA for bulk). If `usb.state` reaches 3 but
  requests time out, this is the suspect.

### The MUSB clock gate (2026-11-13)

Stock turns the MUSB AHB clock off on unplug: `sub_80f40e82` clears
INTRUSBE (`0x2020000b`) and calls `sub_80f4f082(0)`, which writes `0x10`
to `0x20e02000` (AHB_EB clear, bit 4 = USB). Plug-in calls it with 1
(`0x20e01000`). Any MUSB access while bit 4 is clear aborts, which fits the
2026-11-11 crashes on cable removal. Now:

- `usbdbg_musb.c` checks AHB_EB bit 4 before every poll and releases the
  link without touching the core when it is clear.
- The debug port's peek/poke refuses `0x20200000..` (USB) and
  `0x20800000..` (LCDC) while their AHB_EB bits (0x10, 0x800) are clear.
- `lcd_own.c` re-enables LCDC (AHB 0x800) and SPI1 (APB 0x200) before
  saving or restoring their registers, and treats a gated LCDC as "not
  intact" (`fail_why = 5`) instead of reading it.

Checked: `test_itel_debug` (new `test_ahb_clock_gated_unplug`) and
`src/re/usbdbg_emu.py` on the built host.elf, at both speeds. Not yet on the
phone. Stock's bring-up after that: reset pulse `0x70` on `0x20e01004`/
`0x20e02004`, then `0x402e10b0 = 0x800`; a Linux gadget driver needs the
same.
