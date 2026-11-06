# WeaverOS inside the stock UserImg

Static analysis of the phone's own images, 2026-11-06. Nothing was run on the
phone, nothing was flashed. Sources: `dump/hello-20261106-092734/kernel.bin`
(file offset 0 = `0x80e65e00`) and `dump/backup-20261106-093440/user.bin`
(file offset 0 = `0x88000000`, sha256 `efb33902…e8cf`). IDA databases:
`/mnt/data/agent-scratch/itel-mocor/{kernel-exact,user-analysis}.elf.i64`.
"Proved" = read from code/data bytes; "inferred" = from names, order or
decompiler shape; "unknown" = not established.

Scripts: `src/re/userimg_patch_plan.py` writes
`/mnt/data/agent-scratch/weaveros-userimg/patch-plan.json` (format of
`src/re/userimg_image.py`) and a pass-through blob;
`src/re/userimg_emu_check.py` checks a built image in unicorn.

## Recommendation: patch 7 BL instructions, append one blob

Keep BOOT0, BOOT1, KernelImg **and almost all of the stock UserImg**. Change
seven 4-byte Thumb `BL` instructions so that three stock functions are
called through a WeaverOS blob. The blob goes into the empty end of the UserImg
partition. Each hook calls the stock function unless WeaverOS wants to act:

| Hook | Patched calls | Stock callee | What WeaverOS does there |
|---|---|---|---|
| `ext_signal` | 1 (`0x88a6004e`) | `0x88b0a778` APP_Task external-signal dispatch | Peek at every signal P_APP receives (keys, modem `APP_MN_*`, charger, our own tick). Swallow keys while WeaverOS owns the screen; always forward modem events to stock |
| `mmi_update` | 2 (`0x88a5fffe`, `0x88a60064`) | `0x882ce7fa` MMI screen update | Run the WeaverOS frame (`Shell::frame`) and present it; call stock only when stock owns the screen |
| `lcd_gate` | 4 (`0x882bae1c/30/86/9c`) | `0x882baa14` GUILCD invalidate core | Drop stock LCD flushes while WeaverOS owns the screen (return 0) |

**Why this design.**

1. **The kernel calls into UserImg at fixed addresses.** Besides creating
   `T_P_APP` at `0x88a5fdef`, the kernel holds **322 veneers into UserImg**
   (281 ARM `ldr pc,[pc,#-4]` and 41 Thumb `movw/movt ip; bx ip`, at
   `0x813ef0cc`–`0x813efca0`, scanned from the kernel dump). A rebuilt
   UserImg would have to put every one of those functions back at the same
   address with the same behaviour. Patching keeps them all.
2. **The modem, SIM, calls, SMS and PDP depend on the MMI's own state.**
   `APP_RegisterPsService` (`0x88a5f8d0`), the app framework
   (`0x88a5fc1c`: "MMI SRV MANAGER", `MMIAPIPDP_AppInit`, …) and the 228-entry
   signal → app table at `0x886e1d78` route `APP_MN_*` events to stock apps
   that keep the call/SMS/PDP state. The patch keeps all of it running.
   WeaverOS only watches the events and calls the stock services.
3. **Little risk.** 28 bytes of stock code change, plus 2 bytes of the DHTB
   size and the appended blob. With the pass-through blob, the image does
   exactly what stock does (checked in emulation below). That is the first
   image worth flashing, and it tests the whole flash and paging path without
   any behaviour change.

Confidence: **high** for the entry, the main loop, the patch sites, paging
and the display buffer. **Medium** for the display composition (other UI
layers) and the key handling. **Low/unknown** for heap headroom and for the
backlight/keylock interaction (see Unknowns).

## How UserImg runs: demand paging (proved)

UserImg is **not loaded at boot**. The kernel MMU table at `0x81c201e0`
(scatter-initialised RW; three 24-byte rows from `0x810105d6`) contains:

```
virt 0x00000000 size 0x100000  phys 0x00000000 type 7
virt 0x81b00000 size 0x100000  phys 0x81b00000 type 3   (L2 tables + page pool)
virt 0x88000000 size 0x1200000 phys 0x81b00000 type 2   (demand-paged window)
```

- `0x811e41ce` builds the map. Type 2 calls `0x811e3d80`, which fills the L2
  tables with fault entries. The pager `mmu_vm.c` uses the frame pool
  `0x81b09000..0x81c00000`: **about 247 frames of 4 KiB, shared by all
  UserImg code**.
- Partition 4 (= `UserImg`, pac addr `0x80000004`) is opened at
  `0x80f3792e`. The fault handler `0x80f37952` checks
  `0x88000000 <= va < 0x88000000+0x1200000` (`0x81c2322c`/`0x81c23230`, set
  from the table above, **not** from the DHTB size). It takes a frame (LRU
  lists, `0x80f37a34`) and reads `va - 0x88000000` from the partition
  (`0x80f37a8a`; it asserts "@@Read Failed" after 4 retries).
- Page descriptor (`0x811e3c48` type 2): `phys | 0x27e`, i.e. a small page,
  **XN=0 (executable)**, C=B=1, TEX=001 (cacheable), **APX:AP=111 (read-only)**.

Consequences for the blob:
- Any VA in `0x88cda020..0x89180000` (end of partition) is paged in and
  executable, whatever the DHTB size says. The builder still grows the size
  field (FDL2 enforces size ≤ `0x1180000`, docs/14).
- `0x89180000..0x89200000` lies inside the window but past the partition:
  touching it makes the read fail and assert. The blob must stay below
  `0x89180000`.
- **The blob is read-only and can be evicted at any time.** It can hold
  code and rodata only. All `.data`/`.bss`/heap must be in kernel heap
  memory (see Toolchain).
- Stock UserImg has no RW of its own. Its globals live in the kernel RW/ZI
  (`0x81c20000..0x826b6780`, e.g. MMI main state `0x81c24270`), which the
  kernel scatter loader initialises. That is also why a relink is not
  practical.

| Fact | Value |
|---|---|
| Partition | `0x1180000` (phone readback; FDL2 limit) |
| Stock payload | file `0x200..0xcda020`, VA `0x88000200..0x88cda020`, rest is `0xFF` |
| DHTB fields | magic `DHTB` @0, version 1 @4, payload size @0x30, everything else zero, **no checksum** |
| Blob start | file `0xcdb000`, VA `0x88cdb000` (first whole page after stock) |
| Blob max | `0x4a5000` bytes (4.6 MiB), to file `0x1180000` |
| Free in partition after the pass-through build | `0x4a4fd0` |

## Q1. Entry and init order

**Entry (proved).** `0x80f473f8` (os_cfg.c) creates the static threads with
`SCI_CreateThread` `0x8151a974`: T_CM, T_DIAG, T_KPDSVR (id 2), T_AUDIO,
T_TIMESVR (id 9). Then:

```
SCI_CreateThread(21, "T_P_APP", 0x88a5fdef, 0, 0, stack, 51200, prio 228, 1,
                 "Q_P_APP", queue, 500, 1)
```

The entry is Thumb; the stack is 51200 bytes allocated with tag `0x22222222`.
This is the only kernel-created thread whose entry is in UserImg. The kernel
also calls back into UserImg through the 322 veneers above (callbacks into
FS/MMI/PS-adapter code). Other UserImg tasks (e.g. `T_P_APP_FILE_TASK`) are
created by UserImg itself through `0x88b49ef4`.

**APP_Task `0x88a5fdee` (mmimain.c), in order** (names from trace strings;
"?" means unnamed):

1. trace and setup, `0x880d9d50` (kernel `0x812da485`), `0x88a5f858(4096)`
2. `0x882b4020`?, `0x88a600b4`?, `0x88391abc` user NV registration
   (mmi_modu_main.c), `0x88a61a54` module info (mmk_modinfo.c),
   `0x88af83c2` and `0x88af937e` resources (mmi_resource.c, "nand res"),
   `0x88a5fbe6` MMK message queue, `MMI_UPDATE_MUTEX`,
   `UILAYER_InitSystem`, `0x88a9a898`?
3. `restart = 0x880d9fb8()` (kernel `0x80f3402f`, power-on reason;
   inferred). Switch: 1/4 = normal, 2/3/5 = charge/alarm-like paths (exact
   meaning unknown). The normal path calls `0x88a5fbb0`,
   **`0x88a5f8d0` APP_RegisterPsService**, `0x880d28b4`, `0x88b30aae`,
   `0x88a9a8b4`, **`0x88a5fc1c` app/service init** (SRV manager, PDP
   `MMIAPIPDP_AppInit`, settings, call log…), `0x88a9efd0`/`0x88a9edd2`,
   `0x880552e2(26,1)`.
4. `0x88b2fd1a(1)` MMIDEFAULT_StartLcdBackLightTimer, `0x880f26d6`, the
   watchdog `0x88b49924("…", 0x2bf20)`, `0x8845e3e8`.
5. **Main loop** (Q4).

**What must keep running:** all of 1–4 and the loop, unchanged. The patch
design does not touch init. Which of these could be dropped is not needed
and not established.

## Q2. Display path

- **LCD buffer (proved).** `LCD_GetInfo(lcd_id, info)` = kernel `0x80ea9cbd`
  (user import `0x8838be34`; locked wrapper `0x80f9fb91` / import
  `0x8838a86c`). It sets the masks `0xf800/0x07e0/0x001f` and 16 bpp
  (**RGB565**), the size from the panel driver, and `info+24` = buffer from
  `0x81010609`. That getter allocates **153856 bytes = 240×320×2 + 256**
  once, aligned to 256 (mem_prod.c).
- **GUI main layer = that buffer (proved).** `0x882ba812` (the GUI block 0
  buffer) returns `LCD_GetInfo(0).info[6]` through `0x8838a86c`.
- **Flush (proved shape).** MMI screen update `0x882ce7fa` takes
  `MMI_UPDATE_MUTEX`, then `0x882ce6e2` (MMITHEME_UpdateRect,
  mmitheme_update.c) calls `0x882bae0e` **GUILCD_InvalidateRect(lcd_id,
  rect_lo=l|t<<16, rect_hi=r|b<<16, mode)** for each dirty rectangle.
  `0x882bae4c(lcd_id, mode)` invalidates the full screen. Both end in the
  core `0x882baa14` (guilcd.c "InvalidateLcdRect() layer_num"). The core
  collects the enabled UI layers (`0x882ba856`, up to 5 blocks) and calls
  kernel `0x80fb83cd` (import `0x8838bb94`; layer blend). That reaches
  `LCD_InvalidateRect(lcd, l, t, r, b)` `0x80eaa149` (lcd.c, asserts
  `l<r && t<b`). It has no user import, but its address is fixed.
- **WeaverOS present.** Copy the 240×320 RGB565 frame into the buffer
  `LCD_GetInfo(0).info[6]`, set `presenting=1` (so `lcd_gate` lets the call
  through), call `0x882bae4d(0, 0)` (full screen) or `0x882bae0f` for a
  dirty rectangle, then clear `presenting`. This runs in the P_APP thread, so
  stock painting cannot run at the same time.
- **Layers (unverified).** Other enabled stock UI layers (status bar,
  pop-ups) would be blended over block 0. The first device build must log
  the number of layers (`0x882ba856` return) on the idle screen. Fallbacks:
  disable them with the stock UILAYER API, or call `0x80fb82cb(lcd, layer*,
  rect*)` / `LCD_InvalidateRect` directly with block 0 only.
- The DMA may still be running after the call returns; WeaverOS should not
  write the buffer again within the same frame. Tearing risk: low, unverified.

## Q3. Key input path (proved route, partly inferred meaning)

- T_KPDSVR (thread id 2) sends signals to P_APP. APP_Task dispatch
  `0x88b0a778` switches on sender `sig+12`: **sender 2 → `0x8854bf04`**
  (mmk_kbd.c), sender 21 → internal codes `0xe10c/0xe10d/0xe1xx`, everything
  else → `0x88b0a668` (table dispatch).
- `0x8854bf04`: **code `0x201` = key down, `0x202` = key up**. The raw key
  code is a `u32` at `sig+16`, mapped by `0x88b2ff58`. It posts MMI messages
  `0xfa00` (down), `0xfb00`/`0xfd00` (up/long-up variants, inferred), and
  runs the long-press/repeat timers.
- **Signal header** (proved from charge.c `0x80ea7120` and the dispatch):
  `u16 code @0, u16 size @2, prev @4, next @8, u32 sender @12, payload @16`.
- **Power/red key:** not proved to arrive as a KPDSVR signal. The first
  device build logs every sender-2 signal with its `sig+16` code to find it.
- WeaverOS: in `ext_signal`, if WeaverOS owns the screen and sender == 2
  and code ∈ {0x201, 0x202}, translate and **do not forward** (stock never
  sees the key). The main loop still frees the signal (`0x88064f66` →
  SCI_FREE), so do not free it in the hook.

## Q4. Main loop, tick and modem indications

APP_Task loop (`0x88a5ffd0..0x88a6008e`, proved):

```
loop:
  while (0x88b0a30a(&msg))           // MMK internal queue
      0x88b0a52a(msg); 0x882ce7fa(); /*P2*/ 0x88a5fda8(); 0x88b0a544(msg)
  watchdog off; 0x88064f2e(21, &sig) // blocks: SCI_GetSignal(P_APP)
  watchdog on
  0x88b0a778(&sig)                   // P1: external dispatch
  0x882ce7fa()                       // P3: screen update
  0x88a5fda8(); 0x88064f66(&sig)     // free signal; 0x88b0b424()
```

- **Tick.** The loop blocks in SCI_GetSignal, so WeaverOS needs a wake-up:
  `SCI_CreatePeriodTimer(name, cb, param, ms, auto)` `0x8151cfaf`. The
  callback (timer context: do no drawing there) allocates 16–20 bytes with
  SCI_ALLOC_APP, sets code `0x7e57` (a WeaverOS choice; it must not be
  `0xe1xx`), size, sender 21, and calls `SCI_SendSignal(sig, 21)`
  `0x8151ad71` **only if the previous tick has been consumed** (Q_P_APP holds
  500). `ext_signal` turns this into `Shell::frame`, and `mmi_update`
  presents. For the battery saver, slow the period with `SCI_ChangeTimer`
  `0x8151d123` or stop the timer when idle.
- **Modem/system indications** reach `ext_signal` before stock does.
  Peek, then always forward:

| Event | Code | Source |
|---|---|---|
| APP_MN_CALL_START_IND | 41311 `0xa15f` | proved (ccapp.c `0x880e446a`) |
| APP_MN_ALERTING_IND … SETUP_COMPLETE_IND/CNF | 41312–41314 | enum order, inferred |
| APP_MN_CALL_DISCONNECTED_IND / CALL_ERR_IND | 41315 / 41316 | enum order, handled as a pair in ccapp |
| **APP_MN_SETUP_IND (incoming call)** | 41317 `0xa165` | enum order + ccapp handler, inferred-strong |
| APP_MN_SMS_IND / SEND_SMS_CNF | 41416 / 41413 | docs/11 |
| CC range in dispatch table | `0xa15d..0xa1a2` → app `0x81e3ae68` | proved |
| SMS range | `0xa1be..0xa1de` → `0x820046b8` | proved |
| Phone/network/SIM range | `0xa101..0xa148` → `0x81cee328` | proved range; exact `NETWORK_STATUS_IND`, `SIM_READY_IND`, `SCELL_RSSI_IND` codes unknown (names in enum order at user `0xcc04e8`) |
| Charger/battery | `0x901..0x904` → `0x81ceddfc` (charge.c sends `code`,`sig+16`) | range proved, meaning inferred |

The name list at file `0xcc04e8..` is in enum order. One anchor per range
(like 41311 for calls) gives the rest. The first device build should also log
`(sender, code)` for every signal, which settles them.

- **Acting on events:** prefer the stock MMI functions that keep the stock
  state machine consistent, e.g. `CC_ConnectCallReq` `0x880e1678` for
  answering, rather than the raw kernel functions in docs/11. Stock CC still
  opens its own windows and rings. WeaverOS covers them because it owns the
  screen; audio stays stock.

## Q5. Designs ranked

| | (a) Patch stock + blob **(recommended)** | (b) Custom UserImg | (c) Overlay window / other |
|---|---|---|---|
| Stays stock | Kernel, all UserImg code except 7 BLs | Kernel only | Same as (a) |
| Main risk | Hidden stock UI (backlight, keylock, PIN, pop-ups) fighting for the screen; paging pressure | Must re-provide 322 kernel→user callees at fixed addresses, RW layout in kernel ZI, full PS/SIM/CC init. Practically a MOCOR port | Writing a real MMK window/applet into a closed framework; many more patch points |
| Effort | Days for the pass-through + hooks; weeks to polish | Months, high chance of a dead radio | Weeks; better coexistence, more RE |
| Validate without flashing | Build, diff, unicorn per site (done) | Hard | Partly |

(c) is the natural next step after (a) works. Register WeaverOS as a stock
window, so that stock pop-ups such as incoming call or low battery can be
handled through the framework instead of being hidden.

## Q6. Toolchain facts

- **State at entry:** every hook is entered by Thumb `BL` from Thumb code;
  the blob entries must be Thumb (bit 0 set when used as pointers). Kernel
  imports are Thumb addresses (odd); call them with `BLX reg` under plain
  AAPCS (r0–r3, then stack). `BL` from the patch sites to the blob is in
  range: about 2.5–10.1 MB, the limit is ±16 MB.
- **Hook ABI:** `ext_signal(r0 = &sig_ptr)`, `mmi_update()` returning
  int, `lcd_gate(r0..r3 + stack, varargs)`. `lcd_gate` must leave r0–r3, SP
  and LR untouched when it forwards. Tail-jump with `ldr.w pc,[pc,#0]` after
  a flag test that uses only r12, as the pass-through blob does.
- **Writable memory:** none in the blob. Options: (1) build the Rust/C code
  **RWPI** (`-C relocation-model=rwpi`, `-frwpi`). `.data/.bss` are then
  reached through r9. At first use, `SCI_ALLOC_APP` a block, copy `.data`,
  zero `.bss`, and keep its address where each hook stub can load it into r9
  (save and restore r9 around calls; the stock armcc code treats r9 as
  callee-saved: inferred). (2) Map a heap block at a fixed VA with the
  kernel MMU helpers `0x811e401c`/`0x811e3e6a` (unverified, riskier).
- **Heap:** `SCI_ALLOC_APP(size, 0x44444444, file, line)` `0x8151e879`
  (737 stock call sites), `SCI_FREE(ptr, file, line)` `0x8151ebe3`.
  **Free heap size: unknown**; measure on the device first. Budget: 150 KB
  frame + shell heap (the current RAM build is 216 KB of code).
- **Stack:** hooks run on the P_APP stack (51200 B, shared with deep MMI
  call chains). Keep the WeaverOS frame shallow, or create a dedicated thread
  (`SCI_CreateThread` `0x8151a975`) and post work back to P_APP for drawing.
- **Floating point (proved):** reset `0x80e66290` sets CPACR cp10/cp11 =
  full access and FPEXC.EN. ThreadX context switch saves `S0–S31` + FPSCR
  (`0x80e66824`, `0x80e6a5dc`), i.e. **only D0–D15**. Stock UserImg uses VFP
  (thousands of `VLDR/VMUL.F32/F64`) and some NEON. Use VFP with
  **`-mfpu=vfpv3-d16`/`+d16`, no NEON/D16–D31**, and the softfp calling
  convention at the boundary (the current `armv7-linux-androideabi` target
  is softfp, so keep it). Whether stock code passes floats in VFP registers
  is unknown and does not matter for integer-only kernel calls.
- **Tick / time:** `SCI_GetTickCount` `0x8151e24f` returns ms (used for the
  `APP_INT(ms)` timing).

Kernel/user addresses WeaverOS needs: `kernel_imports` and `user_functions`
in `patch-plan.json`. Timer names other than Create/CreatePeriod are inferred
from source-line order in threadx_os.c.

## Exact patch plan

All offsets are file offsets in the phone's `user.bin` (VA = `0x88000000` +
offset). Thumb BL encodings; the script decodes each original and checks it
targets the stock function before encoding the new one.

| File off | Orig | New | Call → |
|---|---|---|---|
| `0xa6004e` | `aaf093fb` | `7af2d7ff` | `0x88b0a778` → `ext_signal` `0x88cdb000` |
| `0xa5fffe` | `6ef4fcf3` | `7bf207f8` | `0x882ce7fa` → `mmi_update` `0x88cdb010` |
| `0xa60064` | `6ef4c9f3` | `7af2d4ff` | `0x882ce7fa` → `mmi_update` `0x88cdb010` |
| `0x2bae1c` | `fff7fafd` | `20f200d9` | `0x882baa14` → `lcd_gate` `0x88cdb020` |
| `0x2bae30` | `fff7f0fd` | `20f2f6d8` | same |
| `0x2bae86` | `fff7c5fd` | `20f2cbd8` | same |
| `0x2bae9c` | `fff7bafd` | `20f2c0d8` | same |
| `0x30` | size `0xcd9e20` | grown by the builder | covers the blob |
| `0xcdb000` | `0xFF…` | blob (≤ `0x4a5000`) | entries at +0x00, +0x10, +0x20 |

The gap `0xcda020..0xcdb000` is zero-filled by the builder. The entry table
layout is fixed (16 bytes each), so later WeaverOS blobs keep the same patch
bytes.

## Implementation steps

1. **Done (no device):** `python3 src/re/userimg_patch_plan.py` →
   `python3 src/re/userimg_image.py build …/patch-plan.json
   …/user-weaveros-passthrough.bin`. The result has sha256 `f67bb5d9…3f69`,
   changed ranges: header size + 7×4 bytes + `0xcda020..0xcdb030`.
   Capstone shows each site as `bl 0x88cdb0x0` and each entry as
   `ldr.w pc,[pc,#0]` → stock. `python3 -I src/re/userimg_emu_check.py
   IMAGE` (unicorn) runs all 7 sites: each reaches its stock target with
   LR = site+4|1 and r0–r3/SP unchanged.
2. **No device:** write the real hook blob (asm stubs + RWPI Rust/C). It is
   linked at `0x88cdb000`, the entry table comes first, the RO-only output is
   checked (no writable sections in the blob) and `max` is checked. Add a
   `MocorPhone` Platform implementation that calls the imports above.
3. **No device:** unicorn harness that maps the image and fakes the kernel
   imports (alloc/send/timer/LCD) with hooks. Run `ext_signal` with
   synthetic signals (key `0x201`, 41317, 41416, tick), `mmi_update` and a
   present. Check the frame bytes land in the fake LCD buffer and that the
   right stock functions are called.
4. **First flash (needs the owner's approval, recovery per docs/14):** the
   **pass-through image** from step 1, UserImg partition only. Expected:
   phone behaves exactly like stock (calls, SMS, data). This validates the
   writer, the paging of the appended page and the DHTB size change.
5. Observe-only blob: logs `(sender, code, sig+16)` for every signal, layer
   count, heap info and frame timing through the stock trace (`0x81523069`
   printf-style trace, import `0x880da478`), and still forwards everything.
   This settles the unknowns below without changing behaviour.
6. Display takeover behind a key combo (e.g. hold `#`): draw + gate +
   key swallow, with a way back to stock (same combo). Then default-on once
   stable.
7. Wire calls/SMS/data through stock MMI functions, then the battery saver
   timer policy.

## Unknowns (biggest first)

1. Stock behaviour while hidden: backlight timeout and keylock
   (`MMIDEFAULT_*`, driven by stock key handling that we swallow), SIM PIN
   window, stock pop-ups. WeaverOS must call the stock backlight functions
   (not yet located) or forward some keys.
2. Free heap and the paging pressure from WeaverOS code (247 shared frames).
3. Whether other UI layers are composited over block 0 on the idle screen.
4. Power/red key signal code. Exact codes of network/SIM/RSSI/charger events.
5. Restart-condition values (charge-only boot must probably stay stock).
6. Pages are re-read from NAND after eviction. Patched pages behave like any
   other UserImg page; FTL bad-block handling is the stock path (docs/14).
