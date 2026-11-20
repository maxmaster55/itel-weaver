# Modem: stock MOCOR inside Linux (mocord)

The stock modem stack running as a Linux process: interfaces, scheduler, timers, SIM, registration, dual SIM.

## Contents

- [Running stock MOCOR's modem stack inside Linux (compatibility layer)](#47-mocor-compat-layer)
- [Running stock's scheduler (ThreadX) in mocord](#48-threadx-user-port)
- [mocord control interface: Route A (AT) vs Route B (MN API)](#50-control-interface)
- [Stock MOCOR modem interface: exact-dump evidence](#11-mocor-modem)
- [Stock MOCOR OS Services & Signal Structures for WeaverOS](#17-mocor-services)
- [Stock trace functions: signatures, id encoding, tables, hook proposal](#49-stock-trace-decoding)
- [Modem timer interrupts and the GSM frame start (research, 2026-11-14)](#51-modem-timers)
- [SIM power-on under mocord (2026-11-14)](#52-sim-poweron)
- [GSM-only power-on under mocord (itel IT9220, image 5151593f)](#53-gsm-only-mode)
- [GSM layer 1 under mocord: why the DSP's answers were never read, and the fix (2026-11-14)](#56-gsm-registration)
- [SIM Toolkit (STK) - findings, 2026-11-15](#60-sim-toolkit)
- [Dual SIM under WeaverOS (2026-11-18)](#69-dual-sim)

<a id="47-mocor-compat-layer"></a>

## Running stock MOCOR's modem stack inside Linux (compatibility layer)

Research only, 2026-11-14, offline (nothing touched the phone). Addresses are
for the phone's `dump/hello-20261106-092734/kernel.bin` (file offset 0 =
`0x80E65E00`). Scripts and their outputs: `/mnt/data/agent-scratch/mocor-compat/`
(`tx_scan`, `sysinsn_scan`, `os_surface`, `isr_regs`, `high_io`, `mmio_pages`).
Function data from the stock decompile index `/mnt/data/agent-scratch/fulldec`
(67,277 functions, 1,120 source files).

### Verdict

Possible in principle, and the only route that plausibly reaches LTE. It works
only if stock's own ThreadX kernel is kept and just its port layer and the
shared hardware are replaced. Large: about 3 to 5 months to a first call, then
1 to 2+ months for data. Three things could stop it: layer-1 timing, hardware
both sides own, and hidden physical-address use.

### Key numbers

- **Where to cut.** ThreadX with five wrapper layers on top (SCI, OSA, GKI, the
  LTE OS wrappers, the IMS OS layer). A Wine-style API rewrite is about 470
  functions (369 OS-layer + about 100 ThreadX core); stock also reads ThreadX
  internals directly (current thread `0x81C21F78` from 102 functions, system
  state `0x81C21F94` from 42). Keeping ThreadX and replacing its port layer
  plus the shared hardware is about **30 to 60 hooks**.
- **No clean split.** GSM layer 1 alone reaches 33,992 functions (5.8 MiB) and
  209 OS entry points; the GSM/GPRS stack 261, the LTE stack 277. So "just
  layer 1" means running the whole kernel image.
- **Privileged instructions.** No `CPS`. 48 functions touch CPSR/SPSR (silently
  wrong in user mode: hook all). About 165 CP15 accesses in about 75 functions
  (trap: make no-ops or `cacheflush()`). About 40 `SVC` hits are probably data
  decoded as code; this must be proven, since a real one would become a random
  Linux system call.
- **Memory.** Code `0x80E65E00..0x81A91200` (12.2 MB); page pool
  `0x81B00000..0x81C00000`; RW `0x81C20000..0x81C8E884`; BSS to `0x826B6780`;
  GSM DSP RAM `0x80100000..0x80420000`; LTE DSP RAM `0x80468000..0x80906000`;
  dual-port area `0x10C00`; heaps of 1.9 MiB (system) and 11.5 MiB (app, used
  by the menus and screens only). It overlaps Linux's RAM today
  (`0x81000000..0x82600000`). It cannot be relocated: about 28,000 absolute
  code pointers and 37,000 data pointers, with no relocation table.

### 1. Memory layout that works

- Run the image in a Linux process at its own addresses (`mmap` with
  `MAP_FIXED`). The 3G/1G split leaves user space up to `0xBF000000`. The code
  is file-backed, so only touched pages use RAM.
- Reserve `0x81B00000..0x826B8000` (11.7 MiB), the DSP ranges and the two
  128 KiB blocks as `no-map`, mapped virtual = physical, so pointers stock gives
  a DSP or DMA engine stay valid.
- Linux gets `0x80906000..0x80DA6000`, `0x80E06000..0x81B00000` and
  `0x826B8000..0x83FE0000`: about **42 MB, against 22 MB today**.
- **Problem:** modem I/O at `0xC0000000..0xEFFFFFFF` cannot be mapped by a user
  process. There are 190 candidate literal words in 108 functions
  (`0xE0410000` x43, `0xE0440000` x31, `0xE0020000` x10, `0xD15E0000` x5, ...),
  about 150 of them real. Patch them to an alias window, and emulate any missed
  access in a SIGSEGV handler.
- Mapping the vectors page at address 0 needs `vm.mmap_min_addr=0`.
- **Check:** the LTE DSP and CM4 keep running after Linux takes over. If they
  still write into stock's BSS buffers, they are writing into Linux's RAM today.

### 2. Interrupts and timing

- Interrupts that matter:
  - mailbox SPI 68/69;
  - the modem timers SPI 113/115 (`WCDMA_INT` and `WCDMA_SLP_INT`, registered
    in `0x810693B4`);
  - `DMA_LINK` SPI 71;
  - SIM and audio;
  - the OS tick (`timer_hal.c` `0x80E682BE`). The tick comes from a Linux
    `timerfd`; stock must never reprogram the timer Linux uses (SPI 29).
- Delivery: a small kernel module masks the line and sends a real-time signal to
  the process. Inside the process, all of ThreadX runs on one SCHED_FIFO
  thread. The signal handler acts as the interrupt: it calls stock's dispatcher
  `0x811EAB90` and switches threads by editing the saved context. It runs on its
  own stack, because some stock thread stacks are about 1,500 bytes.
- **Biggest risk:** layer 1 must refill the DSP frame queue within 1 to 3 GSM
  frames (4.6 to 13.8 ms); a miss is a stock assert (docs/gsm-dsp.md). That needs:
  - `CONFIG_PREEMPT=y` (+45.8 KB zImage, docs/gsm-dsp.md);
  - SCHED_FIFO and `mlockall`;
  - an audit of long non-preemptible driver sections. The main suspect is the
    LCD push: about 26 ms for one frame over SPI if sent in one piece.

  The current PREEMPT_NONE kernel will miss deadlines, and LTE's 1 ms timing is
  tighter still. The fallback is a kernel-thread co-kernel, which is much
  riskier for Linux stability.
- Hardware both sides touch must be arbitrated in the kernel module:
  - the interrupt controller and the AP timer;
  - ADI/PMIC (raw ADI reads froze the phone);
  - clock gates and AP DMA;
  - the watchdog and deep sleep.

  NV writes go to a file; stock's flash layer must never write NAND.

### 3. Calls and data

- **Call control.** The MN layer (call, SMS and PDP control) is in the kernel
  image, reachable through the 2,003 kernel entry points the user image imports.
  A small RIL inside the process registers as the app task (thread 21) and
  exposes a socket to the Linux GUI. OsmocomBB is not needed.
- **Call audio.** The GSM DSP does the speech coding. Simplest: stock owns the
  codec and VBC during a call, and Linux's audio driver steps aside.
- **Mobile data.** TCP/IP and PDP management live in the user image (docs/connectivity.md).
  Either re-implement that glue to a Linux TUN device (new reverse
  engineering, about 2 to 4 weeks), or try the kernel's own PPP server
  (`DsmPpp.c`) with `pppd`.

### 4. Phased plan

| Phase | Work | Effort | Done when |
|---|---|---|---|
| 0 (PC) | Boot the whole stock kernel under Unicorn with ThreadX kept; hook only the port layer, tick, cache/MMU, sleep, watchdog, interrupt controller, NV, log and asserts. Log heap locations and any RAM address written to hardware. | 2–4 weeks | every stock task created and idle; layer-1 init reaches "wait for DSP run word" |
| 1 (phone) | Linux host process (`mocord`) and kernel module. **M1:** run stock's radio power-on `0x8106469A`, layer-1 init `0x8104B65E`, GSM `l1_init` `0x814A678E` and DSP start `0x8119941E` natively, single-threaded, with real register reads | 2–3 weeks | DSP run word `0x80119CA4` non-zero and the frame-queue read index moves. If stock's own code also stalls there, the cause is outside the AP code (CM4/LTE side, clocks): a decisive and cheap answer |
| 2 | ThreadX user-mode port, `CONFIG_PREEMPT`, latency measurement | 3–4 weeks | stock kernel (no menus) runs for hours without an assert; camps on a cell |
| 3 | SIM, registration, RIL socket, GUI, call audio | 4–6 weeks | first voice call (test number only when the owner expects it) |
| 4 | Data: GPRS, then LTE | 4–8+ weeks | `ping` over GPRS, then LTE |

docs/gsm-dsp.md's own-stack route is 3 to 6 months for GSM calls alone, with LTE judged
not realistic.

### 5. Risks

- Layer-1 deadlines not met from user space, even with PREEMPT.
- A piece of hardware both sides use is missed and freezes the phone (two known
  so far: the ADI window and `0xE0020000` before the radio power-on).
- Stock passes physical addresses outside the reserved ranges to DMA or a DSP.
- Stock's init does not cope with running late, after Linux has changed clocks
  and power, with the LTE DSP and CM4 still running.
- The data glue in the user image is bigger than expected.
- Memory gets tight (lever: cut the 11.5 MiB app heap).
- Every address is for this exact build: generate and check the address
  table, never hand-copy it.

### 6. Prior art

- **lovelytingy/Nokia-2660-Emulator:** Rust/Unicorn emulator of a UMS9117
  MOCOR build, boots to the splash/UI stages; nothing on the modem or DSP.
- **openfeaturephone/f286-bringup:** Linux on the same chip. Its LTE DSP
  reports ready, but releasing it hangs the AP about 1.1 s later, so hardware
  ordering matters. That favours running stock's own init code.
- **Wine, libhybris, qemu-user:** same idea of loading a foreign binary and
  redirecting its system layer. Here there is no relocation and there are no
  system calls; instead, privileged instructions and direct hardware access.

### 7. M1 progress on the phone (2026-11-14)

`mocord` (`os/linux/rootfs/src/mocord.c`) maps stock's image at its own
addresses in a Linux process and calls stock functions one by one.

- Build: `nix develop .#linux -c armv7l-unknown-linux-gnueabihf-gcc -static
  -O2 -Wall -Wextra -mthumb -D_FILE_OFFSET_BITS=64
  -Wl,-Ttext-segment=0x90000000 -o OUT/mocord os/linux/rootfs/src/mocord.c`.
- Files: `python3 src/re/mocord_prep.py dump/hello-20261106-092734/kernel.bin
  OUT` (code.bin, rw.bin, iram.bin, nv.bin, hooks.txt).
- PC test: `qemu-arm -B 0x100000000 mocord --fake FILE -d OUT CMD...` in
  `.#kernel` (fake hardware reads as zero, so hardware-dependent steps assert).
- Hooks (25 entries): trace/printf/sprintf, sleep, asserts and OSA fatal,
  irq off/restore, osa_exit, NV size/read (from the NV backup), ISR
  register/enable/disable (recorded only), OSA and SCI allocators (bump
  pool at 0x84100000, frees ignored).
- I/O at 0xC0000000 and up is emulated in the SIGSEGV handler (Thumb and
  ARM load/store forms); CP15 and WFI are skipped in SIGILL; each call has a
  timeout (`timeout:S`) that prints where stock was spinning.

Results:

| Stock code | Result |
|---|---|
| radio power-on 0x8106469a | runs, 23 ms; PMU/AON end state as stock |
| layer-1 init 0x8104b65e, all 22 steps | all run (0x81267dc8/0x81267ecc needed the allocator hooks) |
| NV loaders 0x811f86e0..0x811f8f7a | run (0x811f8c84 alone asserts; it runs fine inside 0x81077f3c) |
| GSM l1_init steps, without mailbox init | 0x810eeb6c asserted in SCI_ALLOC (now hooked), 0x80eb175a needs mailbox init, 0x8147bfa2 waits for the DSP |
| + mailbox init 0x815252c2, DSP start 0x8119941e, calibration 0x810eeb6c | every call returned (DSP start 38 ms, calibration 0.5 ms), then the **phone froze** a few ms later, during the next call 0x8147650c, which is an empty function |

0x80f79cc6 is only a config flag (u16 at +8 of a table); it returned 0, so
l1_init skipped its DSP start, and the step list calls 0x8119941e directly.

The freeze is therefore asynchronous, some milliseconds after stock's DSP
start. Not the cause: 0x8147650c and the on-chip routine 0xbc4 (both `bx lr`);
Linux's mailbox interrupts (the gsmdsp driver had them disabled after `stop`,
and stock's interrupt enables are only recorded by mocord). Open: the DSP
itself, now started after stock's full init, doing something that stops the
AP (compare f286-bringup, §6). NV item 0x1b1 (TCXO/DCXO type) is missing from
the NV backup, but that is ruled out: its reader 0x80f4e74c zeroes the value
first and takes its default path when the read fails, which mocord's hook
reports.

Next test: `scripts/phone-mocord-dspstart.sh A` (then B, C). It reads the DSP
run word 0x80119ca4 and the image markers at 1, 5, 20 and 100 ms after the
start with live output (`phone-sh.py --live`).

#### 7.1 Stock's DSP start after stock's layer-1 init (2026-11-14, second boot)

Three runs of `scripts/phone-mocord-dspstart.sh A` in one boot:

1. DSP RAM empty after the boot (nothing loads the firmware until the Linux
   driver's `loadtcp`): stock's start does nothing, no freeze.
2. After a driver `start` (no fresh `loadtcp`; the driver reported
   `image_bytes 0`, **`mbox from_dsp 4`**: the first mailbox messages from the
   DSP ever seen under Linux, with stock's layer-1 init already run by
   mocord in that boot), then `stop` and stock's start: no freeze in 600 ms.
   The probes read the wrong address (0x80100050; the image is at 0x80120000).
3. Fresh `loadtcp` of the first 3 MiB of gsmdsp.bin, `stop`, stock's layer-1
   init and start: right after the start **image+0x50 = 0xa5a51111 and
   image+0x54 = 0x87654321** (before, +0x54 always stayed 0: the DSP now gets
   past its stall), run word 0x80119ca4 still 0; the phone froze between the
   1 ms and the 5 ms probe.

So stock's layer-1 init is what the DSP was missing, and the freeze follows the
DSP actually running. Ruled out offline: stock handing the DSP pointers into
Linux's RAM (no value in 0x81000000..0x82600000, nor its word address, is
written to DSP memory or hardware in the emulated init). Open: what the
running DSP does in its first milliseconds that stops the AP when nobody
serves the mailbox (run 2, with the driver's handlers live, did not freeze).

Next test: `loadtcp`, stock's layer-1 init through mocord without the start,
then the Linux driver's own `start 200`, `state`, `events` (handlers live).

Other projects (checked 2026-11-14): openfeaturephone/f286-bringup (same SoC)
is behind this: its LTE DSP never executes and the AP hangs 1.1 s after the
release; it suspects a watchdog (PMU 0x402b3080 bit 4 = LTE watchdog reset
flag) and ECC-uncorrected DSP images. No open GSM stack exists for Unisoc
chips (OsmocomBB: TI Calypso only).

#### 7.2 Stock's start against the Linux driver's start (2026-11-14, third and fourth boot)

New mocord commands: `trace:1` (every register access of later calls is
emulated and printed), `dump:ADDR:LEN:FILE`, `sleep:MS`; `scripts/phone-sh.py
--live`; `scripts/phone-pull-mem.py`; test scripts
`scripts/phone-mocord-dspstart.sh` and `scripts/phone-mocord-driverstart.sh`.

| Start | Result |
|---|---|
| stock layer-1 init, then the Linux driver's `start` | no freeze; `mbox from_dsp 3` (payload `0001 0000 0000 0000`); image+0x50 = 0xa5a51111, +0x54 stays 0: stalled as always |
| same plus the five GSM l1_init steps before the driver's `start` | same stall |
| stock init, GSM steps, stock's start 0x8119941e (fresh image) | +0x50 and +0x54 = 0x87654321 within 1 ms, then the phone freezes (2 of 2) |
| same with `sleep:3000` before stock's start | same: both markers, then freeze. So nothing set by the init wears off |
| stock's start with the image zero-filled, traced | no freeze during the run; the phone restarted by itself some time later |

Trace of stock's start on the phone (real read values): 0x402e0130 0x30000
-> 0x30000; 0x402e0254 := 0; 0x402e006c 0x80009620 (already set) ; 0x402e0250
:= 0x40090040; 0x402e0254 := 1; 0x402e0130 := 0x10000. These are the driver's
register writes too. Shared block A (0x80100000+0x20000) and block B
(0x803a8000+0xc000) are byte-identical after both starts (zeroed image), and
the driver's start does not change the dual-port area 0x10000+0x2000.

So what makes the DSP pass its stall is something stock's start does and the
driver's does not (or the reverse). Known differences left: the driver writes
the ready word := 1 before the start (stock's cold start does not; only the
restart 0x80f3f8a8 does), runs `gd_hw_clear_shared`, and unmasks and serves
the mailbox. Next: make the driver's cold start leave the ready word alone.

The freeze follows the DSP's full boot by 1 to 5 ms. Leading suspect (not
tested): the booted DSP votes for sleep and, with no "AP awake" vote from
Linux, the PMU stops the clocks (the f286 project's AP also dies a fixed time
after its DSP release). Check stock's sleep-vote registers against Linux's.

DSP code: CEVA TeakLite-4. No public disassembler, Ghidra or IDA module was
found for it (2026-11-14 search); only CEVA's own toolchain.

#### 7.3 Confirmed: the ready word caused the stall (2026-11-14, fifth boot)

Stock's init, GSM steps and shm init 0x80f3f6b8, then `set:0x801b8000:1`
(the ready word, as the Linux driver's cold start wrote it) and stock's
start 0x8119941e with a fresh image: the DSP answered 2 at once, wrote
0xa5a51111 at image+0x50 and nothing at +0x54 for 2.6 s; no freeze. That is
exactly the driver's long-standing stall, now with stock's own start code.
Without the preset the same sequence gives marker 2 within 1 ms (section 7.2).

So a ready word of 1 at release sends the DSP into the restart handshake
(answer 2, then wait), and a cold boot needs it at 0. The driver fix is
006b7cc (not on the phone yet: needs a new Linux image). Still open: the
freeze 1 to 5 ms after the full boot.

### 8. Freeze watchdog (2026-11-14)

Tests that boot the DSP fully freeze the phone, and each freeze needed the
owner to reset it by hand. `ums9117-pmic.c` now has an opt-in watchdog on the
PMIC's own counter (the one `reboot` already uses):

    echo 8 > /sys/devices/platform/40600000.pmic/watchdog     # arm, 8 s
    echo 0 > /sys/devices/platform/40600000.pmic/watchdog     # off
    echo 1 > /sys/devices/platform/40600000.pmic/watchdog_starve   # test: stop feeding

- A kernel work item reloads the counter four times per timeout, so it runs
  out only when the kernel is dead or the clocks have stopped.
- Off at boot: the loader stops the watchdog, and nothing arms it until the
  sysfs write, so a broken feed cannot cause a boot loop.
- After the reset the stock boot chain starts Linux again without a key
  press: `reboot -f` (same reset) was back on the USB network after about
  17 s on the phone (2026-11-14, image 5bdc8bd2).
- Not proven yet: that the PMIC counter keeps running in the freeze the DSP
  causes. If the freeze stops the 32 kHz domain too, this will not fire.

### 9. The GSM DSP boots fully under Linux (2026-11-14, image 0cd64906)

Owner flashed `user-linux-0cd64906.bin` (ready-word fix, watchdog).

- **Watchdog:** armed at 8 s and fed for 20 s: no reset. `watchdog_starve`:
  the phone left the USB network after 8 s and was back in Linux 23 s after
  the starve command, untouched.
- **DSP:** `scripts/phone-mocord-driverstart.sh` (firmware load, stock radio
  power-on and layer-1 init through mocord, then the Linux driver's own
  `start`), watchdog armed at 10 s:
  - image+0x50 = 0xa5a51111 and image+0x54 = 0x87654321;
  - run word 0x80119ca4 = 0x5a5a (0 in every earlier test);
  - ready word 0x801b8000 = 0 and the version string after it
    (`FM_BASE_V2_G...`), as in stock's memory dump (docs/gsm-dsp.md);
  - response queue: two responses, types 0x4d (`0000 0cf4 0000 0000`) and
    0x72 (`0000 0001 0000 0000`); mailbox: 5 from the DSP, 12 from other
    cores (not seen before);
  - driver status afterwards: reset register 0, vector register reads
    0x18000200 (before: 0x10000 and 0x40090040; not explained yet);
  - **no freeze**: stable for more than 10 s, the watchdog stayed fed.

So M1's test is met from Linux's own driver: stock's layer-1 init (mocord)
plus a cold start with the ready word at 0. The earlier freezes followed
stock's start with nobody serving the mailbox; with the driver's handlers
live there is none (the sleep-vote suspicion is not needed to explain it,
and is not tested).

Next: the DSP now waits for frame instructions (frame queue idle, `frames
written 0`). Feeding it is stock layer 1's job every 4.6 ms: interrupt
delivery to mocord and stock's scheduler (section 4, phase 2).

<a id="48-threadx-user-port"></a>

## Running stock's scheduler (ThreadX) in mocord

Work notes, 2026-11-14. Follows docs/modem.md (phase 2). Addresses are for
`dump/hello-20261106-092734/kernel.bin`. Nothing here is on the phone yet.

### Why

The GSM DSP now boots fully under Linux (docs/modem.md §9) and waits for frame
instructions. Feeding it is stock layer 1's job, and layer 1 is a set of
ThreadX tasks driven by interrupts. So mocord has to run stock's scheduler,
not only single functions.

### Stock's ThreadX port (ARM mode, found by disassembly)

| What | Address | Notes |
|---|---|---|
| `_tx_thread_current_ptr` | `0x81C21F78` | |
| `_tx_thread_execute_ptr` | `0x81C21F7C` | |
| `_tx_thread_preempt_disable` | `0x81C21F8C` | |
| `_tx_thread_system_state` | `0x81C21F94` | interrupt nesting count |
| `_tx_thread_schedule` | `0x80E69560` | sets the system stack `0x826B645C + 0x320`, calls `0x812C87D2` (trace), idles until the execute pointer is set (idle calls `0x80E69664`, `0x813EF128`), then `0x80E69668(thread)` (trace, returns the thread), current := it, `[thread+4]++`, `sp := [thread+8]`, `sl := [thread+0xC]`, VFP from `[thread+0x10] & ~7` (fpscr, then s0..s31), pops the frame |
| `_tx_thread_system_return` | `0x80E6A5A8` (Thumb veneer, ARM body at `+4`) | pushes the solicited frame, saves VFP, current := 0, jumps to the scheduler |
| `_tx_thread_context_save` | `0x819481E8` | this is the IRQ vector's target (`0x80E6632C` branches here); ends by jumping to `0x80E66330` |
| IRQ body | `0x80E66330` (Thumb) | `bl 0x811EAA40` (dispatcher), then jumps to context restore |
| `_tx_thread_context_restore` | `0x80E66750` (veneer) / `0x80E66754` | system state --, preempts when execute != current and preempt-disable is 0 |
| interrupt control | `0x81244A48`, `0x81244A68`, `0x81244A88`; `0x80E6A5A8`'s `mrs`; `0x81519DDA` / `0x81519D8A` (already hooked) | all read or write CPSR: wrong in user mode, must be hooked |
| exception vectors | on-chip RAM `0x0..0x3C`: IRQ -> `0x80E6632C`, FIQ -> `0x80E666D4` (asserts), undefined/abort handlers `0x80E66404..0x80E66688` dump registers to `0x81C8E0A0` | |

Frames on a thread's stack (`[thread+8]` points at them):

- solicited (from system return): `0, cpsr, r4..r11, ip, pc` (`pc` = caller's `lr`);
- interrupt: `1, cpsr, r0..r3, r4..r11, ip, lr, pc`.
- `_tx_thread_stack_build` makes an interrupt frame for a new thread.

### Stock's interrupt dispatcher `0x811EAA40` (int_hal.c)

- Reads the GIC acknowledge register (`0x80EA94D0`), calls
  `[0x81C231A0]+24` (timer hook), looks the line (`IAR - 32`) up in a table of
  128 entries of 28 bytes at `0x81C202A4` (`+4` line, `+0x10` handler,
  `+0x18` second handler).
- Calls the handler with the line number. If it returns `0xE05A05A5`, calls
  `0x80EA3024(index)`: queue the line's HISR (table of 20-byte entries at
  `0x81CBA090`, three priority lists `0x81C222C8..`) and wake the HISR
  thread (`0x80EA2E7E(81|82|83)`).
- Ends the interrupt (`0x80EAB916`).
- Under Linux the GIC belongs to Linux, so mocord must not run this
  function: it calls the handler and `0x80EA3024` itself.
- Tick: line 0's handler `0x80E6828C` (timer_hal.c) calls through
  `[0x81C231A0]`; the ThreadX timer interrupt is below it.

### Stock's start-up order (init.c)

- Reset code `0x80E662A0`: `0x8127DD84`, `0x80E6608E`, scatter load
  `0x8191D864`, then `0x819481CC` (kernel enter).
- Init thread `0x80F4E6E4`: `0x8151A9AA`, then **`0x80F4E31C`** (drivers:
  serial, flash, LCD, power, NV, static threads `0x80F473F8` (os_cfg.c),
  DSP images `0x80F4E04E`), then for a normal boot (mode 3 or 5):
  `0x80F2B98C`, `0x815A392C`, **`0x8104B65E`** (layer-1 init, already run by
  mocord), `0x815A3B9A(0)`, `0x8154400E` (GKI tasks), `0x8105DC5A`,
  `0x813EF820`, `0x80FB241E`, `0x811F5C3A`.
- `0x80F4E31C` cannot run as a whole under Linux (it owns the LCD, flash,
  USB, keypad). mocord has to run the kernel start, the static thread table
  and the modem part of this list, with the driver calls hooked or skipped.

### Design for mocord (one Linux thread)

- **Contexts:** mocord keeps each ThreadX thread's registers itself (a saved
  `ucontext`: r0..r15, CPSR with the Thumb and IT bits, VFP), keyed by the
  thread pointer. A switch happens inside a signal handler by swapping the
  handler's `ucontext`; the kernel's signal return then restores everything,
  which user code cannot do itself (IT bits). A thread that has never run is
  started from the interrupt frame stock's stack builder made.
- **System return** (hook on `0x80E6A5A8`): raise the switch signal; when the
  thread is chosen again the hook simply returns to its caller.
- **Interrupt lock:** one flag instead of the CPSR I bit; the interrupt
  control functions are hooked to set, clear and report it. A signal that
  arrives while it is set is remembered and delivered when it clears. The
  flag is part of each saved context.
- **Interrupts:** a Linux signal per source. The handler raises the system
  state, calls stock's handler for the line and `0x80EA3024` when asked,
  lowers the state, and switches when the execute pointer changed.
- **Tick:** a Linux timer signal calls stock's ThreadX timer interrupt.
- **Hardware interrupts** (mailbox 68/69, modem timers 113/115): a small
  kernel driver hands them to the process (masks the line, signals, unmasks
  on request). Mailbox: the gsmdsp driver already owns 68/69 and can pass
  messages on.
- **Development:** on the PC under `qemu-arm` with `--fake`, phone only for
  hardware steps.

### Steps

1. Port core in mocord; test on the PC with stock's own kernel init, two
   stock threads, sleep and a semaphore.
2. Stock's OS layer init (SCI/OSA/GKI) and the static thread table, with
   driver calls hooked; list what each task needs.
3. Interrupt delivery from Linux; run layer 1 on the phone; target: the
   DSP's frame queue moves and a cell search starts.
4. Then SIM, registration, calls, data (docs/modem.md §3, §4).

### Progress (2026-11-14)

**Step 1 done.** `mocord` runs stock's scheduler (`txinit`, `txrun:MS`,
`txtest`). Build: `scripts/build-mocord.sh`.

- Extra facts found on the way:
  - `tx_kernel_enter` is `0x80E67158`: state := `0xF0F0F0F0`, low-level init
    `0x80E6610C` (mode stacks; sets `0x81C21F74`, timer stack `0x81C21F9C`
    / size `0x81C21FA0` / priority `0x81C21FA4`, unused memory
    `0x81C21FB8`), high-level init `0x80E68760`, application define
    `0x8151D6F4` -> `0x80F4E6E4` (the init above runs here, before any
    thread), state := 0, scheduler.
  - `_tx_thread_create` `0x80F32F60`, stack builder `0x80F3777C` (frame of
    18 words, CPSR `0x33`), `_tx_thread_system_resume` `0x8102FAE8`,
    `tx_thread_sleep` `0x80F33060`.
  - The CPSR writers do not trap in user mode, they silently do nothing:
    `0x81244A48` (I and F), `0x81244A68` (I), `0x81244A88` (F), reader
    `0x81244AA8` (F bit). Hooked.
  - Stock's ThreadX is **tickless**: the timer thread `0x80E69398` keeps a
    sorted list (`0x81C21FB0`) and asks for one interrupt after N ms
    (`0x8151E06A` -> `0x80E67230`); the interrupt ends in `0x80E67104`
    (expired flag `0x81C21F98`, resume the timer thread). Time is the 1 kHz
    counter `0x4023000C` (`0x80E684CE`); it runs under Linux at 1000/s.
- Self-test, two threads made by stock's `tx_thread_create`, sleeping 30 and
  50 ms: correct order and times on the PC (qemu-arm) and on the phone
  (within 1 ms). One phone run stalled 44 ms at the start (first read of
  code pages from the SD card): real-time work needs the code in RAM.

**Step 2 started (PC).** With `native:alloc native:sci_alloc native:free`
(stock's own allocators) and `call:0x810105A4` (memory layout: pools at
`0x8276D000`: INFRA 1.5 MB, STACK 7.7 MB, OSA 16.4 MB, now mapped lazily),
these run natively: SCI kernel init `0x8151A9AA` (creates `RTOS_Manage`),
the static thread table `0x80F473F8`, `0x80F2B98C`, `0x815A392C`,
`0x8154400E`, `0x80FB241E`, `0x811F5C3A`. Fake hardware stops the rest
(layer-1 NV/RF asserts), so the next runs are on the phone.

Open points found:

- `0x813EF820` in the start-up list is a veneer into stock's **user image**
  (`0x88A575F1`); mocord does not map `user.bin` yet (`0x88000200` up).
- Stock's threads use the mailbox as soon as they run (`g_mboX_inited`), so
  stock must own the mailbox and the DSP start, and the mailbox and modem
  timer interrupts (68, 69, 113, 115) must reach mocord. That needs a small
  kernel driver (claim a line, signal the process, re-enable on request)
  and the gsmdsp driver giving up 68/69: a new Linux image.
- `call:` assumes Thumb; ARM-mode entries need their own command.

#### Later the same day

- `mocord` maps stock's user image (`user.bin`, read-only, `0x88000000`) and
  has `acall:` for ARM-mode entries; stock's handler table is used directly
  (its registration `0x811EAACA` only writes the table, at `0x81C202A4`).
- **The whole start-up list ran on the phone** (real hardware, image
  0cd64906): memory layout, ThreadX init, SCI init (2.9 s, swapping), static
  threads, `0x80F2B98C`, `0x815A392C`, layer-1 init `0x8104B65E` in one call
  (7,758 emulated register accesses), `0x815A3B9A` (efuse, LDOs; 10,412
  accesses), `0x8154400E`, `0x8105DC5A`, the user-image call, `0x80FB241E`,
  `0x811F5C3A`. No assert, no freeze. Memory after: 5.6 MB in swap.
- Memory: without swap the process is killed while stock sets up its pools.
  A 64 MB swap file on the card fixes that for now; the next image gives
  Linux 48 MB (the range `0x82600000..0x83FE0000` and `0x80906000..0x81000000`
  showed no writes in 20 s under Linux; the first is added).
- New kernel piece: `ums9117-irqfwd.c` (`/dev/mocirq`), mocord commands
  `irqfwd`, `lines`, `raise:LINE`. In image e8c24538, not flashed yet.

#### Normal-mode start-up, 109 threads, power-on request (2026-11-14, image e8c24538)

`scripts/phone-mocord-run.sh [MS] [extra commands]` runs: memory layout,
`txinit`, SCI init `0x8151A9AA`, HISR init `0x80EA2FCA`, static threads
`0x80F473F8`, `0x80FEDDD8`, mailbox init `0x815252C2`, `irqfwd`, then stock's
**normal-mode start `0x80F33EF2`** (the earlier list was the calibration-mode
path) and `txrun`.

- `0x80F33EF2` returns 3 after 2.8 s (19,378 emulated register accesses);
  stock starts the GSM DSP itself inside it (marker 2 present).
- 109 stock threads exist afterwards (GLAYER1, GRR, MM, CC, SMS, SIM_1/2,
  GMAC/GRLC/GLLC/GSNDCP, the LTE and WCDMA tasks, IMS, `tcpip_main`,
  `T_P_ATC`, ...). Parked: `T_P_APP`, `T_KPDSVR`, `T_CM`, `T_DIAG`,
  `T_AUDIO`. 3 s and 6 s runs: no assert, no fault, no freeze; mailbox line
  69 delivers (6 per run), lines 113/115 never fired, run word
  `0x80119CA4` stays 0.
- Stock's own TCP/IP stack (InterNiche) is in the kernel image and starts.
- The AT command processor's handlers are in the user image (`+SFUN` table
  at `0x8879D7A5`).
- **Power-on request:** the stock app's `MMIAPIPHONE_PowerOnPs`
  (`0x88384AC6`) calls kernel `0x8150B3EE(dual_sys)` (mnphone_api.c), then
  `0x81505DCC` and `0x815E12A6`. `call:0x8150B3EE:0` before `txrun` returns
  0, and the stack reacts: LTE NAS power-up, LRRCA state notifies, MN to
  IMS `POWER_ON_REQ` / `POWER_ON_CNF`. No SIM or GSM layer-1 activity seen
  in 6 s. A stock task also read the charger status through ADI
  (`ANA_CHGR_STATUS`): shared-hardware use to arbitrate later.
- Needed on the way: user-image protected read `0x813EFC68` served from NV
  (IMEI items 5, 0x179), serial read `0x80F35BBC` stubbed, stray
  null-context reads in `0x20000..0x20000000` return 0 (stock reads its
  trace level through a null MTA context before MTA init).
- Open: what follows `0x8150B3EE` in the app's sequence (SIM power-on
  confirm, then `0x81505DCC` / `0x815E12A6`), why lines 113/115 stay silent,
  and making trace output readable (`h_trace` drops stock's trace calls).

<a id="50-control-interface"></a>

## mocord control interface: Route A (AT) vs Route B (MN API)

Offline analysis of stock MOCOR (itel IT9220, UMS9117). Thumb addresses are given as even entry addresses; call with +1. Kernel image base 0x80E65000, user image base 0x88000000.

### Recommendation

Use Route A (AT commands) as the primary control interface. The ATC task (T_P_ATC) initialises itself, already subscribes to every MN event service, and contains the parsers and formatters for +CFUN/+CPIN/+COPS/+CREG/+CGREG/+CEREG, D/A/H, +CLCC, +CMGF/+CMGS/+CNMI and +CGDCONT/+CGACT/+CGDATA. Inject text lines into the ATC receive callback and capture output by hooking the kernel MUX_Write. Use Route B (direct MN calls) only as fallback or for functions AT lacks.

### Verified facts (by disassembly)

#### ATC task
- T_P_ATC is not in the kernel static task table (0x80F473F8). It is created by user function 0x88A575F0 (atc_main.c) via kernel SCI create-thread 0x8151A974: id 24 (0x18), entry 0x88B46604, stack 0x3000, prio 224, queue "Q_P_ATC" length 200.
- Entry 0x88B46604: creates a mutex, calls MUX_Set_Atc_CallbackFunc 0x81790210(0xFF, cb 0x88B3E52E), sets SIO ATC callback (0x80F367B2), runs init 0x88B4623E (must return 1; calls 0x88B45B66 which registers for MN events), then loops SCI_GetSignal 0x8151A402(24) -> dispatcher 0x88B42780 -> free signal 0x8151EBE2. No app trigger is needed.
- 0x88B45B66 calls SCI_RegisterMsg 0x8110DFAC for services 7 (0..0x72), 13, 9, 10, 8, 12, 11, 14. T_P_APP registers the same only when its init runs (it is parked), so ATC is the only subscriber.

#### Receive path (injection)
- UART/SIO -> "Mux RECV TASK" (entry 0x80F65DB0) -> MUX_Forward_Up 0x80F65C0C(link_id, len, data). Link table 0x81E97CD0, 60 bytes per entry: +0 dlci, +1 type (1 ATC, 2 DTI data), +2 port id, +4 state (0 closed, 1 connecting, 2 open, 3 closing, 5 flow stopped), +0x30 "+++" timer, +0x34 ATC callback, +0x38 DTI callback. Type 1 calls the callback at +0x34, else logs "ATC task Not Ready, Discard Recv Data!".
- ATC receive callback 0x88B3E52E(link, len, data): assembles bytes until S3 CR (or 0x1A/0x1B), then sends a 24-byte signal, code 0x1801, to the ATC task (+0xC sender thread id, +0x10 line count, +0x14 link id). Handler 0x88B42F82 -> 0x88B3D912 -> parser 0x88B4189A (atc_yacc) -> 0x88B4152C. Drops if 16 or more lines are pending. ATC context global 0x81C37878.
- Injection options: (1) call 0x88B3E52E(link, len, "AT...\r") from a stock thread; (2) app-channel API 0x88B48546(unused, chan 0..24, data, len) which calls the callback with link = chan + 0x22.

#### Output path (capture)
- Central writer 0x88B3BCE6(link, str), about 50 callers. Link 0x3B -> 0x80F36518; link == ctx[7] -> MUX_Write(str, strlen, ctx[8]); link-0x22 < 0x19 -> channel callback in ctx+0x2C (0x81C378A4, registered by 0x88B48536) with buffer 0x81E6361C; else MUX_Write.
- Kernel MUX_Write 0x81790360(data, len, link) is the single choke point for text and PPP bytes (non-MUX: UART write 0x8125D11E; MUX: 07.10 framing 0x816A4016). Hook it, or register a callback through 0x88B48536.

#### AT command keyword records (user.bin)
+SFUN 0x88A375CC, +CFUN 0x886FB9A0, +CPIN 0x88A36CD4, +COPS 0x881BD9B0, +CREG 0x8848CC08, +CGREG 0x886FB708, +CEREG 0x8848D9A0, +CLCC 0x88C50880, +CMGF 0x88A36F14, +CMGS 0x88A36F34, +CNMI 0x8848CE30, +CGDCONT 0x88A36DCC, +CGACT 0x88C50A40, +CGDATA 0x88C50A88, +CGATT 0x886FB6C0, +CGPADDR 0x88C50A80, +CSQ 0x8848CC40, +CHUP 0x88A37234, +CHLD 0x886FB5C8, +VTS 0x881BD9A8, +CMGR 0x881BDB68, +CMGL 0x88A36F1C, +CSCA 0x88A36F64, +CLIP 0x88A36CDC, +CPMS 0x886FB760, +CSMS 0x881BDB58, +CGEREP 0x881BDAE8, +CIMI 0x88C50930, +CPAS 0x8848CBD8, +CGSN 0x886FB648, +CGMR 0x88A36D94. ATC handlers call the MN API through user veneers, e.g. power-on veneer 0x8838BCCC -> 0x8150B3EE, PDP activate at 0x88BD527E -> 0x815DFFE8.

#### MN event delivery (Route B)
- Kernel server.c registry: SCI_RegisterMsg 0x8110DFAC(service, start_bit, end_bit, 0) from the receiving thread; notify 0x8110DEE4(service, event_id, argv) builds a signal (+0 code u16, +2 size u16, +12 sender, params at +16) and sends via SCI_SendSignal 0x8151AD70. Event id = (service<<8)+bit. Default callbacks: svc 7 0x80FB2EAC, 10 0x811CF394, 8 0x80FD4F36, 12 0x816F3612, 9 0x80FAC35E, 14 0x81017BD0, 11 0x80FE2258, 13 0x8156670C. A replacement task would create a thread with a queue, register, then SCI_GetSignal 0x8151A402 / free 0x8151EBE2.
- Phone events -> signals: 0x700->0xA101 (NETWORK_STATUS_IND), 0x701->0xA10E, 0x702->0xA10F (SIM_NOT_READY_IND), 0x70E->0xA102 (PLMN_LIST_CNF), 0x70F->0xA103, 0x728->0xA127, 0x729->0xA128 (PS_POWER_OFF_CNF), 0x72A->0xA129, 0x72B->0xA12A, 0x707->0xA117. Call: 0xA15F START_IND, A160 ALERTING, A161 SETUP_COMPLETE_IND, A162 SETUP_COMPLETE_CNF, A163 DISCONNECTED_IND, A164 CALL_ERR_IND, A165 SETUP_IND. SMS: 0xA1C5 SEND_SMS_CNF, A1C6 WRITE_SMS_CNF, A1C8 SMS_IND, A1C9 STATUS_REPORT_IND. GPRS events 0x900..0x917 -> 0xA1AA, A1A7, A1A6, A1A5, A1AC.. A1BB (0x916 -> 0xA1BA MODEM_ACTIVATE_PDP_CONTEXT_IND).

#### MN request functions (kernel)
- Power on PS: 0x8150B3EE(dual_sys) (request 0x2050); SIM power on 0x8150B7C0(dual_sys) (0x2051).
- Calls: CC_MakeCallReq 0x8174C635(sim, call_type, address180*, subaddr*, ...); CC_ConnectCallReq 0x8174CE43(dual_sys, call_id, 0); CC_ReleaseCallReq 0x8174CE89(dual_sys, call_id, cause, 0); DTMF 0x8174D1A3 / 0x8174D231.
- SMS: MNSMS_SendSmsEx 0x8119662D(dual_sys, smsc, tpdu254, flag); MNSMS_ReadSms 0x81195CFD.
- PDP: SetInteralPdpContextEx 0x815DF838 (request 0x2075, ctx 1..11, APN <= 100); SetPdpContextPcoCipherEx 0x815E138C; Activate 0x815DFFE8(dual_sys, is_all, u32 pdp_id[], handle < 9, callback, flag) (request 0x2079); Deactivate 0x815DFB6C; GetPdpContext 0x815E0E3C. Return 0 = accepted.

#### Data path
- The TCP/IP stack (InterNiche, tcpip_main) is in the USER image, not the kernel. TCPIPPS adapter init 0x882B6166 registers receive/tx-check pointers in kernel mngprs_data.c (0x80FABCC6 -> 0x81C3AF50, 0x80FABCF8 -> 0x81C3AF54, 0x80FABC94 -> 0x81C3AF4C, 0x80FAB3D8 -> 0x81C3AF5C). Transmit is kernel 0x80FABB5A (veneer 0x8838A87C).
- PPP over MUX in the user stack: link registered via MUX_DTI_Create 0x8179030C(link, cb) (veneer 0x88B4A250), destroyed by 0x817902C0; MPPP_SetPPPInterface at 0x88512C90.

### Inference (not verified)
- Handler 0xA127 is PS_POWER_ON_CNF (ATC waits on it after PowerOnPs); 0xA12A is SIM power-off.
- A Linux pppd could be attached by faking a MUX link (type 2, state 2 in table 0x81E97CD0), hooking MUX_Write 0x81790360 into a pty and feeding MUX_Forward_Up 0x80F65C0C. Needs ATD*99# / +CGDATA to make ATC set up MPPP_SetPPPInterface.
- Kernel DsmPpp.c (0x812372BA..0x81237582) is a DSM net interface and probably not reachable from AT data mode.

### Not determined
- Mapping of AT command table entries to handler functions.
- Which link receives URCs (+CREG, RING, +CMTI etc.).
- Exact names of GPRS signal codes (attach, activate CNF).
- Kernel consumer of the TCPIPPS RX pointers; who creates tcpip_main.
- Whether ATC depends on app state (for example MMIAPIPHONE_IsAllowPowerOnPs, 0x88B32A52).
- Voice audio under the AT route needs T_AUDIO, which is parked in mocord: unverified risk.
- Whether PPP is actually available (some "no ppp supported" log strings at 0x882B6D50, 0x882B6DC4, 0x885934CC; referenced from 0x882B6A58, 0x882B6B04, 0x8859311E; condition not analysed).
- Meaning of 0x81505DCC(dual_sys, 0/1) and 0x815E12A6(dual_sys, 0) in the power-on sequence.
- Fields of the 328-byte NETWORK_STATUS_IND struct.

<a id="11-mocor-modem"></a>

## Stock MOCOR modem interface: exact-dump evidence

Verified statically on 2026-11-06. These findings identify stock entry points;
they do not make the current bare-metal WeaverOS RAM build capable of calls,
SMS or mobile data. No modem function was executed, no call or SMS was made,
and no phone partition was written during this work. There is deliberately no
callable binding yet.

The machine-readable evidence is [`src/re/mocor-modem.json`](../src/re/mocor-modem.json).
It records raw import words, exact kernel entry bytes, source-image hashes,
observed arguments, uncertainty and event identifiers. Function labels in that
file describe observed behavior; they are not recovered SDK declarations.

### Use the phone's exact kernel

| Image | SHA-256 | Address of file offset zero |
| --- | --- | --- |
| `dump/hello-20261106-092734/kernel.bin` | `de89d6c9d8bd2f1b80e794d51c4ef1dfe7b5e7ed66be507f58c5501a12cf7207` | `0x80e65e00` |
| `dump/backup-20261106-093440/user.bin` | `efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf` | `0x88000000` |

Both have a 512-byte DHTB header. Kernel payload starts at `0x80e66000`;
User payload starts at `0x88000200`.

**The older `KERNEL_IMG.i64` / `work/KERNEL_IMG.elf` is a different kernel
image, not merely the same image at a different base.** Its payload SHA-256 is
`8355dfde25661902c05cbb9cfaa3f66928b4a41d590935475be355220f10503f`;
the phone's kernel payload SHA-256 is
`5bd156e6684fe7be69f8a9ddcff39cda3275d19339b49b5bb67187ec8d7e7a02`.
Matching entry bytes occur at varying offsets:

| Exact phone code address | Older DB matching code address | Why a single base delta fails |
| --- | --- | --- |
| `0x8174c634` (dial) | `0x208e663c` | Eight bytes beyond the predicted `0x208e6634` |
| `0x81195fcc` (native SMS) | `0x2032fd50` | Different displacement in this region |

The scratch ELF `/mnt/data/agent-scratch/itel-mocor/kernel-exact.elf` contains
only the phone dump payload, mapped at `0x80e66000`. Its IDA analysis completed;
all kernel functions below were inspected in this exact image. To reproduce
without that scratch file, load the raw kernel dump at `0x80e65e00` and treat
the header as data. The User analysis ELF at
`/mnt/data/agent-scratch/itel-mocor/user-analysis.elf` was compared byte for byte
with the complete User dump payload and matches.

### Verified entry points and limits

User imports have the ARM bytes `04 f0 1f e5` (`ldr pc,[pc,#-4]`) followed by
the absolute kernel pointer. The kernel pointers below include the Thumb bit;
clear bit zero when locating their instruction bytes.

| Operation | User import veneer | Exact kernel pointer | Observed argument shape |
| --- | --- | --- | --- |
| Originate call | `0x880d9c20` | `0x8174c635` | Nine machine-word arguments; partial semantics below |
| Answer call | `0x880da008` | `0x8174ce43` | `(sim, call_id)` |
| Release call | `0x880da0a8` | `0x8174ce89` | `(sim, call_id, cause)`; stock also passes an unused fourth zero |
| Read cached SMSC | `0x880d9aa4` | `0x81195f89` | `(sim, address180_out)` |
| Send encoded SMS TPDU | `0x8838a9f4` | `0x8119662d` | `(sim, encoded_smsc, tpdu254, opaque_flag)` |
| Send native SMS structure | `0x8838b98c` | `0x81195fcd` | `(sim, native_sms576, storage, arg4, arg5)` |

These functions use existing per-SIM globals, allocations and queued modem
requests. Address validation alone cannot make them safe before MOCOR starts.
The observed ordinary User paths select SIM indices zero or one; the complete
multi-system enum is not recovered.

Answer disassembly at `0x8174ce42` rejects `call_id >= 7`, allocates 152 bytes,
writes the call ID at request offset 8, queues request `8196 / 0x2004`, and
returns zero after queueing or one on failure. The stock call site is
`0x880e16c2` in `0x880e1678`, whose trace names `CC_ConnectCallReq`.

Release at `0x8174ce88` checks the same call ID bound, allocates 340 bytes,
stores the cause at offset 12, and queues `8197 / 0x2005`. Stock active-call
release at `0x880e1966` uses cause 16 for its ordinary path; other states use
other causes. The native return is zero after queueing. Neither return means
the network has completed the requested action.

The dial call site `0x880e051a` in `0x880e00b8` supplies:

```
(sim, call_type, address180_number, optional_subaddress32,
 arg5, 0, arg7, arg8, 0)
```

The ordinary stock path uses `call_type = 0`; emergency/special paths use other
values. Do not name the remaining arguments CLIR or emergency flags in a
binding yet: their complete semantics remain unresolved. The kernel copies
`arg5` to its internal request at offset 240. Helper `0x8174bb82` creates a
436-byte request and queues `8194 / 0x2002`. The dialer can change the supplied
number buffer. Stock User code checks a zero/nonzero return, but Hex-Rays
currently emits `void` because the function shares an epilogue. The exact
assembly at `0x8174c254` restores the stack and branches to `0x8174bcaa`;
resolve all success and failure paths before declaring a callable prototype.

### Address buffers are not interchangeable

The native number/SMSC buffer copied by stock code is 180 bytes:

| Offset | Width | Verified interpretation |
| --- | --- | --- |
| 0 | `u32` | Number type; stock ASCII conversion sets 1 for a leading `+`, otherwise 0 |
| 4 | `u32` | Numbering plan; ordinary stock dial sets 1 |
| 8 | `u16` | Number of BCD bytes; ordinary dial rejects more than 20 |
| 10 | 6 bytes | Unresolved/reserved in observed buffer |
| 16 | 164 bytes | Address payload; ordinary phone-number BCD uses its first 20 bytes |

This is a verified partial layout, not a complete SDK type. User conversion
`0x88b2d280` and its caller `0x880e00b8` establish the number fields. Exact
kernel helper `0x810277a8`, called by the SMSC getter, writes the same offsets
and clamps cached SMSC BCD length to ten bytes. The getter returns zero when
SMSC is present, or `1048584 / 0x100008` when absent.

The encoded SMS API instead expects a separate SMSC representation: `u16`
length at offset 0, TON/NPI at offset 2, and BCD digits at offset 3. Length
includes TON/NPI. Stock `0x884520e0` constructs the byte as
`0x80 | (type << 4) | plan` and calls the import at `0x88452314`.
The kernel rejects `length - 1 >= 12`. Passing the 180-byte native structure
directly to the encoded API would be wrong.

TPDU input has a `u16` byte length followed by TPDU bytes. The normal kernel
path asserts length at most 251 and copies **254 bytes including the length**,
so the entire 254-byte input must be readable regardless of actual payload
length. Stock uses a zeroed 256-byte local. Argument four is narrowed to a
byte in the internal request; its meaning has not yet been established. The
kernel also has an alternate path which converts the TPDU to a 576-byte
native SMS. Full alternate-path limits need review before implementation.

The native-SMS send function reads a 576-byte structure. Its destination
address starts at offset 20, and its SMSC flag/address are at offsets
200/204. It may fill the SMSC itself. The complete encoding, ownership and
structure contract remain unresolved. Both send forms are asynchronous;
zero means immediate acceptance, not message delivery.

### SMS events identified in the stock dispatcher

`0x88b58d96` switches on event IDs and prints diagnostic strings which identify
these cases unambiguously:

| Event | Name | Stock handler | Trace string |
| --- | --- | --- | --- |
| `41413 / 0xa1c5` | `APP_MN_SEND_SMS_CNF` | `0x88b5c3ec` | `0x88b58fbc` |
| `41414 / 0xa1c6` | `APP_MN_WRITE_SMS_CNF` | — | `0x88b59054` |
| `41416 / 0xa1c8` | `APP_MN_SMS_IND` | `0x88ae99ac` | `0x88b58fe0` |
| `41417 / 0xa1c9` | `APP_MN_SMS_STATUS_REPORT_IND` | `0x88ae9d00` | `0x88b59000` |

Incoming SMS is **41416**. A preliminary investigation message incorrectly
called 41414 incoming SMS; the exact dispatcher proves that 41414 is the
storage-write confirmation.

The send-confirmation handler reads a `u32` result at indication offset 16
and a SIM/system index at offset 24, treating result zero as successful send
confirmation. This is distinct from the delivery-report event. Indication
ownership, minimum lengths, acknowledgement and receive-body decoding are not
yet recovered. Do not consume or free an indication before the stock handler
has processed it. Incoming-call/connected/released event layouts also remain
to be decoded.

### Packet-data leads, not working 4G

Stock User function `0x88ab9244` traces `MMIPDP_ActiveInternalPdp` and calls:

| Trace/API spelling | User veneer | Exact kernel pointer |
| --- | --- | --- |
| `MNGPRS_SetInteralPdpContextEx` | `0x8838bd64` | `0x815df839` |
| `MNGPRS_SetPdpContextPcoCipherEx` | `0x8838bd74` | `0x815e138d` |

The first trace uses `Interal`, exactly as stock spells it. The caller selects
`IP`, `IPV6` or `IPV4V6` and passes APN data from `link_info + 215`. The exact
kernel validates context IDs 1 through 11, limits the APN to 100 characters,
and queues request `8309 / 0x2075`. The PCO helper checks non-null strings of
at most 64 characters. These are configuration leads. The many stack
arguments in the first function and a fifth caller argument omitted by the
second function's current decompilation need ABI work.

No current-RAT/LTE enum, signal/operator query, LTE network-mode setter, PDP
activation sequence, data-interface binding or successful IP transaction has
been verified. Finding PDP configuration does not establish LTE registration
or usable internet.

### Safe integration plan and remaining prerequisites

The approach is to reuse the stock libraries already driving the modem:
WeaverOS supplies the UI and a narrow adapter, while stock MOCOR continues to
manage the radio, SIM, calls, SMS, audio and packet-data services. This is not
a replacement modem stack or an SDK port into the bare-metal image.

1. Prove a reversible RAM-loading path into an already initialized stock
   runtime. The current fpdoom RAM boot does not retain that runtime. Loading
   a stock kernel image is also insufficient without scatter initialization,
   task setup, firmware services and the stock MMI initialization sequence.
   No such runtime-loading path has been demonstrated here.
2. Preserve stock `T_P_APP` dispatch and service registrations. Investigate a
   bounded idle-window overlay/render hook, returning to the original stock
   handler. Replacing the whole MMI task risks dropping initialization and
   the asynchronous call/SMS events it owns. The overlay hook is a plan,
   not a verified deployable loader.
3. Complete the ABI, event ownership and audio-routing work; marshal commands
   onto the established MMI thread. Validate exact firmware hashes and entry
   bytes, then perform read-only registration/SIM queries before initiating
   any operation. Unknown or uninitialized state must report unavailable.
4. Verify one expected dial/send operation and its real asynchronous result;
   add receive handling while leaving stock processing alive. Treat accepted,
   connected, sent and delivered as separate states. Only then connect the
   shell's `Platform` methods.
5. Decode registration/RAT and packet-data APIs separately, then test APN
   activation and real network traffic. Do not label a bearer 4G based on a
   selected setting or successful context configuration.

All deployment remains RAM-only. BOOT0, BOOT1, KernelImg and other partitions
must not be written as part of this work. Parent-agent coordination owns
phone/USB tests and commits; this evidence change itself contains no build
or deployment step.

<a id="17-mocor-services"></a>

## Stock MOCOR OS Services & Signal Structures for WeaverOS

Verified statically from phone dumps (`dump/hello-20261106-092734/kernel.bin` and
`dump/backup-20261106-093440/user.bin`) on 2026-11-06.

This document specifies the exact stock MOCOR entry points, parameters, and
asynchronous signal structures required for **WeaverOS Stage 2** on the
itel IT9220 (Unisoc UMS9117, Cortex-A7).

The machine-readable definition file is located in `/mnt/data/agent-scratch/radio-re/services.json`.

---

### 1. Image Bases & Calling Conventions

- **KernelImg Base**: `0x80E65E00` (file offset 0, DHTB header); code payload starts at `0x80E66000`.
- **UserImg Base**: `0x88000000` (file offset 0, DHTB header); code payload starts at `0x88000200`.
- **ARM Veneer Format**: 8 bytes per import in UserImg:
  ```arm
  ldr pc, [pc, #-4]
  .word <kernel_target_address>   ; Bit 0 set for Thumb
  ```
- **Thread Context**: All high-level MMI APIs and signal handlers must be marshaled onto
  or called from the `T_P_APP` thread (`APP_Task`). Low-level kernel veneers interact
  directly with the modem/audio queues.

---

### 2. Voice Calls

#### 2.1 Function Entry Points

| Operation | Level | Symbol / Address | Veneer | Kernel Target | Parameters / Prototype |
|---|---|---|---|---|---|
| **Dial (Make Call)** | High-Level MMI | `MMIAPICC_MakeCall`<br>`0x880e1d24` | — | — | `(dual_sys, number_str, number_len, call_type, call_origin, sim_account, flag1, flag2)` |
| **Dial (Low-Level)** | Kernel Import | `CC_MakeCallReq`<br>`0x8174c635` | `0x880d9c20` | `0x8174c635` | `(sim, call_type, address180, subaddr32, arg5, arg6, arg7, arg8, arg9)` |
| **Answer** | High-Level MMI | `MMICC_AnswerCall`<br>`0x880e6190` | — | — | `void MMICC_AnswerCall(void)` |
| **Answer (Low-Level)** | Kernel Import | `CC_ConnectCallReq`<br>`0x8174ce43` | `0x880da008` | `0x8174ce43` | `(dual_sys, call_id, 0)` |
| **Hangup** | High-Level MMI | `MMIAPICC_HangUpCall`<br>`0x880e5506` | — | — | `int MMIAPICC_HangUpCall(uint32_t cause)` |
| **Release Active** | Mid-Level MMI | `CC_ReleaseActiveCall`<br>`0x880e18f2` | — | — | `int CC_ReleaseActiveCall(void)` |
| **Release (Low-Level)**| Kernel Import | `CC_ReleaseCallReq`<br>`0x8174ce89` | `0x880da0a8` | `0x8174ce89` | `(dual_sys, call_id, cause, 0)` |

#### 2.2 Dialing Semantics (`MMIAPICC_MakeCall`)

Ordinary outgoing calls call `MMIAPICC_MakeCall` (`0x880e1d24`):
```c
void MMIAPICC_MakeCall(
    uint32_t dual_sys,            // 0 = SIM1, 1 = SIM2
    const uint8_t *number_str,   // ASCII digits (e.g., "01029914996" or "+201029914996")
    uint32_t number_len,         // Length of string (e.g., 11)
    uint32_t call_type,          // 0 = Normal voice call
    uint32_t call_origin,        // 0
    uint32_t sim_account,        // dual_sys (0 or 1)
    uint32_t flag1,              // 0
    uint32_t flag2               // 0
);
```
`MMIAPICC_MakeCall` automatically handles ASCII-to-BCD conversion via `0x88b2d280` into the
180-byte `address180` structure and invokes kernel veneer `0x880d9c20`.

#### 2.3 Answer Semantics (`MMICC_AnswerCall` / `CC_ConnectCallReq`)

When an incoming call is ringing (call state 4), `MMICC_AnswerCall` (`0x880e6190`) invokes
`CC_ConnectCallReq` (`0x880e1678` -> veneer `0x880da008`):
```c
int CC_ConnectCallReq(
    uint32_t dual_sys,  // SIM index (0 or 1)
    uint8_t call_id,    // Call ID assigned in SETUP_IND (0..6)
    uint32_t param3     // 0
);
```
Returns `0` upon queuing to the modem, or `1` on error.

#### 2.4 Hangup Semantics (`MMIAPICC_HangUpCall` / `CC_ReleaseCallReq`)

```c
int MMIAPICC_HangUpCall(uint32_t cause);
```
Standard cause codes:
- `16` (`0x10`): Normal call clearing (user pressed End / red key during active call).
- `17` (`0x11`): User busy (reject incoming call).

The underlying kernel call is:
```c
int CC_ReleaseCallReq(
    uint32_t dual_sys,  // SIM index (0 or 1)
    uint8_t call_id,    // Call ID (0..6)
    uint32_t cause,     // 16 = normal, 17 = busy
    uint32_t unused     // 0
);
```

---

#### 2.5 Call State Signals (Received by MMI Task)

All call signals are routed through `MMICC_HandlePsMsg` (`0x880e467c`).

##### Signal 41311 (`0xa15f`): `APP_MN_CALL_START_IND`
Fired when outgoing call initiation starts.
- **Handler**: `0x880e4226` (`CC_CallStartInd`)
- **Structure offsets**:
  - `+16` (`uint8_t`): `call_id` (0..6)
  - `+200` (`uint32_t`): `dual_sys` (0 or 1)
  - `+208` (`uint8_t`): `is_ip_call` (1 = VoLTE/IMS, 0 = CS)

##### Signal 41312 (`0xa160`): `APP_MN_ALERTING_IND`
Fired when the remote end is alerting (ringing / ringback).
- **Handler**: `0x880e4128` (`CC_CallAlertingInd`)
- **Structure offsets**:
  - `+16` (`uint8_t`): `call_id` (0..6)
  - `+20` (`uint32_t`): `alerting_type` (0 = remote alerting)
  - `+24` (`uint32_t`): `dual_sys` (0 or 1)
  - `+128` (`uint8_t`): `is_ip_call`

##### Signal 41313 (`0xa161`): `APP_MN_SETUP_COMPLETE_IND` / 41314 (`0xa162`): `CNF`
Fired when call connects and speech channel opens.
- **Handler**: `0x880e3f4e` / `0x880e3b5a`
- Activates voice codecs and audio routing.

##### Signal 41315 (`0xa163`): `APP_MN_CALL_DISCONNECTED_IND`
Fired when a call is disconnected / terminated by network or peer.
- **Handler**: `0x880e3928` (`CC_CallDisconnectedInd`)
- **Structure offsets**:
  - `+16` (`uint8_t`): `call_id` (0..6)
  - `+20` (`uint32_t`): `cause` (Disconnect cause code, e.g. 16)
  - `+28` (`uint32_t`): `dual_sys` (0 or 1)
  - `+32` (`uint8_t`): `diag_cause`

##### Signal 41316 (`0xa164`): `APP_MN_CALL_ERR_IND`
Fired on call error.
- **Handler**: `0x880e3928`

##### Signal 41317 (`0xa165`): `APP_MN_SETUP_IND` (Incoming Call)
Fired when the network indicates an incoming call.
- **Handler**: `0x880e27d4` / `0x880e2178` (`CC_CallSetupIndEx`)
- **Total Payload Size**: 264 bytes
- **Structure offsets**:
  - `+16` (`uint8_t`): `call_id` (0..6)
  - `+17` (`uint8_t`): `calling_num_present` (1 = number present, 0 = private/withheld)
  - `+20` (`uint32_t`): `number_type` (1 = international with leading `+`)
  - `+36` (`uint16_t`): `bcd_len` (Number of valid BCD bytes)
  - `+38` (`uint8_t[20]`): `bcd_number` (BCD nibble-swapped phone number)
  - `+116` (`uint32_t`): `dual_sys` (0 = SIM1, 1 = SIM2)
  - `+120` (`uint32_t`): `call_type` (2 = VoLTE, 0 = CS)
  - `+128` (`uint32_t`): `is_ip_call`
  - `+132` (`char[128]`): `calling_uri` (SIP / IMS URI if available)

---

### 3. Short Message Service (SMS)

#### 3.1 Function Entry Points

| Operation | Level | Symbol / Address | Veneer | Kernel Target | Parameters / Prototype |
|---|---|---|---|---|---|
| **Send SMS (High-Level)**| MMI API | `MMISMSAPP_SendSmsWithData`<br>`0x88089d24` | — | — | `(dual_sys, save_option, body_ptr, body_len, num_chars, callback)` |
| **Add Recipient** | MMI Helper | `MMISMS_AddRecipient`<br>`0x88b5c630` | — | — | `(dest_str, dest_len, recip_list)` |
| **Clear Recipients** | MMI Helper | `MMISMS_ClearRecipients`<br>`0x88b5c624` | — | — | `void MMISMS_ClearRecipients(void)` |
| **Send TPDU (Low-Level)**| Kernel Import| `MNSMS_SendSmsEx`<br>`0x8119662d` | `0x8838a9f4` | `0x8119662d` | `(dual_sys, smsc, tpdu254, opaque_flag)` |
| **Send Native** | Kernel Import| `MNSMS_SendSms`<br>`0x81195fcd` | `0x8838b98c` | `0x81195fcd` | `(dual_sys, native576, storage, arg4, arg5)` |
| **Read SMS (High-Level)**| MMI API | `MMISMSAPP_ReadSms`<br>`0x88089240` | — | — | `(dual_sys, storage, record_id, ...)` |
| **Read SMS (Low-Level)** | Kernel Import| `MNSMS_ReadSms`<br>`0x81195cfd` | `0x880d9aac` | `0x81195cfd` | `(dual_sys, storage, record_id)` |

#### 3.2 High-Level Send Procedure (`MMISMSAPP_SendSmsWithData`)

Sending an SMS through the MMI stack:
```c
// 1. Clear recipient list
MMISMS_ClearRecipients(); // 0x88b5c624

// 2. Add destination number (ASCII, e.g. "+201029914996")
MMISMS_AddRecipient(dest_num, strlen(dest_num), recip_list); // 0x88b5c630

// 3. Send SMS content
MMISMSAPP_SendSmsWithData(
    dual_sys,     // 0 = SIM1, 1 = SIM2
    save_option,  // 1 = Save copy to Sent folder, 0 = Do not save
    body_ptr,     // Pointer to UCS2 / text payload
    body_len,     // Length in bytes
    num_chars,    // Number of characters
    0             // Callback pointer (or 0)
); // 0x88089d24
```

#### 3.3 Low-Level Read Procedure (`MNSMS_ReadSms`)

```c
int MNSMS_ReadSms(
    uint32_t dual_sys,   // 0 = SIM1, 1 = SIM2
    uint32_t storage,    // 1 = ME (flash storage), 2 = SIM storage
    uint16_t record_id   // SMS record index
);
```
Sends modem request `8286` (`0x205e`). Result arrives asynchronously via signal `41391` (`APP_MN_READ_SMS_CNF`).

---

#### 3.4 SMS Signals (Received by MMI Task)

##### Signal 41416 (`0xa1c8`): `APP_MN_SMS_IND` (Incoming SMS)
Fired whenever an incoming SMS arrives from the network.
- **Handler**: `0x88ae99ac`
- **Structure offsets**:
  - `+20` (`uint16_t`): `record_id` (Index in storage)
  - `+24` (`uint32_t`): `storage` (1 = ME, 2 = SIM)
  - `+28` (`uint8_t`): `dcs` (Data Coding Scheme: 7-bit GSM, 8-bit, UCS2)
  - `+212` (`struct address180`): Sender phone number structure:
    - `+220` (`uint8_t`): `bcd_len` (Number of sender BCD bytes)
    - `+228` (`uint8_t[20]`): `bcd_digits` (Sender BCD digits)
  - `+397` (`uint8_t`): `concat_total_parts` (Total parts if multipart SMS; 0 if single)
  - `+400` (`uint32_t`): `concat_part_index` (Current part index)
  - `+416` (`uint32_t`): `message_ref`
  - `+428` (`uint8_t[7]`): `scts` (Service Center Time Stamp: YY MM DD HH MM SS TZ)
  - `+435` (`uint8_t[]`): `content` (SMS body text payload)
  - `+832` (`uint32_t`): `dual_sys` (0 = SIM1, 1 = SIM2)

##### Signal 41413 (`0xa1c5`): `APP_MN_SEND_SMS_CNF`
Fired when the network acknowledges SMS transmission.
- **Handler**: `0x88b5c3ec`
- **Structure offsets**:
  - `+16` (`uint32_t`): `result` (`0` = Sent successfully, nonzero = error)
  - `+24` (`uint32_t`): `dual_sys` (0 or 1)

##### Signal 41414 (`0xa1c6`): `APP_MN_WRITE_SMS_CNF`
Fired when an SMS storage write finishes.

##### Signal 41417 (`0xa1c9`): `APP_MN_SMS_STATUS_REPORT_IND`
Fired when an SMS delivery report arrives.
- **Handler**: `0x88ae9d00`

---

### 4. Audio & Volume Control

| Operation | Symbol / Address | Veneer | Parameters / Notes |
|---|---|---|---|
| **Set Call Volume** | `MMIAPICC_SetCallVolume`<br>`0x8804bb3e` | — | `volume` (1..7). Sets active voice call volume. |
| **Microphone Mute** | `MMICC_EnableMute`<br>`0x8804c054` | — | `is_mute` (1 = mute mic, 0 = unmute). Calls audio_service command 18 (`0x88a8f150`). |
| **Speaker Mute** | `ARMVB_SetDownlinkMute`<br>`0x8867faee` | — | `is_mute` (1 = mute receiver/speaker, 0 = unmute). |
| **Play Tone** | `AUD_GenericTonePlay`<br>`0x88166976` | — | `(dev, tone_id, volume, duration_ms)`. `tone_id` (0..11), `volume` (0..7), `duration_ms` (-1 for continuous). |
| **Stop Tone** | `AUD_GenericToneStop`<br>`0x881667c8` | — | `void AUD_GenericToneStop(void)` |
| **Play Audio/Ring File**| `MMISRVAUD_Play`<br>`0x88b79262` | — | Plays MP3 / AMR / WAV audio / ringtone files. |
| **Set Profile Volume** | `SetEnvSetOptValue`<br>`0x8837dd02` | — | `(opt, value, 0)`: opt 0 = Call Ring (0..7), opt 2 = SMS Tone (0..7), opt 4 = Key Tone (0..7), opt 14 = FM Radio (0..7), opt 15 = Media Volume (0..7). |

---

### 5. FM Radio

All FM Radio hardware control routes through Spreadtrum / Unisoc kernel drivers with direct UserImg veneers:

| Operation | Symbol / Address | Veneer | Kernel Target | Parameters / Notes |
|---|---|---|---|---|
| **FM Driver Init** | `FM_Init`<br>`0x811c76a9` | `0x8838be7c` | `0x811c76a9` | Initializes chip interface. |
| **FM Power On** | `FM_Open`<br>`0x811c7a3b` | `0x8838be84` | `0x811c7a3b` | Powers on FM receiver chip. |
| **FM Power Off** | `FM_Close`<br>`0x811c7ac3` | `0x8838be8c` | `0x811c7ac3` | Powers off FM receiver chip. |
| **FM Stop Stream** | `FM_PlayStop`<br>`0x811c7a7d` | `0x8838b6cc` | `0x811c7a7d` | Stops audio playback stream. |
| **Set Frequency (Tune)**| `FM_ManualSeek`<br>`0x811c7b25` | `0x8838be94` | `0x811c7b25` | `(freq_100khz, 1, 0, 0)`. Valid range: `875`..`1080` (87.5 MHz to 108.0 MHz, 100 kHz units). |
| **FM Auto Seek** | `FM_AutoSeek`<br>`0x811c7b7f` | `0x8838b6c4` | `0x811c7b7f` | `(start_freq, direction, step, callback)` |
| **FM Soft Mute** | `FM_Softmute`<br>`0x811c7c4d` | `0x8838aa94` | `0x811c7c4d` | Mutes FM audio stream. |
| **FM Unsoft Mute** | `FM_UnSoftmute`<br>`0x811c7c6f` | `0x8838aa9c` | `0x811c7c6f` | Unmutes FM audio stream. |
| **FM Volume** | `ARMVB_FM_SetVolume`<br>`0x88682518` (corrected 2026-11-09; `0x8868252e` is inside it; takes 2 args) | — | — | Sets FM audio hardware volume (0..7). |
| **FM Mute** | `ARMVB_FM_SetMute`<br>`0x886820ca` (corrected 2026-11-09; `0x886820f2` is inside it) | — | — | `(is_mute)`: 1 = mute, 0 = unmute. |

---

### 6. Battery & Fuel Gauge (Reference)

- **Battery Reading**: `CHGMNG_GetModuleInfo` (Kernel `0x80ea8073`, User veneer `0x8838bb44`).
  Returns pointer to persistent 52-byte struct `CHGMNG_STATE_INFO_T`:
  - `+0x00`: `uint32_t vbat_vol` (Battery voltage in mV, e.g. 3850)
  - `+0x04`: `uint32_t charging_current` (Charging current in mA)
  - `+0x08`: `uint32_t charger_type`
  - `+0x0c`: `uint32_t charger_state` (0 = Unplugged, 1 = Charging, 2 = Full)
  - `+0x10`: `uint32_t bat_remain_cap` (Battery remaining percentage: 0..100 %)
  - `+0x14`: `int32_t battery_temp` (Battery temperature in °C)
- **Charging Signals**:
  - `41985` (`0xa401`): `CHR_CAP_IND` (Battery percentage changed)
  - `41986` (`0xa402`): `CHR_CHARGE_START_IND` (Charger connected)
  - `41987` (`0xa403`): `CHR_CHARGE_END_IND` (Charger disconnected / charge complete)
  - `41992` (`0xa408`): `CHR_WARNING_IND` (Low battery alert)

---

### 7. RTC / Real-Time Clock (Reference)

- **Read System Time**: `TM_GetSysTime` (Kernel `0x8127e5cf`, User veneer `0x880da1b8`)
  - Argument: `SCI_TIME_T *time_ptr` (3 bytes: `sec`, `min`, `hour`).
- **Read System Date**: `TM_GetSysDate` (Kernel `0x8127e54f`, User veneer `0x880da1c0`)
  - Argument: `SCI_DATE_T *date_ptr` (6 bytes: `year` uint16, `mon` uint8, `mday` uint8, `wday` uint8).
- **Set System Time**: `TM_SetSysTime` (Kernel `0x8127e105`, User veneer `0x88604cc0`)
- **Set System Date**: `TM_SetSysDate` (Kernel `0x8127e2c3`, User veneer `0x88604cb8`)
- **Hardware Register Read**: `RTC_GetTime` (Kernel `0x80f4ec03`).

---

### 8. Summary Checklist for WeaverOS Stage 2 Integration

1. **Incoming Call Interception**:
   - Filter signal `41317` (`0xa165` `APP_MN_SETUP_IND`) in WeaverOS signal hook.
   - Extract `caller_number` from `+38` (length at `+36`) and `call_id` from `+16`.
   - Present WeaverOS Call UI; trigger `MMICC_AnswerCall` (`0x880e6190`) on green key or `MMIAPICC_HangUpCall(17)` (`0x880e5506`) on red key.
2. **Call Progress Tracking**:
   - Track `41311` (started), `41312` (alerting), `41313`/`41314` (connected/audio active), `41315` (disconnected).
3. **Outgoing Calls**:
   - Call `MMIAPICC_MakeCall(sim, ascii_number, strlen(ascii_number), 0, 0, sim, 0, 0)`.
4. **SMS**:
   - Receive: Intercept `41416` (`0xa1c8` `APP_MN_SMS_IND`), extract sender at `+212`, body at `+435`.
   - Send: Add recipient via `MMISMS_AddRecipient(dest, len, list)` and invoke `MMISMSAPP_SendSmsWithData(...)`.
5. **FM Radio**:
   - Open via `FM_Open` (`0x8838be84`), tune via `FM_ManualSeek(freq, 1, 0, 0)` (`0x8838be94`), close via `FM_Close` (`0x8838be8c`).

---

### 9. Stage 2 UserImg Struct Layouts & C/Rust Declarations

Verified and implemented in `os/userimg/src/services.rs` and `os/userimg/src/glue.c`.

#### 9.1 Signal 41317 (`APP_MN_SETUP_IND`) Layout (264 bytes)

```c
typedef struct __attribute__((packed)) {
    uint16_t signal_code;         // offset 0x00 (41317 / 0xa165)
    uint16_t signal_size;         // offset 0x02 (264 bytes)
    void*    pre_ptr;             // offset 0x04 (ThreadX queue link)
    void*    suc_ptr;             // offset 0x08 (ThreadX queue link)
    uint32_t sender;              // offset 0x0c
    uint8_t  call_id;             // offset 0x10 (16): Call ID 0..6
    uint8_t  calling_num_present; // offset 0x11 (17): 1 = present, 0 = private
    uint8_t  reserved1[2];        // offset 0x12 (18..19)
    uint32_t number_type;         // offset 0x14 (20): 1 = international ('+')
    uint8_t  reserved2[12];       // offset 0x18 (24..35)
    uint16_t bcd_len;             // offset 0x24 (36): number of valid BCD bytes
    uint8_t  bcd_number[20];      // offset 0x26 (38..57): 3GPP BCD digits
    uint8_t  reserved3[58];       // offset 0x3a (58..115)
    uint32_t dual_sys;            // offset 0x74 (116): 0 = SIM1, 1 = SIM2
    uint32_t call_type;           // offset 0x78 (120): 0 = CS, 2 = VoLTE
    uint32_t reserved4;           // offset 0x7c (124)
    uint32_t is_ip_call;          // offset 0x80 (128): 1 = VoLTE / IMS
    char     calling_uri[128];    // offset 0x84 (132..259): SIP URI if VoLTE
    uint8_t  reserved5[4];        // offset 0x104 (260..263)
} app_mn_setup_ind_t;
```

##### Verification via Static Assertions
Both `glue.c` (`_Static_assert`) and `services.rs` (`#[test]`) assert:
- `sizeof(app_mn_setup_ind_t) == 264`
- `offsetof(app_mn_setup_ind_t, call_id) == 16`
- `offsetof(app_mn_setup_ind_t, calling_num_present) == 17`
- `offsetof(app_mn_setup_ind_t, number_type) == 20`
- `offsetof(app_mn_setup_ind_t, bcd_len) == 36`
- `offsetof(app_mn_setup_ind_t, bcd_number) == 38`
- `offsetof(app_mn_setup_ind_t, dual_sys) == 116`
- `offsetof(app_mn_setup_ind_t, is_ip_call) == 128`
- `offsetof(app_mn_setup_ind_t, calling_uri) == 132`

#### 9.2 3GPP BCD Semi-Octet Decoding Specification
In 3GPP TS 24.008 (Section 10.5.4.7 Calling Party BCD Number):
- Digit 1 is encoded in the low nibble (`b & 0x0f`).
- Digit 2 is encoded in the high nibble (`(b >> 4) & 0x0f`).
- Nibble `0x0f` denotes the end of number digits (filler for odd digit lengths).
- When `number_type == 1` (TON = 001 international number), a leading `+` is prepended.

Example: `+201029914996` (Egypt test number)
- Raw BCD bytes: `[0x02, 0x01, 0x92, 0x19, 0x94, 0x69]`
- Byte 0 (`0x02`): low `2`, high `0` -> `"20"`
- Byte 1 (`0x01`): low `1`, high `0` -> `"10"`
- Byte 2 (`0x92`): low `2`, high `9` -> `"29"`
- Byte 3 (`0x19`): low `9`, high `1` -> `"91"`
- Byte 4 (`0x94`): low `4`, high `9` -> `"49"`
- Byte 5 (`0x69`): low `9`, high `6` -> `"96"`
- Result: `"+201029914996"`

---

### 10. C Glue & Rust FFI API Signatures

#### 10.1 C Glue Prototypes (`os/userimg/src/glue.c`)

```c
// Voice Calls
void wos_mmi_make_call(uint32_t dual_sys, const uint8_t* number_str, uint32_t number_len);
int  wos_mmi_hangup_call(uint32_t cause);
void wos_mmi_answer_call(void);

// Audio & Volume
void wos_mmi_set_call_volume(uint32_t volume); // 1..7
int  wos_audio_set_mic_mute(int is_mute);       // 1 = mute, 0 = unmute
int  wos_audio_set_speaker_mute(int is_mute);   // 1 = mute, 0 = unmute

// FM Radio
int  wos_fm_open(void);
int  wos_fm_manual_seek(uint32_t freq_100khz);  // 875..1080 (87.5..108.0 MHz)
int  wos_fm_play_stop(void);
int  wos_fm_close(void);
int  wos_fm_set_volume(uint32_t volume);        // 0..7
int  wos_fm_set_mute(int is_mute);             // 1 = mute, 0 = unmute

// Signal router callbacks from C to Rust
int  wos_incoming_call(void* os_ptr, const uint8_t* sig);
void wos_call_signal(void* os_ptr, uint16_t code, const uint8_t* sig);
```

#### 10.2 Rust Services Module (`os/userimg/src/services.rs`)

```rust
pub fn make_call(dual_sys: u32, number: &str) -> bool;
pub fn hangup_call(cause: u32) -> bool;
pub fn answer_call() -> bool;
pub fn set_call_volume(volume: u32);
pub fn set_mic_mute(mute: bool) -> bool;
pub fn set_speaker_mute(mute: bool) -> bool;

pub fn fm_open() -> bool;
pub fn fm_tune_khz(khz: u32) -> bool;
pub fn fm_play_stop() -> bool;
pub fn fm_close() -> bool;
pub fn fm_set_volume(volume: u32) -> bool;
pub fn fm_set_mute(mute: bool) -> bool;

pub fn decode_bcd_number(bcd: &[u8], bcd_len: usize, number_type: u32) -> String;
pub fn parse_setup_ind(raw: &[u8]) -> Option<CallerInfo>;
```

#### 10.3 ABI & Architecture Guarantees
- **Target**: `armv7-linux-androideabi` (Thumb-2, softfp float ABI).
- **Function Entry Addresses**:
  - Thumb functions (`MMIAPICC_MakeCall`, `MMIAPICC_HangUpCall`, `MMICC_AnswerCall`, `MMIAPICC_SetCallVolume`): bit 0 set to 1.
  - ARM veneers (`FM_Open`, `FM_ManualSeek`, `FM_PlayStop`, `FM_Close`): bit 0 set to 0.
- **Demand-Paged Flash Safety**: Zero mutable statics, 0 bytes in `.data`, 0 bytes in `.bss`. Verified by linker script assertions `ASSERT(SIZEOF(.data) == 0)` and `ASSERT(SIZEOF(.bss) == 0)`.

<a id="49-stock-trace-decoding"></a>

## Stock trace functions: signatures, id encoding, tables, hook proposal

Offline only. Scripts and tables are in /mnt/data/agent-scratch/research/trace/. Kernel addresses from
/mnt/data/agent-scratch/fulldec/part0..3.c; user image from dump/backup-20261106-093440/user.bin.

### 1. Signatures (from the decompiled bodies, 39177 call sites scanned)

All gating is done by tables the PC tool fills; mocord replaces the whole function so the gates are irrelevant.
"id" = 32-bit trace id: `id >> 20` = id module (stock asserts `(msg_index>>MAX_MSG_NBR_IN_MODULE)<=MAX_MOD_NUM`,
i.e. shift 20, max 0x200, in 0x81523192), `id & 0xFFFFF` = number inside the module.

| Addr | Name used here | C signature | Meaning / evidence | Sites |
|---|---|---|---|---|
| 0x81523192 | T_D | `int f(int level, uint id, const char *desc, ...)` | Gate: byte `[0x81C2336C + 4*(id>>20)] & 0x1F` != 0 (and `[0x81C23360]`). Builds a 204-byte packet {level, id, args...} and sends it with 0x81522FE2. `desc` is an argument-TYPE string, one letter per variadic arg, read by the loop in the body: `d i n u o` = 32-bit int (case 'd' -> LABEL_26 `*v10++`), `c C` = one 32-bit slot stored as byte, `s S` = pointer to C string, strlen+1 bytes copied (max 199 total), `f g e E G` = double (va pointer rounded up to 8: `(v10+7)&~7`), converted to float; any other letter consumes nothing. level is 16 at 2564 of 2577 sites (the rest pass the caller's own a1). Letter census over all call sites: d 2764, s 102 (almost no floats). | 2577 + 259 in the user image |
| 0x81519B5C | T_F | `int f(uint cls, uint id, const char *fmt, ...)` | Gate: bit `cls` of the bitmap `**([0x81C25DA0]+740)`; returns -1 when fmt is NULL. `fmt` is a REAL printf format (passed to vsnprintf 0x816A1C08 with a 250-byte buffer): `%d`, `%x`, `%s`, `%u`, `%p`, `%08x`; multiple values separated by byte 0x01 inside the format, e.g. `"%d\x01%d"` (verified: bytes at 0x81508928 are `25 64 01 25 64 00`). The message queued to the log task (0x80E7DCCC, queue `[0x81C25DA0]`) is {id, len, formatted text}. Census: %d 21485, %x 2044, %s 724, %u 258. | 13475 |
| 0x81519AE4 | T_0 | `int f(uint cls, uint id)` | Same bitmap gate; queues {id, 0, 0}. A pure marker ("point N reached"). | 14240 |
| 0x81519C9E | T_W | `int f(uint cls, uint id, uint n, uint w1..wn)` | Same bitmap gate. NO descriptor: n raw 32-bit words copied (loop `while v9 < a3`), packet header byte 0xC6, length 4*n+4. n is 1..5 mostly (n=1 2565, 2 2158, 4 1390, 3 1387, 5 221). The IDA call sites show only the first extra argument (r3); the rest are on the stack. Used for L1 binary dumps, class 27..34. | 8374 |
| 0x81519C18 | (not hooked yet, sibling) | `void f(uint cls, uint id_value)` | Same class-gate, packet {0xC6,..., 4 bytes}. Has callers (0x80efe338, 0x81031958, ...). Add to the hooks as T_1 (same body as T_0 but id is its 2nd arg). I did not count its sites. | ? |
| 0x812C87F4 | T_E | `uint f(uint code, int value)` | If `[0x81C22090] & 0x10`: calls 0x812C8770(112, code, value), which stores {u16 112, code, value, timestamp} into a 3960-entry ring of 16 bytes at `[0x81C22088]`. Returns `code`. NO id: `code` is an event number (e.g. 11184 = 0x2BB0 in 0x80E67... timer code, 8496 in dspintisr.c, 24598..24616 L1c ISR). Sister functions 0x812C87D2 / 0x812C87E4 call 0x812C8770 with other types (110/111; scheduler uses them, docs/modem.md). | 493 |
| 0x816FEBE0 | T_R | `int f(uint code, uint value)` | Records {timestamp(0x8151E24E), code, value} in a 2000-entry ring of 12 bytes (index `0x81C3724C`), also calls T_E. Only 18 call sites: 0xFE20AB / 0xFE20AC in mailbox_hal.c (`0x812BA378 mbox_send(target_id,msg,w0,w1)` and `0x812BA3C4 mbox_clear(target_id)`; value = target core, GSM DSP = 2), 0xFE1000.. in sci_log.c, ip_stack_api.c, isp_service.c, nv_hwversion_adpter.c. | 18 |

Relation between `cls` and id module (verified on all 30455 numeric call sites of T_F/T_0/T_W, 0 exceptions):
`cls == (id_module - 12) / 4`. So cls 21 = id modules 96..99, 23 = 104.., 24 = 108.., 31 = 136.., 33 = 144.. The class
selects a block of four modules; it is the enable bit the PC tool sets, not extra information. For T_D `level` is
(almost) always 16 and the module comes only from the id.

Argument passing for a hook (mocord convention r0..r3 + stack at `hook_caller_sp + 16`): all four are variadic
functions whose fixed parameters are r0..r2, so the FIRST variadic value is r3 (the 4th C argument) and the rest are
`stack[0..]`. For T_D/T_F/T_0/T_W the hook signature is `(r0, r1, r2, r3)`. Double alignment: r3 lives at 4 mod 8 and the
stack arguments start 8-aligned, so a double begins at an odd slot index (slot 0 = r3, slot k = stack[k-1]); my va helper
does this.

### 2. Is there a text table? No.

Evidence:
- The format strings in the firmware are only argument formats (`"%d\x01%d"`, `"dd"`). 6186 of the T_F sites use exactly `"%d"`.
  There is no message text such as "cell search started". Per-id text is not stored.
- Looked for the id values as data: the 32-bit values of three sample ids (0x2400039, 0x100003D, 0x4C00FB7) occur 0..2 times in
  code.bin, 0 times in rw.bin, 0..1 in user.bin, i.e. only as literal-pool constants of their own call sites, not in a table.
  Ids are sequential per source file (monotone with address in 80%+ of the large files, e.g. shell_test.c 62,63,64,...; 32137
  distinct ids), so they are generated by the build, not line numbers: the text lives in the PC-side trace database
  (the Unisoc tool matches `msg_index`; the `(msg_index>>20)<=MAX_MOD_NUM` assert shows that is the intended scheme).
- The only strings that do exist in the image are assertion and printf-style text (already printed by h_printf).

What CAN be recovered (done):
1. **id -> function address -> source file.** 32137 distinct ids (32137 of the 39177 sites are T_D/T_F/T_0/T_W with a literal id; the
   rest are T_E/T_R codes or ids in variables), 893 source files, 15370 functions. Caveat: IDA treats some blobs as one big function, so
   several sites share a function address (e.g. 0x80ed497a, 0x8147730a); file name is still right, function address is coarse.
2. **id module -> component.** Because one id module covers 4-5 neighbouring source files, the module name is only a coarse label
   (see modules.tsv, purity column). Examples (id_mod: dominant file): 96/class 21: GSM layer 1 (dcwg_gsmframegen.c,
   dspintisr.c, sharedmem_proc.c, frameinstrutil.c, mphhandle.c; wins by count of ids 100663298..100667463); 104/class 23 and 108/class 24:
   L1c_* (LTE layer 1) and RR; 136..147/class 31..34: T_W dumps of WCDMA/TD layer 1 (wl1c_*) ; 76: mnphone_*; 64: esm.c. Exact file per id
   from the id table.
3. **User image**: 259 call sites, all T_D (no T_F), 256 of them with id module 7 (id 0x70002B.. = 7341995); veneer addresses
   0x880da460 (T_D), 0x880d9f40 (T_F), 0x880d9f38 (T_0), 0x880d9910 (T_E), 0x880da478 (printf). Hook works unchanged (entry
   is the kernel address behind the veneer).

Files (all in /mnt/data/agent-scratch/research/trace/):
- `scan_traces.py` : scans part0..3.c -> `trace_sites.tsv` (39177 rows: kind, function, class, id, id hex, id module, id low, enclosing function, source module, descriptor/format, number of args IDA shows) and `idmod_to_source.tsv`.
- `scan_user.py` : capstone census of the user image -> `user_sites.tsv` (run with `nix develop .#kernel -c python3`).
- `make_tables.py` : `modules.tsv` (52 id modules), `ids.tsv` (32137 ids: id, hex, module, function, source, descriptor, kinds), `ids.bin`, `funcs.tsv`.
- `make_runtime.py` : the three runtime files below.
- `mocord_trace_hooks.c` : the proposed hooks (section 3). Syntax-checked with gcc -Wall.

Runtime table sizes (what the phone would hold): `trace_mods.txt` 1 KB, `trace_files.txt` 27 KB (893 paths), `trace_ids.bin`
257 KB (32137 records of 8 bytes {u32 id; u16 file index; u16 kinds}, sorted, binary search). It is mmap'd read-only, so
only the touched pages cost RAM; with no table file the hooks still print id, module number and arguments.

### 3. Replacement hooks (full code in mocord_trace_hooks.c)

Structure (summary; the file is the authority):
- `h_tr_d(lvl, id, desc, v1)`: walks `desc` letters over a slot reader (`slot 0 = r3`, then `hook_caller_sp+16`), prints
  `D c16 id=0x2400039 m36(shell_test.c) ref_param.c 17 0x5 "text"`.
- `h_tr_f(cls, id, fmt, v1)`: formats with the existing `stock_format(out, cap, str(fmt), regs={v1}, 1)` (it already takes extra
  arguments from `hook_caller_sp+16`, so nothing new), turns 0x01 separators into spaces.
- `h_tr_0(cls,id)`, `h_tr_w(cls,id,n,v1)` (prints n<=16 words in hex), `h_tr_e(code,val)` (returns `code` as stock does),
  `h_tr_r(code,val)`.
- Table entries for `impls[]`: `{ "tr_d", h_tr_d, 0 }, { "tr_f", h_tr_f, 0 }, { "tr_0", h_tr_0, 0 }, { "tr_w", h_tr_w, 0 }, { "tr_e", h_tr_e, 0 }, { "tr_r", h_tr_r, 0 }`
  and in mocord_prep.py HOOKS: 0x81523192:"tr_d", 0x81519B5C:"tr_f", 0x81519AE4:"tr_0", 0x81519C9E:"tr_w", 0x812C87F4:"tr_e", 0x816FEBE0:"tr_r"
  (+ 0x81519C18:"tr_1" if wanted). Keep `h_trace` for rollback.
- Filter: env `MOCORD_TRACE` = `all` | `none` | `76,96-111,-104` (id modules; a list starting with `-` removes from "all"). Rate
  limit: `MOCORD_TRACE_RATE` lines per module per second (default 100, 0 = unlimited); at each new second a line `tr: mod N: K lines suppressed` is printed.
  T_E uses one shared bucket (module slot 511), T_R uses module 15.
  Layer 1 only: `MOCORD_TRACE=96-99,104-111` (GSM class 21 = 96..99; L1c = 104/108 blocks), or start with `none` and add.
- Not done and needed if the hooks run inside IRQ context: the existing h_printf already prints from stock threads; the hooks are also reachable from
  stock ISR handlers (L1c_DSPIsr posts T_E/T_F). `printf` there is the same risk h_printf already takes; if it shows up as a deadlock
  queue lines into a small ring in IRQ context (system state `*(u32*)0x81C21F94 != 0`) and print them from the next thread-context hook call.
  I did not implement that (cannot test offline).

### 4. Layer 1 and mailbox visibility

- GSM layer 1 uses the same functions: id module 96 (class 21) gets the T_F/T_0 traffic of `dcwg_gsmframegen.c` (about 45 sites,
  e.g. ids 100663298, 100663303..100663320), `dspintisr.c` (0x8117F9F6: ids 100663972.., DSP response handler: `%d`/`%x`, and T_E code 8496),
  `sharedmem_proc.c`, `frameinstrutil.c` (T_F 80, T_0 19, T_E 2), `cellsyncinfo.c` (88 T_F), `mphhandle.c` (T_E 34 sites, measurement
  results), `gsmframegen.c`, `dmwggsmframegen.c`, `rxlevmon.c`, `voice_process.c`. These are T_F/T_0 with real format strings
  (arguments are decoded by `%d/%x`), and T_E event codes; there is no GSM-specific trace function.
- L1c (the other layer, LTE/W-TD, docs/gsm-dsp.md section 6) uses T_W (binary dumps, classes 30..34 = id modules 132..147:
  wl1c_meas*.c, wl1c_srch*.c, wl1c_xdsp*.c, wl1c_chan.c, wl1c_tx/rx.c) plus L1c_*.c, L1c_DSPIsr.c (T_E 12, T_F 12, T_D 0). T_W's words
  are the raw measurement and command values; there is no field name, only the module/file and the id.
- DSP command mailbox: the visible thing is not a trace but `0x812BA378 mbox_send(target_id, msg, w0, w1)` (asserts msg == 0
  MBOX_DSP_CMD; target 2 = GSM DSP, 3 = LTE DSP; stores w0/w1 in the outbox words, then 0x816FEE06(core, 0x812D9DB2, core) raises the
  interrupt) and `0x812BA3C4 mbox_clear(target_id)`. Callers: 0x80FDF5B8, 0x80FDF624, 0x811ECF80 (GSM, docs/gsm-dsp.md), 0x8167FE36 (LTE).
  Suggestion: hook these two directly with `printf("mbox send core=%u w0=%#x w1=%#x")` instead of relying on T_R (the T_R records exist, but are
  only (code,value) and filtered by the "R" bucket); they are small and not hot.
- Frame instructions: written by ~107 places (docs/gsm-dsp.md) into shared memory, not through a trace call. The trace calls show the generator
  (dcwg_gsmframegen.c / frameinstrutil.c ids above), not the 36-byte instruction itself. To see the instruction, hook the queue write
  (the function the driver mirrors in gsmdsp_driver_check.py, `0x81476420` area, sharedmem_proc.c) -- not analysed here.
- DSP responses: `dspintisr.c` 0x8117F9F6 traces with module 96 ids 100663972..100667463, so `MOCORD_TRACE=96` shows them (argument values only).

### 5. Not determined

- The text of any trace (it is not in the firmware; needs the PC tool's database, which was not found offline).
- The exact function (not only the file) for sites inside IDA mega-functions; the site address inside the function is not in the decompiler output.
- What the 16-bit event numbers of T_E (e.g. 11184, 8496, 43947, 65244) mean; no name table either (the ring is a stock-internal debug trace).
- The id module names are only labels derived from file names (modules mix 3..5 files; purity 0.11..1.00 in modules.tsv).
- 0x81519C18's call-site count and the "level" byte table at 0x81C2336C values at run time (needs the phone; not touched).
- Behaviour of the hooks on the phone (only syntax-checked, selftest main exists but I did not run it on ARM).

<a id="51-modem-timers"></a>

## Modem timer interrupts and the GSM frame start (research, 2026-11-14)

Sources: decompiled kernel (/mnt/data/agent-scratch/fulldec), phone runs through scripts/with-phone.sh,
logs in /mnt/data/agent-scratch/research/timers/ (base-run1/2, irq-run3, ack-run4, ack-run5; helper
run.sh, lists.sh; modified mocord copy in timers/mo/mocord.c). "V" = verified (code read or phone log),
"I" = inference.

### 0. Short answer

1. **GSM layer 1 is NOT clocked by lines 113/115 or by the WCDMA sub-interrupt controller.** (V) every handler
   registered in that controller belongs to wl1c / hal_srch / xdsp (WCDMA, LTE-side searcher and DSP glue) or to the
   FRC 32 kHz sleep measurement. GSM frames are clocked by the **GSM DSP itself**, which tells the ARM through
   the **mailbox (line 69, core 2)**; the ARM-side frame ISR is HISR `0x80FDE2CE` (L1c_DSPIsr.c).
2. **That frame HISR is not installed after stock's start-up under mocord.** (V) Mailbox core-2 slots read
   `0x81DE8CAC = 0x8117F9A5`, `0x81DE8CBC = 0x8117F9F7` (the l1_init handlers, dspintisr.c: only decode DSP
   responses), mode word `0x81ECD9BC = 2`, L1 state `0x81ECD9A8 = 0`, `0x81C277AC = 0`. The frame HISR (lisr
   `0x80FDF59A`, hisr `0x80FDE2CE`, registered by `0x80FDF5B8` through `0x812BA378(2,0,..)`) is installed only by
   the **"activate layer 1" function `0x80F79C1C`** (via `0x80F79C1A`), which is called from
   `0x80F7A47A(1,..)` (reached by `0x8150C1DA` case 1, i.e. the MN/phone power-on request path coming from the user
   image) and from `0x80F79E3A` only when `0x80F79CCC()!=1 && 0x81506C24()!=1`. In our run the other branch ran
   (l1_init `0x80EBC422`, mode 2).
3. **Run word `0x80119CA4 == 0` after start-up is the normal, successful result.** (V) `0x8147BFA2` polls it
   (<=5000 x 1 ms), checks RF times, then **clears it itself** (`*(blk+1588)=0`). Phone: `0x81C49F50 = 1` (set at the
   end of `0x8147BFA2`), `0x81C3BF08 = 1`, RF times `0x80119DE0 = 0x00870133` (non-zero, else assert), `0x81C3BFB0`
   same. The 0x5A5A seen with the Linux driver start is just the DSP's value before nobody clears it.
4. **What to do:** run the activate path (`0x8150C1DA(1, ...)` or `0x80F7A47A(1, a3, a4+100)`) after start-up
   so that `0x80F79C1A` installs the frame HISR and starts the L1 state machine; keep mailbox lines 68/69 serviced; do
   NOT chase 113/115 for GSM. The 113/115 problem (section 6) is separate and must not be "fixed" by simply
   acking them (froze the phone).

### 1. WCDMA sub-interrupt controller (drv_bb_interrupt_wcdma.c)

Verified from code and phone:

- Register block pointer `0x81C3E434` = `0xE00F2000` (phone: read after start-up). Set by `0x815475F0`.
- Registers (offsets, from the writers `0x8154771E / 0x815476B6 / 0x81547848 / 0x815479CA`):
  `+0x00` mask0, `+0x04` clear0 (write 1 to clear), `+0x08` status0, `+0x10` mask1, `+0x14` clear1,
  `+0x18` status1. Mask bit = 1 means **disabled**: enable does `state &= ~mask; reg = state`, disable does `|=`.
  Sources 0..31 use set 0, 32..63 set 1.
- Software copies: `0x81FD4B20` (mask0 state), `0x81FD4B24` (clear0 last), `0x81FD4B28` (status0 last),
  `0x81FD4B30/34/38` the same for set 1; `0x81FD4B1C` = 3 (a control word written to `[0x81C52110]+40`).
  After stock's start-up: `B20=0xFFFFFE00` (sources 0..8 enabled), `B30=0xBDFFFF9F` (enabled: 37, 38, 57, 62).
  After 6 s of threads `B30=0xB87E749F`: stock enables more sources at run time (data: base-run2.log).
- Handle (28 bytes, array at `0x81FD2EF4`, index = int_num): `+0` u16 0x5555 password, `+2` assigned state (2),
  `+3` int_num, `+4` u16 1=enabled, `+6` u16 type (1 = separate lisr/hisr, 2 = array handler), `+8` mask bit,
  `+12` lisr, `+16` hisr, `+20/+24` array handlers.
  Reserve `0x81547654(resource, ..)`, register `0x8154790C(h, lisr, hisr)` (array form `0x81547950`),
  enable `0x8154771E(h)` (one source; clears the mask bit, writes mask register), disable `0x815476B6`,
  bulk enable/disable `0x815479CA(flag, a2)` (0x1FF / 0x67E18B7E masks), status check `0x81547848`.
- Resource index -> int_num via `0x81C5200C` (2 bytes per entry; second byte), priority table `0x81C3E47C`
  (8 bytes: u16 num at +2, u32 mask at +4, 30 entries).
- Top-level lines: **113 = WCDMA_INT** lisr `0x810611B6` (wrapper `0x810615F6`): reads status0/1, masks with
  `~state`, calls each source's lisr in priority order, queues a 168-byte record in a ring (`0x81C3E45C` write,
  `0x81C3E460` read), returns "wake HISR"; hisr `0x810614D8` (wrapper `0x81061600`) drains the ring and calls
  the per-source hisrs. **115 = WCDMA_SLP_INT** lisr `0x81060C98` (reads timer `0x71400000`, saves a tick) and hisr
  through pointer `0x81C3E44C`. Both registered (V: `lines` output) in `0x810693B4` (layer-1 init, inside the normal
  start-up) with `0x811EAB48`, then `0x811EAB84` = enable.
- Registered sources after start-up (V, handle dump base-run2.log, decoded with timers/../hand.py logic):
  0..8 (`0x810B6Cxx..6Dxx`, hal_srch_iram), 37/38 (`0x81267C80/DC6`, hal_srch), 40 (`0x8107724C`, xdsp),
  41 (`0x81079D40`, xdsp_iram), 43/48 (`0x8126111E/113C`, wl1c), 47 (`0x81075372`), 55/56 (`0x81264C50/28`),
  **57 = FRC 32 kHz measurement** (`0x812D29AE/28A0`, mask 0x02000000), 58 (`0x812DD13C`, wl1c_rx),
  62 = resource 122 (array type, `0x81061794/1608`).
- FRC / GPTA block `0xE0020000` (drv_bb_frc_wcdma.c): `0x812D29EC` init (reads `+0`, writes `+0x40 = 8..0x20`,
  `+0x44 = 0x2100A`, registers source 57); `0x812D2A8E(n)` starts a 32 kHz-versus-FRC measurement (period n-1 in
  `+0x44`, `|0x30000`, then `&~0x20000|0x2000`); lisr `0x812D29AE`, hisr `0x812D28A0` reads `+0x44/+0x48`;
  snapshot `0x812D2B1E` (`+0x40`, results `+0x54/+0x58/+0x5C`). Caller of start: `0x815F3548` (sleep code). So the
  "frame timer" at `0xE0020000` is the **sleep-clock calibration counter**; nothing in it is a GSM frame source.
  Phone: `0x81C3E820 = 1` after 6 s (a measurement started), `0x81FD4B80 = 0x2100A`.
- Which code enables sources: only the registering functions above plus `0x815479CA` (called from `0x810649D6`,
  wake/sleep path). GSM layer 1 enables none (I: GSM files contain no call to these functions).

### 2. How the GSM frame loop starts (stock)

(V = decompiled; the ordering is V, the claim "DSP raises the frame interrupt itself" is I, supported by
docs/gsm-dsp.md §13: stock's leftover state shows idle frames 0x1207/0x1208 consumed and responses with frame numbers,
and `l1_fi_put` does not kick the mailbox.)

- GLAYER1 thread: table entry (`0x82666xxx`), entry wrapper `0x80F42896`, queue "GLAYER1 Q", priority 62;
  it receives events posted by the DSP ISR (`0x81237E58`) and RR/MM signals.
- Normal-mode start `0x80F33EF2 -> 0x815A29EA -> 0x80F79E3A` (L1 task init). In our run `0x80F79CCC()==1`
  (rat config `0x81C3C2C2 = 1`), so: `0x81C3C2C8=1`, `0x80FDF5F2` (mailbox mode 2), `0x80EBC422` = l1_init
  `0x814A678E`: `0x80FEFB20`, `0x81476420`, `0x8147EF06`, `0x8147D13E`, DSP start `0x8119941E` (GSM image,
  boot vector `0x80120080>>1`), `0x80F79CC0(2)`, mailbox core 2 handlers `0x8117F9A4/0x8117F9F6`
  (`0x811ECF80`), NV download `0x810EEB6C`, **wait `0x8147BFA2`**, then `0x80EB175A(0)` = AP->DSP command 53,
  rest of init `0x814A476E`, `0x80FC1BAC(0)`.
  Result states measured: `0x81C3C2C8 = 0x10002`, `0x81C277AC = 0`, `0x81ECD9A8 = 0`.
- The frame ISR: `0x80FDF5B6 -> 0x80FDF5B8` registers lisr `0x80FDF59A` (sets a state, returns "wake HISR") and hisr
  `0x80FDE2CE` on mailbox core 2. `0x80FDE2CE` drains the DSP response queue (`0x80FEE674`), posts events
  (codes 0x6017..0x601F) to the GLAYER1 queue, and per frame calls the state handler
  `*(&off_819787B8 + 48*state + 23)` (table `0x819787B8`, stride 192, handler at +92):
  state0 `0x80E994A8`, state1 `0x80E99734`, state2 `0x80E99822`, state3 `0x80E9A932`, state4 `0x80E9AD62`,
  state5 `0x80E99262` (L1c_FrameGen.c). Those generate frames through `frameinstrutil.c` writers into
  `l1_fi_put 0x81476854` (frame instruction slot = `[0x81C3BFD0] + 36*idx`, write index `+938`, read index `+936`,
  26 slots), e.g. idle frame `FrameGen_PlotIdleFrame` (`0x80ED6034`), search frame `0x8148D076`.
- The installers of that ISR: `0x80F79C1C` (L1 activate, mode 1) and `0x80F79C62` (re-activate, from
  `0x80FDF9AC`). `0x80F79C1C`: `0x80FEFB20`, `0x80FEDE90`, `0x80F3FD68`, `0x80F3F7A8` (second DSP image restart at
  `0x803BA000`, only if `0x81C3C2CC != 1`), `0x80FDF5F2`, **`0x80FDF5B6` (frame ISR)**, `0x80FC1BAC(1)`,
  `0x80F7998E`, `0x80FEDE68`, `[0x81C3C310+58192]=1`, `0x813EFC50(1)`, `0x80FB9BEA(0)`.
- Who requests it: `0x8150C1DA(a1,a2,a3,a4)` (kernel entry with a veneer at `0x8838B4D4` in the user image):
  case 0 = `0x815B9A6E(1,..)` (re-run l1_init, mode 1), case 1 = sleep 200 ms + `0x80F7A47A(1, a3, a4+100)`
  = activate (`0x812DAE50(1)` DSP clock on, `0x80FDF6A4`, `0x80FC1BAC(1)`, **`0x80F79C1A`**), case 2 = deactivate.
  First call also sets `0x81C26A59=1`, sends `0x8150C1AA(i)` and sleeps 1 s. I did not find a BL to the veneer in
  the user image (called indirectly), and did not run it (see section 7).
- So the answer to "at start-up or only after an activate request": **only after the activate request**
  (from the phone's power-on / SIM-ready flow), with an optional alternative branch inside `0x80F79E3A` that
  stock takes on boards where `0x80F79CCC()!=1`. Doc 48's observation that `0x8150B3EE(0)` alone starts no GSM
  layer-1 activity matches: that is MN power-on (LTE NAS, IMS), not the `0x8150C1DA` L1 control entry.
  (I: the owner of the call is the user image's power-on / flight-mode control, `MMIAPIPHONE_*`.)

### 3. Run word 0x80119CA4

- Address = block A `0x80100000` + 104048 + 1588 (parameter block `0x80119670` + 1588). u16, written by the DSP,
  non-zero when its main loop runs (0x5A5A with the Linux driver).
- Stock: `0x8147BFA2` (called by l1_init, and by `0x80FE8014`/`0x80FEB6C6` re-init paths): loops
  `while (0x81476522(addr)==0) { sleep 1 ms; if (++n >= 5000) assert "GSM DSP not Run after Mode Change!!" }`,
  then copies RF open/close times (`blk+1904/1906` -> `0x81C3BFB0/B2`, asserts both non-zero), `0x80F7A3AE`,
  `0x80F79072(0)`, `0x80FB9BEA(0)`, **`*(blk+1588) = 0`**, `0x81C49F50 = 1`.
- Phone (base-run1/2, probes before txrun): `0x81C49F50=1`, `0x81C3BF08=1`, `0x81C3BFB0=0x870133`,
  `0x80119DE0=0x870133`, run word 0, `0x80120054=0x87654321`, `0x801B8000=0`. Therefore the DSP did set the run
  word and the RF times, stock saw it and cleared it. **Not** a restart, sleep or ARM-side clobbering. A
  non-zero run word later would need the DSP to set it again (stock never expects that); do not use it as a
  health signal. Better health signals: DSP marker `0x80120054`, FrameInst read index (`dp 0x3A8`) moving,
  `0x80119DE0` RF times, RespQ write index.

### 4. Line 113 "fired once but not serviced" (answer for the main session)

Evidence (V): kernel counts in `/sys/devices/platform/mocirq/lines` (cumulative, free-running): 113 went
3 -> 5 over one run, 115 stayed 0; mocord's `fwd_count[2]` (line 113) stayed 0 (`get:0x900a2e6c`), while
`irq_pending=0`, `fwd_off=0`, `virq_off=0` at the end. So the signals were not lost in the pending word: the
service loop never saw bit 2.

Cause (I, strongly supported): in `fwd_open` (current repo source) the line is claimed with
`ioctl(CLAIM)` and `fwd_line[bit]` is set only **after** it returns. If the level line is already asserted,
`request_irq` runs `mocirq_handler` inside the ioctl: the line is masked (`disable_irq_nosync`), the signal arrives,
`tx_service` finds `fwd_line[2] == 0`, skips it and never sends ACK. The line stays masked for the whole run, so
that one hit is all that is ever seen (kernel count +1 per run, matching the main session's first run).

Experiments (my mocord copy timers/mo/mocord.c: `fwd_line` set before the claim with env `MOC_PRESET=1`, new
command `ack:MASK`):
- ack-run4 (preset before the claim, so the claim-time hit is serviced during start-up): stock's lisr
  `0x810611B6` asserts `drv_bb_rf_wcdma_iram.c:0x792` (= 1938: a status bit whose handle has no type 1/2),
  called from `0x810615FC`, **aborting `0x80F33EF2`** (12 threads instead of 109). So servicing 113 early is harmful.
- ack-run5 (no preset; start-up completes, 109 threads; raw status read through stock's `0x81547848` is 0 in both
  words: `0x81FD4B28 = 0x81FD4B38 = 0`; then `ack:0x4` to unmask 113): **the phone froze during txrun** (log ends,
  watchdog reset, phone came back after ~1 min; no damage). I did not repeat it.
- Interpretation (I): line 113 is asserted by the modem block right after claim (probably sub-controller
  sources unmasked by reset defaults before stock programs the mask registers), stock's lisr then
  finds sources without a registered handle. Status is 0 later, so the cause of the continuing assertion
  after unmasking (storm vs. real freeze) is not determined. Since GSM does not need 113/115, the safe choice is
  to claim 113/115 but keep them masked until a WCDMA/LTE test needs them (and then ack only from a place that
  has already read and cleared the sub-controller through stock's own functions).

### 5. Other lines registered by stock (calls to 0x811EAB44 / 0x811EAB48)

Registered after our start-up (V, `lines`): **68** (`0x81525025`) and **69** (`0x81525195`) mailbox,
**113** (`0x810615F7`), **115** (`0x81061143`), 71 (`0x816F4A49`, `0x816F4CAA`), 93 (`0x81916673`).
Call sites in the whole image (static): mailbox `0x815252C2` (lines from `[0x82010C88/89]` = 68/69);
113/115 `0x810693B4`; peripherals/others: 19 LCDC (`0x80E9F2D6`), 20 (`0x81814E02`), 34 (`0x80F4D880`),
36 (`0x80FAF7C6`, `0x40250000` block), 45 (`0x811267E6`, `0x20C00000` block), 54 (`0x817F4DB4`), 55 (`0x80F414D4`),
61 (`0x80F4DE7C`), 71 (`0x816F4CAA`), 124 (`0x8109E6AA`, software watchdog), dynamic ones through variables
(`0x80E682BE` tick, `0x80EB1B0A`, `0x80F33A7E`, `0x80F40630`, `0x80F4CD5A`, `0x817579E2`, `0x8191F834/F99A`,
`0x8192071E`). None of these is a GSM/LTE layer-1 line apart from 68/69 (and 113/115 for WCDMA/LTE). The WCDMA
sub-controller handlers do not register more top-level lines. **So Linux needs no further lines for GSM**; the
LTE DSP, if it uses its own mailbox core, is via 68/69 as well (mailbox cores 0..3, `0x81525194`).

### 6. What has to change

For the frame interrupt / layer 1 feeding the DSP:

1. After `call:0x80F33EF2` (DSP up, run word seen and cleared) **call the activate path** once:
   `call:0x8150C1DA:1:A2:A3:A4` or directly `call:0x80F7A47A:1:A3:A4+100`
   (a2/a3/a4 unknown: a3 and a4 end up in the L1 command `[0x81C3C310+58208]`; start with 0). It sleeps (200 ms
   and 1 s), so call it with `later:MS:ADDR:ARGS` from a stock thread. Expected effects to check: core-2
   handler slots `0x81DE8CAC/BC` become `0x80FDF59B / 0x80FDE2CF`, `0x81ECD9BC = 1`, `0x81C277AC = 1`, then
   mailbox line 69 count grows, FrameInst write index (`dp 0x3AA`) moves, RespQ moves.
2. mocord: keep lines 68/69 serviced and acked (as now); claim 113/115 but leave them masked (or
   apply the `fwd_line` pre-set + ack only after reading/clearing via stock). Fix for the dropped claim-time hit:
   set `fwd_line[bit]` before `MOCIRQ_IOC_CLAIM` (use `MOCIRQ_IOC_INDEX`), and either ACK or intentionally
   keep masked, never leave it undecided. `ack:MASK` is useful for tests.
3. Do not look at the run word for liveness.

### 7. Not done / limits

- I did not run `later:` calls of `0x8150C1DA` / `0x80F7A47A`: the phone froze once during this session (after
  acking 113) and these calls enable the DSP clock and the L1 state machine; they should be the next test, with
  the watchdog armed (run.sh does `echo 10 > .../watchdog`) and a log, ideally with `MOCORD_TRACE=96` for stock's
  GSM L1 trace output (docs/modem.md).
- The user-image caller of `0x8150C1DA` (veneer `0x8838B4D4`) was not found by scanning Thumb BLs; probably
  called through a function pointer or ARM code.
- Which sub-controller source asserted line 113 at claim time is unknown.
- Logs: timers/base-run1.log (pre-fix mocord, 113/115 unclaimed: "stock has no handler, not claimed" because
  `irqfwd` ran before the layer-1 init), base-run2.log (state words, handle dump), irq-run3.log (pending/off flags),
  ack-run4.log (assert at 0x792), ack-run5.log (freeze after ack).

<a id="52-sim-poweron"></a>

## SIM power-on under mocord (2026-11-14)

Logs: /mnt/data/agent-scratch/research/sim/run*.log (run1 first try, run3 state dump, run12 = the run that
powers the SIM LDO). Patched mocord (not run, see section 5): /mnt/data/agent-scratch/research/sim/mc/mocord.c.
Helper copy of the run script with a POST hook (commands after `threads`): sim/run.sh.

### 1. Summary

- Verified: the stock app's SIM power-on request (kernel 0x8150AF88, signal 8264 to MN_AL) is a no-op in the
  state the stack is in after `0x8150B3EE`: it only resets state and sends an app event. It never reaches the SIM
  task. The call that really starts the SIM is `0x80F19004(dual_sys, 0)` (the body of MNC's "4203" handler).
- Verified: `later:3000:0x80F19004:0:0` after PowerOnPs makes stock's SIM driver switch the SIM LDO (vddsim0,
  LDO id 7) 1.8 V -> 3.0 V -> 1.8 V on the real PMIC (class C then class B try), SIM_1 Task wakes twice.
  No ATR, no SIM-ready indication in 8 s.
- Verified (static): the SIM controller driver is interrupt driven on SPI line 10 (SIM0) / 13 (SIM1). Linux
  forwards only 68, 69, 113, 115. This is the first thing that stops the SIM from answering. Not yet proven on the
  phone because the polling experiment (section 5) was refused by the permission system.

### 2. Call sequence of the stock app (user image, offline, verified from disassembly)

Boot path: `0x88384C8E` (BootPowerOnPs, uses a bitmask from 0x8805F5BE; loops over SIM 0..1):
1. `0x88384ABA`-ish `MMIAPIPHONE_PowerOnPs(dual_sys)` = `0x88384AC6`: sets state[dual]=2 (array 0x81C24468), then
   - `0x8150B3EE(dual_sys)` (PowerOnPs, veneer 0x8838BCCC; sends signal 8272 to MN_AL, 8150AFE6(dual,1)),
   - tail `0x88384A28`: for each SIM i: `0x81505DCC(i, flag)` (veneer 0x8838BCA4; flag from 0x88396EF8, 0 or 1;
     writes NV-cache byte "sim enabled" +3) and, if the PS state is not 2, `0x815E12A6(i, 0)` (veneer 0x880DA248).
2. `0x8150AF88(x)` (veneer 0x8838BC94): arg = dual_sys when byte [0x81C24436+dual] != 0, else byte [0x81C24417+dual]
   (helper 0x88384BE0 "SIM enabled", both zero at boot, so x = 0 at boot).
3. `0x81510A38(dual_sys)` (veneer 0x8838BBF4): state query (returns MN state 1, 2 or 5 = "PS on"), used before the
   above in the state-reset helper 0x88384C0A.
4. Replies arrive as app events; HandlePowerOnSimCnf (0x88384E2C string) "Sim plugIn" prints sim_id, then the app
   calls 0x88B563CC / 0x882C5492 for each SIM (not analysed).

What each kernel entry does (decompiled, /mnt/data/agent-scratch/fulldec):
- `0x8150B3EE` (mnphone_api.c): checks, then sends 8272 via 0x81505C5C. Handler `0x80F8FC38` (MN_AL): state machine
  that ends in `0x80F8F85A`, which calls `0x81505DCC(0/1)` and sends **4190** to MNC (`0x80FB9578`). MNC handler
  `0x80FAC99C` (case 4190) reads NV item 10, sends **302** (sub 73) to MNM; MNM (dispatch 0x80E75294 -> big
  switch 0x8125E0E2, case 302 at 0x8125E5E0) turns it into 0x2419 for MM/NAS (this is the PS power-on, not SIM).
  Effect on MNC state: `[0x81C49944 ptr]+24` = 1, `+32` = 1 (seen in run3).
- `0x8150AF88(dual)`: `0x81505C5C(dual, 8264, msg)`. Handler `0x80F8F6E0` (MN_AL). With MNC state byte0 == 0 and
  +116 != 1 (our case) it resets state, sends app event 1835 (0x80FB37BE) and returns. Only if byte0 == 1 or
  +116 == 1 it sends signal **4203** to MNC (`0x80F8DCAA` -> `0x80FB9578(dual,4203)`).
- MNC handler of 4203 (0x80FAD1D8 -> 0x80FACE24, or 0x80FACEC0 when `[0x81C26A56] != 0`, i.e. test/flight mode):
  sets `+116 = 1` and calls `0x80FF4312 -> 0x80F19004(dual_sys, flag)`. That is stock's SIM start (sim_uicc: reads
  config byte 0x81C25D60+1540, calls 0x81503BEE, 0x814FF72C ..., then drives usim_drv).
- byte0 of the MNC struct (`*(char*)[0x81C49948+4*dual]`) is set to 1 only by MNC's handler of signal **4204**
  (`0x80FACF3E`), which is a message from the SIM module (sender 0x80F274B0 in sim_uicc_handler_aux.c, and
  0x80F17BCA / 0x80F17DA4) after the SIM layer is initialised. So 8264 waits for something that needs the SIM
  layer to have run first.

### 3. Hardware used by the SIM driver (usim_drv.c, 0x80F2BF36.., verified statically; LDO part also seen live)

- Controller registers: SIM0 `0x70F00000`, SIM1 `0x71000000` (table 0x81C39300, set by sub 0x80F2xxxx
  config function; docs/gsm-dsp.md agrees). Offsets used by the ISR 0x80F318CA: +8 raw status, +16 mask/enable, +20 clear,
  +24 control, +128 counters. Data FIFO at +0.
- Clock: `0x402E10B0` written with `0x20000` (SIM0), `0x40000` (SIM1), `0x80000` (SIM2) (AON APB enable set).
- Pad config: `0x402E1540/44/48` or `0x402E2540/44/48` (SIM0..2) written with 4 (which block depends on hotswap
  config bit).
- LDO: `LDO_*` in ldo_phy.c, SIM0 = LDO id 7 ("vddsim0"), SIM1 = id 8 ("vddsim1"). Control registers are in the
  PMIC ADI window: vddsim0 power-down reg `0x40608CC0` bit 1, level reg `0x40608CC4`, with `0x40608D74` bit 4
  and `0x40608D50` (table at 0x81C36C84, 92-byte entries); vddsim1 `0x40608CCC` / `0x40608CD0`. Accessed through
  stock's ADI functions 0x8102F9B8 / 0x8102F9E2. Live log: "LDO[7] will be turn on ref cnt", "vddsim0 1800 =
  ... +1798387mv ... trim=0x0f", then "vddsim0 3000 ... trim=0x6f".
- Config: `0x80F31AE6` reads 4 bytes at offset 0xAA4 of the board config block (`0x80E6B666` / `0x80E6BCCC`) into
  `0x81C392E4` (default 0xFFFFFFFF = all on). Bit n = controller n used, bit 0x100<<n = hotswap (EIC detect),
  bit 0x10000 / 0x1000000 flags. Log line at start-up: "sim cfg: 15, 0xff ..." (NV copy).
- Interrupt lines registered (0x811EAB48(line, lisr, hisr, 1) in `0x80F31F5C`):
  - **line 10**: SIM0, LISR `0x80F318CA`, HISR `0x80F3169C`.
  - **line 13**: SIM1, same handlers.
  - Hotswap/card-detect only if enabled (config bit 0x100<<n): EIC ids 98 (SIM0) / 100 (SIM1) through
    `0x8105AB74` (eic_phy.c). EIC group 3 = base `0x400E0000`, its interrupt is **line 48**
    (`0x80F33A7E` registers 0x25=37 for groups 0..2 and 0x30=48 for group 3; table 0x81C36AC0..). Handler
    `0x80F31C66`. Not needed for a first power-on.
  - 98/100 are EIC ids, not lines.
- Timers (stock OSA timers, work already): clk-stop, ATR 300 ms, reset 300 ms, status word 150 ms, BWT, wait LDO
  150 ms, reset-for-LDO 150 ms, hotswap stable 400 ms.

**Needed in the Linux image:** add lines 10 and 13 (SPI numbers, same convention as 68/69: stock line = SPI) to
`mocirq` in os/linux/kernel/it9220.dts (`itel,lines` and `interrupts = <0 10 4>, <0 13 4>`), and make sure Linux
has no driver bound to the SIM controllers or their LDOs (vddsim0/1 in the PMIC driver) and does not gate their clock.
Add 10 and 13 to the `lines[]` list in mocord `fwd_open()` (os/linux/rootfs/src/mocord.c). Line 48 only for hotswap.

### 4. What happened on the phone

Setup: normal run, `later:1000:0x8150B3EE:0` (stock power-on of the stack: LTE NAS power-up, IMS power-on CNF as
before), then:

| Call (time into run) | Result |
|---|---|
| `0x8150AF88(0)` at 3000 ms (run1/run2/run3) | returns 0, no stock log, no thread activity. State after (run3): MNC byte0 = 0, +24 = 1, +32 = 1, +116 = 0; SIM_1 Task runs = 1. MNM runs 4 (it got the 302). `0x81510A38(0)` returns 0 before and after (stack not in state 1, 2, 5 as seen by that field). |
| `0x80F19004(0, 0)` at 3000 ms (run12) | returns 0x80. Log, in order: `LDO[7] type 0, set level 0` / `vddsim0 1800 = ... trim=0x0f` / `LDO[7] will be turn on ref cnt 0x1` / `USIMDRV[0](0):ldo_id: 7, is LDO on:1` / `LDO[7] will be turn off` / `set level 2` / `vddsim0 3000 ... trim=0x6f` / `LDO[7] turn on` / `turn off` x3 / back to 1800 / `mnc_send_msg_from_em_to_app: src 51, dst 47, msg 1071` / `MN_AL: PHONE_SendAcbSsacToAPP and send APP_MN_LTE_ACB_SSAC_IND`. Thread runs after: SIM_1 3 (was 1), MNC 6 (was 3), MM 12. 0 interrupts delivered in the run (no line 68/69 either because the DSP side stayed idle). No ATR / "sim ready" text; trace calls are dropped so the SIM state itself was not read. |
| Phone health | Two other runs (run10/run11) hung during stock start-up after another agent's phone run and the watchdog rebooted the phone (uptime 3 min after). Cause not known; unrelated to my calls (they happened before any later: fired). Phone came back and the run12 worked. |

Reading: stock's SIM driver powered the card (LDO up at both voltage classes, in the right order, so the PMIC
and ADI path work under mocord), released reset and then waited for the ATR interrupt, which cannot arrive:
SIM0 line 10 is not forwarded. After the voltage steps are exhausted the driver gives up and powers the LDO off.
This is inference from the code; it matches the observed sequence and the missing line.

### 5. Not done: polling experiment (the permission system refused it)

I built a mocord with a poller (no phone use yet): `/mnt/data/agent-scratch/research/sim/mc/bin/mocord`, source
`.../mc/mocord.c`. Change against os/linux/rootfs/src/mocord.c (10:59 version): a POSIX timer signal
`SIGRTMIN+5` every N ms (command `simpoll:MS`, printed counters with `simhits`); the handler reads `base+8` and
`base+16` of SIM0 (0x70F00000) and SIM1 (0x71000000) and, if `raw & mask` is non-zero, queues stock's line 10 / 13
through the existing `raised_line` / `irq_pending` mechanism (slots 12 and 13). It was meant to run as
`MOCORD_OUT=.../mc ... run.sh 10000 simpoll:2 later:1000:0x8150B3EE:0 later:3000:0x80F19004:0:0`
with `POST="simhits get:0x70f00008 get:0x70f00010"`. This would show whether the card answers (ATR, SIM ready)
without a new Linux image. The auto-mode classifier blocked running a patched binary on the phone, so I stopped
phone work here. Whoever continues should either run that or add lines 10/13 to the image.

### 6. What is still missing (inference unless marked)

1. Lines 10 and 13 (verified static) in `mocirq` + `fwd_open()`; and the SIM LDO/clock/pad not owned by Linux
   (verified: LDO and ADI path already work from mocord).
2. The stock app's sequence to drive the real flow. The 8264 call (PowerOnSim) is useless until MNC byte0 is 1, i.e.
   until the SIM module has sent signal 4204 (needs the SIM start first). Use instead, after PowerOnPs settles
   (about 1.5 s): `0x80F19004(0, 0)` per SIM (this was verified to start the driver), or send signal 4203 to MNC
   with the stack's own sender (0x80FB9578(0, 4203, 0) from a stock thread) so MNC state (+116) is also kept
   consistent. Then watch MNC byte0 (`chain:0x81C49948:0`, expect 1) and `[0x81C49948]+24` (SIM state) and APP_MN
   events (the app, not run, normally consumes them; mocord has to read them or log them: events go to the app queue,
   pid at 0x81C8E2D8[dual]= 0x2F for SIM0).
3. After the SIM answers: PIN state and IMSI come through the same event path (APP_MN_SIM_READY_IND etc. in the
   user image HandleSimReadyInd 0x88509680). mocord needs a small consumer for the app queue (or a hook that prints
   the message codes) to read IMSI/PIN; nothing prints them today. Trace output of stock cannot show them (trace
   calls carry ids only).
4. If the card does not answer even with interrupts: check `[0x81C392E4]` (config; expect 0xFFFFFFFF) and hotswap bit
   (then card detect via EIC id 98 and line 48 matters), the SIM pad block (0x402E1540 vs 0x402E2540), and the
   clock 0x402E10B0.
5. Parked threads T_KPDSVR / T_AUDIO / T_CM / T_DIAG / T_P_APP are not involved in the SIM path (checked: no SIM
   code references them). The big init function 0x80F4E31C is not needed for the SIM: usim_drv is initialised
   by `0x80F31F5C` when the SIM layer starts (verified that calling 0x80F19004 reached the LDO code without it).
6. Open unverified: meaning of fields in MNC struct (byte0 = "SIM module has reported", +24 = 1 after PowerOnPs,
   +32 = 1, +116 = SIM start sent); the +8/+16/+20 register roles are read from the ISR only.

<a id="53-gsm-only-mode"></a>

## GSM-only power-on under mocord (itel IT9220, image 5151593f)

Logs: /mnt/data/agent-scratch/research/gsmonly/run1..run8.log (run5/run8 = the working mode switch).

### Result in one paragraph
`AT+SPTESTMODEM=10,254` (after the SIM power-on, before the stack power-on) switches the stack to GSM-only.
The LTE wait is gone (no NAM_IND_AS_AL_powerOn_Confirm assert any more); stock now activates GSM layer 1
("s_is_layer1_active is changed from 0 to 1!", baseline never does). New blocker, about 0.5 s later: the
"GLAYER1 Task" asserts `(SCI_SUCCESS == state)` layer1_main.c:9897 (0x26a9), text "L1:event fail Act" -
layer 1 waits for event bit 2 on its event group "GL1 EVENT" (0x81C27904) and it is not set in time.
So CREG/CSQ do not change yet; the stack dies at the L1 activation.

### Verified facts (observed on the phone)
- `^SYSCONFIG` is a facade in this build: stock runs with ps mode 5 (byte at [0x81C25D60]+12 == 5, LTE capable).
  `AT^SYSCONFIG?` always answers `17,5,1,2` (0x815092C8 returns 17 because the SIM is the "LTE sim").
  Accepted sets: first parameter 2 or 12 -> OK, but nothing changes (query stays 17,5,1,2; work-mode byte
  [0x81C25D60]+1542 stays 0x13). First parameter 0,1,3,13,14,15,16,17 -> `Error! AT command type mismatch.` ->
  `+CME ERROR: 65536014` (0x3E8000E). 65536014 is therefore NOT "SIM busy": it is stock's generic
  parameter/type error. `AT^SYSCONFIG=?` -> same error ("parameter number mismatch"). (run1, run2, run4)
  The tests I ran: 13/14/15/16/17,0,1,2; 17,5,1,2; 13,1,1,2; 13,0,2,2; 13,3,2,4; 3/1/0,0,1,2: all rejected. 2/12 with any
  of the other three fields tried (acqorder 0,1,5; roam 1,2; domain 0,2,4): OK.
  Why 13 is rejected I did not find (the range table at 0x8848D2A4 lists 2,12,13,14,15,16,17, so the
  rejection is not the plain range check; the handler 0x88432E66 looks like it would accept 13). Not needed.
- `AT+SPTESTMODEM?` -> `+SPTESTMODEM: 6,254,0,19,3,1` at start (also `AT+SPTESTMODE?` prints the same
  format but with 254,254,...). `AT+SPTESTMODEM=?` -> `(0-255),(0-255)`.
- `AT+SPTESTMODEM=10,254` -> OK; query then `0,254,1,19,3,1` (first field 6 -> 0). stock also logs
  nvm_write_sync for NVM types 61/55 (and later "nvm_write_to_flash failue" for 55/61/80, harmless as before).
  `=15,254` -> OK but query `5,254,0,19,3,1` and behaviour is the baseline (NAM assert after 20 s): not GSM only.
  (run5, run7, run8)
- With `=10,254`: stack power-on `later:9000:0x8150B3EE:0` -> L1 activation, then the GL1 assert above,
  at once (the AT at +500 ms is no longer answered). Layer-1 trace lines (MOCORD_TRACE=96) 26 vs 10 in the baseline.
  "line 69 free count" at the end of the log: 65 (run5) vs 83/89 (baseline); the number is not a clear signal.
- The first start-up of run8 died with a known flake (adi_phy.c assert / sdi msg assert); a rerun was fine.

### Code reading (disassembly/decompile; the mapping is inferred, the call chain is verified)
- +SPTESTMODEM set handler: user function at 0x88BFD9C8 (param count check via 0x8151484C, then kernel
  0x81510A5A(modeSim0, modeSim1, sim)). 0x81510A5A stores the modes and calls 0x81507C00(mode, sim), which
  turns a mode number into the per-sim RAT byte through 0x81507A6A(.., rat, ..). In ps mode 5 that function
  writes ctx(sim)+88 = rat ([0x81C3B2D4]/[0x81C3B2D8] are the two sim contexts). Mode 10 (and 15) go to
  `0x81507A6A(0, 0, 0, 255, 255, sim)` = RAT 0 = GSM; modes 11/12/18/19/64 -> RAT 1; 255/20 -> RAT 2;
  1..3 and 0 -> RAT 16 (LTE-ish), 4..9 -> RAT 19. (15 gave a different first field in practice, see above;
  only 10 changed behaviour.)
- RAT values 0/1/2 are below 0x10, and `plm_lte_is_to_be_powerup` (0x814F3900) answers false when ue_prefer_rat < 16
  (ctx+60 of [0x81C3B4C4], derived from 0x81508990) - this is the likely reason LTE power-on is no longer
  requested. Inference: I did not read ue_prefer_rat directly.
- "lte GetWorkMode is 2" (0x80F3915E) still prints (byte +1542 = 19), also in GSM-only mode: it is not the selector.
- Not found: where bit 2 of GL1 EVENT is set. 0x814A6058 (layer1_main.c) sends commands via 0x80EB032E/0x80EB0D8E
  (0x81478EA8, msg ids 2 and 27) and then waits `SCI_GetEvent(grp, 2, option 1, &act, 0x78 ticks)`; when
  [0x81C27862] != 0 it instead waits thread event on thread id 93 with wait -1. Setter not in the decompile
  (no sub_8151AAB8(...,2,...) on that group in the L1 files); probably an ISR/HISR or DSP-ack path.

### Working sequence (as far as it gets)
cd /mnt/data/proj/itel && MOCORD_TRACE=96 LOG=...run.log scripts/with-phone.sh scripts/phone-mocord-run.sh 20000 \
  later:1000:0x80F19004:0:0 'at:3000:AT+SPTESTMODEM=10,254' later:9000:0x8150B3EE:0
Result: GSM L1 activates, GL1 task asserts "L1:event fail Act" within 0.5 s. (SPTESTMODEM must be after the SIM
power-on; before it I did not test. It must be before the stack power-on.)

### What remains / next steps (suggestions)
1. Find the setter of GL1 EVENT bit 2 (activation ack). Look at the L1 message handler for msg id 27/2 queued by
   0x80EB0D8E/0x80EB032E (0x81478EA8) and at what the GSM DSP must answer; check whether the answer comes through
   mailbox line 69 / a line mocord does not forward (docs: stock also registers lines 71 and 93, 93 = the thread id
   used in the other wait variant is a coincidence to check).
2. If it is only the 120-tick timeout being too short under Linux (ticks vs the slow emulated I/O), try a private
   mocord that raises the wait (patch the immediate 0x78 at 0x814A60AC, `movs r0,#0x78`) - NOT tried.
3. As a stop-gap to see what happens next, hook 0x814A6082 (`cbz r0`) to treat the wait as success - NOT tried;
   no private mocord was built, nothing was changed in the repo.
4. Not verified: whether the LTE confirm would still block after L1 works; the mode 10 switch removed the
   NAM assert only because L1 died first. Re-check after fixing item 1.

<a id="56-gsm-registration"></a>

## GSM layer 1 under mocord: why the DSP's answers were never read, and the fix (2026-11-14)

Logs: /mnt/data/agent-scratch/research/l1reg/run1..run10.log. Private mocord (only a diagnostic dump added to the
assert hook, not needed for the fix): /mnt/data/agent-scratch/research/l1reg/mo/ (mocord.c, bin/mocord).
"V" = verified (code read or phone log), "I" = inference.

### 0. Result in short

The premise of the task was wrong in one point and the real cause is a different, smaller thing.

- V: the core-2 mailbox callbacks are NOT unregistered at GSM activation. At 6100 ms (just after the stack power-on,
  "s_is_layer1_active 0 -> 1") `[0x81DE8CAC] = 0x8117F9A5`, `[0x81DE8CBC] = 0x8117F9F7` (the l1_init lisr/hisr,
  dspintisr.c), `[0x81ECD9BC] = 2`, `[0x81ECD9A8] = 0` (run2). 0x80F79E3A unregisters (0x80FDF5F2) and then 0x80EBC422 ->
  0x814A678E -> 0x811ECF80(0x8117F9A4, 0x8117F9F6) registers the init handlers again. So the frame ISR / L1C path is not
  needed for GSM layer 1 to read DSP responses; the init handlers are the readers (their hisr 0x8117F9F6 is the response
  decoder that sets "GL1 EVENT" bit 2).
- V: what is missing is stock's **mailbox HAL init `0x812BA320`**. It is called only from 0x80F4E31C (stock's full boot
  function, called from 0x80F4E6E4), which mocord does not run (it runs 0x80F33EF2 and a hand-picked list). Without it
  the core-2 mailbox dispatcher `0x812D9DB2` has no DSP index pointers and its HISR is not installed, so the l1_init
  lisr/hisr are never serviced even though line 69 fires.
- V: with that init replicated (8 `set:` words + 1 `set:`) and one extra stock call for a timer (`0x8121566C`), under
  `AT+SPTESTMODEM=10,254` the GSM layer 1 activates, scans (rxlevmon, cellsyncinfo traces), and the phone **registers on
  its home network**: `+CREG: 1,"57E5","00008BF6",3`, `AT+CREG?` -> `+CREG: 2,1,"57E5","00008BF6",3`,
  `AT+COPS?` -> `+COPS: 0,2,"60202",3`, `AT+CSQ` -> `+CSQ: 23,0` (run10, 40 s, no assert, no hang).

### 1. The fix (exact change to mocord's run sequence)

No code hook is needed. Add these commands before `txrun` (in scripts/phone-mocord-run.sh after `call:0x80F33EF2`, or on
the command line before the `later:`/`at:` items):

    set:0x82665304:0x11D00  set:0x82665308:0x11D04  set:0x8266530C:0  set:0x82665310:0      # core 2 index pointers + saved values
    set:0x82665324:0x11D08  set:0x82665328:0x11D0C  set:0x8266532C:0  set:0x82665330:0      # core 3 (table entry i=2; the i=1 slot at 0x82665314 is unused; fixed 2026-11-14)
    set:0x81C437EC:0x812D9D55                                                             # mailbox HISR hook (Thumb address of 0x812D9D54)
    later:500:0x8121566C                                                                  # creates the "DoIdleOnPage" timer (see 4.)

Working command (run10):

    cd /mnt/data/proj/itel && MOCORD_WHERE=1 MOCORD_TRACE=24,96 LOG=.../run10.log scripts/with-phone.sh \
      scripts/phone-mocord-run.sh 40000 set:0x82665304:0x11D00 set:0x82665308:0x11D04 set:0x8266530C:0 set:0x82665310:0 \
      set:0x82665324:0x11D08 set:0x82665328:0x11D0C set:0x8266532C:0 set:0x82665330:0 set:0x81C437EC:0x812D9D55 \
      later:500:0x8121566C later:1000:0x80F19004:0:0 at:3000:AT+SPTESTMODEM=10,254 later:6000:0x8150B3EE:0 \
      at:20000:AT+CREG? at:26000:AT+CSQ at:32000:AT+COPS?
    (run10 used MOCORD_OUT=.../l1reg/mo, which differs from the repo's mocord only in the assert dump; the stock-sets
     above work with the repo's mocord, run8 used it.)

Meaning of the words (from the decompile of 0x812BA320 and 0x812D9DB2, V):
`0x826652F4 + 16*core` is the per-core mailbox state: +0x10 = pointer to the DSP's "message in" counter (core 2:
dual-port 0x11D00), +0x14 = pointer to the second counter (0x11D04), +0x18 / +0x1C = the values last seen. The ROM source
table is 0x81C24AD4 (core 0: 0x11D00/0x11D04, core 2 entry: 0x11D08/0x11D0C; the table's index is "core" 0..2, 0x812D9DB2
maps its core ids 2 and 3 to entries 0 and 2). Stock's 0x812BA320 copies them and also zeroes the two counters
(skipped here: the DSP is already running; the saved values are set to 0 so the first interrupt sees DSP counter = 7 as
"new" and drains the queue). The HISR hook: 0x812BA320 ends with `r0 = 0x812D9D55; b 0x816FEE0A` -> 0x81525588, which
stores r0 at `[0x81C437EC]`; stock's line-69 HISR 0x8152525A calls that pointer; 0x812D9D54 then runs each core's
pending hisr (slot 0x81DE8CBC = l1_init response decoder 0x8117F9F6).

Not tested: calling `0x812BA320` itself. It would also call 0x815252C2 a second time (mocord's script already calls it)
and create the thread "mbox_send_thread" (needed for ARM->DSP mailbox sends through 0x816FEDAC; not needed so far, GL1
sends through the shared-memory command queue), and zero the DSP counters. The sets above are the minimal variant.

### 2. Evidence chain (phone)

| run | change | result |
|---|---|---|
| run1 | baseline command | assert layer1_main.c:9897 "L1:event fail Act", line 69: 6 interrupts |
| run2 | read state at 6100 ms through the stock function `0x80E6A072` (`ldr r0,[r0]; bx lr`) with `later:MS:0x80E6A072:ADDR` ("returned" prints the word) | slots 0x81DE8CAC/CBC = 0x8117F9A5/F9F7, mode word 2, L1 state 0 (init handlers ARE registered) |
| run3 | read mailbox state | `[0x82665304]=[0x82665308]=0`, `[0x8266530C]=[0x82665310]=0xFFFFFFFF`: core-2 index pointers never set |
| run4 | read dual-port | `0x11D00 = 7` (DSP message counter), `0x11D04 = 0`, `0x10FA8 = 0x90009`; ROM table `0x81C24AD4 = 0x11D00, 0x11D04` |
| run5/6/7 | pointers + saved values only | same assert, but `[0x8266530C] = 7` (the lisr ran and noticed the counter) while the response queue (`[0x113D0]` = out 0, in 7) stays unread: HISR missing |
| run8 | + `set:0x81C437EC:0x812D9D55` | GL1 activation passes; traces: rxlevmon ARFCN scan, cellsyncinfo, frameinstrutil; `+PRENWINFU:"60202"`, `+CREG: 2`, `+CSQ: 17,99`. Then once: stock assert `dspintisr.c:0x24B` = the GSM DSP's own "dsp assert" report (response type 6) after about 4 s (not reproduced in run9/run10; words not captured) |
| run9 | same, private mocord with ring dump | `+CREG: 1,"57E5","00008C76",3` (registered); at about 15 s assert `SCI_NULL != _timer_ptr` threadx_os.c:4188 in "GLAYER1 Task" |
| run10 | + `later:500:0x8121566C` | 40 s clean: registered, CREG?/COPS?/CSQ answered, 401 line-69 interrupts, no assert |

### 3. Intended stock sequence (offline, with evidence) and why L1C Task stays idle

- V: `0x80FB9FF8` (L1c_Export.c, trace 0x1800074) is the exported "set layer-1 mode" setter: stores the value in
  `[0x81ECD9B4]`; for 16..20 it traces the value and stores 6. `0x80FB9F12` ("dual mode active") is true when
  `[0x81ECD9B4] == 6`. Trace `| 20`: called from `0x814A7A8E` (reached from the stack power-on 0x8150B3EE and from
  the +SPTESTMODEM path, layer1_main.c); trace `| 19`: from the GL1 activation function `0x80EB5B30` (mphhandle.c, via
  `0x80FBA13E`). So "20 then 19" is GL1's own mode bookkeeping, not an L1C message.
- V: "L1C Task " = task id 6 (task table 0x82665AAC + 60*id; entry 0x82665C14, queue "L1C Q", priority 62, entry function
  0x80F42896 = generic loop: wait on the queue, dispatch). Its message handler is 0x80F79574 (pointer at code 0x80E6EE84).
  Message code 0x6003 (24579) -> `0x80F790D0(config container)`; the container is the RRC config
  (`"PNULL != g_rrc_config_container_ptr"`, L1c_DualMode.c:367; fields +101/+102 = old/new RAT). `0x80F790D0` calls
  `0x80FDF9AC(type...)`; types 10/12/14 -> `0x80F79C62` (frame ISR re-register + activate) are the TD/LTE dual-mode
  activation commands. No sender of 0x6003 exists in the decompile as a literal (built from a variable); I did not find
  the sender. I: it is the WCDMA/TD/LTE RRC side. In GSM-only mode no RRC configures L1C, so L1C Task idle is expected and
  not a bug.
- V: `0x80F79E3A` (L1C start-up, called from 0x815A29EA): `v0 = 255` unless the run-mode word (run_mode.c, `[0x81C2203C]`,
  calibration/test mode from the diag channel) is 14 or 9; with v0 == 255 it activates (0x80F79C1A) only if
  `0x80F79CCC() != 1 && 0x81506C24() != 1`. `0x81506C24 -> 0x815001EE` returns constant 1 in the binary, so stock also
  takes the "inactive" branch (0x80FDF5F2 + 0x80EBC422 + 0x80FC1BAC(0)). Stock's frame ISR (0x80FDF5B6) is installed only
  by 0x80F79C1C: callers 0x80F79E3A (calibration run modes), `0x80F7A47A(1,..)` (from 0x8150C1DA case 1, called from
  the user image only with a1 = 0 at the three call sites I found: 0x88438898 / 0x884388C6 / 0x884388F0 -> case 0 ->
  0x815B9A6E), and 0x80FB0228 (L1c_Calibration.c path). So in stock's normal GSM operation the frame ISR is not installed
  either; GL1 runs on the l1_init handlers.

### 4. The simpler alternatives (item 2)

- (a) Keeping the init-time callbacks registered: that IS the state at activation (V, run2); nothing breaks, nothing
  needs to be kept. **This is the correct reading**; what was missing is the mailbox HAL init, not the registration.
- (b) `0x80FDF5B6` alone (frame ISR 0x80FDE2CE) is not needed and would replace the l1_init handlers by the frame
  ISR whose hisr 0x80FDE2CE also calls 0x8117F9F6, but it is the dual-mode/calibration path. Not run. Do not use.
- (c) `0x80F79C1C / 0x80F79C1A`: not needed, not run. The L1c_ShareMemoryProc.c:1766 assert (from 0x80F7998E inside
  0x80F79C1C/0x80F79C62) I did not analyse (pre_num / w_ptr / r_ptr not examined).
- Second missing boot piece (V): `0x8121566C` creates the timer `[0x81C24110]` ("DoIdleOnPage", doidleonpage.c), also only
  called from 0x80F4E31C. Without it the first DSP "type 9" response handled in GL1 (`0x80ED2BDA -> 0x812155E2 ->
  SCI_GetTimerInfo(NULL)`) asserts (run9, ~15 s after start). `later:500:0x8121566C` returned 1 (OK).
- I: other pieces of 0x80F4E31C may still be missing for later stages (it initialises many modules: 0x80F3C564,
  0x80F4E210, 0x80F430F2, 0x80EA2634, 0x8165BA7C, ...). Not examined beyond the two above.

### 5. Notes

- `later` and `at` share a table of 16 entries in mocord (silent drop beyond that; more laters made the run look dead in
  run2 before I counted).
- The state reader trick: `later:MS:0x80E6A072:ADDR` prints the 32-bit word at ADDR as "returned" (kernel function
  `ldr r0,[r0]; bx lr`). `get:` only works before `txrun`.
- Remaining unknowns: the single DSP-reported assert of run8 (type-6 response, `dspintisr.c:0x24B`; ring dump code is in
  the private mocord, no repeat so far); whether paging/calls need the frame ISR (0x80FDE2CE) or the 113/115
  sleep-clock lines (not forwarded); LTE untouched (GSM-only mode).

<a id="60-sim-toolkit"></a>

## SIM Toolkit (STK) - findings, 2026-11-15

Status: NOT working yet. No proactive command has reached the AT side. wtui
has no STK UI yet (nothing to drive it with).

### Stock ATC commands (strings in the stock UserImg, confirmed live)
Spreadtrum style, not STGI/STGR: `AT+SPUSATPROFILE` (set/get terminal profile),
`AT+SPUSATENVECMD` (envelope), `AT+SPUSATTERMINAL` (terminal response),
`AT+SPUSATAPREADY=0|1`, `AT+SPUSATCAPREQ`, `AT+SPUSATCALLSETUP`,
`AT+SPUSATCHECKFDN`, `AT+CUSATR/W/E/T`. URCs: `+SPUSATPROCMDIND:`,
`+SPUSATENDSESSIONIND`, `+SPUSATDISPLAY:`, `+SPUSATSMS:`, `+SPUSATSS:`,
`+SPUSATUSSD:`, `+SPUSATSETUPCALL:`, `+SPUSATREFRESH:`, `+SPUSATSMSERR:`.
Live: `AT+SPUSATAPREADY?` = 1 already; `AT+SPUSATPROFILE="<hex>"` sets the TE
profile and replies with the merged profile (e.g. FFFFFFFF7F0F00DFFF03FF1FE2
-> 89E1973F610F0058E303FF1FE2); `AT+CUSATR=1` (MT profile) is all zeros;
envelope (`AT+SPUSATENVECMD`) answers +CME ERROR 3 (no session).

### What was tried
- `!call:0x8102F892:0` (SIMAT profile download, simat_main.c 0x80F662E8): no URC.
- AT+SPUSATAPREADY toggle, `!call:0x80F19004:0:0` (SIM start) again: no URC.
- Profile set before SIM start (phoned now does this, STKPROFILE in
  modem.conf): installed and mocord restarted; still no +SPUSATPROCMDIND
  and CUSATR=1 stays zero. The SIM driver reads the profile in
  sim_uicc_handlers.c (0x80F143D8 -> 0x8170FEE6), so the download path is
  not firing, or the SIM has no STK menu (unverified; CRSM reads fail, CME 21).

### Next steps
1. Trace the SIM activation in mocord (MOCORD_TRACE) for the terminal-profile
   APDU (A0 10) and see whether SIM answers 91xx.
2. Check the SIM supports STK (EF UST/SST service) via stock MNSIM reads.
3. Once +SPUSATPROCMDIND appears: parse BER-TLV (D0: 81 cmd details,
   82 devices, 85 alpha, 8F items), answer with AT+SPUSATTERMINAL, menu
   selection = envelope D3; then add the wtui screens in simtools.rs.

<a id="69-dual-sim"></a>

## Dual SIM under WeaverOS (2026-11-18)

The IT9220 has two SIM slots. Stock MOCOR runs them in dual standby (one
radio, both SIMs registered). Under Linux the stock modem stack runs in
mocord (os/linux/modem/README.md), and until now only SIM 1 was ever started.

### 1. What is in the phone

Slot 2 was **empty** on 2026-11-18 (or holds a card that does not answer):

- Stock's SIM driver for slot 2 (`0x80F19004(1, 0)`, after setting the
  "SIM start" flag at `[0x81C4994C] + 0x74`) powered `vddsim1` (LDO 8) at
  1.8 V, then at 3.0 V, then switched it off again after about 2 s. For SIM 1
  the same driver keeps `vddsim0` on at 1.8 V (its card answers the reset).
- Slot 2's controller interrupt (SPI 13, GIC 45, forwarded to mocord by
  `mocirq`) fired twice during that attempt; SIM 1's line (SPI 10) has fired
  thousands of times. So the interrupt path works and no card answered.
- On SIM 2's channel: `AT+CPIN?` = `+CME ERROR: 14` (the slot never reported
  a card), `AT+CIMI` = `+CME ERROR: 10` (SIM not inserted), `AT+CREG?` =
  `+CREG: 2,0`, `AT+CSQ` = `0,99`.
- SIM 1 kept working throughout: `+CREG: 2,1`, data up, ping fine.

Everything below is ready for a card in slot 2. With a card, phoned
powers on SIM 2's protocol stack and it should register (not yet seen).

### 2. How stock's AT task picks the SIM

Stock's AT task (ATC, user image) runs in MUX mode here (byte
`[0x81C37878 + 6]` = 1). Its link-to-SIM function `0x88B3D912(link)`:

- link 59 or 32: the "auto" SIM (`0x88B3D880`: the global `[0x81C38504]` if
  0 or 1, else the only ready SIM);
- link 20: SIM 1;
- in MUX mode, any other link: **the word `[0x81C37898]`** (ATC context + 32);
- outside MUX mode: links 1-3 = SIM 1, 4-6 = SIM 2 (with an optional swap
  byte at `0x81E5DA20`).

Every AT command handler gets its `dual_sys` from that function. So writing
`[0x81C37898] = 1` before a command line sends the command to SIM 2. Checked
on the phone: with 1, `AT+CPIN?` answers for slot 2 (`+CME ERROR: 14`), with 0
SIM 1 answers `READY` as before. The per-SIM state byte stock uses is
`[0x81E664FC + 58 + dual_sys]` (1 = SIM ready; slot 2 reads 0xFF, "no report").

`AT+SPACTCARD=1` and `AT+SSYS=1` answer OK but change nothing while SIM 2 is
not ready (stock refuses a card that is not there); they are not needed.

Unsolicited lines (RING, `+CMTI`, `+CREG`) come out on the same link for
both SIMs (sim-to-link `0x88B3CED0` returns ATC byte 7 in MUX mode): they do
not say which SIM. Clients therefore ask both SIMs (call list, messages).

### 3. What was built

#### mocord (os/linux/rootfs/src/mocord.c)

- `!sim:N` (live command, answered "! sim: N"): this client's AT commands go
  to SIM N (0 = SIM 1, 1 = SIM 2). Each client starts on SIM 1, so phoned,
  `atc` and older clients behave as before. mocord writes `[0x81C37898]`
  right before each of the client's lines goes to stock (one command is in
  flight at a time, so this cannot mix clients). `at:` start-up commands go
  to SIM 1.
- `!datasim:N`: the SIM that mdm0's uplink goes to (`DSM_UPLINK(sim, ...)`).
  Downlink is not SIM-specific.
- `atc '!sim:1' 'AT+CPIN?' 'AT+CREG?'` asks SIM 2 from the shell.

The phone's card runs the 12cf2d0 + 09c92fb mocord (not HEAD, which has the
LTE experiments). The same patch was applied to that source
(`/mnt/data/agent-scratch/modem-fix/dep/mocord.c` -> `/mnt/data/agent-scratch/dualsim/dep/mocord.c`,
patch script `/mnt/data/agent-scratch/dualsim/patch_mocord.py`) and that
binary is the one installed.

#### phoned (os/linux/modem/phoned)

- `SIM2=1` (default) in modem.conf: after SIM 1 is registered and data is up,
  phoned starts slot 2's driver, waits up to 24 s for `AT+CPIN?` on SIM 2,
  and only when a card answers READY powers on SIM 2's protocol stack
  (`0x8150B3EE(1)`), waits for registration and starts SIM 2's SMS/phonebook
  file init (`0x8101CFEE(1)`). State in `/tmp/phoned.sim2`: off, absent,
  pin, puk, searching, ready.
- `phoned sim2` shows the state, `phoned sim2 on` starts it now;
  `phoned status` adds SIM 2's lines.
- `DATASIM=2`: mobile data on SIM 2 when SIM 2 is ready (SIM 1 detached,
  AT attach and context 1 on SIM 2, address from `AT+CGPADDR=1`, DNS 8.8.8.8
  and 1.1.1.1, `!datasim:1`). Falls back to SIM 1 when that fails. The data
  watcher checks the SIM that carries data. **Not tried with a real SIM 2.**
- `at2` (the shell helper) refuses to run when mocord does not answer
  `! sim: 1`, so an older mocord never gets SIM 2 commands sent to SIM 1.

#### wtui (os/linux/tui)

- `modem.rs`: one connection, switched with `!sim:N` before each command
  whose SIM differs. `Shared::status2` = SIM 2 (polled every 12 s, only when
  SIM 2 is on in Settings). The call list is read from both SIMs and each
  `Call` has `sim`; answer, hang-up, hold and DTMF go to the call's SIM.
  `SmsList` moves SIM 2's messages into the phone's store too. New requests
  `DialOn(sim, n)`, `SmsSendOn(sim, n, text)`, `RawOn(sim, ...)`; `SmsSend`
  without a SIM uses the default from Settings. PC tests in modem.rs.
- `apps/simcards.rs`: Settings > Network > SIM cards: SIM 1 state, names per
  SIM, SIM 2 on/off (modem.conf `SIM2`, `phoned sim2 on`), "Calls from" and
  "Messages from" (SIM 1, SIM 2, ask each time), "Mobile data on" (SIM 1, SIM
  2: modem.conf `DATASIM`, `phoned data on`). Built from the Settings page
  engine and the APN editor's layout.
- With "ask each time" and two SIMs, a "Call with" / "Send with" page opens
  before the call or message (Back cancels). The call screen's state pill
  says which SIM ("00:12 · SIM 2", or the SIM's name) when two SIMs are in
  use; the status bar shows SIM 2's signal bars right of SIM 1's.
- PC: `WTUI_FAKE_SIM2=1 wtui --fake ...` fakes a ready SIM 2.

### 4. Not done / limits

- SIM 1 cannot be switched off: phoned's start (SIM 1 driver, PS power-on,
  data) is built around it. The setting says "always on".
- SIM 2 off in Settings stops wtui using it and phoned starting it on the
  next modem start; its network stays until then (no PS power-off call yet).
- Data on SIM 2, SIM 2 registration, calls and SMS on SIM 2: code paths only;
  no card was in slot 2 to try them. No test calls or SMS were made.
- Incoming SMS on SIM 2 (`+CMTI` has no SIM): wtui reads both SIMs when any
  `+CMTI` comes, so they arrive; which SIM a message came to is not kept in
  the store.
- Not exposed to wasm apps, the SDK or the devlink MCP yet (devapi calls and
  `SmsSend` use the default SIM).
- No NV change is needed: stock's dual-SIM settings live in NV only for the
  MMI (parked here), and the driver config (NV 0x7E4 / 0x7E5 "sim cfg",
  `0xAA4`) already enables both slots.

### 5. Rollback

On the phone (`/sdcard/.weaveros/mocord/`):

```
cp mocord.bak-predual mocord; cp phoned.bak-predual phoned; ./phoned restart
```

Backups made 2026-11-18: `mocord.bak-predual` (md5 e4b6d200, the 12cf2d0 +
09c92fb build) and `phoned.bak-predual` (md5 eeeee02c, c6a2c83's phoned).
Installed: mocord md5 7c0413ba (`/mnt/data/agent-scratch/dualsim/mocord.dual`),
phoned from this branch.

wtui was only tested briefly (Settings > SIM cards showed "SIM 2 state: no
card", SIM 1 kept working) and the previous wtui was put back. The dual-SIM
wtui build is on the card as `bin/wtui.bak-tools2` (md5 73b409bb).

### 6. Lesson

Copying two 6 MB files to the card while the modem ran (00:48 UTC) came with
a GSM DSP assert 0x1c20 (mocord stalled behind the card writes; phoned
restarted the modem) and, with another agent writing at the same time on a
card left dirty, the card went read-only (FAT error). Install large files in
one lock, as X.new, `sync`, `mv -f X.new X`, `sync`, and avoid copying big
backups (`mv` instead of `cp`).
