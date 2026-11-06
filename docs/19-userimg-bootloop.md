# UserImg boot-loop review and correction — 2026-11-06

The owner reported a repeated itel logo after flashing the Stage 2 image
SHA-256 `26361d10d8866152c2afc41406d4d82c95ef3939a12292684a1fcd657751e727`.
The read-back at `/mnt/data/agent-scratch/userimg-verify-20261106-163208.bin`
matches that image exactly. This establishes a correctly transferred image,
not a functioning runtime. **Do not flash that image again.**

The owner restored stock and confirmed normal boot. The 16:36 restore
read-back matches the original stock backup hash
`efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf`.
Agents did not run the writer. BOOT0, BOOT1 and KernelImg must remain stock.

**Follow-up:** the owner also flashed corrected candidate `d5df39cd…98d29`
with matching read-back at `userimg-verify-20261106-164736.bin` and reported
the same repeating itel logo. It is withdrawn too. The first two fixes are
real but do not establish the remaining reset trigger. A separate C-only
stock-UI animation is the next isolation step; see `20-boot-animation.md`.

## Confirmed defects

1. Commit `ebceba9` changed the allocator to pool `0x33333333`. Exact stock
   configuration gives that base heap **102400 bytes**, smaller than even
   one **153600-byte framebuffer**. WeaverOS needs two such buffers.
   The fixed-block fallback pools do not handle blocks that large. This is
   a deterministic allocation failure. Pool `0x44444444` is the stock
   application heap, used by the stock LCD framebuffer allocator itself;
   its configured capacity is `0xb7b590` bytes. See `19-heap-evidence.md`
   for initializer order and exact addresses.
2. The failed blob contains instructions using D16-D31, including in
   `wos_init`. Exact stock ThreadX context switches save only S0-S31
   (D0-D15). Live high-register values can be corrupted on task switches.
   Rust now disables `neon` and `d32`; C uses `vfpv3-d16`. The final linked
   code must be checked, including precompiled Rust runtime functions.
   The new final ELF passes the checker: 48513 instructions in 582
   functions, zero FP violations and zero decode gaps. The archived failed
   ELF is rejected with 917 violations. The build now enforces this check.
3. The claimed panic/OOM fallback does not exist. The Rust panic handler
   allocates a String and spins; `panic_tripped` is never set. A null check
   after `wos_init` cannot catch Rust's infallible Vec/Box allocation failure.
   Do not claim recovery to stock on panic. A real recoverable allocation
   design remains necessary for later hardening.
4. Follow-up exact-kernel review found that SCI returns only four-byte
   alignment, while the Rust allocator assumed eight for layouts containing
   u64/f64. The wrapper now retains the original SCI pointer and aligns
   every layout above four bytes. The emulator deliberately returns
   4-mod-8 SCI pointers and checks the Rust Os pointer: d5df fails at
   `0x8244b9e4`, while the corrected image passes. State access also now
   verifies the MOCOR task header/ID and RAM bounds before dereferencing
   the thread parameter. These fixes are not yet device verified.

No new call/audio/FM binding is normally invoked during unattended boot;
their existence alone does not identify this reset's cause. Their ABIs and
device behavior still need testing. Fake battery/network values were also
removed from MocorPhone.

## Stronger offline checks

`src/re/userimg_stage1_emu.py` now models 64 MiB RAM, a 51200-byte P_APP
stack, read-only executable UserImg pages, a nonzero stock thread-entry
parameter, and per-tag heap limits from the exact stock configuration.
Stock imports and scheduling remain mocked. Fresh heap capacity is not
the same as free memory after the real stock services have initialized.

```sh
nix develop .#kernel -c python3 src/re/userimg_stage1_emu.py
nix develop .#kernel -c python3 src/re/userimg_stage1_emu.py --image \
  /mnt/data/agent-scratch/weaveros-userimg/failed-26361d10/user-weaveros.bin
```

The corrected candidate passes all five bounded hook checks: 309590 bytes
of mock allocations and a measured WeaverOS stack peak of 1180 bytes in
those paths. The failed image is rejected with
`Pool 0x33333333 exhausted by 153600 byte allocation`. These results
reproduce the previous oversight; they do not execute a complete boot.

## Candidate and next device test

The withdrawn d5df candidate described below has been superseded offline by
SHA `40ecc84ebef7eb99d9651369965a28308e06c0ec21d9d39b169a884b2ae0cdbf`,
with alignment and thread-scope guards. Its final ELF scan and bounded hook
tests pass (48818 instructions, 309602 mock allocated bytes, 1180-byte stack
peak). It has not been approved for flashing. The separately built C-only
animation is currently the authorized physical diagnostic.

Candidate path: `/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin`.
SHA-256: `d5df39cda174db637df3515a536f2f9ed69a48db76b706eb60982d5575198d29`.
Built using the phone's own backup, preserving the seven stock hook sites
and keeping the linker assertions for zero data/BSS. Build log:
`/mnt/data/agent-scratch/weaveros-userimg/boot-fix-build.log`.
The failed image/blob/plan are archived under `failed-26361d10/`.

The linked FP check and bounded hook checks passed, but the device still
reset. Do not flash this candidate again. Continue with the isolated C-only
animation, then allocation/Rust-init/render stages, preserving stock service
dispatch. Record each read-back and physical result. Do not guess new
peripheral addresses or replace KernelImg.

## Device bisect result and fix (evening, 2026-11-06)

The bisect image (`scripts/build-userimg-diag.sh`, sha `93a50348…`, commit
e53b911) ran on the phone without resetting, and its last step showed the
WeaverOS frame over the running stock UI. So the deep code pages, the P_APP
slot read/write, ~1 MB of SCI allocations, `wos_init` and `wos_frame` all
work **once stock has finished booting**. The difference from the
boot-looping images: those started WeaverOS on the first hook call during
the power-on logo, never called the stock MMI update, and dropped every
stock flush from boot.

Fix (glue.c): every hook is pure pass-through for the first 15 s
(`TAKEOVER_MS`), and `mmi_update` always calls the stock update first, then
copies the WeaverOS frame over the shared buffer on every update. Image
`firmware/userimg-weaveros-6666bf89.bin` (sha `6666bf89…562a`). All 5
emulator checks pass (run 20 s after boot). Not yet run on the device.

Device result for `6666bf89`: stock booted, then the phone reset (owner:
"after it booted into the original one it crashed"), i.e. at the 15 s
takeover. New image `firmware/userimg-weaveros-5e6a0f66.bin`: lcd_gate never
drops a stock flush (it copies the WeaverOS frame into the shared buffer and
forwards), and the takeover waits 30 s, closer to the bisect timing that
worked. Not yet run on the device.

Device result for `5e6a0f66`: stock booted, reset at ~30 s, WeaverOS never
appeared. Next image `firmware/userimg-weaveros-dc815343.bin` copies the
bisect image's shape exactly: untouched until 45 s, then one step per MMI
update (slot, wos_init, first frame, live) with a 4-block status band, and
no Rust code on modem signals (41317 only hands the screen back to stock).

Device result for `dc815343`: reset as soon as the status band appeared,
i.e. within the same second as the takeover (all four steps run on
consecutive updates). The only thing every resetting takeover had and the
bisect image did not: work inside the stock LCD flush (lcd_gate). Next image
`firmware/userimg-weaveros-c49babb1.bin`: lcd_gate is a pure pass-through
(as in the bisect image); WeaverOS redraws after each stock MMI update.

## Four-way investigation (2026-11-06) and the paced fix

`c49babb1` was never device-tested; instead four read-only agents audited the
whole takeover (notes in `/mnt/data/agent-scratch/investigation/`). Conclusions:

- **Ruled out:** the thread-slot write at offset 0x64 (it is genuinely the entry
  parameter, read once at thread start, never by timer/thread-dump code); the VFP
  context (saved/restored unconditionally per thread, globally enabled, no ISR
  uses it); the per-task watchdog (APP timeout is 180 s, impossible to trip); the
  NULL return from `ext_signal` (APP_Task ignores it and frees the signal itself);
  and heap exhaustion at init (the bisect already allocated ~768 KB on-device, and
  the reset happens with no keypress, so there is no navigation/transition clone).
- **Mechanism:** a silent reset to the logo is a release-mode SCI assert (or a CPU
  fault, which ends in the same assert); it reboots showing nothing. Debug assert
  mode is gated by NV item 500, which we will not write.
- **Prime suspect:** `LCD_InvalidateRect` (0x80eaa149) is synchronous and blocks on
  a shared LCD-done event flag with an infinite wait, and stock serialises every
  flush under MMI_UPDATE_MUTEX. Our full-screen invalidate ran outside that mutex
  on every update. This reconciles the device history: the bisect mostly
  invalidated 20 rows and only went full-screen at 60 s (settled) and stayed up;
  every full image crammed init + first frame + full-screen present into
  consecutive updates at takeover and reset within ~1 s.

Fix (`firmware/userimg-weaveros-e0de2a29.bin`, sha `e0de2a29…308d`):

1. **Paced takeover by wall-clock time**, mirroring the bisect that stayed up:
   state block @45 s, `wos_init` @49 s, first frame @53 s, go live @57 s. One
   heavy step per ~4 s, never crammed together. `lcd_gate` stays a pure
   pass-through; the live present is a full copy + full invalidate, exactly the
   bisect's stable step.
2. **On-screen fault reporting** instead of silent reboots: a Rust panic now paints
   `WEAVEROS PANIC <file:line>` on the LCD (tiny 3x5 font) and holds it; an
   allocation failure paints `WEAVEROS OUT OF MEMORY`. So if this image still
   resets, the screen tells us panic (our code) vs a silent reset (stock assert /
   LCD path), and the next step is informed rather than another guess.
3. `Framebuffer::dim`/`add` now clamp and guard their rectangles (a latent
   out-of-range slice panic the Rust audit found; no current caller hit it).

All 5 emulator checks pass (Test 0 now ticks the paced schedule). Not yet run on
the device.
