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
