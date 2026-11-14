# Modem timer interrupts and the GSM frame start (research, 2026-11-14)

Sources: decompiled kernel (/mnt/data/agent-scratch/fulldec), phone runs through scripts/with-phone.sh,
logs in /mnt/data/agent-scratch/research/timers/ (base-run1/2, irq-run3, ack-run4, ack-run5; helper
run.sh, lists.sh; modified mocord copy in timers/mo/mocord.c). "V" = verified (code read or phone log),
"I" = inference.

## 0. Short answer

1. **GSM layer 1 is NOT clocked by lines 113/115 or by the WCDMA sub-interrupt controller.** (V) every handler
   registered in that controller belongs to wl1c / hal_srch / xdsp (WCDMA, LTE-side searcher and DSP glue) or to the
   FRC 32 kHz sleep measurement. GSM frames are clocked by the **GSM DSP itself**, which tells the ARM through
   the **mailbox (line 69, core 2)**; the ARM-side frame ISR is HISR `0x80FDE2CE` (L1c_DSPIsr.c).
2. **That frame HISR is not installed after stock's start-up under mocord.** (V) Mailbox core-2 slots read
   `0x81DE8CAC = 0x8117F9A5`, `0x81DE8CBC = 0x8117F9F7` (the l1_init handlers, dspintisr.c: only decode DSP
   responses), mode word `0x81ECD9BC = 2`, L1 state `0x81ECD9A8 = 0`, `0x81C277AC = 0`. The frame HISR (lisr
   `0x80FDF59A`, hisr `0x80FDE2CE`, registered by `0x80FDF5B8` through `0x812BA378(2,0,..)`) is installed only by
   the **"activate layer 1" function `0x80F79C1C`** (via `0x80F79C1A`), which is called from
   `0x80F7A47A(1,..)` (reached by `0x8150C1DA` case 1, i.e. the MN/phone power-on request path coming from the user
   image) and from `0x80F79E3A` only when `0x80F79CCC()!=1 && 0x81506C24()!=1`. In our run the other branch ran
   (l1_init `0x80EBC422`, mode 2).
3. **Run word `0x80119CA4 == 0` after start-up is the normal, successful result.** (V) `0x8147BFA2` polls it
   (<=5000 x 1 ms), checks RF times, then **clears it itself** (`*(blk+1588)=0`). Phone: `0x81C49F50 = 1` (set at the
   end of `0x8147BFA2`), `0x81C3BF08 = 1`, RF times `0x80119DE0 = 0x00870133` (non-zero, else assert), `0x81C3BFB0`
   same. The 0x5A5A seen with the Linux driver start is just the DSP's value before nobody clears it.
4. **What to do:** run the activate path (`0x8150C1DA(1, ...)` or `0x80F7A47A(1, a3, a4+100)`) after start-up
   so that `0x80F79C1A` installs the frame HISR and starts the L1 state machine; keep mailbox lines 68/69 serviced; do
   NOT chase 113/115 for GSM. The 113/115 problem (section 6) is separate and must not be "fixed" by simply
   acking them (froze the phone).

## 1. WCDMA sub-interrupt controller (drv_bb_interrupt_wcdma.c)

Verified from code and phone:

- Register block pointer `0x81C3E434` = `0xE00F2000` (phone: read after start-up). Set by `0x815475F0`.
- Registers (offsets, from the writers `0x8154771E / 0x815476B6 / 0x81547848 / 0x815479CA`):
  `+0x00` mask0, `+0x04` clear0 (write 1 to clear), `+0x08` status0, `+0x10` mask1, `+0x14` clear1,
  `+0x18` status1. Mask bit = 1 means **disabled**: enable does `state &= ~mask; reg = state`, disable does `|=`.
  Sources 0..31 use set 0, 32..63 set 1.
- Software copies: `0x81FD4B20` (mask0 state), `0x81FD4B24` (clear0 last), `0x81FD4B28` (status0 last),
  `0x81FD4B30/34/38` the same for set 1; `0x81FD4B1C` = 3 (a control word written to `[0x81C52110]+40`).
  After stock's start-up: `B20=0xFFFFFE00` (sources 0..8 enabled), `B30=0xBDFFFF9F` (enabled: 37, 38, 57, 62).
  After 6 s of threads `B30=0xB87E749F`: stock enables more sources at run time (data: base-run2.log).
- Handle (28 bytes, array at `0x81FD2EF4`, index = int_num): `+0` u16 0x5555 password, `+2` assigned state (2),
  `+3` int_num, `+4` u16 1=enabled, `+6` u16 type (1 = separate lisr/hisr, 2 = array handler), `+8` mask bit,
  `+12` lisr, `+16` hisr, `+20/+24` array handlers.
  Reserve `0x81547654(resource, ..)`, register `0x8154790C(h, lisr, hisr)` (array form `0x81547950`),
  enable `0x8154771E(h)` (one source; clears the mask bit, writes mask register), disable `0x815476B6`,
  bulk enable/disable `0x815479CA(flag, a2)` (0x1FF / 0x67E18B7E masks), status check `0x81547848`.
- Resource index -> int_num via `0x81C5200C` (2 bytes per entry; second byte), priority table `0x81C3E47C`
  (8 bytes: u16 num at +2, u32 mask at +4, 30 entries).
- Top-level lines: **113 = WCDMA_INT** lisr `0x810611B6` (wrapper `0x810615F6`): reads status0/1, masks with
  `~state`, calls each source's lisr in priority order, queues a 168-byte record in a ring (`0x81C3E45C` write,
  `0x81C3E460` read), returns "wake HISR"; hisr `0x810614D8` (wrapper `0x81061600`) drains the ring and calls
  the per-source hisrs. **115 = WCDMA_SLP_INT** lisr `0x81060C98` (reads timer `0x71400000`, saves a tick) and hisr
  through pointer `0x81C3E44C`. Both registered (V: `lines` output) in `0x810693B4` (layer-1 init, inside the normal
  start-up) with `0x811EAB48`, then `0x811EAB84` = enable.
- Registered sources after start-up (V, handle dump base-run2.log, decoded with timers/../hand.py logic):
  0..8 (`0x810B6Cxx..6Dxx`, hal_srch_iram), 37/38 (`0x81267C80/DC6`, hal_srch), 40 (`0x8107724C`, xdsp),
  41 (`0x81079D40`, xdsp_iram), 43/48 (`0x8126111E/113C`, wl1c), 47 (`0x81075372`), 55/56 (`0x81264C50/28`),
  **57 = FRC 32 kHz measurement** (`0x812D29AE/28A0`, mask 0x02000000), 58 (`0x812DD13C`, wl1c_rx),
  62 = resource 122 (array type, `0x81061794/1608`).
- FRC / GPTA block `0xE0020000` (drv_bb_frc_wcdma.c): `0x812D29EC` init (reads `+0`, writes `+0x40 = 8..0x20`,
  `+0x44 = 0x2100A`, registers source 57); `0x812D2A8E(n)` starts a 32 kHz-versus-FRC measurement (period n-1 in
  `+0x44`, `|0x30000`, then `&~0x20000|0x2000`); lisr `0x812D29AE`, hisr `0x812D28A0` reads `+0x44/+0x48`;
  snapshot `0x812D2B1E` (`+0x40`, results `+0x54/+0x58/+0x5C`). Caller of start: `0x815F3548` (sleep code). So the
  "frame timer" at `0xE0020000` is the **sleep-clock calibration counter**; nothing in it is a GSM frame source.
  Phone: `0x81C3E820 = 1` after 6 s (a measurement started), `0x81FD4B80 = 0x2100A`.
- Which code enables sources: only the registering functions above plus `0x815479CA` (called from `0x810649D6`,
  wake/sleep path). GSM layer 1 enables none (I: GSM files contain no call to these functions).

## 2. How the GSM frame loop starts (stock)

(V = decompiled; the ordering is V, the claim "DSP raises the frame interrupt itself" is I, supported by
docs/46 §13: stock's leftover state shows idle frames 0x1207/0x1208 consumed and responses with frame numbers,
and `l1_fi_put` does not kick the mailbox.)

- GLAYER1 thread: table entry (`0x82666xxx`), entry wrapper `0x80F42896`, queue "GLAYER1 Q", priority 62;
  it receives events posted by the DSP ISR (`0x81237E58`) and RR/MM signals.
- Normal-mode start `0x80F33EF2 -> 0x815A29EA -> 0x80F79E3A` (L1 task init). In our run `0x80F79CCC()==1`
  (rat config `0x81C3C2C2 = 1`), so: `0x81C3C2C8=1`, `0x80FDF5F2` (mailbox mode 2), `0x80EBC422` = l1_init
  `0x814A678E`: `0x80FEFB20`, `0x81476420`, `0x8147EF06`, `0x8147D13E`, DSP start `0x8119941E` (GSM image,
  boot vector `0x80120080>>1`), `0x80F79CC0(2)`, mailbox core 2 handlers `0x8117F9A4/0x8117F9F6`
  (`0x811ECF80`), NV download `0x810EEB6C`, **wait `0x8147BFA2`**, then `0x80EB175A(0)` = AP->DSP command 53,
  rest of init `0x814A476E`, `0x80FC1BAC(0)`.
  Result states measured: `0x81C3C2C8 = 0x10002`, `0x81C277AC = 0`, `0x81ECD9A8 = 0`.
- The frame ISR: `0x80FDF5B6 -> 0x80FDF5B8` registers lisr `0x80FDF59A` (sets a state, returns "wake HISR") and hisr
  `0x80FDE2CE` on mailbox core 2. `0x80FDE2CE` drains the DSP response queue (`0x80FEE674`), posts events
  (codes 0x6017..0x601F) to the GLAYER1 queue, and per frame calls the state handler
  `*(&off_819787B8 + 48*state + 23)` (table `0x819787B8`, stride 192, handler at +92):
  state0 `0x80E994A8`, state1 `0x80E99734`, state2 `0x80E99822`, state3 `0x80E9A932`, state4 `0x80E9AD62`,
  state5 `0x80E99262` (L1c_FrameGen.c). Those generate frames through `frameinstrutil.c` writers into
  `l1_fi_put 0x81476854` (frame instruction slot = `[0x81C3BFD0] + 36*idx`, write index `+938`, read index `+936`,
  26 slots), e.g. idle frame `FrameGen_PlotIdleFrame` (`0x80ED6034`), search frame `0x8148D076`.
- The installers of that ISR: `0x80F79C1C` (L1 activate, mode 1) and `0x80F79C62` (re-activate, from
  `0x80FDF9AC`). `0x80F79C1C`: `0x80FEFB20`, `0x80FEDE90`, `0x80F3FD68`, `0x80F3F7A8` (second DSP image restart at
  `0x803BA000`, only if `0x81C3C2CC != 1`), `0x80FDF5F2`, **`0x80FDF5B6` (frame ISR)**, `0x80FC1BAC(1)`,
  `0x80F7998E`, `0x80FEDE68`, `[0x81C3C310+58192]=1`, `0x813EFC50(1)`, `0x80FB9BEA(0)`.
- Who requests it: `0x8150C1DA(a1,a2,a3,a4)` (kernel entry with a veneer at `0x8838B4D4` in the user image):
  case 0 = `0x815B9A6E(1,..)` (re-run l1_init, mode 1), case 1 = sleep 200 ms + `0x80F7A47A(1, a3, a4+100)`
  = activate (`0x812DAE50(1)` DSP clock on, `0x80FDF6A4`, `0x80FC1BAC(1)`, **`0x80F79C1A`**), case 2 = deactivate.
  First call also sets `0x81C26A59=1`, sends `0x8150C1AA(i)` and sleeps 1 s. I did not find a BL to the veneer in
  the user image (called indirectly), and did not run it (see section 7).
- So the answer to "at start-up or only after an activate request": **only after the activate request**
  (from the phone's power-on / SIM-ready flow), with an optional alternative branch inside `0x80F79E3A` that
  stock takes on boards where `0x80F79CCC()!=1`. Doc 48's observation that `0x8150B3EE(0)` alone starts no GSM
  layer-1 activity matches: that is MN power-on (LTE NAS, IMS), not the `0x8150C1DA` L1 control entry.
  (I: the owner of the call is the user image's power-on / flight-mode control, `MMIAPIPHONE_*`.)

## 3. Run word 0x80119CA4

- Address = block A `0x80100000` + 104048 + 1588 (parameter block `0x80119670` + 1588). u16, written by the DSP,
  non-zero when its main loop runs (0x5A5A with the Linux driver).
- Stock: `0x8147BFA2` (called by l1_init, and by `0x80FE8014`/`0x80FEB6C6` re-init paths): loops
  `while (0x81476522(addr)==0) { sleep 1 ms; if (++n >= 5000) assert "GSM DSP not Run after Mode Change!!" }`,
  then copies RF open/close times (`blk+1904/1906` -> `0x81C3BFB0/B2`, asserts both non-zero), `0x80F7A3AE`,
  `0x80F79072(0)`, `0x80FB9BEA(0)`, **`*(blk+1588) = 0`**, `0x81C49F50 = 1`.
- Phone (base-run1/2, probes before txrun): `0x81C49F50=1`, `0x81C3BF08=1`, `0x81C3BFB0=0x870133`,
  `0x80119DE0=0x870133`, run word 0, `0x80120054=0x87654321`, `0x801B8000=0`. Therefore the DSP did set the run
  word and the RF times, stock saw it and cleared it. **Not** a restart, sleep or ARM-side clobbering. A
  non-zero run word later would need the DSP to set it again (stock never expects that); do not use it as a
  health signal. Better health signals: DSP marker `0x80120054`, FrameInst read index (`dp 0x3A8`) moving,
  `0x80119DE0` RF times, RespQ write index.

## 4. Line 113 "fired once but not serviced" (answer for the main session)

Evidence (V): kernel counts in `/sys/devices/platform/mocirq/lines` (cumulative, free-running): 113 went
3 -> 5 over one run, 115 stayed 0; mocord's `fwd_count[2]` (line 113) stayed 0 (`get:0x900a2e6c`), while
`irq_pending=0`, `fwd_off=0`, `virq_off=0` at the end. So the signals were not lost in the pending word: the
service loop never saw bit 2.

Cause (I, strongly supported): in `fwd_open` (current repo source) the line is claimed with
`ioctl(CLAIM)` and `fwd_line[bit]` is set only **after** it returns. If the level line is already asserted,
`request_irq` runs `mocirq_handler` inside the ioctl: the line is masked (`disable_irq_nosync`), the signal arrives,
`tx_service` finds `fwd_line[2] == 0`, skips it and never sends ACK. The line stays masked for the whole run, so
that one hit is all that is ever seen (kernel count +1 per run, matching the main session's first run).

Experiments (my mocord copy timers/mo/mocord.c: `fwd_line` set before the claim with env `MOC_PRESET=1`, new
command `ack:MASK`):
- ack-run4 (preset before the claim, so the claim-time hit is serviced during start-up): stock's lisr
  `0x810611B6` asserts `drv_bb_rf_wcdma_iram.c:0x792` (= 1938: a status bit whose handle has no type 1/2),
  called from `0x810615FC`, **aborting `0x80F33EF2`** (12 threads instead of 109). So servicing 113 early is harmful.
- ack-run5 (no preset; start-up completes, 109 threads; raw status read through stock's `0x81547848` is 0 in both
  words: `0x81FD4B28 = 0x81FD4B38 = 0`; then `ack:0x4` to unmask 113): **the phone froze during txrun** (log ends,
  watchdog reset, phone came back after ~1 min; no damage). I did not repeat it.
- Interpretation (I): line 113 is asserted by the modem block right after claim (probably sub-controller
  sources unmasked by reset defaults before stock programs the mask registers), stock's lisr then
  finds sources without a registered handle. Status is 0 later, so the cause of the continuing assertion
  after unmasking (storm vs. real freeze) is not determined. Since GSM does not need 113/115, the safe choice is
  to claim 113/115 but keep them masked until a WCDMA/LTE test needs them (and then ack only from a place that
  has already read and cleared the sub-controller through stock's own functions).

## 5. Other lines registered by stock (calls to 0x811EAB44 / 0x811EAB48)

Registered after our start-up (V, `lines`): **68** (`0x81525025`) and **69** (`0x81525195`) mailbox,
**113** (`0x810615F7`), **115** (`0x81061143`), 71 (`0x816F4A49`, `0x816F4CAA`), 93 (`0x81916673`).
Call sites in the whole image (static): mailbox `0x815252C2` (lines from `[0x82010C88/89]` = 68/69);
113/115 `0x810693B4`; peripherals/others: 19 LCDC (`0x80E9F2D6`), 20 (`0x81814E02`), 34 (`0x80F4D880`),
36 (`0x80FAF7C6`, `0x40250000` block), 45 (`0x811267E6`, `0x20C00000` block), 54 (`0x817F4DB4`), 55 (`0x80F414D4`),
61 (`0x80F4DE7C`), 71 (`0x816F4CAA`), 124 (`0x8109E6AA`, software watchdog), dynamic ones through variables
(`0x80E682BE` tick, `0x80EB1B0A`, `0x80F33A7E`, `0x80F40630`, `0x80F4CD5A`, `0x817579E2`, `0x8191F834/F99A`,
`0x8192071E`). None of these is a GSM/LTE layer-1 line apart from 68/69 (and 113/115 for WCDMA/LTE). The WCDMA
sub-controller handlers do not register more top-level lines. **So Linux needs no further lines for GSM**; the
LTE DSP, if it uses its own mailbox core, is via 68/69 as well (mailbox cores 0..3, `0x81525194`).

## 6. What has to change

For the frame interrupt / layer 1 feeding the DSP:

1. After `call:0x80F33EF2` (DSP up, run word seen and cleared) **call the activate path** once:
   `call:0x8150C1DA:1:A2:A3:A4` or directly `call:0x80F7A47A:1:A3:A4+100`
   (a2/a3/a4 unknown: a3 and a4 end up in the L1 command `[0x81C3C310+58208]`; start with 0). It sleeps (200 ms
   and 1 s), so call it with `later:MS:ADDR:ARGS` from a stock thread. Expected effects to check: core-2
   handler slots `0x81DE8CAC/BC` become `0x80FDF59B / 0x80FDE2CF`, `0x81ECD9BC = 1`, `0x81C277AC = 1`, then
   mailbox line 69 count grows, FrameInst write index (`dp 0x3AA`) moves, RespQ moves.
2. mocord: keep lines 68/69 serviced and acked (as now); claim 113/115 but leave them masked (or
   apply the `fwd_line` pre-set + ack only after reading/clearing via stock). Fix for the dropped claim-time hit:
   set `fwd_line[bit]` before `MOCIRQ_IOC_CLAIM` (use `MOCIRQ_IOC_INDEX`), and either ACK or intentionally
   keep masked, never leave it undecided. `ack:MASK` is useful for tests.
3. Do not look at the run word for liveness.

## 7. Not done / limits

- I did not run `later:` calls of `0x8150C1DA` / `0x80F7A47A`: the phone froze once during this session (after
  acking 113) and these calls enable the DSP clock and the L1 state machine; they should be the next test, with
  the watchdog armed (run.sh does `echo 10 > .../watchdog`) and a log, ideally with `MOCORD_TRACE=96` for stock's
  GSM L1 trace output (docs/49).
- The user-image caller of `0x8150C1DA` (veneer `0x8838B4D4`) was not found by scanning Thumb BLs; probably
  called through a function pointer or ARM code.
- Which sub-controller source asserted line 113 at claim time is unknown.
- Logs: timers/base-run1.log (pre-fix mocord, 113/115 unclaimed: "stock has no handler, not claimed" because
  `irqfwd` ran before the layer-1 init), base-run2.log (state words, handle dump), irq-run3.log (pending/off flags),
  ack-run4.log (assert at 0x792), ack-run5.log (freeze after ack).
