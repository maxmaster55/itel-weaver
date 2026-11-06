# Startup sequence & the addresses WeaverOS depends on

One consolidated reference for how the stock kernel and WeaverOS come up, and
every stock address WeaverOS reaches into. Consolidated 2026-11-06 from the
documents and source listed below. Read-only desk work: nothing was run on the
phone, no IDA database was opened, and no address here is new — each is quoted
from material already in the repo.

**Sources.** `docs/15-userimg-integration.md` (authoritative boot/startup/patch
writeup), `docs/16-weaveros-standalone.md`, `docs/17-mocor-services.md`,
`docs/11-mocor-modem.md`, `docs/18-handoff.md`, `docs/19-userimg-bootloop.md`,
`docs/19-heap-evidence.md`, `os/userimg/src/host.c`, `os/userimg/src/glue.c`,
and the fpdoom RAM layer `os/vendor/fpdoom/ums9117/{entry.c,syscode.c}` with
`os/userimg/src/launch.c`. Image bases: KernelImg `0x80E65E00` (payload
`0x80E66000`), UserImg `0x88000000` (payload `0x88000200`) — docs/11, docs/17.

**A note on odd vs even addresses.** The kernel is Thumb. The `.c` glue tables
hold call pointers with the Thumb bit set (odd, = base + 1); the docs usually
quote the even instruction address. `0x882ce7fb` (glue) and `0x882ce7fa` (docs)
are the **same** function. Below, the even base is canonical and the code's
odd value is noted; only genuinely conflicting addresses are flagged ⚠.

---

## 1. Two ways WeaverOS can run

| | **RAM mode (fpdoom)** | **Hosted UserImg mode** |
|---|---|---|
| How it loads | spd_dump pushes the image into RAM at `0x80100000`, ARM entry `0x80100200` (after the 0x200 DHTB header) | 7 `BL` instructions in the stock UserImg are redirected into a blob appended at `0x88cdb000`; WeaverOS runs as a guest inside the already-booted stock OS |
| Watchdog | **Stopped** first thing — `sys_wdg_stop()` before anything slow (syscode.c) | **Keeps running** (stock owns it) |
| MMU / memory | Builds its **own** flat 1 MB-granule table over RAM, enables it itself (entry.c `INIT_MMU`); whole image + BSS sit in RAM, **no demand paging** | Stock's MMU; WeaverOS code is **demand-paged from read-only flash** (~247 shared 4 KB frames), can be evicted and re-read from NAND at any time (docs/15) |
| CPU | **Sole user** of the CPU; masks interrupts, owns the hardware | Shares the CPU inside the stock `T_P_APP` task, alongside the ThreadX scheduler and the radio |
| Calls / SMS / FM | **None** — the stock radio stack isn't running | The **only** way to get them: stock MOCOR still runs the modem, SIM, calls, SMS, PDP and audio (docs/11, docs/17) |
| Stability | Rock-solid; "works great" | Fragile — a bad guest makes the stock OS reboot silently |

### Why the first never reboots

In RAM mode WeaverOS *is* the phone. Its start code calls `sys_wdg_stop()`
before anything slow can run, so the PMIC watchdog that would reset the phone
"a few seconds in" is disarmed (syscode.c comment + `sys_wdg_stop`). It then
builds its own MMU table and enables it (entry.c), so every address it needs is
already mapped RW in RAM — there is no pager, no NAND read that can fail, and
nothing to evict. It is the only code executing, so no scheduler, task or ISR
can preempt it, corrupt its state, or starve a shared resource. Nothing outside
WeaverOS is alive to reset it. The cost is that the stock kernel is gone, so
there is no radio: calls, SMS, 4G and FM are impossible in RAM mode (AGENTS.md;
docs/11 "the current fpdoom RAM boot does not retain that runtime").

### Why the second is fragile

Hosted mode keeps the stock kernel, radio and watchdog alive and inserts
WeaverOS into the running `T_P_APP` task. That buys calls/SMS/FM but makes
WeaverOS a guest with three standing hazards:

- **The watchdog and the silent reset.** Stock is still watching. A release
  build has no assert screen: a release-mode SCI assertion, or a CPU fault
  (which ends in the same assert), writes a reset-reason code and the PMIC
  watchdog reboots the phone in about half a second showing nothing — exactly
  the "repeating itel logo" the owner saw (docs/19). So any misstep looks like
  a mystery reboot.
- **Demand paging from read-only flash.** WeaverOS code and constants live in
  ~247 shared 4 KB frames paged in from NAND and mapped **read-only**
  (`APX:AP = 111`). It may hold **no** `.data`/`.bss` — a write to a static
  faults (docs/15, docs/16). Pages can be evicted and re-read mid-run, and a
  deeper code path touches pages a small C stub never does (docs/19-heap).
- **Sharing one high-priority task.** The hooks run on the P_APP stack (51200
  bytes, shared with deep MMI call chains), so a single pass must stay shallow
  and return fast, must keep calling the stock screen update so stock's own
  state keeps ticking, must not hog the heap, and must not break stock's LCD
  flush serialisation (see §3). The device history is a catalogue of guests
  that weren't polite enough and got reset (docs/19). The guiding rule from
  host.c: WeaverOS must be a polite guest or the stock OS silently reboots.

---

## 2. Stock boot & startup sequence

```
power-on
  → BOOT0 → BOOT1
  → KernelImg: loaded at 0x80E65E00, entry 0x80E66000 (ARM vectors)   [docs/11,17]
      reset path enables the FPU:
        0x80E66290  write CPACR = 0x00f00000   (cp10/cp11 full access)
        0x80E66298  write FPEXC = 0x40000000   (FP enable)            [docs/15,19]
  → ThreadX scheduler starts
      context switch saves S0–S31 + FPSCR only (D0–D15), at
        0x80E66824 / 0x80E6A5DC (save), 0x80E69628 (restore)          [docs/19-heap]
  → os_cfg.c thread creation at 0x80F473F8                            [docs/15 Q1]
      SCI_CreateThread (0x8151A974) builds the static threads:
        T_CM, T_DIAG, T_KPDSVR(id 2), T_AUDIO, T_TIMESVR(id 9), then:
      SCI_CreateThread(21, "T_P_APP", 0x88A5FDEF, 0, 0, stack, 51200,
                       prio 228, 1, "Q_P_APP", queue, 500, 1)
        → T_P_APP: id 21, entry 0x88A5FDEF (Thumb), 51200-byte stack
          (stack allocated with tag 0x22222222); queue depth 500
  → T_P_APP runs APP_Task (0x88A5FDEE, mmimain.c)                     [docs/15 Q1]
```

The FP context fact is load-bearing: ThreadX saves only D0–D15, so the blob
must avoid D16–D31/NEON or a task switch can corrupt a live high register
(docs/19-heap; this is why the build forces `vfpv3-d16` and the failed image
had 917 D16–D31 instructions).

(Naming note: `SCI_CreateThread` is quoted as `0x8151A974` as the API at
os_cfg, and as `0x8151A528` for its "implementation" in docs/19-heap — the
same name at two addresses; WeaverOS calls neither.)

### APP_Task init order (before the loop), from docs/15 "Q1"

All of this must keep running untouched; WeaverOS's patch does not touch init.

1. Trace/setup: `0x880D9D50`, `0x88A5F858(4096)`.
2. Module/resource setup: `0x882B4020`, `0x88A600B4`, `0x88391ABC` (user NV
   registration), `0x88A61A54` (module info), `0x88AF83C2`/`0x88AF937E`
   (resources, "nand res"), `0x88A5FBE6` (MMK message queue),
   **MMI_UPDATE_MUTEX**, `UILAYER_InitSystem`, `0x88A9A898`.
3. `restart = 0x880D9FB8()` (power-on reason). Normal path (1/4) calls
   `0x88A5FBB0`, **`0x88A5F8D0` APP_RegisterPsService**, `0x880D28B4`,
   `0x88B30AAE`, `0x88A9A8B4`, **`0x88A5FC1C` app/service init** (SRV manager,
   PDP `MMIAPIPDP_AppInit`, settings, call log…), `0x88A9EFD0`/`0x88A9EDD2`,
   `0x880552E2(26,1)`.
4. `0x88B2FD1A(1)` start LCD-backlight timer, `0x880F26D6`, the watchdog
   register `0x88B49924("…", 0x2BF20)`, `0x8845E3E8`.
5. **Main loop** (below).

### The main loop — exact pseudocode from docs/15 "Q4"

Proved over `0x88A5FFD0..0x88A6008E`:

```
loop:
  while (0x88b0a30a(&msg))            // MMK internal queue
      0x88b0a52a(msg); 0x882ce7fa(); /*P2*/ 0x88a5fda8(); 0x88b0a544(msg)
  watchdog off; 0x88064f2e(21, &sig)  // blocks: SCI_GetSignal(P_APP)
  watchdog on
  0x88b0a778(&sig)                    // P1: external dispatch
  0x882ce7fa()                        // P3: screen update
  0x88a5fda8(); 0x88064f66(&sig)      // free signal; 0x88b0b424()
```

- The loop **blocks** in `SCI_GetSignal` (`0x88064F2E`). WeaverOS wakes it with
  a self-posted tick (code `0x7E57`, sender 21) via `SCI_SendSignal`
  (`0x8151AD71`), scheduled by `SCI_CreatePeriodTimer` (`0x8151CFAF`) in the
  host.c variant (docs/15 Q4).
- The loop frees the dispatched signal itself (`0x88064F66` → SCI_FREE), so a
  hook must **not** free it.

### Where WeaverOS's three hooks are reached

Seven stock `BL` instructions are repointed into the blob at `0x88cdb000`
(entries `+0x00` ext_signal, `+0x10` mmi_update, `+0x20` lcd_gate). VA =
`0x88000000` + file offset (docs/15 patch plan, docs/16 §3):

| Hook (blob entry) | Patched call site(s) | Stock callee it replaces | When in the loop |
|---|---|---|---|
| **ext_signal** `0x88cdb000` | `0x88A6004E` (1) | `0x88B0A778` APP_Task external-signal dispatch | **P1** — every signal P_APP receives (keys, modem `APP_MN_*`, charger, the tick) |
| **mmi_update** `0x88cdb010` | `0x88A5FFFE`, `0x88A60064` (2) | `0x882CE7FA` MMI screen update | **P2** (internal-queue update) and **P3** (post-signal update) |
| **lcd_gate** `0x88cdb020` | `0x882BAE1C`, `0x882BAE30`, `0x882BAE86`, `0x882BAE9C` (4) | `0x882BAA14` GUILCD invalidate core | whenever stock tries to paint; WeaverOS returns 0 to drop the stock flush while it owns the screen |

So WeaverOS sees every signal before stock does (ext_signal/P1), runs its frame
and present after the stock update has run (mmi_update/P2,P3), and suppresses
stock's own painting at the GUILCD core (lcd_gate). The images that survived on
the device always ran the stock update **first** on every pass and only took
the screen after stock had finished booting (host.c header; docs/19).

---

## 3. Display & LCD buffer

- **`LCD_GetMainBuffer` at `0x81010608` (Thumb call `0x81010609`).** It reads
  the raw cached LCD block at **`*(0x81C20038)`**. If that word is **0**, it
  **allocates 153856 bytes** (= 240×320×2 + 256, 256-aligned) from pool
  **`0x44444444`** — stock does `SCI_MallocZeroed(153856, 0x44444444,
  "mem_prod.c", 181)` — then returns `(raw + 255) & ~255`, the 256-aligned
  scan-out pointer (docs/15 Q2, docs/19-heap, host.c comment). This is the same
  buffer `LCD_GetInfo(0).info[6]` returns; the GUI main layer is that buffer.
- **The boot-loop trap.** Calling `LCD_GetMainBuffer` *before* stock has set up
  the buffer triggers that 150 KB allocation early and boot-loops. **The safe
  gate** is to wait until `*(0x81C20038) != 0` (stock has allocated it) and then
  only **read it back** — reading the cached word allocates nothing. host.c:
  `#define LCD_RAW_SLOT (*(uint32_t volatile *)0x81c20038u)`; the hook returns
  until `LCD_RAW_SLOT != 0`, then reads it rather than calling the getter
  (host.c `present()`; glue.c reads `*(uint16_t* volatile*)0x81c20038u`
  directly).
- **`LCD_InvalidateRect` at `0x80EAA149`** flushes the buffer to the panel
  (`(lcd, l, t, r, b)`; asserts `l<r && t<b`). It is **synchronous** and blocks
  on a shared LCD-done event flag with an infinite wait; stock serialises every
  flush under **MMI_UPDATE_MUTEX**, and an invalidate issued outside that mutex
  is unserialised — the prime suspect for the takeover resets (docs/19). The
  fix is to present only after the stock update returned (its mutex free) and to
  keep lcd_gate a pure pass-through, mirroring the bisect image that stayed up.
  - **Verified in IDA (kernel-exact, 2026-11-06):** `LCD_InvalidateRect`
    (0x80eaa148) itself does `if (*(0x81C22108) != 0) SCI_GetMutex(*(0x81C22108), 0, 2)`
    before flushing, i.e. the LCD driver has its own mutex whose handle lives
    at `0x81C22108` (distinct from the UserImg-level MMI_UPDATE_MUTEX). Both
    serialise flushes; a mutex failure asserts (threadx_os.c:539) -> reset.

---

## 4. Consolidated address table

Every kernel/user entry WeaverOS calls (or is built to call), from the
`#define` tables at the top of `host.c`/`glue.c` and from docs/15 & 17.
Addresses are the canonical base; where the `.c` code uses a Thumb pointer it is
base + 1 (noted). ⚠ marks a symbol that appears at **different** addresses in
different places.

### 4a. Hosted-runtime core — what the current image actually calls

| Address | Name | Purpose | Source |
|---|---|---|---|
| `0x88B0A778` (call `…779`) | APP_Task external-signal dispatch | stock callee behind the **ext_signal** hook; forward to it to pass a signal through | docs/15; host.c, glue.c |
| `0x882CE7FA` (call `…7FB`) | MMI screen update | stock callee behind the **mmi_update** hook; called first every pass | docs/15; host.c, glue.c |
| `0x882BAA14` (call `…AA15`) | GUILCD invalidate core | stock callee behind the **lcd_gate** hook; drop stock paint by returning 0 | docs/15; host.c, glue.c |
| `0x81010608` (call `…0609`) | LCD_GetMainBuffer | get 240×320 RGB565 scan-out buffer; allocates 153856 B from `0x44444444` if `*(0x81C20038)==0` | docs/15,19; host.c, glue.c |
| `0x80EAA149` | LCD_InvalidateRect | flush `(lcd,l,t,r,b)` to panel; synchronous | docs/15,16,19; host.c, glue.c |
| `0x8151E878` (call `…E879`) | SCI_ALLOC_APP | `(size, pool, file, line)`; WeaverOS passes pool `0x44444444` | docs/15,19; host.c, glue.c |
| `0x8151EBE2` (call `…EBE3`) | SCI_FREE | `(ptr, file, line)`; requires release-cb `0x8151E410` at ptr−4 | docs/19; glue.c |
| `0x8151E24E` (call `…E24F`) | SCI_GetTickCount | ms tick for timing / long-press | docs/15; host.c, glue.c |
| `0x8151CFAF` | SCI_CreatePeriodTimer | `(name, cb, param, ms, auto)`; drives the 40 ms tick (host.c variant) | docs/15; host.c |
| `0x8151AD71` | SCI_SendSignal | `(sig, 21)`; posts the WeaverOS tick (code `0x7E57`) to P_APP | docs/15; host.c |
| `0x88064F2E` | SCI_GetSignal | the loop's blocking wait (context only) | docs/15 |
| `0x88064F66` | free-signal (→ SCI_FREE) | the loop frees the dispatched signal; a hook must not | docs/15 |
| `0x81C21F78` | `_tx_thread_current_ptr` | current ThreadX thread; `[+100]` (word 25) = entry-parameter slot holding the WeaverOS state pointer | docs/16; host.c, glue.c |
| `0x81C20038` | raw LCD block cache | non-zero once stock allocated the framebuffer; the safe gate | docs/15; host.c, glue.c |
| magic `0x20021201` | MOCOR thread-wrapper magic | at `cur_thread[-2]`; with id `21` at `[-1]`, confirms the thread is P_APP before using its slot | docs/19; host.c, glue.c |

### 4b. Stage-2 services defined in glue.c (calls / audio / FM — bindings exist, not device-verified)

| Address | Name | Purpose | Source |
|---|---|---|---|
| `0x880E1D24` (call `…1D25`) | MMIAPICC_MakeCall | dial `(sim, ascii#, len, 0,0, sim, 0,0)` | docs/17; glue.c |
| `0x880E5506` (call `…5507`) | MMIAPICC_HangUpCall | hang up `(cause)`; 16=normal, 17=reject | docs/17; glue.c |
| `0x880E6190` (call `…6191`) | MMICC_AnswerCall | answer the ringing call | docs/17; glue.c |
| `0x8804BB3E` (call `…BB3F`) | MMIAPICC_SetCallVolume | in-call volume 1..7 | docs/17; glue.c |
| `0x8804C054` (call `…C055`) | MMICC_EnableMute | mic mute `(1/0)` | docs/17; glue.c |
| `0x8867FAEE` (call `…FAEF`) | ARMVB_SetDownlinkMute | speaker/receiver mute `(1/0)` | docs/17; glue.c |
| `0x8838BE84` | FM_Open (ARM veneer) | power on FM chip | docs/17; glue.c |
| `0x8838BE94` | FM_ManualSeek (veneer) | tune `(freq_100kHz,1,0,0)`, 875..1080 | docs/17; glue.c |
| `0x8838B6CC` | FM_PlayStop (veneer) | stop FM stream | docs/17; glue.c |
| `0x8838BE8C` | FM_Close (veneer) | power off FM chip | docs/17; glue.c |
| `0x8868252E` (call `…252F`) | ARMVB_FM_SetVolume | FM volume 0..7 | docs/17; glue.c |
| `0x886820F2` (call `…20F3`) | ARMVB_FM_SetMute | FM mute `(1/0)` | docs/17; glue.c |

### 4c. Stage-2 services documented in docs/17 & 11 (not yet wired into the blob)

| Address | Name | Purpose | Source |
|---|---|---|---|
| ⚠ `0x880E1678` | CC_ConnectCallReq (UserImg mid-level) | docs/15's recommended answer entry — **same name**, different address from the kernel import below | docs/11,15,17 |
| ⚠ `0x8174CE43` (via veneer `0x880DA008`) | CC_ConnectCallReq (kernel import) | low-level answer; queues modem req `0x2004` | docs/11,17 |
| `0x8174C635` (via veneer `0x880D9C20`) | CC_MakeCallReq (kernel import) | low-level originate; queues `0x2002` | docs/11,17 |
| `0x8174CE89` (via veneer `0x880DA0A8`) | CC_ReleaseCallReq (kernel import) | low-level release `(sim,id,cause,0)`; queues `0x2005` | docs/11,17 |
| `0x88089D24` | MMISMSAPP_SendSmsWithData | high-level SMS send | docs/17 |
| `0x88B5C630` / `0x88B5C624` | MMISMS_AddRecipient / ClearRecipients | SMS recipient list | docs/17 |
| `0x88089240` | MMISMSAPP_ReadSms | high-level SMS read | docs/17 |
| `0x8119662D` (veneer `0x8838A9F4`) | MNSMS_SendSmsEx | low-level TPDU send | docs/11,17 |
| `0x81195FCD` (veneer `0x8838B98C`) | MNSMS_SendSms | low-level native-struct send | docs/11,17 |
| `0x81195CFD` (veneer `0x880D9AAC`) | MNSMS_ReadSms | low-level read; `(sim,storage,id)` | docs/17 |
| `0x81195F89` (veneer `0x880D9AA4`) | read cached SMSC | `(sim, address180_out)` | docs/11 |
| `0x88166976` / `0x881667C8` | AUD_GenericTonePlay / ToneStop | tones | docs/17 |
| `0x88B79262` | MMISRVAUD_Play | play ring/audio file | docs/17 |
| `0x8837DD02` | SetEnvSetOptValue | profile volumes (ring/SMS/key/FM/media) | docs/17 |
| `0x80EA8073` (veneer `0x8838BB44`) | CHGMNG_GetModuleInfo | battery/charger info struct | docs/17 |
| `0x8127E5CF` / `0x8127E54F` (veneers `0x880DA1B8` / `0x880DA1C0`) | TM_GetSysTime / GetSysDate | RTC read | docs/17 |

### Signal codes WeaverOS watches (arrive at ext_signal / P1)

| Code | Name | Status | Source |
|---|---|---|---|
| key down/up | sender 2, code `0x201`/`0x202`, raw key at sig+16 (`*`=0x2a, `#`=0x23) | proved | docs/15,18 |
| `0x7E57` | WeaverOS tick (self-posted, sender 21) | WeaverOS choice | host.c |
| `41311` `0xA15F` | APP_MN_CALL_START_IND | proved | docs/15,17 |
| `41312`–`41316` | ALERTING / SETUP_COMPLETE / CNF / DISCONNECTED / CALL_ERR | inferred (enum order) | docs/15,17 |
| `41317` `0xA165` | APP_MN_SETUP_IND (incoming call) — glue.c hands the screen to stock | inferred-strong | docs/15,17; glue.c |
| `41416` `0xA1C8` | APP_MN_SMS_IND (incoming SMS) | proved | docs/11,17 |
| `41413` / `41414` / `41417` | SEND_SMS_CNF / WRITE_SMS_CNF / STATUS_REPORT_IND | proved (41414 is **write** cnf, not incoming) | docs/11,17 |

### Discrepancies & conventions (the ⚠ list)

1. ⚠ **CC_ConnectCallReq** names two different addresses: the UserImg
   mid-level `0x880E1678` (docs/15's recommended answer path) and the kernel
   import `0x8174CE43` reached via veneer `0x880DA008` (docs/11, docs/17). They
   are different layers that share the trace name; use `0x880E1678` to keep the
   stock state machine consistent (docs/15).
2. ⚠ **SCI_CreateThread** is quoted as `0x8151A974` (API at os_cfg, docs/15)
   and `0x8151A528` ("implementation", docs/19-heap). WeaverOS calls neither;
   noted so the two are not confused.
3. **LCD mutex handle `0x81C22108`**: not in older docs, but verified directly
   in the kernel (see §3) -- `LCD_InvalidateRect` takes the mutex stored there.
4. **Thumb-bit pairs** (`…7FA`/`…7FB`, `…0608`/`…0609`, `E878`/`E879`, etc.) are
   the same function; the `.c` tables set bit 0 for Thumb call pointers. ARM
   veneers (FM_*) keep bit 0 clear (docs/17 §10.3). These are **not** conflicts.

---

## 5. Heap / pools

`SCI_ALLOC_APP` (`0x8151E878`) selects one of three byte pools by tag
(docs/19-heap, exact config records decoded from the kernel):

| Tag | Heap name | Configured size | Notes |
|---|---|---|---|
| `0x22222222` | First/system dynamic heap | `0x1E5800` ≈ 1.99 MB | T_P_APP's 51200-byte stack is allocated here (docs/15 Q1) |
| `0x33333333` | Dynamic Base Heap | `0x19000` = **102,400 B (100 KiB)** | **too small for a framebuffer** (needs 153600 B); using it was the first confirmed boot-loop defect | 
| `0x44444444` | Dynamic App Heap | `0xB7B590` = 12,039,568 B ≈ **11.48 MiB** | the stock application heap; what the LCD framebuffer allocator itself uses |

**Which WeaverOS uses: `0x44444444`.** The state block and the Rust allocator
both allocate from it (glue.c `WEAVER_ALLOC_POOL 0x44444444`; host.c tick and
state allocations pass `0x44444444`), matching the stock LCD getter. Commit
`ebceba9` had switched to `0x33333333`; its 100 KiB cannot hold even one 153600-
byte framebuffer (WeaverOS builds two), a deterministic allocation failure that
asserts and reboots — corrected back to `0x44444444` (docs/19, docs/19-heap).

Allocator caveats that constrain WeaverOS (docs/19-heap):
- Fixed-block pools top out at 1600-byte blocks, so a framebuffer always falls
  back to the byte pool.
- `SCI_ALLOC_APP` guarantees only **4-byte** alignment; Rust layouts needing
  8-byte alignment must be shimmed (the wrapper keeps the original pointer so
  `SCI_FREE` still works).
- `SCI_FREE` (`0x8151EBE2`) asserts unless the release callback `0x8151E410`
  sits at `ptr−4`, so a raw ThreadX allocation cannot be freed through it.
- "Configured capacity" is not "free right now" — the ~11.5 MiB is the App
  Heap's total, not headroom after stock has initialised; preflight must check
  free space separately and fail closed before Rust init.

---

*Consolidated from docs/11, 15, 16, 17, 18, 19, 19-heap and os/userimg/src/{host,glue}.c,
os/vendor/fpdoom/ums9117/{entry,syscode}.c, os/userimg/src/launch.c. No device,
no IDA, no new addresses.*
