# 47. Running stock MOCOR's modem stack inside Linux (compatibility layer)

Research only, 2026-11-14, offline (nothing touched the phone). Addresses are
for the phone's `dump/hello-20261106-092734/kernel.bin` (file offset 0 =
`0x80E65E00`). Scripts and their outputs: `/mnt/data/agent-scratch/mocor-compat/`
(`tx_scan`, `sysinsn_scan`, `os_surface`, `isr_regs`, `high_io`, `mmio_pages`).
Function data from the stock decompile index `/mnt/data/agent-scratch/fulldec`
(67,277 functions, 1,120 source files).

## Verdict

Possible in principle, and the only route that plausibly reaches LTE. It works
only if stock's own ThreadX kernel is kept and just its port layer and the
shared hardware are replaced. Large: about 3 to 5 months to a first call, then
1 to 2+ months for data. Three things could stop it: layer-1 timing, hardware
both sides own, and hidden physical-address use.

## Key numbers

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

## 1. Memory layout that works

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

## 2. Interrupts and timing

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
  frames (4.6 to 13.8 ms); a miss is a stock assert (docs/44). That needs:
  - `CONFIG_PREEMPT=y` (+45.8 KB zImage, docs/44);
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

## 3. Calls and data

- **Call control.** The MN layer (call, SMS and PDP control) is in the kernel
  image, reachable through the 2,003 kernel entry points the user image imports.
  A small RIL inside the process registers as the app task (thread 21) and
  exposes a socket to the Linux GUI. OsmocomBB is not needed.
- **Call audio.** The GSM DSP does the speech coding. Simplest: stock owns the
  codec and VBC during a call, and Linux's audio driver steps aside.
- **Mobile data.** TCP/IP and PDP management live in the user image (docs/35).
  Either re-implement that glue to a Linux TUN device (new reverse
  engineering, about 2 to 4 weeks), or try the kernel's own PPP server
  (`DsmPpp.c`) with `pppd`.

## 4. Phased plan

| Phase | Work | Effort | Done when |
|---|---|---|---|
| 0 (PC) | Boot the whole stock kernel under Unicorn with ThreadX kept; hook only the port layer, tick, cache/MMU, sleep, watchdog, interrupt controller, NV, log and asserts. Log heap locations and any RAM address written to hardware. | 2–4 weeks | every stock task created and idle; layer-1 init reaches "wait for DSP run word" |
| 1 (phone) | Linux host process (`mocord`) and kernel module. **M1:** run stock's radio power-on `0x8106469A`, layer-1 init `0x8104B65E`, GSM `l1_init` `0x814A678E` and DSP start `0x8119941E` natively, single-threaded, with real register reads | 2–3 weeks | DSP run word `0x80119CA4` non-zero and the frame-queue read index moves. If stock's own code also stalls there, the cause is outside the AP code (CM4/LTE side, clocks): a decisive and cheap answer |
| 2 | ThreadX user-mode port, `CONFIG_PREEMPT`, latency measurement | 3–4 weeks | stock kernel (no menus) runs for hours without an assert; camps on a cell |
| 3 | SIM, registration, RIL socket, GUI, call audio | 4–6 weeks | first voice call (test number only when the owner expects it) |
| 4 | Data: GPRS, then LTE | 4–8+ weeks | `ping` over GPRS, then LTE |

docs/44's own-stack route is 3 to 6 months for GSM calls alone, with LTE judged
not realistic.

## 5. Risks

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

## 6. Prior art

- **lovelytingy/Nokia-2660-Emulator:** Rust/Unicorn emulator of a UMS9117
  MOCOR build, boots to the splash/UI stages; nothing on the modem or DSP.
- **openfeaturephone/f286-bringup:** Linux on the same chip. Its LTE DSP
  reports ready, but releasing it hangs the AP about 1.1 s later, so hardware
  ordering matters. That favours running stock's own init code.
- **Wine, libhybris, qemu-user:** same idea of loading a foreign binary and
  redirecting its system layer. Here there is no relocation and there are no
  system calls; instead, privileged instructions and direct hardware access.

## 7. M1 progress on the phone (2026-11-14)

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

### 7.1 Stock's DSP start after stock's layer-1 init (2026-11-14, second boot)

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

### 7.2 Stock's start against the Linux driver's start (2026-11-14, third and fourth boot)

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

### 7.3 Confirmed: the ready word caused the stall (2026-11-14, fifth boot)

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

## 8. Freeze watchdog (2026-11-14)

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

## 9. The GSM DSP boots fully under Linux (2026-11-14, image 0cd64906)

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
    (`FM_BASE_V2_G...`), as in stock's memory dump (docs/46);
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
