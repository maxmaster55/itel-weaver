# 48. Running stock's scheduler (ThreadX) in mocord

Work notes, 2026-11-14. Follows docs/47 (phase 2). Addresses are for
`dump/hello-20261106-092734/kernel.bin`. Nothing here is on the phone yet.

## Why

The GSM DSP now boots fully under Linux (docs/47 §9) and waits for frame
instructions. Feeding it is stock layer 1's job, and layer 1 is a set of
ThreadX tasks driven by interrupts. So mocord has to run stock's scheduler,
not only single functions.

## Stock's ThreadX port (ARM mode, found by disassembly)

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

## Stock's interrupt dispatcher `0x811EAA40` (int_hal.c)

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

## Stock's start-up order (init.c)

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

## Design for mocord (one Linux thread)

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

## Steps

1. Port core in mocord; test on the PC with stock's own kernel init, two
   stock threads, sleep and a semaphore.
2. Stock's OS layer init (SCI/OSA/GKI) and the static thread table, with
   driver calls hooked; list what each task needs.
3. Interrupt delivery from Linux; run layer 1 on the phone; target: the
   DSP's frame queue moves and a cell search starts.
4. Then SIM, registration, calls, data (docs/47 §3, §4).

## Progress (2026-11-14)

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

### Later the same day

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

### Normal-mode start-up, 109 threads, power-on request (2026-11-14, image e8c24538)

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
