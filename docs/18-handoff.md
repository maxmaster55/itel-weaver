# Handoff: state of WeaverOS on 2026-11-06 (afternoon)

Read `AGENTS.md` first (rules, build, layout). This file says where the work
stopped and what to do next.

## Current phone state: animation UserImg written and verified

The owner explicitly asked this agent to flash the separate animation.
The first attempt timed out starting FDL2, before partition writing. The
retry succeeded and read back all 18350080 bytes, matching animation SHA
`09a5bb9deb15efb114c753f44b836837e7b3a60e8cbad3a0751956985df830e9`.
Read-back: `/mnt/data/agent-scratch/userimg-verify-20261106-165741.bin`.
Log: `/mnt/data/agent-scratch/weaveros-userimg-animation/flash.log`.
No flasher remains running. The owner was told to unplug/power on and
report stock UI + cyan band / stock without band / repeated logo.
The owner confirmed the animation appears while stock also paints, causing
flicker. This establishes physical boot and display-hook execution for the
C-only image. It does not prove the full Rust shell boots. The owner now
requests the corrected full WeaverOS test and its exact flash command;
the agent will provide the immutable 40ecc84e image command for the owner.
No full-image flash has been performed by this agent.

The full WeaverOS alignment and thread-scope fixes now build and pass the
stronger emulator. New full-shell image SHA:
`40ecc84ebef7eb99d9651369965a28308e06c0ec21d9d39b169a884b2ae0cdbf`.
Immutable copy: `/mnt/data/agent-scratch/weaveros-userimg/user-weaveros-40ecc84e.bin`.
The owner has requested its flash command for testing; the physical result
is still pending. Do not record success until the owner reports it.
Tests: final ELF 48818 instructions, 582 functions, zero forbidden FP
instructions/decode gaps; five bounded hook checks, 309602 mock allocated
bytes, 1180-byte stack peak. With SCI returning four-byte-aligned pointers,
the old d5df image fails `Rust Os allocation is not 8-aligned`; the new one
passes. State lookup now validates RAM pointers and P_APP's thread header
before using its parameter slot. See `19-heap-evidence.md`.
No sub-agent is still working on this investigation.

## Most recent result: second image also reset; C-only diagnostic next

The owner flashed `d5df39cd…98d29`, with matching read-back
`/mnt/data/agent-scratch/userimg-verify-20261106-164736.bin`, and reported
the itel logo repeating again. That image is **also withdrawn**. The phone
currently holds it unless the owner has restored stock again. The previous
stock restore was confirmed working; agents have performed no phone writes.

The owner requested a separate simple animation image to prove basic boot.
`scripts/build-userimg-animation.sh` builds one from stock with no Rust,
no private heap and no thread-state slot. It preserves the stock UI and
draws a moving cyan block in a 20-pixel band at the top of the screen.
Its rate follows stock MMI updates. See `docs/20-boot-animation.md` for the
exact image hash and test. The full WeaverOS image is kept separate.
Animation SHA-256: `09a5bb9deb15efb114c753f44b836837e7b3a60e8cbad3a0751956985df830e9`.
The owner has explicitly requested that this agent flash this animation
test now; this is a specific override for this one UserImg test, not
standing authorization for other images or partitions. Read-back and
screen results must be recorded after the operation.

Full-image fixes now implemented and checked: native SCI allocations are
only four-byte aligned, but Rust assumed eight; CAlloc now aligns layouts
above four with a matching free shim. State access now checks the MOCOR
thread header/task ID 21 and RAM bounds before using the TCB parameter.
The emulator now supplies 4-mod-8 SCI pointers. Do not claim these changes
device verified; the next test remains the separate animation.

## Latest update: boot-loop recovery and corrected offline candidate

Historical snapshot below: its candidate later failed as recorded above.

This section supersedes the older afternoon snapshot below.

- The owner flashed image `26361d10d8866152c2afc41406d4d82c95ef3939a12292684a1fcd657751e727`
  and reported a repeating itel logo. Its flash read-back matched exactly.
- The owner then restored `dump/backup-20261106-093440/user.bin` and confirmed
  stock boots normally. Read-back `userimg-verify-20261106-163627.bin` has
  the stock SHA-256 `efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf`.
- **Agents never execute `scripts/userimg-write.sh`. Only the owner does.**
  Earlier permission wording below is obsolete. Do not write BOOT0, BOOT1,
  KernelImg or NV, and do not use the old KernelImg-replacing PAC.
- Current review/fix: `docs/19-userimg-bootloop.md`; exact heap evidence:
  `docs/19-heap-evidence.md`. The previous `0x33333333` pool is only 100 KiB;
  a framebuffer needs 153600 bytes. Allocations now use the stock application
  pool `0x44444444`. The build also disables NEON/D16-D31 because ThreadX
  only saves D0-D15.
- Rebuilt candidate, **not yet tested on the phone**:
  `/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin`, SHA-256
  `d5df39cda174db637df3515a536f2f9ed69a48db76b706eb60982d5575198d29`.
  The five bounded hook checks pass; old image fails at its first
  153600-byte allocation. Emulation is not a physical boot test.
  Final ELF register scan: 48513 instructions / 582 functions, zero
  violations or decode gaps; failed ELF is rejected with 917 violations.
  An immutable copy is `user-weaveros-d5df39cd.bin` in the same directory.
- Failed artifacts are preserved in
  `/mnt/data/agent-scratch/weaveros-userimg/failed-26361d10/`.
  Build and bounded-emulation logs are beside that directory.
- Fake battery percentage, signal strength and operator were removed from
  MocorPhone. Calls/FM bindings exist but are not device-verified; SMS/data
  are still unavailable. Do not claim those features work.
- Hold-0 is reserved for Home and Lock only, per the owner's latest request.
- Update this handoff with each new commit and each device result.

## The owner's goal right now

The phone should boot straight into WeaverOS on its own: no cable, no stock
itel UI visible. Calls, SMS, 4G/internet and the FM radio should work. The
owner wants to test on the real phone as soon as possible.

## What is on the phone now

- **UserImg = the pass-through image** `firmware/userimg-passthrough-v1.bin`
  (sha256 `f67bb5d9bcf96159bd9bef196313854561496faea09ea9202fc078f9c6e83f69`).
  It is the phone's own UserImg with 7 BLs redirected through a blob at
  `0x88cdb000` that jumps straight back to stock. The write was verified by
  read-back. It boots and behaves like stock. **WeaverOS is not on the phone
  yet.** BOOT0, BOOT1 and KernelImg are untouched.
- Backup / restore source: `dump/backup-20261106-093440/user.bin` (sha256
  `efb33902…cfe8cf`). A second read-back on 2026-11-06 matched it.

## How to flash (proven)

Only the owner runs the write command. Agents may inspect and build images
or perform authorized read-only checks. Plug in holding `*`, not red.

```sh
SPD_NOSUDO=1 scripts/userimg-readback.sh          # read-only, prints MATCH
WEAVEROS_WRITE_SHA256=<sha of IMAGE> SPD_NOSUDO=1 scripts/userimg-write.sh IMAGE
# restore stock:
WEAVEROS_WRITE_SHA256=efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf \
  SPD_NOSUDO=1 scripts/userimg-write.sh dump/backup-20261106-093440/user.bin
```

- Run the script in the background first, then tell the owner to plug in
  holding `*`. A write plus read-back takes about 1 minute.
- FDL2 start sometimes drops (`LIBUSB_ERROR_IO`, the phone reboots to the
  listener). Nothing is written at that point; ask the owner to replug and
  retry.
- The battery is removable, and red also powers the phone off. Pull the
  battery if a bad image hangs.
- Recovery analysis: `docs/14-userimg-recovery.md`. The hold-`*` listener is
  in KernelImg and runs before any UserImg code, so a bad UserImg is always
  recoverable.

## The WeaverOS-in-UserImg design (docs/15)

- Patch sites, blob address and kernel imports are in `docs/15` and
  `/mnt/data/agent-scratch/weaveros-userimg/patch-plan.json`. Regenerate the
  plan with `src/re/userimg_patch_plan.py`.
- Build images only with `src/re/userimg_image.py` (it verifies the original
  bytes). Check them with `src/re/userimg_emu_check.py` (unicorn).
- The blob entries are at `+0x00` ext_signal, `+0x10` mmi_update and `+0x20`
  lcd_gate.
- The blob is demand-paged and read-only: code and constants only. All
  writable state must live in a heap block from SCI_ALLOC_APP. Commit
  6d4274e removed the last mutable static from the shell: text::SIZE goes
  through `wp_text_size_slot` under the `ext-state` feature.
- **The open blocker is the state pointer.** The hooks need one writable
  word to find that heap block.
  - Rejected:
    - CPU system registers. Do not scan for or use them; this tripped a
      safety stop twice.
    - Stock ZI globals (no provably dead one).
    - APP_Task frame slots (none free).
  - Being tried: the P_APP thread's entry-parameter field in its kernel
    thread block. It should be read once at thread start and rewritten at
    every boot, so it can't hold a stale value after a watchdog reset. This
    needs proof (all readers of that field, plus how P_APP gets its own
    thread block).
- Stage 1 image, which should be built once the slot is proven:
  - Boots into WeaverOS: frames presented, stock flushes dropped, keys go
    to WeaverOS.
  - Panic or OOM switches to pass-through for the rest of that boot.
  - Holding `*`+`#` for 3 s shows stock.
  - An incoming call (41317/41311) switches to stock so the stock call UI
    handles it.
  - Radio, SMS, data and FM report "not in this build".
- Facts already proven:
  - Keys reach `0x8854bf04`: code 0x201 is down, 0x202 is up, and the raw
    key is at sig+16 (`*`=0x2a, `#`=0x23).
  - 41311 = CALL_START_IND.
  - Inferred-strong (enum order): 41312 ALERTING, 41313/41314
    SETUP_COMPLETE, 41315 DISCONNECTED, 41316 CALL_ERR, 41317 SETUP_IND
    (incoming), 41318 START_DTMF_CNF.

## Background agents that were running at handoff

Their results never came back to this session. Check `git log`, `docs/`,
`src/re/` and `/mnt/data/agent-scratch/` for their output:

1. **State slot + stage 1 image.** Expected output:
   - `docs/16-weaveros-standalone.md`
   - `scripts/build-weaveros-userimg.sh`
   - `/mnt/data/agent-scratch/weaveros-userimg/user-weaveros.bin`

   If they are missing, redo the task as described above.
2. **Radio services research** (capstone only). It finds the stock
   functions for calls, SMS, SIM, PDP/data, FM, audio, backlight, battery
   and RTC. Expected output:
   - `docs/17-mocor-services.md`
   - `/mnt/data/agent-scratch/radio-re/services.json`
   - `src/re/svc_*.py`

   Use these for stage 2: a `MocorPhone` Platform that implements only
   proven entries, so WeaverOS handles calls, SMS, data and FM itself.

Do not trust any agent's image blindly. Before offering it to the owner:
- re-run `userimg_image.py check` and `diff` against the backup;
- disassemble the patch sites;
- run the unicorn checks yourself;
- look at the emulated frame PNG.

## Next steps, in order

1. Finish stage 1 (state slot proven, image built and verified). Then flash
   it with the owner, and have them test boot into WeaverOS, the `*`+`#`
   escape, and an incoming call switching to stock.
2. Stage 2: wire the proven services from docs/17 into `MocorPhone`. Start
   with calls (dial, answer, hang up, events), then SMS, then data, then FM.
   Do this one flash at a time, and add an observe/log build if codes are
   uncertain.
3. Later:
   - the battery saver tick policy;
   - the backlight;
   - SIM contacts;
   - the agent link over the tailnet;
   - the glow on the Living Pixels.

   See docs/06.

## Other state

- Tests (2026-11-06): wp-living 4, wp-shell 18, wp-sim 17 (1 ignored), all
  pass. The RAM phone build is 217 KB.
- Recent shell fixes are in 750392b:
  - lock-screen emergency calls need the green key;
  - call state comes from `Platform::call_phase`;
  - the red key goes home;
  - an alarm keeps the lock;
  - FM fixes.
- The owner-facing RAM test checklist is `docs/13-phone-test-checklist.md`.
- `firmware/weaveros.pac` is an old, never-flashed KernelImg-replacing pac.
  Do not use it.
- `https://claude.ai/artifact/TdZwWGpF3CnJ7ThAZWK71D` is a half-filled
  online doc. The owner wanted .md files instead; offer to delete it.
