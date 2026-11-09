# Stock UI flicker and removing the stock MMI (2026-11-07)

Desk analysis from the repository only. No firmware binaries were available
in this session, so nothing here was disassembled or device-tested.

## Owner report

After flashing the hosted image to the phone, WeaverOS runs and draws, but the
stock itel UI keeps showing through and the screen flickers between the two.

## Likely causes, most likely first

1. **The flush gate only covers four call sites, and only on P_APP.**
   `lcd_gate` patches the four `BL 0x882baa14` GUILCD sites
   (`0x882BAE1C/30/86/9C`, `src/re/userimg_patch_plan.py`). Any other route to
   `LCD_InvalidateRect` (`0x80EAA149`) or the layer blend `0x80fb83cd` is not
   gated. Inside the gate, `host()` returns NULL unless the current ThreadX
   thread is P_APP, so a GUILCD flush from any other task or a timer falls
   through to `STOCK_LCD` and reaches the panel.
2. **Stock still draws into the same main buffer.** `STOCK_UPDATE` runs first on
   every pass and writes into `LCD_GetMainBuffer()`. `present()` only overwrites
   it when WeaverOS's frame changed, on a forced wake, or every second. Any
   ungated flush in between shows stock pixels.
3. **The wake path.** `WAKE()` (`0x88b2f3e9`) performs a stock redraw. If that
   redraw uses an ungated path, every idle-timer sleep/wake shows stock.
4. Tearing between an asynchronous DMA and the next `STOCK_UPDATE` (lower
   likelihood; the symptom is stock showing, not bands).

## Candidate fixes (need the firmware first)

- A. Re-present WeaverOS's frame after every pass on which stock drew.
- B. Give stock a private dummy buffer behind `LCD_GetMainBuffer`; only safe if
  no stock code caches the buffer pointer.
- C. Gate `LCD_InvalidateRect` callers beyond the four sites (UserImg callers
  only; KernelImg is never patched).
- D. Make the gate thread-independent (needs a writable "live" word reachable
  from every thread; the blob has no `.data`/`.bss`).
- Not viable: skipping `STOCK_UPDATE` (proven black screen, docs/22).

Facts to read from the backup: all xrefs to `0x882baa14`, `0x80fb83cd` and
`0x80EAA149`; which threads call them; whether `LCD_InvalidateRect` waits for
its DMA; whether status bar/softkey layers flush outside `0x882baa14`.
On the phone: count gate pass-throughs where `host()` is NULL, with caller
`lr` and thread id.

## Removing the stock MMI, keeping only the kernel

"Removing" means **not calling** stock UI code, not deleting or relinking it:
the kernel holds ~322 veneers into UserImg plus the T_P_APP entry, stock RW/ZI
lives in kernel RAM, and pages never called are never faulted in, so shrinking
stock gains nothing. KernelImg is never modified.

Stock pieces WeaverOS still depends on: the P_APP task loop, `STOCK_UPDATE`
(display path setup), signal dispatch (modem/CC/SMS/PDP state), the idle and
backlight MMI functions (`WAKE`, `KEEP_AWAKE`, `LCD_ON`), the call MMI APIs
and stock audio. Pure UI that can stop being called: stock drawing, applets,
idle screen and the stock key handler (keys are already swallowed).

Order, lowest risk first:
1. Battery and RTC through kernel APIs (`CHGMNG_GetModuleInfo` `0x80ea8073`,
   `TM_GetSysTime` `0x8127e5cf`).
2. WeaverOS owns idle/backlight; find and stop stock's idle timer
   (started at `0x88b2fd1a`).
3. Call `STOCK_UPDATE` only as much as the display path needs.
4. Calls and SMS through kernel `CC_*` / `MNSMS_*` with a WeaverOS PS-signal
   layer; until then, keep forwarding every `APP_MN_*` signal to stock.
5. Audio, then NV storage (no kernel NV API is recorded yet).

Every stage keeps the `*`+`#` and panic hand-back to stock.

## Findings from the stock PAC (2026-11-07)

Source: `Itel_IT9220_UMS9117_LS2404_EG_20240919_FSPD.zip` (sha256
`5e8ea99a…0637cb4`), unpacked in the cloud session. **Both images in this PAC
are different builds from the phone**: the UserImg is shifted (the phone's
GUILCD core `0x882baa14` is `0x882b1656` here) and several documented kernel
addresses (`GET_TICK 0x8151e24f`, `SCI_ALLOC 0x8151e879`) are not function
starts in this kernel. LCD driver addresses do match (`LCD_InvalidateRect
0x80eaa148`, `LCD_GetMainBuffer 0x81010608`, blend `0x80fb83cc`). Use the PAC
for structure only; every patch address must come from the phone's backup.

- UserImg has **no** veneer to `LCD_InvalidateRect`. It reaches the panel
  only through kernel functions that call it. Two veneers lead there:
  - `0x883820e4` → kernel blend+flush `0x80fb83cc` (33 kernel functions
    reach `LCD_InvalidateRect`; this is one of them). Six UserImg call
    sites, in three functions:
    - `0x882b1656` GUILCD core (`guilcd.c InvalidateLcdRect`), and
      `0x8833caa2`, which is only called from the GUILCD core. Both are
      covered by today's `lcd_gate`.
    - **`0x8833cec4`, a thin `ui_layer.c` wrapper that calls the blend+flush
      directly and is not gated.** Its callers (`0x8833b3be`, `0x8833bd4c`)
      are used by stock widgets: list boxes (`ctrllistbox.c`), strings
      (`guistring.c`, which scrolls long text on a timer), and the main-menu
      layer blit (`MatrixMenuSetBltIconMenuDispLayer`). This is the best
      candidate for the stock UI flashing over WeaverOS: any stock widget
      that animates or redraws itself blits straight to the panel.
  - `0x88b4d650` → kernel `0x812c1ab2` (ISP display, used by camera/video
    preview). Not relevant to the idle UI.
- Kernel-side direct callers of `LCD_InvalidateRect`: `0x80eaa5f6`,
  `0x80eaac90`, `0x80ead0a8`, `0x80fb83ac`, plus three in `isp_service.c`.

Next, with the phone's `user.bin`: find the phone build's equivalent of the
`0x8833cec4` wrapper (the other function that calls the blend veneer
outside the GUILCD core), check it's the only ungated path, and gate it the
same way as `lcd_gate` (drop while WeaverOS is live, from any thread).

## Fix, with the phone's own UserImg (2026-11-09)

The phone backup (`user.bin`, sha256 `efb33902…e8cf`, re-dumped by the owner
on 2026-11-09) has the same structure as the PAC:

- One veneer to the kernel blend+flush, `0x8838bb94` → `0x80fb83cd`; no
  UserImg veneer to `LCD_InvalidateRect`.
- Its callers: the GUILCD core `0x882baa14` (already gated), `0x88af6782`
  (only called from that core), and **`0x88af6ba4`, the ui_layer.c wrapper**
  (5 args, returns the blend result). Only two BLs reach that wrapper:
  `0x88af5228` (in `0x88af509e`) and `0x88af5b68` (in `0x88af5a2c`). Neither
  caller reads r0 afterwards.
- Kernel chain that makes this a panel flush: blend `0x80fb83cc` →
  `0x80fb8ad0` → `0x80fb91b2` → `0x80fb82ca` → `LCD_InvalidateRect`.

Fix: a fourth blob entry, `layer_gate` at `0x88cdb030`, patched into those two
BLs (`src/re/userimg_patch_plan.py`). In `host.c` it drops the blit while
WeaverOS is live, exactly like `lcd_gate`, and otherwise calls the stock
wrapper. Builds without a host (diag, stable, launch, animation) get a weak
pass-through from `entry.s`.

Checked in the cloud session, with clang/ld.lld and nightly Rust instead of
the flake toolchain: the patch plan's original-bytes checks pass on the
backup; the FP check passes; `userimg_align_check.py` (now also exercising
the gate) shows a blit passing through before takeover and dropped while
live, with no unaligned accesses. **Not device-tested.** The owner must build
with `scripts/build-weaveros-host.sh` and rerun the verifiers before flashing.

Open item found by the verifier: in this emulation the shell panics on the
first live frame (`fb.rs:152`, "range end index 64572 out of range for slice
of length 76800", which is not a real out-of-range), so the host hands back to
stock. The owner's device runs the shell normally, so this is probably the
emulator or this cloud toolchain, but rerun the verifier with the flake
toolchain: it now prints the host's `to_stock` state.

## Device result: black screen (2026-11-09)

Image `68d21f19` (layer_gate dropping blits while live, plus the census):
the panel stays black with the backlight on, and the owner saw no boot
animation. The only display-path change from the device-proven `edc9189b` is
dropping the ui_layer.c blits, so those blits are what carry the main buffer
to the panel in this build (consistent with docs/22: our pixels only reached
the panel on passes where the stock update ran).

Change: while live, `layer_gate` now refills the main buffer with WeaverOS's
frame and lets the blit through (image `dbfbe489…a4db`).
`HOST_CFLAGS=-DWOS_LAYER_PASS` builds a plain pass-through, i.e. the
`edc9189b` display path, as the fallback test (image `e505947d…4e73`).
Both pass the FP and alignment checks; neither is device-tested yet.
