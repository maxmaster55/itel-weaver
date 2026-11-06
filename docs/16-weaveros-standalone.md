# WeaverOS Stage 1 Standalone: Architecture & Verification

Date: 2026-11-06  
Status: Both full WeaverOS candidates boot-looped despite offline checks. A separate C-only animation is the next diagnostic; see `19-userimg-bootloop.md` and `20-boot-animation.md`.
Partition: `UserImg` only (`user-weaveros.bin`)  
Base: `dump/backup-20261106-093440/user.bin` (sha256 `efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf`)  
Failed output SHA-256: `26361d10d8866152c2afc41406d4d82c95ef3939a12292684a1fcd657751e727` (do not flash again).

The architecture and emulator transcript below describe the earlier build;
they do not establish successful device boot or working telephony. In
particular, panic/OOM fallback is not implemented: the panic handler spins.

---

## 1. Overview & Objective

Stage 1 runs **WeaverOS directly on the real itel IT9220 phone** on its own battery and power, without USB cable or RAM loader:
- Boots straight into WeaverOS shell (Living Pixels, Home screen, Launcher, Clock, Settings).
- Intercepts and swallows all keypad inputs so the stock MMI does not react.
- Presents frames directly to the LCD controller (`LCD_GetMainBuffer` at `0x81010609`, `LCD_InvalidateRect` at `0x80eaa149`).
- Keeps the entire underlying MOCOR RTOS kernel, radio, baseband, and drivers active and healthy.
- Safety net 1: Any incoming call (`41317` `APP_MN_SETUP_IND` or `41311` `APP_MN_CALL_START_IND`) immediately drops WeaverOS active control and switches to stock MMI so calls are answered normally.
- Safety net 2: Holding `*` and `#` simultaneously for 3 seconds escapes WeaverOS and returns to the stock MMI.

---

## 2. Solving the State Slot Blocker

### The Constraint
UserImg flash memory (`0x88000000..0x89200000`) is mapped via small demand-paged read-only pages (`APX:AP = 111` in Cortex-A7 MMU). Any attempt to write to static variables in flash triggers a Data Abort. The WeaverOS blob must contain **0 bytes of `.data`** and **0 bytes of `.bss`**.

### The Solution: ThreadX Thread Control Block
1. ThreadX stores the currently running thread pointer `_tx_thread_current_ptr` at `0x81C21F78`.
2. When the MMI task (`T_P_APP`, thread ID 21) runs, `*(uint32_t*)0x81C21F78` points to its `TX_THREAD` struct.
3. Offset `+100` (`0x64`, word 25) in `TX_THREAD` is `tx_thread_entry_parameter`.
4. In ThreadX, `tx_thread_entry_parameter` is read exactly once when the thread is spawned (`sub_80F376EC`) and is **never accessed or modified by ThreadX or MOCOR again**.
5. On boot, `init_state()` allocates `WeaverState` on the heap using MOCOR's `SCI_ALLOC_APP(sizeof(WeaverState), 0x44444444, "weaveros", 1)` (`0x8151E879`) and stores its pointer at `cur_thread[25]`.
6. Subsequent calls look up `WeaverState*` via `cur_thread[25]` and check `magic == 0x57454156 ('WEAV')`.

---

## 3. Vector Table & Patch Sites

The WeaverOS blob sits at `0x88cdb000` (within unallocated NAND space past the stock payload).
The entry vector table (`os/userimg/src/entry.s`) is strictly aligned:

| Offset | Address | Function | Purpose |
|---|---|---|---|
| `+0x00` | `0x88cdb000` | `wos_entry_ext_signal` | External signal filter & keypad router |
| `+0x10` | `0x88cdb010` | `wos_entry_mmi_update` | Frame render and presentation trigger |
| `+0x20` | `0x88cdb020` | `wos_entry_lcd_gate` | Gates stock redraws while WeaverOS is active |

### Patch Sites in Stock UserImg
Applied via `src/re/userimg_image.py build`:
1. `0x88a6004e`: `BL 0x88b0a778` -> `BL 0x88cdb000` (`APP_Task` external signal dispatch)
2. `0x88a5fffe`: `BL 0x882ce7fa` -> `BL 0x88cdb010` (`APP_Task` internal update)
3. `0x88a60064`: `BL 0x882ce7fa` -> `BL 0x88cdb010` (`APP_Task` post-signal update)
4. `0x882bae1c`, `0x882bae30`, `0x882bae86`, `0x882bae9c`: `BL 0x882baa14` -> `BL 0x88cdb020` (`GUILCD` redraw gate)

---

## 4. Verification in Unicorn Emulation

Ran `src/re/userimg_stage1_emu.py` against the full flashable `user-weaveros.bin`:

```
--- Test 1: First ext_signal hook call (key event 0x201 DOWN, Down arrow 0x05) ---
WeaverState pointer stored in tx_thread[25]: 0x82000000
WeaverState magic: 0x57454156 (expected 0x57454156), active: 1
ext_signal return value: 0x0 (expected 0 for swallowed key)
Test 1 PASS: WeaverOS initialized, key swallowed.

--- Test 2: mmi_update frame presentation ---
LCD invalidations recorded (first frame): 1
LCD invalidations recorded (total): 2
Last LCD invalidation: (0, 0, 0, 239)
LCD buffer non-zero bytes: 93227 / 153600
Test 2 PASS: Frame rendered and presented to LCD buffer.

--- Test 3: lcd_gate drops stock redraws while active ---
lcd_gate return: 0 (expected 0, dropped)
Test 3 PASS: Stock LCD flush gated.

--- Test 4: Incoming call (signal 41317) fallback to stock ---
After incoming call: active=0, PC reached=0x88b0a778
Test 4 PASS: Incoming call cleanly switched to stock MMI.

--- Test 5: Key combo escape (* and # held for 3s) ---
After 3s hold: active=0, PC reached=0x88b0a778
Test 5 PASS: 3-second *+# hold escaped to stock MMI.

========================================================
ALL 5 UNICORN EMULATION CHECKS PASSED WITH 100% SUCCESS!
========================================================
```

---

## 5. Build & Flash Instructions

### Build Command
```sh
./scripts/build-weaveros-userimg.sh
```

### Old Flash Command (withdrawn)
Do not use the prior image or a stale hash from these notes. Use only the
exact reviewed candidate hash and the owner's approval for a device test;
see the current handoff and boot-loop review. Agents never run the writer.

### Safety Restoral (To restore stock at any time)
```sh
WEAVEROS_WRITE_SHA256=efb339020c6b5ef16aa0bb823cf370b8924ad4949a1aeca0b4e6986940cfe8cf \
  SPD_NOSUDO=1 scripts/userimg-write.sh dump/backup-20261106-093440/user.bin
```
