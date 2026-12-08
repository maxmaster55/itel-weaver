# GSM DSP

The GSM DSP under Linux: what drives it, and the hardware interface spec.

## Contents

- [Calls under Linux: the GSM DSP and what drives it (2026-11-13)](#44-linux-gsm)
- [GSM DSP hardware interface: spec and hand-off (Linux calls)](#46-gsm-dsp-spec)

<a id="44-linux-gsm"></a>

## Calls under Linux: the GSM DSP and what drives it (2026-11-13)

The owner wants voice calls in the Linux image (os/linux) by the custom
route: Linux starts the stock GSM DSP firmware itself and a GSM stack under
Linux drives it. No dual boot, no stock system underneath. This is stage 1
(how the stock kernel brings the DSP up and talks to it) and stage 2 (a Linux
driver that does the same), with the plan and size of stage 3.

Nothing here ran on the phone and nothing was written to it. Addresses are in
the phone's own kernel (`dump/hello-20261106-092734/kernel.bin`, file offset 0
= `0x80E65E00`) unless marked otherwise.

### Short answer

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

### The parts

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

### Loading (proven)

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

### The DSP's memory (proven)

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

### Starting the DSP (proven, emulated)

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
`0x60830044`. The Linux image is started by the stock boot chain (docs/linux.md),
which has already powered the radio subsystem and started the DSPs, so the
driver only reads these two registers. The code that powers the subsystem
from cold was not traced.

### Interrupts: the mailbox (proven, emulated)

`mbox_phy.c` drives the block Linux knows as `sprd-mailbox`: inbox (AP to
others) `0x400A0000`, outbox (others to AP) `0x400A8000`. Registers: ID 0,
MSG_LO 4, MSG_HI 8, TRIGGER 0xC, FIFO_RST 0x10, FIFO_STS 0x14, IRQ_STS 0x18,
IRQ_MSK 0x1C, FIFO_DEPTH 0x24.

| Step | Stock | Writes |
|---|---|---|
| Set-up | `0x815252C2` | `0x402E1004 = 0x200000` (mailbox clock), outbox FIFO_RST 0, inbox mask `0xFFFFFFFC`, outbox mask `0xFFFFFFFE` |
| Interrupts | same | 68 -> `0x81525024` (inbox), 69 -> `0x81525194` (outbox). docs/linux.md lists 69 as SPI `MBOX_TAR_AP` |
| Handler for the GSM DSP | `0x811ECF80` -> `0x812BA378(2, 0, isr, hisr)` | core **2**; `0x8117F9A5` and `0x8117F9F7` (`dspintisr.c`). The LTE DSP is core 3 (`0x8167FE36`) |
| Interrupt the GSM DSP | `0x811ECF64` -> `0x81525342` | read inbox FIFO_STS; MSG_LO 0, MSG_HI 0, ID 2, TRIGGER 1 |
| Outbox interrupt | `0x81525194` | count from FIFO_STS (write position bits 23:16, read position 31:24, full bit 2); per message read MSG_LO, MSG_HI, ID & 7, write TRIGGER 1; then IRQ_STS = (status & 0xFF00) \| 1 |
| Inbox interrupt | `0x81525024` | FIFO_RST = status & 0xFFFF00, mask, IRQ_STS 1 |

The message is always zero: the mailbox only wakes the other side, the
content is in the queues.

### The queues (proven, emulated)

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

#### Frame instructions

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

#### Responses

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

#### Speech (located, not decoded)

- The DSP runs the speech codec. PCM crosses in shared block B:
  `sharedmem_proc.c` `0x8147C31C` copies up to 320 words ("vocie count is
  too great", `VOICECALLBUF_LENGTH`) into one of 7 buffers of `0x500` bytes
  at block B `+0x45B4`, write index at `+0x1D9E`; more rings of `0x500` at
  `+0x2CB4` and `+0x36B4`, indices `+0x1D9C..+0x1DA6`.
- The AP side is `layer1_audio.c` and `voice_process.c` (uplink and downlink
  processing, traces "L1:CmdVoiceUL", "L1:CmdVoiceDL" near `0x80EB0FF0`), and
  the audio command queue to the DSP.
- From there the samples go through the VBC and the SC2720 codec, which is
  what docs/linux.md and `ums9117-audio.c` drive. That driver has loudspeaker
  playback only: a call also needs capture and the earpiece route.
- Direction of each ring, sample rate and the commands that open the voice
  path are **guesses** until the code is read or the phone shows them.

### Real time: what has a deadline (measured in the stock code)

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

#### Where the layer-1 control should run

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
  set-up that neither stock nor Linux does here (docs/linux.md: no IGROUPR writes).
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

#### PREEMPT_RT

- **Not selectable.** `PREEMPT_RT` depends on `ARCH_SUPPORTS_RT`
  (`kernel/Kconfig.preempt`), and in Linux 6.12.16 `arch/arm/Kconfig` does not
  select it (arm64 does). ARMv7 needs the out-of-tree `6.12-rt` patch set.
- **Not needed** if the frame work is in the hard interrupt handler, which is
  outside what PREEMPT_RT improves. It would help only the user-space design
  rejected above.
- **Size:** not measured for RT (the patch set was not applied). As a nearby
  number, the same tree with `CONFIG_PREEMPT=y` (full preemption, mainline) is
  in "Built and checked" below.

### The Linux driver (stage 2)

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
  stock DSPs are still running with nobody feeding them (docs/linux.md). `STOP` is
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

#### Built and checked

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

### Remote control from the PC: gsmdspd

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

### First phone tests (owner; read-only first)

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

### Phone results (2026-11-13, image 13a79c98, over the serial shell)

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


### Stage 3: plan and size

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

### Mobile data on the same route (note only)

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

### Files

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

<a id="46-gsm-dsp-spec"></a>

## GSM DSP hardware interface: spec and hand-off (Linux calls)

Written 2026-11-13 for whoever continues Linux calls. Read this first, then
docs/gsm-dsp.md (driver, queues, proofs) and docs/calls-and-sms.md (call routes). Everything here
is either **proven on the phone**, **read from stock code** (address given),
or marked **guess**.

Goal: GSM voice calls under our own Linux (os/linux), with OsmocomBB's
`mobile` (L2/L3, RR/MM/CC, SIM) on top of a layer 1 that drives this phone's
GSM DSP the way stock does. LTE comes after GSM (owner wants both; see
memory "LTE wanted too"). Do not re-derive the GSM protocol from stock:
OsmocomBB and 3GPP have it. Only the hardware interface comes from stock.

### 0. Rules (from AGENTS.md, repeat here because they bite)

- Never write BOOT0, BOOT1 or KernelImg. Only the owner flashes, with
  `scripts/userimg-write.sh` (command in docs/handoff.md). Give them the exact line.
- Never read the ADI window `0x40600000..0x4060ffff` with gsmdspd prd32 /
  devmem: it froze the phone once.
- Test number +201029914996 only for tests the owner expects.
- Commit and push after each change; update docs/handoff.md.
- The owner wants calls; stay on the call path, keep estimates honest.

**Hazard (2026-11-14):** a `prd32 0xe0020000` (modem GPTA / frame
counter block) under Linux **froze the phone** (no network, no serial;
needs a battery pull). Do not read `0xE0020000..0xE0020FFF` from Linux,
same as the ADI window. Earlier single reads at `0xE0101xxx` and
`0xD15Exxxx` did not hang.

### 1. Where things are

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

#### Talking to the phone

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

### 2. Proven on the phone (2026-11-13, image 13a79c98)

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

### 3. Memory map (read from stock code; block A base proven by the boot)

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

### 4. Stock bring-up order (GSM `l1_init` @ `0x814A678E`)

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

#### Experiments already done (2026-11-13, do not repeat)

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

#### Next experiments, in order (all with `gsmdspd -i`, `wr32 ram OFF VAL` etc.)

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
   `dp 0x3a8` move (docs/gsm-dsp.md "First phone tests" step 3).

### 5. AP -> DSP command queue (dual-port `0x70C`)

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

#### Parameter tables: DSP asks, AP answers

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

### 6. Caution: two different layer-1 families in the stock image

`L1c_*` / `l1c_*` (strings "L1C:8800g", RRC config, `l1_exp_set_umts_rat`)
is the TD-SCDMA/W style layer and uses a **different** command queue
(`l1c_push_normal_cmd` @ `0x80FEE36A`: 12 slots at control block `+0x830`,
indices `+0x8C0`/`+0x8C4`, kick core 0 message 2). The GSM layer is
`PS/layer1/glayer1` (`frameinstrutil.c`, `sharedmem_proc.c`,
`dspintisr.c`, `cellsyncinfo.c`, `mphhandle.c`, `datacnfproc.c`). Do not mix
them up; this phone needs GSM (and LTE later), not TD-SCDMA.

### 7. Frame instructions and responses (from docs/gsm-dsp.md, proven in emulation)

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

### 8. Call path: what is needed and where to look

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

### 9. USB receive bug (affects how you talk to the phone)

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

### 10. Continuation audit (2026-11-13)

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

#### Fresh baseline and exact-parameter test (continuation)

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

### 11. Linux command transport added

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

### 12. Further startup tests and disassembly audit (2026-11-13)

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

Full image build and Linux readiness record: docs/linux.md.

### 13. Stock's leftover state and more startup tests (2026-11-14, network link)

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

### 14. Other UMS9117 projects, and three more suspects ruled out (2026-11-14)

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

#### 14.1 Where our DSP stops: two boot markers (2026-11-14)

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

#### 14.2 Hardware spinlocks, the RF stall, and the DSP core (2026-11-14)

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

#### 14.3 RF chip alive; how far our DSP gets (2026-11-14)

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

#### 14.4 Phone tests 2026-11-14 (image 5bdc8bd2; the phone did not get 0a27ed30)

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
- Research on running stock's whole modem stack inside Linux: docs/modem.md.
