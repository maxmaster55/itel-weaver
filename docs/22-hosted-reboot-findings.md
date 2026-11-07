# Hosted WeaverOS: why it reboots, what is proven, what to do next

Written 2026-11-07 for the next session. Everything here is either a device
result the owner reported, a fact read from the exact stock kernel, or an
offline check that can be re-run. Nothing below is a guess unless marked.

## Continuation: owner result, 2026-11-07

The owner confirms `edc9189b` works and requests continuation of Claude's
unfinished stability/calls/SMS work. See the updated top of `18-handoff.md`.
The old "what to flash next" section below is historical, not current advice.
The emergency *+# hand-back now checks periodic updates, counts three seconds
for both keys and ignores key repeats when recording the start time.

## TL;DR

1. **The display path is solved and proven on the phone.** A flush from our
   hook never reboots. Our pixels reach the panel only on a pass where the
   stock screen update (`STOCK_UPDATE`) ran first; then draw into
   `LCD_GetMainBuffer()` and `LCD_InvalidateRect`. (Green probes `5e92684d`
   and `d3e27d68`.)
2. **Every image that ran Rust code rebooted at the takeover; every C-only
   image ran.** The one Rust image that survived (the old bisect, commit
   e53b911) predates most of the current Rust code.
3. **Prime cause, verified in the kernel: the stock CPU setup turns on strict
   alignment checking** (`SCTLR.A`). Rust for `armv7-linux-androideabi` and
   GCC for cortex-a7 both assume unaligned access is allowed and emit it; on
   this kernel each one is a data abort → silent reboot, at whatever point the
   first such access happens (which is why the crash point moved around).
   RAM mode (fpdoom) programs the CPU itself, so it never sees this.
4. **Fix applied:** `scripts/build-weaveros-host.sh` now builds Rust with
   `+strict-align` and C with `-mno-unaligned-access`. Image
   `e407fea0d995fe95d3807e10d55b7f00226238b9dfbe0df59a6bacdd7b4f6b98`
   (`/mnt/data/agent-scratch/weaveros-userimg-host/user-host-strict-e407fea0.bin`).
   The instruction count rose by ~360, i.e. the compiler did have to split
   accesses it previously emitted unaligned.
5. **Offline verifier:** `src/re/userimg_align_check.py` runs the takeover in
   Unicorn and lists every unaligned data access from blob code, by function.
   Results are in the section below (filled in as runs complete).

## RESULT (2026-11-07): image `90c850d6` RUNS ON THE PHONE

WeaverOS boots, draws and navigates on the device, hosted on the stock kernel.
Root cause of every hosted reboot was the strict-alignment mismatch (above);
the fix is the strict-aligned build of our code AND the standard library via
the flake toolchain. Owner's only complaint: stock's UI flashes through each
pass (the diagnostic build let stock's flush reach the panel). Image
`073bd2cc` drops stock's flush at `lcd_gate` once live (stock's update still
runs first every pass) and removes the green corner marker; nothing else
changed. Next: swallow keys again with the *+# hand-back (keys are still
forwarded to stock in these diagnostic builds -- press arrows only), heap
gate 2 MiB, throttle present(), hand back to stock on a Rust panic instead of
spinning, then a safe periodic wake-up for smooth animation.

### `073bd2cc` on the device: black, backlight on, WeaverOS alive underneath

Stock's idle timer dims, then turns the backlight off AND sleeps the panel
(`MMIDEFAULT_CloseAllLight` → kernel `LCD_EnterSleep`); while asleep the
kernel `LCD_InvalidateRect` returns early, so every flush is a silent no-op.
Stock's key path wakes it with `0x88b2f3e9` (void: LCD exit-sleep, a stock
redraw our gate drops, backlight on, timer re-armed); `0x88b2f06d` (void)
re-arms the idle timer; `0x88b2ee91` returns 1 while on/dim, 0 asleep. All
three verified by disassembling the backup image. Image `edc9189b`
(commit 9a486aa): WeaverOS owns the keys (*+# 3 s hands back), wakes the
panel itself, re-arms the timer every 5 s, 40 ms tick with a pre-allocated
signal (nothing allocated in the timer callback; ext_signal swaps a spare
block in for the loop to free), present only on change, panic → hand back
via setjmp/longjmp, `wos_signal` peek for Phase 2, 12 s gate, heap gates
2 MiB / 512 KB. Verifier: 0 unaligned accesses; the wake/keep-awake/timer
paths ran in emulation without faults. Awaiting the device.

## Device evidence (chronological, this session)

| Image | What it did at takeover | Result |
|---|---|---|
| pass-through `f67bb5d9` | nothing (hooks forward to stock) | boots like stock |
| C animation `09a5bb9d` | after `STOCK_UPDATE`, draw a band + invalidate | works (flickers) |
| bisect `93a50348` (e53b911) | stock update first; at 44–60 s: slot write, 3×150 KB allocs, `wos_init`, `wos_frame`, full copy + invalidate | **stayed up**, WeaverOS frame shown |
| host.c blink builds | took over on first hook; blinks; Rust init | reboot after 1,2,3,5,2,4 blinks (varying) |
| `447936c3` | 12 s gate, stock update first, `wos_init_own` | stock, then reboot, no WeaverOS |
| `e96f6a84` | 30 s + heap gate, light path, gate DROPPED stock flush | dark 1–2 s, reboot |
| `af7ffa96` | same, gate pass-through | black (backlight on), reboot |
| `5e92684d` green probe, no stock update | paint green once, hold | **black, no reboot** |
| `d3e27d68` green probe, stock update first | paint green every pass | **green shows** (on keys / stock cadence) |
| `5b54a01d` real build, light path, no timer | claim, `wos_init`, frame, flush | reboot after 30 s, nothing shown |
| `32b7341c` step counter (green bars), `wos_init_own` | bars before each step | not flashed (owner paused) |

Reading: the three things that never reboot are C-only. The only Rust image
that survived is the old bisect. Rust changed a lot after it (allocator
alignment shim, `new_minimal`/`from_leaked`, clamps, probes), which changes
exactly where the first unaligned access falls.

## Facts read from the exact stock kernel (IDA, `kernel-exact.elf`)

- The MMU/cache enable routine sets, in the CPU control register, the
  alignment-check bit along with the MMU, caches and branch prediction; a
  second routine in the same family also sets it. So user code on this kernel
  runs with strict alignment checking on. (Our C hook code is simple and
  naturally aligned; the Rust shell does byte-buffer and text work where the
  compiler merges byte loads into word loads unless told not to.)
- `SCI_ALLOC_APP` has no failure path: a pool that cannot satisfy a request
  asserts (`threadx_mem.c:694`). Keep the heap gate (read the app pool's
  `available` word at `0x81C903D4+8`; magic `'BYTE'` at `+0`).
- The byte-pool wrapper refuses allocation from interrupt/timer context with
  an error that `SCI_ALLOC_APP` turns into that assert. **Never allocate in a
  timer callback.** (Every rebooting build before the probes had a 40 ms
  period timer that did.)
- `LCD_GetMainBuffer` allocates 153856 B only while `*(0x81C20038)` is 0;
  never call it before that word is non-zero (gate kept).
- `LCD_InvalidateRect` takes the LCD driver mutex (handle at `0x81C22108`),
  then waits for the DMA with a timeout that asserts (`lcd.c:1139`). Calling
  it right after `STOCK_UPDATE` returned, from P_APP, is proven safe.
- The per-task software watchdog gives P_APP 180 s; the hardware watchdog is
  fed by its own interrupt. Neither is the reset cause.
- The APP loop ignores the return value of the external-signal dispatch
  (after the `bl` at 0x88a6004e the next instructions overwrite r0 without
  reading it; verified by disassembling the backup image). Swallowing a key
  by returning NULL from `ext_signal` is therefore safe; the loop frees the
  signal itself. Keys must NOT be forwarded to stock once WeaverOS is live:
  stock's key handler would run blind underneath (digits + green = a hidden
  stock call in addition to WeaverOS's own).

## The alignment verifier

```
nix develop .#kernel -c arm-none-eabi-nm -n host.elf > host.syms
nix develop .#kernel -c python3 src/re/userimg_align_check.py \
    --image <user-host.bin> --syms host.syms
```

It mocks the stock imports (alloc returns 4-mod-8 pointers like SCI does),
runs: take over → claim state → `wos_init_own` → first `wos_frame` → present
→ 6 live frames → 4 key events, and prints every unaligned data access from
blob code grouped by function. It is slow (Python hooks on every instruction
and access): allow 10–20 minutes.

Results:

- **Old build (`32b7341c`, no strict-align): 28 unaligned data accesses
  from 3 functions.** By step: take over 0, claim state 0, **`wos_init_own`
  +5 (all in `wp_shell::Shell::new_with_last`, 4-byte stores to 2-aligned
  stack slots: the compiler merged adjacent 16-bit stores)**, first
  `wos_frame` +1, present 0, six live frames +6 (`wos_frame`, same pattern),
  four key events +16 (12 in `core::fmt::num::Display::fmt`: 2-byte reads of
  the digit lookup table at odd addresses, i.e. the clock digits). Stack
  peak 1956 bytes; no unexpected kernel calls.
  This matches the device exactly: the phone dies in the shell-init step,
  and would have died on the first keypress / clock redraw even if init had
  passed.
- **Strict-align build (`e407fea0`): 0 unaligned accesses through take
  over, claim, `wos_init_own`, first `wos_frame`, present and six live
  frames. 12 remain, all in `core::fmt::num::Display::fmt`** (2-byte reads of
  the digit lookup table at odd addresses), hit on the key events. So the
  rebuild fixed every access in our own crates, but NOT the precompiled
  standard library: under LTO each function keeps the target features it was
  originally compiled with, so `core`'s non-generic code (integer formatting)
  stays non-strict. On the device this code runs when numbers are drawn,
  i.e. when the boot animation hands over to Home and the clock is drawn,
  which is exactly the owner's "black, then reboot a few seconds later" with
  image `e407fea0`.
- **Device result for `e407fea0`:** green step bars flickered past (all five
  steps completed), then black (the boot animation's dark start), then a
  reboot a few seconds later. Consistent with the above.
- **Therefore the complete fix is to build the standard library itself with
  strict alignment. Done via the flake (owner's rule: tools come from
  `flake.nix`, not rustup or hand installs):** `rust-overlay` input,
  `rustStrict` nightly (pinned by `flake.lock`, with `rust-src` and the ARM
  target) in the `kernel` shell; `scripts/build-weaveros-host.sh` runs
  `nix develop .#kernel -c cargo build --release -Zbuild-std=core,alloc
  --target armv7-linux-androideabi` with
  `-Ctarget-feature=-neon,-d32,+strict-align`. Image
  `90c850d6d9363e2e3c97190aef67262ee32084b0dfa64b2318f4c3ce29ae5363`
  (`/mnt/data/agent-scratch/weaveros-userimg-host/user-host-90c850d6.bin`),
  FP check clean. **Verifier result: 0 unaligned accesses** through take
  over, claim, `wos_init_own`, first `wos_frame`, present, six live frames
  and four key events (the key path had 12 before). Stack peak 1944 bytes;
  the only other kernel calls are the backlight ADI read/write and
  LCD_SetBackLightBrightness, one set per present, as designed. A longer run
  (12 frames at 300 ms, reaching the Home clock) was started for extra
  coverage; its result goes here when it lands.
  Do NOT work around it by clearing the CPU's alignment-check bit from our
  hook: that is hand-written system-register code (owner's rule), and the
  kernel's own sleep/wake paths set the bit again, so it would come back.

Caveat: the pinned toolchain is stable `rustc 1.99.1` without `rust-src`, so
`core`/`alloc`/`compiler_builtins` are the prebuilt (non-strict) ones. Most
of `core` used by the shell is generic and monomorphised into our crate (so
it is compiled strict), and `memcpy`/`memset`/`memcmp` are our own C in
`glue.c`. If the verifier still reports hits inside sysroot code, install a
nightly with `rust-src` and build with `-Zbuild-std=core,alloc`.

## Lower-ranked items (real, keep the guards)

- Period timer + allocation in the callback → assert. If smooth animation is
  wanted, pre-allocate the tick signal in thread context, or find a stock
  wake-up that does not allocate in interrupt context.
- Dropping stock's flush at `lcd_gate` while NOT calling `STOCK_UPDATE` gives
  a black screen (not a reboot). With `STOCK_UPDATE` first every pass, dropping
  is fine and removes flicker.
- `Framebuffer::from_leaked` must never be dropped (it would free the live LCD
  buffer). `Os` is `Box::into_raw`'d and never reconstructed; fine today.

## What to flash next (one image)

`e407fea0` = the step-counter build (green with N bars before each step,
drawn on the proven path) rebuilt with strict alignment. Expected: stock
~30 s → green bars 1,2,3,4,5 in quick succession → WeaverOS. If it still
reboots, the bar count names the step, and the verifier output for that step
is the next thing to read.

Then, in order: shrink the 30 s gate (the real conditions are the LCD-buffer
word and the heap gate), add a safe periodic wake-up for animation, review and
merge the design pass (worktree `agent-a304aa896442e8387`,
report `/mnt/data/agent-scratch/design/REPORT.md`).

## Where things are

- Hook code: `os/userimg/src/host.c` (step-counter build, commit 3640edd);
  the real no-timer build is commit 27a6270; probes are 60e28e2 / c00d60a.
- Build: `scripts/build-weaveros-host.sh` (strict-align now on).
- Rust side: `os/userimg/src/lib.rs` (`wos_init_own` = bisect path with own
  heap framebuffer; `wos_init` = render into the stock buffer), `glue.c`
  (allocator shim, mem*, fault screen).
- Startup sequence and address map: `docs/21-startup-and-addresses.md`.
- Flash (owner only): `WEAVEROS_WRITE_SHA256=<sha> SPD_NOSUDO=1
  scripts/userimg-write.sh <image>`; stock restore in `docs/18-handoff.md`.
