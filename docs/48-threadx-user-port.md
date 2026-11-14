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
  128 entries of 28 bytes at `0x81C222A4` (`+4` line, `+0x10` handler,
  `+0x18` second handler).
- Calls the handler with the line number. If it returns `0xE05A05A5`, calls
  `0x80EA3024(index)`: queue the line's HISR (table of 20-byte entries at
  `0x81CB6590`, three priority lists `0x81C222C8..`) and wake the HISR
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
