# 44. Calls under Linux: the GSM DSP and what drives it (2026-11-13)

The owner wants voice calls in the Linux image (os/linux) by the custom
route: Linux starts the stock GSM DSP firmware itself and a GSM stack under
Linux drives it. No dual boot, no stock system underneath. This is stage 1
(how the stock kernel brings the DSP up and talks to it) and stage 2 (a Linux
driver that does the same), with the plan and size of stage 3.

Nothing here ran on the phone and nothing was written to it. Addresses are in
the phone's own kernel (`dump/hello-20261106-092734/kernel.bin`, file offset 0
= `0x80E65E00`) unless marked otherwise.

## Short answer

- **Stage 1, bring-up and transport: proven.** Where the firmware goes, the
  reset and boot-vector registers, the mailbox interrupt in both directions
  and the two queues that carry layer 1 are read from the stock code and
  **run** in Unicorn (`src/re/gsmdsp_boot_emu.py`).
- **Stage 1, the layer-1 messages themselves: only started.** The stock
  design is not "send a command, get an indication". The AP's own layer 1
  writes one *frame instruction* for **every TDMA frame** (4.615 ms) and the
  DSP executes it. 107 places in the stock kernel write frame instructions.
  Two kinds are decoded (idle frame, power measurement); cell search, BCCH,
  RACH, dedicated channels and speech are located but not decoded.
- **Stage 2, the Linux driver: written, builds, 24 PC checks pass.**
  `/dev/gsmdsp` loads the firmware, starts the DSP with the stock register
  sequence, queues frame instructions, delivers the DSP's responses and maps
  the shared memory. Its register sequences are compared write for write with
  the stock code (`src/re/gsmdsp_driver_check.py`).
- **Stage 3 is the big one and cannot be proven on the PC.** It needs a new
  layer-1 control for this DSP (the part OsmocomBB calls "layer 1" and gets
  from its own Calypso firmware), a SIM card driver, the voice path, and then
  OsmocomBB's `mobile` on top. My estimate is three to six months with the
  phone on the desk. The DSP firmware (CEVA TeakLite-4 code) cannot be
  emulated here, so every decoded message needs a phone test.
- **Real time:** the stock deadline is one to three TDMA frames (4.6 to
  14 ms), the work per frame is a few hundred instructions. That belongs in
  the driver's interrupt handler, not in a user program. PREEMPT_RT is not
  needed and cannot be selected on ARMv7 in mainline 6.12.

| Finding | State |
|---|---|
| Firmware load address and size | proven (stock loader emulated) |
| Reset, boot vector, boot enable | proven (emulated) |
| "DSP is ready" handshake | proven (emulated) |
| Mailbox registers, core number, interrupts | proven (emulated) |
| FrameInst and RespQ queues | proven (stock writer and reader emulated) |
| Frame instruction: header, idle, power measurement | proven for the fields named below |
| Response numbers 0 to 0x26 | handler addresses proven, meanings not decoded |
| Dual-port area is at physical `0x10C00` | **assumed** (stock uses that virtual address; see below) |
| Clock and power domain set-up | **not needed while stock boots first**; registers stock reads are known, the set-up code is not traced |
| `AON_APB+0x6C \|= 0x9620` | copied from stock, meaning unknown |
| Cell search, BCCH, RACH, SDCCH, TCH messages | **not decoded** |
| Speech path | buffers located, format guessed |
| Anything on the phone | **not tested** |

## The parts

```
        AP (Cortex-A7)                         GSM DSP (CEVA TeakLite-4)
  layer 2/3  RR MM CC SMS
  layer 1 control (frame engine)
        |   FrameInst queue  26 x 36 bytes  ------------>  executes one per frame
        |   RespQ             8 x 12 bytes  <------------  results, "ask more"
        |   shared blocks A and B (parameters, received blocks, voice PCM)
        |   mailbox core 2: interrupt each way
        v
  AON APB: reset, boot vector, boot enable
```

- `gsmdsp.bin` (`dump/backup-20261106-093440`, 3.2 MB) starts with the text
  `V1GGE_Bugid__990513_` and `versionTD1.0001`; file offset `0x138728` holds
  `CEVA_TL4EMUPROFILER_VERSION_STRING_1.0.0_RTL_000_DATE_15_10_12`. It is
  CEVA TeakLite-4 code and data. Code starts at file offset `0x80`; data runs
  to `0x285FF8`.
- The DSP counts 16-bit words: stock writes *byte address / 2* into the boot
  vector register.
- GSM layers 2 and 3 and the layer-1 control are AP code in the stock kernel
  (`PS/layer1/glayer1/source/c/frameinstrutil.c`, `sharedmem_proc.c`,
  `dspintisr.c`, `layer1_dsp_download.c`, `frame_eng_MCU.c`: names from the
  stock assert strings).

## Loading (proven)

`init.c` function `0x80F4E04E`, called from the start-up at `0x80F4E636`,
reads three partitions whole, from sector 0, with no header parsing:

| Partition (stock name) | Goes to | Bytes | Getter |
|---|---|---|---|
| `BML CM4 Code  Download Partition` | `0x80020000` | `0xD4000` | `0x810105E0`, `0x810105E4` |
| `BML GSM DSP Code Partition` | `0x80120000` | `0x300000` | `0x810105EA`, `0x810105EE` |
| `BML LTE DSP Code Partition` | `0x80468000` | `0x49E000` | `0x810105F4`, `0x810105F8` |

Emulated: the BML open, info and read calls (`0x816CB36C`, `0x816CBB96`,
`0x816CB47A`) are stand-ins that print their arguments. A failed read ends in
"Please download g_dsp image again" (`0x80F4E4CA`).

So the file is the memory image: file offset *x* is at `0x80120000 + x`.

## The DSP's memory (proven)

`0x80FEDDD8` sets the layer-1 base pointers from the HAL getters
`0x815B8FBC..0x815B8FDE`, and `0x81476494` (`sharedmem_proc.c`) builds the
pointer table at `0x81C3BFA8`. Emulated result:

| Table word | Value | What |
|---|---|---|
| +0x24 | `0x80100000` | shared block A (0x20000 bytes below the image) |
| +0x28 | `0x00010C00` | dual-port area: FrameInst, RespQ and more (`0xE00` bytes used, `0x81476420` zeroes them) |
| +0x2C | `0x8011C000` | in block A |
| +0x30 | `0x8011EC90` | in block A |
| +0x18, +0x1C, +0x20 | `0x8011F300`, `0x8011FFFE`, `0x8010D400` | in block A |
| +0x34 | `0x803A8000` | shared block B (after the image's data) |

```
0x00010C00  dual-port area (chip internal RAM)   GSM: 0x1000 bytes
0x80100000  shared block A                       0x20000
0x80120000  gsmdsp.bin                           header 0x00, code 0x80 ...
0x803A8000  shared block B                       voice rings and more
0x80420000  end of the GSM DSP's 3 MB + 128 KB
0x80468000  ltedsp.bin
```

**The dual-port address is the one open point.** Stock uses the pointer
`0x10C00` directly. The stock kernel runs with the MMU on, and its page
tables were not read, so "virtual `0x10C00` is physical `0x10C00`" is an
assumption. It is a reasonable one: the boot ROM loads FDL1 to `0x6200` with
the MMU off, so there is RAM at physical 0, and the LTE layer 1 names the
neighbouring area by number in its asserts (`0x0000e400`, 10 KB). The first
phone test settles it (below). The address is a device-tree property.

## Starting the DSP (proven, emulated)

HAL functions, all on the AON APB block `0x402E0000`:

| Function | Register | Does |
|---|---|---|
| `0x815B9004(on)` | `+0x130` bit 17 | GSM DSP reset (1 = held) |
| `0x815B9072(on)` | `+0x254` bit 0 | GSM DSP boot enable |
| `0x815B9062(v)` | `+0x250` | GSM DSP boot vector, in DSP words |
| `0x815B90D8(1)` | `+0x6C` | OR `0x9620` (meaning unknown) |
| `0x815B901E`, `0x815B908C`, `0x815B906A` | `+0x130` bit 16, `+0x24C`, `+0x248` | the same three for the LTE DSP |

First start, `layer1_dsp_download.c` `0x8119941E`, as emulated:

```
0x402E0130 |= 0x20000        hold reset
0x402E0254 &= ~1             boot enable off
0x402E0130 |= 0x20000        (again)
0x402E006C |= 0x9620
0x402E0250  = 0x40090040     (0x80100000 + 0x20080) >> 1 = image offset 0x80
            (100 empty loops)
0x402E0254 |= 1              boot enable on
0x402E0130 &= ~0x20000       release
```

Restart, `0x80F3F8A8`: the same without the second reset write and the
`+0x6C` write, and before it the AP writes **1 into the ready word**.
`0x80F3F828` then polls that word every millisecond, up to 200 times, until
the DSP has written **2**.

The stock layer 1 has a mode word (`0x81C277AC`, getter `0x80FC1BCE`, values
0, 1, 2 set from 42 places). It picks one of two restarts:

| Mode | Ready word | Boot vector | Note |
|---|---|---|---|
| 0 | `0x801B8000` (image offset `0x98000`, zero in the file) | `0x40090040` (image offset `0x80`) | the one the driver uses |
| 1 | `0x80120044` (image header), and `0x80120048 = 0xBB` | `0x401DD800` (byte address `0x803BB000`) | the image is zero there: code must be put there first; not traced |

Mode 1 is not understood. `0x803BB000` is past the end of the file's data and
inside the DSP's RAM, so something else fills it (a second image, or the DSP
saving its own state for a wake-up). Which mode an ordinary GSM call uses is
**not known**; the cold start `0x8119941E` uses the mode-0 vector.

`0x80F3F6B8` prepares the shared memory before the first start: it zeroes
both ready words, writes `0xBB` to `0x80120048`, zeroes `0x6F8` bytes at
`0x80119670` and fills a few words of that block from calls the emulation
stubs (NV and board options). Those values are **not known**.

Power: `DRV_WTLCP_Is_PowerOn_Ready` `0x8106408C` waits for PMU
`0x402B00C4` bits 4:0 = 0 and `0x402B00D4` bits 7:4 = 6, and when the
state reads 7 it clears bits 25 and 24 of `0x402B0044` and sets bit 6 of
`0x60830044`. The Linux image is started by the stock boot chain (docs/40),
which has already powered the radio subsystem and started the DSPs, so the
driver only reads these two registers. The code that powers the subsystem
from cold was not traced.

## Interrupts: the mailbox (proven, emulated)

`mbox_phy.c` drives the block Linux knows as `sprd-mailbox`: inbox (AP to
others) `0x400A0000`, outbox (others to AP) `0x400A8000`. Registers: ID 0,
MSG_LO 4, MSG_HI 8, TRIGGER 0xC, FIFO_RST 0x10, FIFO_STS 0x14, IRQ_STS 0x18,
IRQ_MSK 0x1C, FIFO_DEPTH 0x24.

| Step | Stock | Writes |
|---|---|---|
| Set-up | `0x815252C2` | `0x402E1004 = 0x200000` (mailbox clock), outbox FIFO_RST 0, inbox mask `0xFFFFFFFC`, outbox mask `0xFFFFFFFE` |
| Interrupts | same | 68 -> `0x81525024` (inbox), 69 -> `0x81525194` (outbox). docs/40 lists 69 as SPI `MBOX_TAR_AP` |
| Handler for the GSM DSP | `0x811ECF80` -> `0x812BA378(2, 0, isr, hisr)` | core **2**; `0x8117F9A5` and `0x8117F9F7` (`dspintisr.c`). The LTE DSP is core 3 (`0x8167FE36`) |
| Interrupt the GSM DSP | `0x811ECF64` -> `0x81525342` | read inbox FIFO_STS; MSG_LO 0, MSG_HI 0, ID 2, TRIGGER 1 |
| Outbox interrupt | `0x81525194` | count from FIFO_STS (write position bits 23:16, read position 31:24, full bit 2); per message read MSG_LO, MSG_HI, ID & 7, write TRIGGER 1; then IRQ_STS = (status & 0xFF00) \| 1 |
| Inbox interrupt | `0x81525024` | FIFO_RST = status & 0xFFFF00, mask, IRQ_STS 1 |

The message is always zero: the mailbox only wakes the other side, the
content is in the queues.

## The queues (proven, emulated)

Both live in the dual-port area. The words the other side also writes are read
until two reads agree (`0x8147631E`) and written until they read back
(`0x81483830`).

**FrameInst, AP to DSP.** 26 slots of 36 bytes at offset 0; the DSP's read
index at `0x3A8`, the AP's write index at `0x3AA`. Writer `0x81476854`: slot
(write index + 1) mod 26 is filled, then the index moves; a full queue is the
assert "FrameInst full!". One slot stays free, so 25 frames (115 ms) fit.

**RespQ, DSP to AP.** 8 slots of 12 bytes at `0x770`; the AP's read index
at `0x7D0`, the DSP's write index at `0x7D2`. Reader `0x814792E2`: a
32-bit word (the response number is its low byte) and four 16-bit parameters.

Other areas located and not decoded: four blocks of `0xAC` bytes at `0x3AC`
(cleared by `0x8147C3AC`; "L1 write TXbuffer full" is next to them), a queue
with indices at `0xD58`/`0xD5A`, a second response queue of 10 x 12 bytes in
block B (indices `+0x1D14`, `+0x1D18`, reader `0x8147936E`), the audio command
queue ("AudCmdQ").

### Frame instructions

`frameinstrutil.c` `0x8148B400` starts every instruction: 36 zero bytes, then
`0xFF` in bytes `0x0E..0x1D`.

| Word (offset) | Bits | Meaning | Evidence |
|---|---|---|---|
| 0 (0x00) | 4:0 | kind ("rf_op", below 32) | `0x8148B49C`, assert "L1:write rf_op" |
| 0 | 15:9 | "ask more" mark: `0x41` (`0x8200`) or `0x42` (`0x8400`) | `0x81477FC4`, `0x8147684A` |
| 1 (0x02) | 15:9 | frame number, bits 22:16 | `0x8148B4AA` |
| 2 (0x04) | 15:0 | frame number, low half (counts modulo `0x297000`, the GSM hyperframe) | `0x8148B4B8`, `0x8148B4F4` |
| 7..11 (0x0E..0x16) | 9:0, 15:10 | kind 11: carrier (ARFCN index) and gain index for a measurement; unused = `0xFFFF` | `0x8148B57A..0x8148B61E` |
| 12..14 (0x18..0x1C) | | six "extension" bytes copied over the instruction by the writer | `0x81476900` |
| 17 (0x22) | 2, 3, 5, 6, 14 | flags | `0x8148B596`, `0x8148B4DA` |

Kinds seen: **0 = idle frame**, **11 = power measurement** of up to six
carriers. Emulated: `0x8148B44E` with three carriers (62, 75, 99) at frame
`0x12345` writes

```
000b 0200 2345 0000 0000 0000 0000 503e 544b 5863 ffff ffff ffff ffff ffff 0000 0000 0000
```

The other kinds are in the 105 remaining callers of `0x81476854`:
`0x8148B4EA..0x8149441C` (`frameinstrutil.c`, about 70), `0x80FE8E58..0x80FED7A4`
(12) and `0x80ED502C..0x80EF367E` (3). The stock strings name what they plot
(`AGCH_CHAN_RXTAG`, `BCCH_CHAN_RXTAG`, `PCH_CHAN_RXTAG`, `SDCCHTCH`, "search
number", "sleep count", "wrong dch type for CBCH"). **None of these is
decoded yet.** That is the bulk of stage 3.

### Responses

`dspintisr.c` `0x8117F9F6` runs after each mailbox interrupt from core 2. It
reads RespQ until empty and switches on the number (table at `0x8117FA44`,
39 entries). Most cases only pack the four parameters into a signal for the
layer-1 task (task `0x5D`).

| Number | Handler | Signal to layer 1 | Note |
|---|---|---|---|
| 0 | `0x8117FF74` | | |
| 1, 2, 3 | `0x8117FFD0`, `0x81180070`, `0x811800D2` | `0x394`, `0x395`, `0x396` | |
| 4 | `0x8117FA92` | parameter 1 is a bit mask: bit 1 `0x398`, bit 2 `0x399`, bit 3 `0x39A`, bit 4 `0x39B`, bit 5 `0x39C`; bit 0 calls `0x814A60D4` | the per-frame status |
| 5 | `0x81180150` | `0x39D` | |
| 6 | `0x811801B6` | | ends in an assert: a DSP fault report |
| 7, 8, 9, 10 | `0x811801F0`, `0x811802C4`, `0x811803EC`, `0x81180358` | `0x39F`, `0x3A0`, `0x3A2`, `0x3A1` | |
| 11, 12 | `0x8118030C`, `0x811804DE` | `0x3A5`, `0x3A4` | |
| 13, 14, 15, 17, 19 | `0x81180458`, `0x811804D6`, `0x81180450`, `0x81180470`, `0x81180546` | (direct calls) | |
| 25, 26 | `0x81180476`, `0x8118054C` | `0x3A3`; several | |
| 32..38 | `0x811806BE`, `0x811806A4`, `0x8117FFB8`, `0x811806C4`, `0x81180540`, `0x81180696`, `0x811806C4` | `0x3A6..0x3B3` in 35 and 38 | |

What each number means (synchronisation found, block received, measurement
done, ask more) is **not decoded**; the handlers are the place to read it.

### Speech (located, not decoded)

- The DSP runs the speech codec. PCM crosses in shared block B:
  `sharedmem_proc.c` `0x8147C31C` copies up to 320 words ("vocie count is
  too great", `VOICECALLBUF_LENGTH`) into one of 7 buffers of `0x500` bytes
  at block B `+0x45B4`, write index at `+0x1D9E`; more rings of `0x500` at
  `+0x2CB4` and `+0x36B4`, indices `+0x1D9C..+0x1DA6`.
- The AP side is `layer1_audio.c` and `voice_process.c` (uplink and downlink
  processing, traces "L1:CmdVoiceUL", "L1:CmdVoiceDL" near `0x80EB0FF0`), and
  the audio command queue to the DSP.
- From there the samples go through the VBC and the SC2720 codec, which is
  what docs/42 and `ums9117-audio.c` drive. That driver has loudspeaker
  playback only: a call also needs capture and the earpiece route.
- Direction of each ring, sample rate and the commands that open the voice
  path are **guesses** until the code is read or the phone shows them.

## Real time: what has a deadline (measured in the stock code)

| Question | Answer | Evidence |
|---|---|---|
| Who does the per-frame work in stock? | A normal RTOS task. The mailbox interrupt (`0x81525194`) only empties the outbox; `dspintisr.c` reads RespQ and posts signals; the layer-1 task plots. | `0x8117FAFE`: signal sent with `0x8151AD70(sig, 0x5D)` |
| How far ahead is the queue filled? | In batches. After a batch the AP marks an earlier instruction "ask more": 3 before the end when 5 or more are pending, 2 before when 4 are pending (or a mode flag is set), 1 before when 2 or 3 are pending. | `0x81477ED0..0x81477FCE` |
| So the deadline is | **1 to 3 TDMA frames: 4.6 to 13.8 ms** from the DSP's interrupt to the new instructions being in the queue. Never less than one frame: the queue must not run dry. | same; margin assert `available_size >= ASK_MORE_FRAME_MARGIN` (2) at `0x81476580` |
| What happens on a miss? | Stock treats it as fatal: "L1:dsp overrun %d, %d ms" is an assert (`0x80EEC5DC`), as are "over run!distance" and "FrameInst full!". | strings |
| How long is the work? | Plot one measurement frame and queue it: **214 instructions**. Idle frame: 158. Read one response: 84. Outbox interrupt with one message: 131. Interrupt the DSP: 97. | instruction counts in `gsmdsp_boot_emu.py` (stand-ins for trace calls return at once) |
| Per frame in a call | not measured: the TCH plot functions are not decoded. The channel coding and the speech codec are in the DSP, so the AP's share stays "fill 36 bytes, move a few blocks". | |

A Cortex-A7 runs the measured paths in a few microseconds. The cost is not
the work, it is being on time for it.

### Where the layer-1 control should run

- **In the driver's hard interrupt handler** (the outbox interrupt, SPI 69).
  Linux hard-IRQ latency on this single core is bounded by the longest
  section with interrupts off. The LCD push runs in a thread; the other itel
  drivers were not audited for long interrupts-off sections, so the real
  figure has to be measured on the phone (the driver time-stamps every
  response for that). Well under a millisecond is the expectation against a
  4.6 ms budget. This needs no
  kernel option.
- **Not in a user program for the frame work.** A `SCHED_FIFO` process on the
  current `PREEMPT_NONE` kernel can be held off for as long as any system
  call or driver thread runs without a scheduling point. On 64 MB with one
  core, several milliseconds are normal and the stock code treats one miss as
  fatal.
- **Not FIQ.** Nothing measured needs it, and it would need secure-side GIC
  set-up that neither stock nor Linux does here (docs/40: no IGROUPR writes).
- **Split:** the driver gets a small frame engine: a table of "what to plot
  for the next N frames" that user space programs (camp on this carrier, read
  this block, send this burst at frame X, run this channel), the handler
  plots from it, moves received blocks and measurements into the event queue,
  and keeps the DSP's timing. Layers 2 and 3 stay in user space, where
  latencies of tens of milliseconds are fine (LAPDm T200 is about a second;
  the tightest is the SACCH block every 480 ms).
- The driver today has the pieces for it and no engine yet: it empties
  RespQ in the interrupt handler, time-stamps each response and has an atomic
  "queue these instructions" call. The engine can only be written when the
  frame kinds are decoded.

### PREEMPT_RT

- **Not selectable.** `PREEMPT_RT` depends on `ARCH_SUPPORTS_RT`
  (`kernel/Kconfig.preempt`), and in Linux 6.12.16 `arch/arm/Kconfig` does not
  select it (arm64 does). ARMv7 needs the out-of-tree `6.12-rt` patch set.
- **Not needed** if the frame work is in the hard interrupt handler, which is
  outside what PREEMPT_RT improves. It would help only the user-space design
  rejected above.
- **Size:** not measured for RT (the patch set was not applied). As a nearby
  number, the same tree with `CONFIG_PREEMPT=y` (full preemption, mainline) is
  in "Built and checked" below.

## The Linux driver (stage 2)

`os/linux/kernel/drivers/itel/ums9117-gsmdsp.c`, `CONFIG_ITEL_UMS9117_GSMDSP`,
device-tree node `gsmdsp@80100000`. Interface in `ums9117-gsmdsp.h`:

| Call | Does | Stock equivalent |
|---|---|---|
| `ioctl STOP` | reset held, boot enable off, mailbox interrupts off | first two writes of `0x8119941E` |
| `pwrite()` | firmware bytes to `0x80120000 + offset`, refused unless the reset is held | loader `0x80F4E04E` |
| `ioctl START` | clears the handshake words and the queues, mailbox set-up, start sequence, waits for the ready word | `0x80F3F6B8`, `0x81476420`, `0x815252C2`, `0x8119941E` or `0x80F3F8A8`, `0x80F3F828` |
| `ioctl FRAMES` | queues 1..24 instructions with interrupts off | `0x81476854` |
| `ioctl KICK` | mailbox message 0 to core 2 | `0x811ECF64` |
| `read()`, `poll()` | responses (RespQ emptied in the interrupt handler, each with a time stamp) | `0x81525194`, `0x814792E2` |
| `mmap()` | offset 0: the DSP's RAM (blocks A, B, image); offset `0x01000000`: the dual-port pages; both uncached | |
| `ioctl STATUS`, sysfs `state` | registers, ready word, queue indices, counters | |

Choices that are mine, not stock's:

- **The driver does nothing until a program asks.** After the hand-off the
  stock DSPs are still running with nobody feeding them (docs/40). `STOP` is
  the first thing a user program does.
- The firmware comes from user space (3 MB does not fit in the 1.8 MB left in
  the UserImg): copy `gsmdsp.bin` to the SD card once. The copy stock left
  at `0x80120000` is not reused because the DSP has run on it and changed
  its data.
- The first start writes the ready word like the stock restart does, so one
  wait works for both.
- The DSP memory is mapped uncached, because the DSP reads it behind the
  AP's caches. Whether stock maps it cached is not known.
- When the device is closed the DSP goes back into reset.
- A refused mailbox send returns `EAGAIN` (stock queues it in software).
- It does **not** fill the `0x6F8`-byte parameter block at `0x80119670`, the
  RF calibration, or anything else in the shared blocks: user space can
  through `mmap`, once the contents are known.

### Built and checked

| Check | Result |
|---|---|
| `kbuild.sh` (own tree `linux-6.12.16-gsm`, own out dir, `W=1`) | builds; no warning from `drivers/itel`; zImage 1 650 944 bytes after the merge with the LCD changes (the driver adds about 2.6 KB compressed) |
| Same tree with `CONFIG_PREEMPT=y` | zImage 1 696 224 bytes: **+45.8 KB** compressed, vmlinux text +192 KB. PREEMPT_RT would cost at least this (it builds on full preemption) |
| `src/re/gsmdsp_boot_emu.py` | stock loader, pointer set-up, start, restart (both modes), ready wait, mailbox set-up, both mailbox interrupts, interrupt to the DSP, LTE DSP start, power check, frame plot, response read: all run without a stock assert |
| `src/re/gsmdsp_driver_check.py` | **24 of 24**: the driver's sequence file (`ums9117-gsmdsp-seq.h`, compiled for the PC) against the stock code: cold start (7 writes), restart (6), stop, handshake words, mailbox set-up, interrupt to the DSP, both mailbox interrupts, frame instructions byte for byte in the stock slots, queue-full, response read, addresses in the device tree |

What the checks do **not** cover: the Linux glue (file operations, `mmap`,
interrupt registration) has only been compiled; the DSP itself is not
emulated, so "the DSP answers 2" and "the DSP executes an instruction" are
untested.

## Remote control from the PC: gsmdspd

The driver resets the DSP when `/dev/gsmdsp` is closed, so the image runs a
daemon, `gsmdspd` (`os/linux/rootfs/src/gsmdspd.c`), that holds it open and
takes one command per line on TCP port 4729 over the USB network
(`nc 192.168.7.2 4729`, or `scripts/phone-dsp.py` on the PC). Commands:
`state stop load loadtcp start kick frame events rd rd32 wr8/16/32 wrbytes
fill watch` on the DSP RAM (`ram`) and the dual-port area (`dp`), and
`prd32 pwr32 psave` on physical memory through `/dev/mem`
(`CONFIG_DEVMEM`, strict: registers and memory outside Linux's RAM only).
The ADI window `0x40600000..0x4060ffff` is refused: reading it froze the
phone once. Example, firmware streamed from the PC without a copy in RAM:

    scripts/phone-dsp.py --fw dump/backup-20261106-093440/gsmdsp.bin \
        state stop "loadtcp 4730" "start 200" state "events 16 500"

## First phone tests (owner; read-only first)

1. Boot the Linux image, `cat /sys/devices/platform/*gsmdsp*/state` without
   opening the device. Expected: reset released, vector `0x40090040` (or
   `0x401dd800`, which would mean stock was in mode 1), power state 0. The
   FrameInst and RespQ indices must be below 26 and 8. **If they are
   garbage, the dual-port area is not at physical `0x10C00`.**
2. `STOP`, write `gsmdsp.bin`, `START` with a 200 ms wait. Expected: ready
   word 2 within a few milliseconds, then responses from the DSP on `read()`.
   If the ready word stays 1: the unknown parameter block or mode matters.
3. Queue idle frames (kind 0) with rising frame numbers and watch the read
   index move and the responses arrive every frame.

Each step is safe to repeat; a power cycle restores everything (nothing is
written to flash).

## Phone results (2026-11-13, image 13a79c98, over the serial shell)

Firmware sent with `scripts/phone-serial-upload.py` (first 0x300000 bytes of
gsmdsp.bin, gzip, md5 checked) to `/sdcard/.weaveros/gsmdsp-3m.bin`.

1. Read-only state at boot: reset released, vector `0x18000200` (neither
   expected value: stock's boot chain left the DSP in another mode), power 0,
   FrameInst in/out 15/15, RespQ in/out 1/6. The indices are sane, so the
   dual-port area **is** at physical `0x10C00`.
2. `stop`, `load` (3145728 bytes), `start 200`: **ready word 2 after 1 ms**,
   vector `0x40090040`, 3 mailbox words from the DSP, all queue indices 0.
   One mailbox event (`p=0001`). **The GSM DSP boots under Linux.**
3. Not yet done: idle frames and the response queue.


## Stage 3: plan and size

| Part | What | Size | Can be proven on the PC? |
|---|---|---|---|
| 3a | Decode the frame kinds and responses for: carrier scan, FCCH/SCH search, BCCH read, paging, RACH, AGCH, SDCCH, TCH/F with SACCH, timing advance, power control, frequency correction, handover | large: about 100 stock functions to read, each to confirm on the phone | no |
| 3b | Parameter and RF calibration blocks the stock AP writes before and after the start (`0x80119670`, `0x8011C000`, NV items) | medium | partly (stock code can be emulated with the phone's NV) |
| 3c | Frame engine in the driver (see "Real time") | medium once 3a exists | logic yes, timing no |
| 3d | L1CTL adapter: OsmocomBB's layer23 speaks L1CTL (FBSB, CCCH mode, RACH, DM establish, DATA, TRAFFIC) to its layer 1; ours answers from the frame engine | medium | yes, against OsmocomBB's virtual tools |
| 3e | OsmocomBB `mobile` (LAPDm, RR, MM, CC, SMS, SIM application) built static for armhf with libosmocore | small to medium; a few MB on the SD card | yes |
| 3f | **SIM card driver.** `mobile` needs APDUs to the SIM; nothing in the Linux image talks to the SIM controller yet | medium, a new piece of reverse engineering | no |
| 3g | Voice: PCM rings in block B, the audio commands, microphone capture and the earpiece in `ums9117-audio.c` | medium | no |
| 3h | Ciphering: where A5 runs and how Kc reaches it | unknown | no |
| 3i | GUI: a small daemon owns `/dev/gsmdsp` and `mobile`, and offers a socket; `os/linux/gui` `LinuxPhone` (`impl Platform`) maps dial, answer, hang up, DTMF, incoming call, send and receive SMS, signal and operator onto it. `mobile` already has these as MNCC and VTY commands | small | yes |

Order: 3a for "camp on a cell" first (scan, FCCH/SCH, BCCH), because it needs
no SIM and no transmission, and shows whether the route works at all. Then
3b, 3c, 3d and 3e give a location update, which needs 3f. Calls need 3g.

**Size, honestly:** the stock AP-side layer 1 that 3a to 3c replace is
hundreds of kilobytes of code. With the phone in the loop I estimate three to
six months of work for a call, and the first milestone (BCCH of a real cell
decoded under Linux) in three to five weeks. None of it was started in this
session beyond the driver and the two decoded frame kinds: starting 3d or 3e
before 3a has shown a synchronised cell would be building on a guess.

**Risks that could stop the route:**

- The DSP may refuse to run without parameter blocks we cannot reconstruct
  (test 2 answers this early).
- Mode 1 and the code at `0x803BB000` may be needed for normal operation.
- Transmitting with wrong RF calibration is a real hazard: no transmit test
  before the calibration path (3b) is understood.
- The LTE DSP and the CM4 keep running from the stock boot; whether the GSM
  DSP depends on them (shared RF, clocks) is not known.

## Mobile data on the same route (note only)

- **GPRS/EDGE** uses the same DSP and queues (the stock strings
  "WriteTxGprsBuffer", "tbf_params_ptr"), with multi-slot frame kinds on top
  of 3a, and then RLC/MAC, LLC, SNDCP and GMM/SM above. OsmocomBB's GPRS side
  is experimental. Expect it to cost as much again as voice.
- **LTE** is a different DSP: `ltedsp.bin` at `0x80468000`, boot vector
  `0x402E0248` (`0x40234200` = image offset `0x400`), boot enable `+0x24C`,
  reset bit 16, mailbox core 3, queues at dual-port `0xE400` (asserts name
  `LTE_ADX_L3_CMD_QUEUE_T`, `LTE_ADX_L2_CMD_QUEUE_T`,
  `LTE_ADX_DSP_RESP_QUEUE_T`), start at `0x8167FE36`. It would need a
  complete LTE stack (PHY control, MAC, RLC, PDCP, RRC, NAS). That is not a
  realistic project here.

## Files

| File | What |
|---|---|
| `os/linux/kernel/drivers/itel/ums9117-gsmdsp.c` | the driver |
| `os/linux/kernel/drivers/itel/ums9117-gsmdsp-seq.h` | its register sequences, shared with the PC check |
| `os/linux/kernel/drivers/itel/ums9117-gsmdsp.h` | ioctl and layout header for user space |
| `os/linux/kernel/it9220.dts`, `itel.config`, `drivers/itel/Kconfig`, `Makefile` | node `gsmdsp@80100000`, `CONFIG_ITEL_UMS9117_GSMDSP=y` |
| `src/re/gsmdsp_boot_emu.py` | the stock bring-up in Unicorn |
| `src/re/gsmdsp_driver_check.py`, `gsmdsp_driver_check.c` | driver against stock |

```sh
nix develop .#kernel -c python3 src/re/gsmdsp_boot_emu.py dump/hello-20261106-092734/kernel.bin
nix develop .#kernel -c python3 src/re/gsmdsp_driver_check.py dump/hello-20261106-092734/kernel.bin
```
