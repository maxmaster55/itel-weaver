# GSM DSP hardware interface: spec and hand-off (Linux calls)

Written 2026-11-13 for whoever continues Linux calls. Read this first, then
docs/44 (driver, queues, proofs) and docs/43 (call routes). Everything here
is either **proven on the phone**, **read from stock code** (address given),
or marked **guess**.

Goal: GSM voice calls under our own Linux (os/linux), with OsmocomBB's
`mobile` (L2/L3, RR/MM/CC, SIM) on top of a layer 1 that drives this phone's
GSM DSP the way stock does. LTE comes after GSM (owner wants both; see
memory "LTE wanted too"). Do not re-derive the GSM protocol from stock:
OsmocomBB and 3GPP have it. Only the hardware interface comes from stock.

## 0. Rules (from AGENTS.md, repeat here because they bite)

- Never write BOOT0, BOOT1 or KernelImg. Only the owner flashes, with
  `scripts/userimg-write.sh` (command in docs/18). Give them the exact line.
- Never read the ADI window `0x40600000..0x4060ffff` with gsmdspd prd32 /
  devmem: it froze the phone once.
- Test number +201029914996 only for tests the owner expects.
- Commit and push after each change; update docs/18.
- The owner wants calls; stay on the call path, keep estimates honest.

**Hazard (2026-11-14):** a `prd32 0xe0020000` (modem GPTA / frame
counter block) under Linux **froze the phone** (no network, no serial;
needs a battery pull). Do not read `0xE0020000..0xE0020FFF` from Linux,
same as the ADI window. Earlier single reads at `0xE0101xxx` and
`0xD15Exxxx` did not hang.

## 1. Where things are

| What | Where |
|---|---|
| Linux driver | `os/linux/kernel/drivers/itel/ums9117-gsmdsp.c`, sequences `ums9117-gsmdsp-seq.h` |
| Phone-side control daemon | `os/linux/rootfs/src/gsmdspd.c` (`gsmdspd -i` reads commands on stdin; see its header for the command list) |
| Upload to the phone | `scripts/phone-serial-upload.py SRC DST` (serial shell, md5 per chunk) |
| Firmware on the phone | `/sdcard/.weaveros/gsmdsp-3m.bin` (first 0x300000 bytes of `dump/backup-20261106-093440/gsmdsp.bin`, md5 a3865ebc4c3aaef67aa878b92e2c9c1d) |
| Stock decompile, searchable | `/mnt/data/agent-scratch/fulldec/`: `python3 -I tools/q.py func ADDR|NAME`, `xref`, `str TEXT`, `data ADDR` (2,313 shared names) |
| Research notes per stock source file | `fulldec/clean2/*.md` (pass 2, preferred), `fulldec/clean/*.md` (pass 1). File names are the stock C file names, e.g. `0117_t0_L1c_DSPIsr_0.md` |
| OsmocomBB checkout | `/mnt/data/agent-scratch/osmocom-bb` (Calypso L1: `src/target/firmware/layer1`) |
| NV backup (calibration items) | `dump/nv-backup/` |

### Talking to the phone

The USB network does not receive correctly yet (section 9); **use the
serial shell** `/dev/ttyACM0` (owner may need `sudo chmod 666 /dev/ttyACM0`).
Quirks, all handled by `scripts/phone-serial-upload.py` (import it as a
module, see its `cmd()`):

- Enter is `\r`. The ash prompt ends with `ESC[6n`; answer it with an
  **8-byte** reply `ESC[24;01R`, then wait ~0.3 s before typing.
- Every USB packet sent to the phone must be 0 or 1 mod 4 bytes long
  (section 9). Pad command lines with spaces.
- Run DSP experiments as one `gsmdspd -i < script` session: closing
  `/dev/gsmdsp` puts the DSP back in reset.

## 2. Proven on the phone (2026-11-13, image 13a79c98)

1. Dual-port area is at physical `0x10C00` (queue indices sane at boot).
2. `stop`, `load` (3 MB), `start 200`: ready word 2 after 1 ms, boot vector
   `0x40090040`, 3 mailbox words from the DSP (each `lo=0, hi=1`), all queue
   indices 0. The DSP also writes RF open/close times into the parameter
   block (`+1904 = 0x0133`, `+1906 = 0x0087`, `+1908 = 1`).
3. **Blocker:** 12 idle frame instructions queued (FrameInst write index 12)
   are never consumed (read index stays 0); `kick` does not help; the
   response queue stays empty. The "GSM DSP run" word (block A `+105636`) is
   still 0. Stock waits for exactly that word before it runs any frame
   (section 4).

## 3. Memory map (read from stock code; block A base proven by the boot)

Block A = `0x80100000` (stock global `0x81C3C318`; `0x81C3C31C` holds the
same base for the boot vector). Pointers are set by `sub_81476494(base)`:

| Global | Value | What |
|---|---|---|
| `0x81C3BFCC` | `0x80100000` | block A base (stock zeroes 2508 bytes here in `sub_81476420`) |
| `0x81C3BFD0` | `0x00010C00` | dual-port area (zeroed, 3584 bytes) |
| `0x81C3BFD4` | `0x8011C000` | **DSP parameter tables** (NV copies, section 5) |
| `0x81C3BFD8` | `0x8011EC90` | a word stock sets before start (`sub_8147EF06`) |
| `0x81C3BFC0` / `C4` | `0x8011F300` / `0x8011FFFE` | an area zeroed 2860 bytes |
| `0x81C3BFC8` | `0x8010D400` | |
| `0x81C3BFDC` | `0x803A8000` | block B |
| `0x81C3C314` | `0x8011A800` (mode 0) | L1c control block (2956 bytes, see section 6 caution) |
| parameter block | `0x80119670` (`base + 104048`), `0x6F8` bytes | ready word at +0 (AP writes 1, DSP answers 2) |
| "DSP run" word | `0x80119CA4` (`base + 105636` = parameter block + 1588) | u16, DSP sets non-zero when it runs |
| RF times | parameter block +1904 / +1906 (u16) | DSP writes them; stock asserts both non-zero |
| image | `0x80120000` (`base + 0x20000`); `+0x48` = `0xBB` (or `0xAA`, mode word) | |

Dual-port area (offsets from `0x10C00`):

| Offset | What | Who writes |
|---|---|---|
| `0x000` | FrameInst: 26 slots x 36 bytes | AP |
| `0x3A8` / `0x3AA` | FrameInst read index (DSP) / write index (AP) | |
| `0x3AC` | four blocks of `0xAC` (TX buffers, guess) | |
| `0x70C` | **AP->DSP command queue: 8 slots x 12 bytes** (`sub_81478EA8`) | AP |
| `0x76C` / `0x76E` | command queue read index (DSP) / write index (AP) | |
| `0x770` | RespQ: 8 slots x 12 bytes | DSP |
| `0x7D0` / `0x7D2` | RespQ read index (AP) / write index (DSP) | |
| `0xD58` / `0xD5A` | another queue, not decoded | |

Index rule for every queue: slot = (write index + 1) mod N is filled, then
the index moves. Indices are read until two reads agree (`sub_81476522`,
`sub_8147631E`) and written until they read back (`sub_81483830`).

## 4. Stock bring-up order (GSM `l1_init` @ `0x814A678E`)

1. `sm_init_ctl_block(0)` @ `0x80FEFB20`: control block at `0x8011A800`,
   zeroed 2956 bytes; `sub_81476494(0x80100000)` sets the pointers above.
2. `sub_81476420`: zero dual-port (3584), block A head (2508), `0x8011F300` (2860).
3. `sub_8147EF06`: word at `0x8011EC90` = `(old & 0xFFFC000F) + 0xA0`.
4. `sub_8147D13E`: u16 at `0x8011C000 + 11398` = 0; u32 at
   `0x8011C000 + 0x2000 + 3208` = TD cal version (global `0x81C222B0`).
5. `sub_811ECF7C`, then if `0x81C3C2C8 == 1`: `dsp_dl_start` @ `0x8119941E`:
   - first time only, `sub_80F3F6B8` fills the parameter block:
     image `+0x48` = 187 (`0xBB`), `0x80120044` = 0, `0x801B8000` = 0;
     zero 1784 bytes at `0x80119670`, then (u32 index into the block)
     `[398]` = 0, `[399]` = 0, `[443]` = TCXO/DCXO flag (NV item `0x1B1`:
     `0xFFFF` -> 1, else lookup; global `0x81C27A24` if `0x81C27A00`),
     `[445]` = 0, `[477]` = current RF band (`0x81C22064`),
     `[441]` = RF-output value (u16) | switch_on << 16 (REF_ioctl GET_RFOUTPUT,
     `sub_81118B36`), and `[0]` = 1 (ready word);
   - DSP reset/boot as the Linux driver already does (24/24 proven in emulation),
     including `0x402E006C |= 0x9620` (`sub_815B90D8(1)`).
6. Register the mailbox handlers (`sub_811ECF80(sub_8117F9A4, sub_8117F9F6)`,
   mailbox core 2).
7. `sub_810EEB6C` (`downloadparam.c`): read NV items into AP RAM:
   `0xA44` (3632 B), `2` (3736 B), `1` (1232 B), `0xA45` (436 B), and more
   (read the rest of the function).
8. `sub_8147BFA2`: **poll the run word `0x80119CA4` every tick, up to 5000**
   ("GSM DSP not Run after Mode Change!!"); then read RF open/close times;
   then clear `parameter block + 1588`.
9. `sub_80EB175A(0)`: send AP->DSP command 53 (section 5).

**What our driver does differently:** steps 3, 4, the parameter-block fill
of step 5 (only the ready word is written), and steps 7-9 are missing.

### Experiments already done (2026-11-13, do not repeat)

- Block A keeps **stock's own values from the stock boot** (stock's GSM
  `l1_init` runs before Linux takes over): `0x8011EC90` already reads
  `0xFFFC00AF` (= step 3 applied to `0xFFFFFFFF`), `0x8011EC88` read
  `0x98180001`. So a dump of block A right after a fresh boot, before any
  `stop`/`load`, shows stock's values: **do that first after the next reboot**
  (`rd ram 0x19670 0x700`, `rd ram 0x1c000 0x2000`, `rd ram 0x1ec80 0x40`).
- Parameter block filled like step 5 (`[443]`=1, `[477]`=1, `[441]`=0,
  rest 0), steps 3/4 applied, `+0x20048`=`0xBB`: run word still 0, no frames
  consumed, no responses.
- Command 53 (u32 53, params 0) written to command-queue slot 1
  (`dp 0x718`), write index `dp 0x76E` = 1, `kick`: the DSP's read index
  `dp 0x76C` stays 0, no events. **The DSP processes neither queue after its
  boot handshake.** Suspects, in order: (a) it waits for an AP answer to its
  3 boot mailbox words (`lo=0, hi=1`; look at what stock's mailbox
  core-2 handler `sub_812D9DB2` and `sub_8117F9A4` do with them); (b) its
  frame interrupt / TDMA timer is not running (find who programs it: search
  `fulldec` for writes near `0x402E00xx`/`0x4020xxxx` in `dsp_dl_start`'s
  callees `sub_812DAE50`, `sub_812DAE5C`, `sub_813EFB30`, `sub_80E67A9E`);
  (c) our `kick` reaches the wrong mailbox core/message (stock: core 0,
  message 2, `mbox_kick_core`).

### Next experiments, in order (all with `gsmdspd -i`, `wr32 ram OFF VAL` etc.)

1. Before `start`, fill the parameter block like step 5 (`ram` offsets are
   from `0x80100000`: block `0x19670`, `[443]` = `0x19670 + 4*443`). TCXO flag:
   read NV `0x1B1` from `dump/nv-backup/` (guess: 1 = TCXO). RF band: 1
   (the DSP already showed 1 at `+1908`, **guess**). RF output: 0 then try
   `0x10000`. Also do steps 3 and 4. Start, then `rd ram 0x19ca0 8` until
   non-zero.
2. If the run word stays 0: send command 53 (step 9) and the parameter
   kick (section 5, mode 0) through the AP->DSP command queue, then kick
   mailbox core 0 with message 2 (driver `KICK`).
3. When the run word is set: queue idle frames again and watch
   `dp 0x3a8` move (docs/44 "First phone tests" step 3).

## 5. AP -> DSP command queue (dual-port `0x70C`)

Writer `sub_81478EA8` (40 wrappers `sub_80EB02CA..sub_80EB112E` build the
messages). Slot layout, 12 bytes, copied from a message struct `m`:

| Slot offset | From | Meaning |
|---|---|---|
| +0 u32 | `m+0` | command number |
| +4 u16 | `m+4` | parameter 0 |
| +6 u16 | `m+6` | parameter 1 |
| +8 u16 | `m+8` | parameter 2 |
| +10 u16 | `m+10` | parameter 3 |

After the index write: mailbox kick of core 0 with message 2
(`sub_811ECF64` -> `mbox_kick_core(0, 2)`). If the queue is full or
`0x81C3BFB6 != 0x81C3BFB4`, stock parks the message in a pending list
(`sub_81478E2E`) and sets dual-port `+3536` = 1.

Which wrapper sends which command: read `sub_80EB02CA..sub_80EB112E`
(each a few lines); the struct field order on the stack is a decompiler
guess, check it in the disassembly before relying on it.

### Parameter tables: DSP asks, AP answers

DSP response **15** in RespQ carries a request index in its u16 at byte
offset 6. `sub_8147CFB4` maps it to a mode: index 0 -> mode 0, 1..16 ->
index+1, 17 -> mode 9, and calls `dsp_kick_sharedmem(mode)` @ `0x8147B9EC`,
which copies tables to `0x8011C000 + off` and answers with command 0
(`sub_80EB02CA(mode, flag, 0)`):

| Mode | Copies to `0x8011C000 +` | Source (`downloadparam.c` buffers) |
|---|---|---|
| 0, 2 | +0 (1232 B), +1232 (436 B), +1668 (696 B) | NV 1, NV `0xA45`, third buffer (`sub_810EEE34`) |
| 1 | (frees a buffer) | |
| 3, 4 | +2364 (128 B) | `sub_810EEE60` |
| 5 | +5932 (908 B), +2492 (860 B), +9564 (16 B) | |
| 6.. | more (read the rest of `0x8147B9EC`) | |

## 6. Caution: two different layer-1 families in the stock image

`L1c_*` / `l1c_*` (strings "L1C:8800g", RRC config, `l1_exp_set_umts_rat`)
is the TD-SCDMA/W style layer and uses a **different** command queue
(`l1c_push_normal_cmd` @ `0x80FEE36A`: 12 slots at control block `+0x830`,
indices `+0x8C0`/`+0x8C4`, kick core 0 message 2). The GSM layer is
`PS/layer1/glayer1` (`frameinstrutil.c`, `sharedmem_proc.c`,
`dspintisr.c`, `cellsyncinfo.c`, `mphhandle.c`, `datacnfproc.c`). Do not mix
them up; this phone needs GSM (and LTE later), not TD-SCDMA.

## 7. Frame instructions and responses (from docs/44, proven in emulation)

36 bytes, starts as zeros with `0xFF` in bytes `0x0E..0x1D`. Word 0 bits
4:0 = kind; bits 15:9 = "ask more" mark (`0x41`/`0x42`). Word 1 bits 15:9 =
frame number bits 22:16; word 2 = frame number low 16 bits (modulo
`0x297000` = 2715648). Words 7..11 for kind 11: carrier and gain per
measurement. Six extension bytes at `0x18..0x1D`. Word 17 flags.

Decoded kinds: **0 idle**, **11 power measurement (up to 6 carriers)**.
Not decoded (105 writers): `0x8148B4EA..0x8149441C` (frameinstrutil.c, ~70),
`0x80FE8E58..0x80FED7A4` (12), `0x80ED502C..0x80EF367E` (3).
Research leads already in the notes (pass 2 names):
- `l1_fi_build_rx_frame(q, sub_count, type)`: type 9 = PCH/idle, type 8 = AGCH (sub_count 5).
- `sub_8148D076(cell, frame, type, search)`: type 9 with search 5, 13 or 2;
  type 10 with search 0 is the filler; "the search frame is type 9 with search 13".
- `gfg_cell_schedule` @ `0x81002A7C` (4 enqueues of type 1 per cell),
  `gfg_pch_schedule` @ `0x81002C8C` (type 9).
- These "types" are frame-generator record types, **not necessarily** the
  5-bit DSP kind in word 0: confirm in `frameinstrutil.c` which kind each
  writes.

RespQ entry: u32 word0 (response number = low byte), four u16 parameters.
Handler `sub_8117F9F6` (`dspintisr.c`) switches on the response number
(cases 0..39); 15 = parameter request (section 5). Event codes the L1c ISR
posts (24598..24616) are in `clean2/0117_t0_L1c_DSPIsr_0.md`.

## 8. Call path: what is needed and where to look

| Step (OsmocomBB name) | Stock source to read | Notes files | State |
|---|---|---|---|
| DSP run handshake | `l1_init`, `dsp_dl_start`, `sub_8147BFA2`, `downloadparam.c` | this doc §4-5 | **blocker** |
| Power measurement (PM) | kind 11 (decoded), `mphhandle` power sweep | `0024_t0_mphhandle_1`, `0031_t0_mphhandle_8` | decoded, untested |
| FCCH/SCH sync (FB/SB) | `cellsyncinfo.c`, search frames (type 9 / search 13) | `0013_t0_cellsyncinfo_0` (only one) | **gap**: least researched |
| BCCH / CCCH read | `cellsyncinfo.c`, `gfg_*_schedule`, `datacnfproc.c` | `0017`-`0020` cellsyncinfo, `mphhandle_1/3/7/8` | partial |
| RACH / access burst | `L1c_FrameUnit`, `datacnfproc.c` | `0093`, `0094`, `0142` | partial |
| SDCCH / SACCH | `mphhandle` | | thin |
| TCH + speech | `layer1_audio*.c`, "SDCCHTCH" plot, VBC audio | `layer1_audio_0/2`, `layer1_audio_codec_0` | thin |
| Ciphering A5 | `mphhandle_0` | `0023_t0_mphhandle_0` | partial |
| RF tuning (SR3532) | `drv_rf_ic*.c`: writes via `0xE041AFB4` (`data | 0x1AC0000`), RFIC type `0x81C3D8C8`, NV 301/304 | `drv_rf_ic_*` | partial, likely done by the DSP per frame |
| SIM | `usim_drv*.c`: MMIO `0x70F00000`/`0x71000000`, clocks `0x402E10B0` | `usim_drv_*` | partial |

OsmocomBB mapping to aim for: its Calypso `layer1` (TDMA scheduler,
`l1s_pm`, `l1s_fbsb`, `l1s_nb`, `l1s_rach`, `l1s_tch`) becomes a Linux-side
scheduler that writes one FrameInst per frame and reads RespQ; `mobile`
talks to it over L1CTL (unix socket). Calypso DSP fields it uses (db_w
`d_task_md/d/u/ra`, ndb `d_fb_det`, `a_sync_demod`, `a_cd`, db_r `a_pm`,
`a_serv_demod`) are the things to find equivalents for in the FrameInst
words and RespQ parameters.

## 9. USB receive bug (affects how you talk to the phone)

Measured: the phone's RX FIFO gives a wrong **last byte** for packets whose
length is 2 or 3 mod 4 (byte reads; lengths 0/1 mod 4 are fine). It broke
the USB network (ARP never answered, ICMP checksum errors) and made serial
commands fail at random. Fix built and pushed, **not flashed**:
`ums9117-musb.c` reads such tails with one 32-bit access, switchable at
run time in `/sys/module/ums9117_musb/parameters/tail_mode` (0 bytes,
1 word, 2 half+byte). Image `/mnt/data/agent-scratch/linux/user-linux-f68a3751.bin`.
After the owner flashes it, test with packets of length 6, 7, 10, 11 in each
mode, then the network (`ping 192.168.7.2`). Also open: the phone's serial
output sometimes waits for the next input (TX interrupt missed; a 1 ms poll
was added and did not fully cure it).

## 10. Continuation audit (2026-11-13)

Serial access verified. Two captures in `work/gsm-*-capture-20261113-*.txt`
contain all 628 expected 16-byte rows (0x700 + 0x2000 + 0x40 bytes).
They are NOT fresh-boot baselines: uptime was 40 minutes before and after
plain `reboot`, which returned without restarting. Parameter ready/run
words were zero; parameter-table RAM was populated; 0x8011EC90 was
0xFFFC00AF. `sync; reboot -f` was subsequently sent; verify uptime before
calling any later capture fresh. No stop/load/start or flash was issued.

Correction to the mailbox wording above: decompiled `mbox_kick_core`
(0x812BA3F4) takes its target ID from its SECOND argument. The call
`sub_811ECF64 -> mbox_kick_core(0, 2)` builds a zero-initialized message
and passes target 2 via 0x812BA360 -> 0x816FEDAC -> 0x81525342.
The latter writes the 64-bit payload to mailbox +4, target to +0,
and trigger 1 to +12. Our `GD_MB_CORE_GSM_DSP = 2` and zero payload agree
with that decompilation. Thus “core 0, message 2” in sections 4/5 is
misleading; do not change the driver to target core 0 on that basis.
This is decompiler evidence, pending disassembly verification of the
message construction; it does not prove interrupt delivery on hardware.

### Fresh baseline and exact-parameter test (continuation)

`reboot -f` succeeded; serial re-enumerated as ttyACM1. Fresh capture
at uptime 1 minute, before any DSP stop/load/start, is preserved in
`docs/research/gsm-dsp-stock-20261113.txt` (628 rows, 10048 bytes).
Nonzero u32 parameter words within the captured 0x700 bytes:
[0]=1, [431]=0x400, [441]=0x10003, [443]=1, [447]=0x4AFF.
In particular [477] is outside that captured range, so its stock value
was NOT established by this dump. 0x8011EC88=0x98180001;
0x8011EC90=0xFFFC00AF. Parameter-table region is populated.

RAM-only experiment: stop, load the 3 MB firmware, restore all captured
0x700 parameter bytes, start 200, state/events, poll run word, stop.
Result: ready 2 after 1 ms; mailbox count 3, response count 0;
run word remained 0 for 16 polls spanning about 8 seconds. All three
queue index pairs remained zero (no frames/commands submitted).
Raw transcript: work/gsm-exact-params-20261113-155632.txt.
This rules out the captured parameter differences alone as the fix;
it does not test uncaptured parameter bytes or alternate timer setup.
DSP explicitly stopped at end. No flash or call performed.

## 11. Linux command transport added

`GSMDSP_IOC_COMMAND` (6) accepts `struct gsmdsp_command` (u32 number,
four u16 parameters). It publishes one command in the stock queue, or
returns EAGAIN when full/invalid and ENXIO when not started. It does not
kick automatically: call KICK next; retry only KICK if that returns EAGAIN.
`gsmdspd -i`: `command 35 0 0 0 0` queues decimal command 53 (hex input).
This requires the updated kernel; the currently running phone kernel
will return ENOTTY. No command was sent by this change.

Verified stock 0x81478EA8 in Unicorn against the driver's command bytes
and index. Capacity/wrap and corrupt-index refusal checked on PC.
29 stock/driver checks pass; driver W=1 and daemon ARM static builds pass.
Stop/start is serialized with command/frame submission and kicks.
These changes do not fix the DSP run handshake or implement GSM L1/L2/L3.

## 12. Further startup tests and disassembly audit (2026-11-13)

- IDA phonek2 disassembly confirms 0x812BA3F4 ignores original r0, copies
  original r1 as target and initializes all three stack words to zero.
  Core 2 / zero payload is now instruction-verified, not only decompiled.
- 0x815B903C (callee of 0x812DAE5C) only pushes, writes zero to its stack,
  and returns. It does NOT program a frame clock. Search elsewhere.
- 0x8117F9A4 reads dual-port +0xDD4 through 0x8147ECDE; conditionally calls
  0x8105D8A2 when that word and AP flag 0x81C3BE9D are nonzero, and marks
  AP byte 0x81C3C002=1. 0x80ECF1EC does not send an acknowledgement;
  disassembly shows just the AP byte store and return.
- RAM test: additionally zero head 0x80100000, 2508 bytes, and 0x8011F300,
  2860 bytes, restore captured parameter bytes, start. Still ready 2 / 1ms,
  run=0 over ~8 seconds. work/gsm-clear-regions-20261113-160426.txt.
- Parameter wrapper 0x80EB02CA instruction-verified field order:
  command=0; param0=r1 (flag), param1=r0 (mode), param2=r3,
  param3=r2. Modes 0/2 in dsp_kick_sharedmem send mode 2 after copying.
  This corrects the ambiguous parameter order in section 5.
- RAM test with the same clears/parameters and retained stock table RAM:
  publish command 0, params [0,2,0,0], index 1, kick core 2. Run still 0,
  command pair 0x00010000 (read 0/write 1), response pair 0 after 2 seconds.
  work/gsm-param-ack-20261113-160502.txt. Tables were retained, not freshly
  reconstructed from NV, so this is not a full stock table-download test.
- Each experiment explicitly stopped the DSP afterward. No flash or call.

Full image build and Linux readiness record: docs/47-linux-readiness.md.

## 13. Stock's leftover state and more startup tests (2026-11-14, network link)

The USB network works on image 5bdc8bd2: `scripts/phone-dsp.py` talks to
`gsmdspd` on TCP 4729 directly, no serial needed.

**At fresh boot the dual-port area still holds what stock's L1 did before
Linux took over** (read without stop/load/start):

- FrameInst read = write = 15; slots 14/15 are idle frames (kind 0) for
  frame numbers `0x1207`/`0x1208`: stock ran ~21 s of idle frames and the
  DSP consumed every one. Stock's frame writer `l1_fi_put` @ `0x81476854`
  does **not** kick the mailbox: the DSP takes frames on its own tick.
- Command queue (`dp 0x70C`) read = write = 5. **Stock's startup commands,
  all consumed by the DSP**, slot 1..5 (u32 number; u16 at +4, +6, +8, +10):

  | Slot | Number | +4 | +6 | +8 | +10 |
  |---|---|---|---|---|---|
  | 1 | 53 (`0x35`) | 0 | 0 | 0 | 0 |
  | 2 | 3 | 0 | `0x1F` | `0x0101` | 2 |
  | 3 | 3 | 0 | `0x1F` | `0x0101` | 2 |
  | 4 | 47 (`0x2F`) | 0 | 1 | 0 | 0 |
  | 5 | 1 | 0 | 0 | 0 | 0 |

- RespQ read 6, write 1 (wrapped), slots hold stock responses, e.g.
  number 4 (params 0, `0x41`, `0x1206`, 0) and number 6 (params `0x0F`,
  `0x1C20`, `0x1208`, 0): frame numbers appear in parameter 2.
- The stock DSP left running is **not** alive for us: an idle frame for
  `0x1209` written to slot 16 with write index 16 is never consumed.

**Block B is overwritten by our firmware load.** Block B
(`0x803A8000` = image offset `0x288000`) is where gsmdsp.bin's real
content ends; loading 3 MB fills it with the file's `0xFF` padding. Stock's
`sub_80F3F6B8` (run inside `dsp_dl_start` before the reset release) calls
`l1c_clear_td2` = **zero `0xB0AC` bytes of block B**. Our driver does not.
Block B holds the second response queue: 10 x 12 B at `+0x1C9C`, DSP write
index `+0x1D14`, AP read index `+0x1D18` (reader `sub_8147936E`, called by
the GSM ISR). The driver's `gd_hw_clear_shared` now zeroes it (2026-11-14;
`gsmdsp_driver_check.py` 29/29); takes effect with the next Linux image build.

Tests with block B zeroed before `start` (RAM only, DSP stopped after):
- run word stays 0;
- stock's five startup commands replayed (driver `COMMAND` + `KICK` each,
  `sent 5`): command read index stays 0;
- six idle frames queued: FrameInst read index stays 0; no responses.

So after `ready = 2` and its 3 doorbells, **the DSP reacts to nothing**
(doorbells, commands, frames). It behaves halted or asleep rather than
waiting for a parameter. Also checked and ruled out:
- `0x813EFB30` / `0x813EF10A` are veneers to `0x00000BC4` in on-chip RAM;
  `work/stock-iram-page.bin` shows it is `bx lr` (empty).
- The FRC timer at `0xE0006000` (`sub_8105F824`, `drv_bb_frc_wcdma.c`) is
  WCDMA's, not GSM's.
- Mode word `+0x20048`: the driver forces `0xBB` at every start; stock uses
  `0xAA` when calibration byte `0x81C27AF8` (cal NV `+1528`) is 1. Untested:
  needs a driver option.

Next suspects: the DSP's power/sleep control (`pmu_sleep 0x66`: what stock
writes there and when), what the 3 doorbells ask for (the GSM ISR's
pre-handler reads `dp+0xDD4`), and whether a DSP-side clock (26 MHz RF
reference, `[441] = 0x10003` = RF output on, value 3) must be on.

## 14. Other UMS9117 projects, and three more suspects ruled out (2026-11-14)

**Other projects on the same chip** (read 2026-11-14; nobody has calls,
SMS or data outside stock):

| Project | What it has for us |
|---|---|
| [openfeaturephone/ruio-f286](https://github.com/openfeaturephone/ruio-f286) `docs/radio.md`, [f286-bringup](https://github.com/openfeaturephone/f286-bringup) `docs/bringup-status.md`, `docs/radio-driver.md` | Ruio F286 (UMS9117), Linux ("FPLinux") on the phone. Same GSM boot as ours (AON `0x130` bit 17, `0x254` bit 0, `0x06C |= 0x9620`, `0x250 = 0x40090040`). PMU/AON map: PMU `0x038` GSM DSP power, `0x0B0` CP soft reset, `0x0C0` power state, `0x0CC` sleep (bit 17 DSP, bit 21 CM4); AON `0x004 |= 0x16BE0000` (DSP INTC and mailbox enables), `0x010 |= 0x30400`, `0x134 = 0x200`. Their **LTE** DSP stalls after release just like our GSM DSP (no VERSION reply, AP hangs ~1.1 s later); their open suspects: missing LTE calibration at `0x80678000`, CM4 not started, XDSP follow-up config (`0xE041B2F4`, `0xE041AF80`, `0xE041B328/C`, `0xE0418CF4`, `0xE0498D08`), and ECC bit-flips in their DSP images. LTE rings in on-chip RAM `0xE400..0x10BFF` (command ring `0xE400`, 8 slots; response ring `0xE478`, 12; types 5 VERSION, 0 downlink, 7 assert). Driver source (fplinux branch) is 404. |
| [lovelytingy/Nokia-2660-Emulator](https://github.com/lovelytingy/Nokia-2660-Emulator) | Unicorn emulator of the Nokia 2660's MOCOR build. The DSP is **faked**: it writes the run word (param block `+0x634`) and RF times (`+0x770`/`+0x772`) itself, i.e. the same handshake as our §4 step 8. Hints: modem GPTA / free-running counter at `0xE0020000` (counter at `+0x10`/`+0x14`, status `+0x40` bit 6), RF SPI at `0x40070000` (RF chip id at `+0x248` = `0x743`, SR3532). Firmware addresses are the Nokia build's, not ours. |
| [lovelytingy/Nokia-2660-RE](https://github.com/lovelytingy/Nokia-2660-RE) | Unsourced DSP notes (CEVA cores, partition ids). |
| [ELISTE770/nokia-3210-mod](https://github.com/ELISTE770/nokia-3210-mod), [lovelytingy/OpenFeatureOS](https://github.com/lovelytingy/OpenFeatureOS) | Nothing on the modem. |

**Ruled out on this phone:**

- **ECC-corrupted firmware** (ruio's problem): the vendor PAC's
  `GSMDSPCODE_NEMOL_DM_DSP.bin` (2 654 208 bytes, `/tmp/opencode/rt/a/`) is
  byte-identical to the first 2 654 208 bytes of our `gsmdsp.bin` dump.
- **A clock, power or interrupt enable left off**: read under Linux:
  AON `0x004 = 0x16BE0185` (all of `0x16BE0000`), `0x010 = 0x386FF`
  (has `0x30400`), `0x06C = 0x80009620`, `0x134 = 0x3E300` (has `0x200`),
  `0x244 = 0x10100` (as stock's radio-on); PMU `0x038 = 0x10501`
  (bits 25:24 clear = on), `0x0C0 = 0x0E039C07` (GSM field 9:5 = 0 = on),
  `0x0CC = 0xC0` (bit 17 clear; ruio saw stock write `0xC2`, bit 1 is the
  only difference, meaning unknown), `0x0D4 = 0x66`, `0x0B0 = 2`.
- **The `0xFF` padding past the image**: loaded only the real 2 654 208
  bytes and zeroed DSP RAM `0x2A8000..0x320000` (block B and everything up
  to the old 3 MB end), then start: ready 2 in 1 ms, run word 0, the five
  stock startup commands + kicks: command read index stays 0 (write 5), no
  events, FrameInst/RespQ indices 0. DSP stopped afterwards.

So static configuration matches a running stock phone, and stock's own
DSP also stops when stock's ARM side stops (§13). What is left is
**dynamic**: something the stock ARM does around and after the start.
Candidates, in order: (1) the parameter block / table download done in the
exact stock order with NV data (§4 steps 3, 4, 7), (2) mode word `0xAA`,
(3) PMU `0x0CC` bit 1, (4) the GPTA timing engine at `0xE0020000` (who
programs it, and does the GSM DSP need it running). A stock-side trace
(hosted build + usbdbg, or a longer Unicorn run of `l1_init` through the
first frames) is the reliable way to get (1) and (4).

Tool note: gsmdspd reads numbers as hex, so `loadtcp 4730` listens on
port `0x4730`. `scripts/phone-dsp.py` now converts the same way (it used
to connect to decimal 4730 and hang the daemon in `accept`).

### 14.1 Where our DSP stops: two boot markers (2026-11-14)

Compared stock's live DSP RAM from a fresh boot
(`work/gsm-pristine-ram-20261113.bin`, offset 0 = `0x80100000`) with the
firmware file and with our own start (`work/gsm-after-start.bin`):

| Image word | File | Our start | Stock |
|---|---|---|---|
| `+0x00..+0x10` | version text `V1GGE_Big_…` | unchanged | `0x3C 0x1C 0x20 0x09 0x5555` |
| `+0x48` mode | 0 | `0xBB` | `0xBB` (so mode `0xAA` is **ruled out**) |
| `+0x50` | 0 | **`0xA5A51111`** | `0xA5A51111` |
| `+0x54` | 0 | 0 | **`0x87654321`** |

`0xA5A51111` is written by the DSP's boot code itself: the constant and
the store to DSP word address `0x40090028` (= `0x80120050`) sit at file
offset `0x12A..0x135`, a few instructions after the entry at `0x80`.
`0x87654321` is built from halves `0x8765` / `0x4321` near file offset
`0x1008..0x1016`. **So our DSP runs its boot code, writes marker 1, sets
ready = 2, and stops before marker 2.** Whatever it waits for sits in the
code between file `0x136` and `0x1008`. That code refers to the ready
word (DSP word `0x400DC000` = `0x801B8000`) at file `0x1AE`, `0x300`,
`0x320`. Neither marker appears in the ARM kernel, so the ARM does not
poll them.

Next: decode the DSP boot code from `0x80` to `0x1060` (CEVA DSP,
16-bit words; constants are stored as plain little-endian 32-bit values
in the instruction stream, e.g. `1111 a5a5` then address `2800 0940`). A
disassembler for this core is the missing tool.

### 14.2 Hardware spinlocks, the RF stall, and the DSP core (2026-11-14)

- **The DSP never finishes RF bring-up.** On a stock boot it writes RF
  open/close times `0x0133` / `0x0087` at parameter block `+0x770`
  (`0x80119DE0`). Ours never writes them. Apart from that word and a
  counter at `0x801009E0`, block A in stock's live RAM is identical to ours
  before the start. So the configuration in DRAM is not the difference.
- Earlier probes (`work/gsm-baseband-*.jsonl`, `gsm-iram-init-*`,
  `gsm-wake-*`) already replayed stock's radio-on: HU3G power
  (`0x402B0210`, `0x402B003C`), WTL die power request (`0x60830044 |= 0x40`),
  the WTL die block (`E010102C`, `E010100C`, `E0101014`) and die clocks
  (`D15E0068`, `D15E1028`, `D15E2000`). No change.
- **Hardware spinlocks** (`spinlock_phy.c`, Linux `sprd-hwspinlock`
  layout): base `0x33000000`, clock AON `0x402E0000` bit 22, token
  `0x800 + 4x` (a read returning 0 takes it, a write of `0x55AA10C5` frees
  it), holder `0x80 + 4x` (8 = AP). GSM/RF code uses lock 31 ("INIT_FLG",
  `drv_bb_rfctrl_switch_wcdma.c`, `sub_8117EFD2` / `sub_8117F00E`).
  On the phone, all 32 locks are free, and none is held while our DSP
  runs. **Ruled out.**
- **The core is a CEVA TeakLite-4**: the image contains
  `CEVA_TL4EMUPROFILER_VERSION_STRING_1.0.0_RTL_000_DATE_15_10_12`. No
  open disassembler exists for TL4 (Teakra covers the older Teak). Decoding
  the boot code between the markers (§14.1) needs one, or the ISA worked
  out by hand from the image.

### 14.3 RF chip alive; how far our DSP gets (2026-11-14)

- **RF transceiver answers.** Replaying stock's `DRV_RF_ReadChipID`
  (`sub_8117F7A6`: AON `0x402E1004 = 0x20000`; save then set RF SPI
  `0x400700F0 = 1`, `+0x2C = 1`, `+0x30 = 5`, AON `0x402E1134 = 0x1000`;
  write `0x40070240 = reg << 16 | val` with `0x40070244 = 1`; read with
  `0x40070240 = reg << 16 | 0x80000000`, result at `0x40070248`; restore,
  `0x402E2134 = 0x1000`) on the phone, DSP stopped: reg `0x7F` = `0x0747`
  (chip id; the Nokia build shows `0x743`), reg `0x7E` = 0, reg 0 =
  `0x1400`. The RF chip has power, clock and a working bus; the controller
  is DSP-owned in normal running (`+0xF0 = 0`). **Ruled out.**
- **Our DSP initializes a lot before it stops**: ~500 areas of its RAM,
  including the same task table as stock (records with fill markers
  `0x11..0xCC` at `ram 0xA8000`). So it is not stuck in early boot.
- **What stock's DSP did and ours never did** (RAM stock wrote, ours left
  untouched):
  - the version string at `0x801B8004`, right after the ready word:
    `FM_BASE_V2_GGE_W22.23_P5 !!!SREV:NOIGG1VuB_E_dig099__315`, and the
    ready word back to 0;
  - the image header (`3C 1C 20 09 5555`, also copied to `0x801B8200`) and
    marker 2 `0x87654321`;
  - a copy of the **multi-mode common register block** (`"MULT"` …
    `"MODE"`, 0xD08 bytes, NV item 2722 per the Nokia emulator) at
    `ram 0xC33A0`. The ARM's staging copy is in block A at `ram 0x105DC`
    (present in our runs too). The DSP code refers to the destination
    (word address `0x400E19D0`, file `0x3F064`, `0x5D110`, …). The block
    holds the hardware bases the RF code needs (`g_HW_MDAR_BASE`,
    `g_HW_ADI_BASE`, spinlocks, AON share RAM, clash detect, RFTI, RF
    SPI; `nv_load_mm_common_regs` @ `0x811F9056` asserts each is non-zero).
- So our DSP stops after its task set-up and before it copies the MULT
  block, writes its version and runs RF bring-up. The wait is inside the
  DSP; its stack is in its internal memory (task record stack pointers
  `0x0150Dxxx`), not visible from the ARM.
- Writing the ready word (`0x801B8000`) to 0, 1 or 3 after the DSP set 2
  (0.9 s each, watched): no reaction, no version string, no marker 2, run
  word 0. The DSP is not polling that word for a new value.

- The modem frame counter at `0xE0020010` could not be read: the read of
  `0xE0020000` hung the phone (see the hazard at the top). Whether the
  counter runs under Linux is unknown.

### 14.4 Phone tests 2026-11-14 (image 5bdc8bd2; the phone did not get 0a27ed30)

- Same stall as before with the firmware from `/sdcard/.weaveros/gsmdsp-3m.bin`:
  ready 2 after 1 ms, marker `0xA5A51111` at image `+0x50`, nothing at `+0x54`,
  no queue movement. Block B still `0xFF` after start, which shows the running
  image is the old one (the new driver clears it). The by-hand block B clear
  (§13) already showed that clearing it does not change the stall.
- PMU `0x402B00CC = 0xC2` (stock's value, bit 1) before load and start: no
  change; the marker stays at `+0x50` for 2.5 s. After `stop` the register
  reads `0xC0` again.
- The GPTA block `0xE0020000` is read directly by stock's
  `drv_bb_frc_wcdma.c` init `0x812D29EC` (called from `0x810693FA` and
  `0x81129D64`; the latter first sets `0xE0022000+8 |= 0x1000`). The setup
  functions run before it (`0x810636FA`: `0xE00F0000`, `0xE0026000`,
  `0xE0762000`; `0x810D3C52`: `0xE0024000`; `0x815475F0`: `0xE00F2000`)
  write registers only; none is a clock enable. What enables the
  `0xE002xxxx` block for AP reads is still not found.
- **Hazard:** `prd32 0xE010102C` froze the phone (2026-11-14) on a boot
  where the radio power-on below had not run. The WTL die block and D15E
  clocks are readable only after it; earlier "safe" reads were after replays.
- Stock's full radio power-on `0x8106469A` (first call in layer-1 init
  `0x8104B65E`), run natively in Unicorn (`gsmdsp_boot_emu.py ... radioon`),
  writes in this order (`+0x1000` = set alias, `+0x2000` = clear alias):
  PMU `0xCC &= ~0x20000`; PMU clr `0xCC` `0x20000`; AON clr `0x144` `0x10`,
  `0x1`; AON set `0x144` `0x2`; AON set `0xB0` `0x1`; PMU clr `0x44`
  `0x2000000`, `0x1000000`; `0x60830044 |= 0x40`; AON `0x244 = 0x10100`;
  wait WTLCP ready (PMU `0xC4`/`0xD4`); PMU `0x210 &= ~1`;
  `0x60830044 |= 0x40`; `0xE010102C |= 0x2000000`, then `&= ~0x1000000`;
  PMU `0x210 |= 1`; `0x60830044 |= 0x80`; `0xE010100C &= ~0x1000000`;
  `0xE0101014 = 0xCC`; `0xD15E0068 = 0xDD00DD`; clr `0x60830044` `0x80`;
  `0xD15E1028 = 0x380`; `0xD15E2000 = 0x380`; clr `0x60830044` `0x80`;
  `0xD15E2000 = 0x300000`; PMU `0x3C &= ~0x2000000`; `0x404D0008 |= 0x80`.
- Live Linux values before it (5bdc8bd2): AON `0x144 = 6`, AON `0xB0 =
  0x6B870` (bit 0 clear), PMU `0x44 = 0x01010105` (bit 24 set), PMU `0x3C =
  0x02010303` (bit 25 set), PMU `0x210 = 0`, `0x60830044 = 0x800`,
  `0x404D0008 = 0x38C`. So on a Linux boot the radio is NOT powered on;
  the earlier replays were partial and in other boots. Next test: the whole
  sequence above in stock order, then load and start the DSP, in one boot.
- **Result (5bdc8bd2, `scripts/phone-radio-on.py --start`):** the full
  power-on ran without a freeze. The DSP then behaves differently: the
  `+0x50` marker appears about 1.3 s after release (was at once), and it
  sends no mailbox messages (was 3). It still stops there: nothing at
  `+0x54`, no version string, queues idle, RF times not written. So the
  radio power state matters to the DSP's start, but is not the whole
  answer. Next: the rest of stock's layer-1 init after the power-on
  (`0x8104B65E`: `0x81077F3C` NV/RF regs, `0x8117F286`, `0x810D74E4`,
  `0x810693B4` FRC/GPTA set-up, `0x8123B6F2`...), recorded in Unicorn first.
- **Stock layer-1 init recorded (2026-11-14).** `gsmdsp_boot_emu.py ... l1init`
  now answers stock's NV calls (`0x80E6B666` size, `0x80E6BCCC` read) from
  `nv.trimmed.bin` (items from offset 4: u16 id, u16 size, data padded to 4),
  runs the layer-1 NV loaders (`0x811F86E0`..`0x811F8F7A`: items `0x12E 0x132
  0x131 0x514 0x519 0x51D 0x51E 0x521 0xAA2`), then `0x8104B65E`. NV item
  `0xAA2` ("MULT".."MODE") gives the modem block bases: MDAR `0xD15C0000`,
  ADI `0x40600000`, spinlock `0x3300087C`, IRAM `0x11C00`, `0xD15CC000`,
  RF SPI `0x40070000`, `0xD15C2000`. The init reaches the GPTA start
  (`0xE0020040 = 0x20`, `0xE0020044 = 0x2100A`) and then polls the frame
  counter `0xE0020010` (frozen in Unicorn, so the run ends there). The 660
  writes from `0xE0026004` to that poll are in `src/re/data/stock-l1init-writes.json`.
- **Phone (5bdc8bd2):** `scripts/phone-radio-on.py --l1 --start` (radio
  power-on, then those 660 writes, then load and start): every write went
  through, no freeze, but the DSP still stalls at `+0x50`. Next: make the
  Unicorn frame counter tick so the init continues past the poll (MDAR
  `0xD15C0000` set-up and the DSP parameter download come after it).
- **All layer-1 init steps (2026-11-14).** With a ticking GPTA counter, I/O
  pages mapped on demand and stock's OS wrappers (`osa_exit` `0x810DFD04`,
  null callbacks) returning 0, `l1init` runs `0x8104B65E`'s 22 steps one by
  one. 7317 32-bit I/O writes (`src/re/data/stock-l1init-all-writes.json`):
  GPTA/timers (`0x810693B4`), `0xE0740000`/`0xE0748000` (`0x8123B6F2`),
  `0x60800000` (`0x816F2D98`), `0xE06xxxxx`/`0xE07xxxxx` multimode blocks
  (`0x81167ACA`, `0x81168206`, `0x81233E06`, `0x810D8A86`, `0x810D8D8E`).
  `0x8117F286` only zeroes IRAM `0x11C00..0x1240F` (already 0 on Linux).
  `0x81267DC8` and `0x8112AB7A` stop in OS code. Item `0x514`'s loader also
  asserts on `g_rf_common_init_params.has_load` (a loader not run yet).
- **Phone:** `scripts/phone-radio-on.py --l1all --start`: radio power-on plus
  all 7317 writes, no freeze, every write accepted. The DSP still stalls at
  `+0x50` (ready 2 after 4 ms, no mailbox, queues idle). So the ARM-side
  hardware set-up that layer-1 init does is not what the DSP waits for.
  Left: what stock does between ready = 2 and the first frame (the layer-1
  task's start-up commands and parameter download, OS-driven), and the
  DSP's own wait (needs TL4 decoding).
- **The modem frame timer runs under Linux (2026-11-14).** After
  `phone-radio-on.py --l1all` (radio power-on done, so `0xE0020000` is
  readable; reads before it froze the phone): `+0x10` = `0x01718C08` and does
  not move, but it is not the live counter. Stock's snapshot `0x812D2B1E`:
  `+0x40 |= 0x33`, clear bit 0; on the phone the snapshot completes once bit 1
  is cleared too (`+0x40 = 0x20`, then it reads `0x60`, bit 6 = ready). Two
  snapshots: `+0x54` `0x92A4A4E8` -> `0xA484D0DB`, `+0x5C` `0x1323` ->
  `0x131D` (bits 13:0 = what stock keeps). So the timer counts; it is not
  the reason the DSP stalls. Stock's start `0x812D2A8E(n)` (period n-1 in
  `+0x44` bits 11:0, `|0x30000`, wait, `&~0x20000 |0x2000`; caller
  `0x815F35BC`, period from the mode table `0x821E6DF0`) was also replayed
  with period 0xA: `+0x44` reads `0x4300A`.
- **CM4 (2026-11-14):** stock starts it in `init.c` `0x80F4E00C`: PMU clr
  `0xCC` `0x200000`, 8-byte copy to `0x50800000` (its boot vector), PMU clr
  `0xB0` `0x100` (reset release), AON clr `0x114` `0x10` and `0x1`. Under
  Linux: AON `0x114 = 0`, PMU `0xB0 = 2`, PMU `0xCC = 0xC0`: all in stock's
  "started" state, so the CM4 is out of reset. Whether it still runs is
  unchecked (its memory at `0x5080xxxx` has not been read from Linux; treat
  as unsafe until checked offline).
- **GSM layer-1 init `0x814A678E` (2026-11-14, Unicorn, `... l1init gsml1`).**
  Steps in order:
  1. `0x80FEFB20(0)`;
  2. `0x81476420`: memsets IRAM `0x10C00` (`0xE00`), DSP RAM `0x80100000`
     (`0x9CC`) and `0x8011F300` (`0xB2C`);
  3. `0x8147EF06` and `0x8147D13E`: small DSP RAM writes;
  4. `0x811ECF7C`: interrupt set-up, stops in Unicorn;
  5. `0x80F79CC6`: if it returns 1, the DSP start `0x8119941E`, then mode 2;
  6. ISR registration;
  7. `0x810EEB6C`: NV items `0xA44 2 1 0xA45 0xA47 0xAA3`; it asserts on an
     ADI read in Unicorn, so the calibration load reads the PMIC;
  8. `0x8147650C`;
  9. `0x8147BFA2`: asserts `assert_count<5000`, a wait on the DSP;
  10. `0x814FA25E`;
  11. `0x80EB175A`: asserts `g_mboX_inited`.

  So stock loads calibration after the DSP start. Phone test: both DSP RAM
  areas were already almost all zero; clearing them as stock does before the
  start changes nothing (stall at `+0x50`).
- Research on running stock's whole modem stack inside Linux: docs/47.
