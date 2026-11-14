# GSM layer 1 under mocord: why the DSP's answers were never read, and the fix (2026-11-14)

Logs: /mnt/data/agent-scratch/research/l1reg/run1..run10.log. Private mocord (only a diagnostic dump added to the
assert hook, not needed for the fix): /mnt/data/agent-scratch/research/l1reg/mo/ (mocord.c, bin/mocord).
"V" = verified (code read or phone log), "I" = inference.

## 0. Result in short

The premise of the task was wrong in one point and the real cause is a different, smaller thing.

- V: the core-2 mailbox callbacks are NOT unregistered at GSM activation. At 6100 ms (just after the stack power-on,
  "s_is_layer1_active 0 -> 1") `[0x81DE8CAC] = 0x8117F9A5`, `[0x81DE8CBC] = 0x8117F9F7` (the l1_init lisr/hisr,
  dspintisr.c), `[0x81ECD9BC] = 2`, `[0x81ECD9A8] = 0` (run2). 0x80F79E3A unregisters (0x80FDF5F2) and then 0x80EBC422 ->
  0x814A678E -> 0x811ECF80(0x8117F9A4, 0x8117F9F6) registers the init handlers again. So the frame ISR / L1C path is not
  needed for GSM layer 1 to read DSP responses; the init handlers are the readers (their hisr 0x8117F9F6 is the response
  decoder that sets "GL1 EVENT" bit 2).
- V: what is missing is stock's **mailbox HAL init `0x812BA320`**. It is called only from 0x80F4E31C (stock's full boot
  function, called from 0x80F4E6E4), which mocord does not run (it runs 0x80F33EF2 and a hand-picked list). Without it
  the core-2 mailbox dispatcher `0x812D9DB2` has no DSP index pointers and its HISR is not installed, so the l1_init
  lisr/hisr are never serviced even though line 69 fires.
- V: with that init replicated (8 `set:` words + 1 `set:`) and one extra stock call for a timer (`0x8121566C`), under
  `AT+SPTESTMODEM=10,254` the GSM layer 1 activates, scans (rxlevmon, cellsyncinfo traces), and the phone **registers on
  its home network**: `+CREG: 1,"57E5","00008BF6",3`, `AT+CREG?` -> `+CREG: 2,1,"57E5","00008BF6",3`,
  `AT+COPS?` -> `+COPS: 0,2,"60202",3`, `AT+CSQ` -> `+CSQ: 23,0` (run10, 40 s, no assert, no hang).

## 1. The fix (exact change to mocord's run sequence)

No code hook is needed. Add these commands before `txrun` (in scripts/phone-mocord-run.sh after `call:0x80F33EF2`, or on
the command line before the `later:`/`at:` items):

    set:0x82665304:0x11D00  set:0x82665308:0x11D04  set:0x8266530C:0  set:0x82665310:0      # core 2 index pointers + saved values
    set:0x82665324:0x11D08  set:0x82665328:0x11D0C  set:0x8266532C:0  set:0x82665330:0      # core 3 (table entry i=2; the i=1 slot at 0x82665314 is unused; fixed 2026-11-14)
    set:0x81C437EC:0x812D9D55                                                             # mailbox HISR hook (Thumb address of 0x812D9D54)
    later:500:0x8121566C                                                                  # creates the "DoIdleOnPage" timer (see 4.)

Working command (run10):

    cd /mnt/data/proj/itel && MOCORD_WHERE=1 MOCORD_TRACE=24,96 LOG=.../run10.log scripts/with-phone.sh \
      scripts/phone-mocord-run.sh 40000 set:0x82665304:0x11D00 set:0x82665308:0x11D04 set:0x8266530C:0 set:0x82665310:0 \
      set:0x82665324:0x11D08 set:0x82665328:0x11D0C set:0x8266532C:0 set:0x82665330:0 set:0x81C437EC:0x812D9D55 \
      later:500:0x8121566C later:1000:0x80F19004:0:0 at:3000:AT+SPTESTMODEM=10,254 later:6000:0x8150B3EE:0 \
      at:20000:AT+CREG? at:26000:AT+CSQ at:32000:AT+COPS?
    (run10 used MOCORD_OUT=.../l1reg/mo, which differs from the repo's mocord only in the assert dump; the stock-sets
     above work with the repo's mocord, run8 used it.)

Meaning of the words (from the decompile of 0x812BA320 and 0x812D9DB2, V):
`0x826652F4 + 16*core` is the per-core mailbox state: +0x10 = pointer to the DSP's "message in" counter (core 2:
dual-port 0x11D00), +0x14 = pointer to the second counter (0x11D04), +0x18 / +0x1C = the values last seen. The ROM source
table is 0x81C24AD4 (core 0: 0x11D00/0x11D04, core 2 entry: 0x11D08/0x11D0C; the table's index is "core" 0..2, 0x812D9DB2
maps its core ids 2 and 3 to entries 0 and 2). Stock's 0x812BA320 copies them and also zeroes the two counters
(skipped here: the DSP is already running; the saved values are set to 0 so the first interrupt sees DSP counter = 7 as
"new" and drains the queue). The HISR hook: 0x812BA320 ends with `r0 = 0x812D9D55; b 0x816FEE0A` -> 0x81525588, which
stores r0 at `[0x81C437EC]`; stock's line-69 HISR 0x8152525A calls that pointer; 0x812D9D54 then runs each core's
pending hisr (slot 0x81DE8CBC = l1_init response decoder 0x8117F9F6).

Not tested: calling `0x812BA320` itself. It would also call 0x815252C2 a second time (mocord's script already calls it)
and create the thread "mbox_send_thread" (needed for ARM->DSP mailbox sends through 0x816FEDAC; not needed so far, GL1
sends through the shared-memory command queue), and zero the DSP counters. The sets above are the minimal variant.

## 2. Evidence chain (phone)

| run | change | result |
|---|---|---|
| run1 | baseline command | assert layer1_main.c:9897 "L1:event fail Act", line 69: 6 interrupts |
| run2 | read state at 6100 ms through the stock function `0x80E6A072` (`ldr r0,[r0]; bx lr`) with `later:MS:0x80E6A072:ADDR` ("returned" prints the word) | slots 0x81DE8CAC/CBC = 0x8117F9A5/F9F7, mode word 2, L1 state 0 (init handlers ARE registered) |
| run3 | read mailbox state | `[0x82665304]=[0x82665308]=0`, `[0x8266530C]=[0x82665310]=0xFFFFFFFF`: core-2 index pointers never set |
| run4 | read dual-port | `0x11D00 = 7` (DSP message counter), `0x11D04 = 0`, `0x10FA8 = 0x90009`; ROM table `0x81C24AD4 = 0x11D00, 0x11D04` |
| run5/6/7 | pointers + saved values only | same assert, but `[0x8266530C] = 7` (the lisr ran and noticed the counter) while the response queue (`[0x113D0]` = out 0, in 7) stays unread: HISR missing |
| run8 | + `set:0x81C437EC:0x812D9D55` | GL1 activation passes; traces: rxlevmon ARFCN scan, cellsyncinfo, frameinstrutil; `+PRENWINFU:"60202"`, `+CREG: 2`, `+CSQ: 17,99`. Then once: stock assert `dspintisr.c:0x24B` = the GSM DSP's own "dsp assert" report (response type 6) after about 4 s (not reproduced in run9/run10; words not captured) |
| run9 | same, private mocord with ring dump | `+CREG: 1,"57E5","00008C76",3` (registered); at about 15 s assert `SCI_NULL != _timer_ptr` threadx_os.c:4188 in "GLAYER1 Task" |
| run10 | + `later:500:0x8121566C` | 40 s clean: registered, CREG?/COPS?/CSQ answered, 401 line-69 interrupts, no assert |

## 3. Intended stock sequence (offline, with evidence) and why L1C Task stays idle

- V: `0x80FB9FF8` (L1c_Export.c, trace 0x1800074) is the exported "set layer-1 mode" setter: stores the value in
  `[0x81ECD9B4]`; for 16..20 it traces the value and stores 6. `0x80FB9F12` ("dual mode active") is true when
  `[0x81ECD9B4] == 6`. Trace `| 20`: called from `0x814A7A8E` (reached from the stack power-on 0x8150B3EE and from
  the +SPTESTMODEM path, layer1_main.c); trace `| 19`: from the GL1 activation function `0x80EB5B30` (mphhandle.c, via
  `0x80FBA13E`). So "20 then 19" is GL1's own mode bookkeeping, not an L1C message.
- V: "L1C Task " = task id 6 (task table 0x82665AAC + 60*id; entry 0x82665C14, queue "L1C Q", priority 62, entry function
  0x80F42896 = generic loop: wait on the queue, dispatch). Its message handler is 0x80F79574 (pointer at code 0x80E6EE84).
  Message code 0x6003 (24579) -> `0x80F790D0(config container)`; the container is the RRC config
  (`"PNULL != g_rrc_config_container_ptr"`, L1c_DualMode.c:367; fields +101/+102 = old/new RAT). `0x80F790D0` calls
  `0x80FDF9AC(type...)`; types 10/12/14 -> `0x80F79C62` (frame ISR re-register + activate) are the TD/LTE dual-mode
  activation commands. No sender of 0x6003 exists in the decompile as a literal (built from a variable); I did not find
  the sender. I: it is the WCDMA/TD/LTE RRC side. In GSM-only mode no RRC configures L1C, so L1C Task idle is expected and
  not a bug.
- V: `0x80F79E3A` (L1C start-up, called from 0x815A29EA): `v0 = 255` unless the run-mode word (run_mode.c, `[0x81C2203C]`,
  calibration/test mode from the diag channel) is 14 or 9; with v0 == 255 it activates (0x80F79C1A) only if
  `0x80F79CCC() != 1 && 0x81506C24() != 1`. `0x81506C24 -> 0x815001EE` returns constant 1 in the binary, so stock also
  takes the "inactive" branch (0x80FDF5F2 + 0x80EBC422 + 0x80FC1BAC(0)). Stock's frame ISR (0x80FDF5B6) is installed only
  by 0x80F79C1C: callers 0x80F79E3A (calibration run modes), `0x80F7A47A(1,..)` (from 0x8150C1DA case 1, called from
  the user image only with a1 = 0 at the three call sites I found: 0x88438898 / 0x884388C6 / 0x884388F0 -> case 0 ->
  0x815B9A6E), and 0x80FB0228 (L1c_Calibration.c path). So in stock's normal GSM operation the frame ISR is not installed
  either; GL1 runs on the l1_init handlers.

## 4. The simpler alternatives (item 2)

- (a) Keeping the init-time callbacks registered: that IS the state at activation (V, run2); nothing breaks, nothing
  needs to be kept. **This is the correct reading**; what was missing is the mailbox HAL init, not the registration.
- (b) `0x80FDF5B6` alone (frame ISR 0x80FDE2CE) is not needed and would replace the l1_init handlers by the frame
  ISR whose hisr 0x80FDE2CE also calls 0x8117F9F6, but it is the dual-mode/calibration path. Not run. Do not use.
- (c) `0x80F79C1C / 0x80F79C1A`: not needed, not run. The L1c_ShareMemoryProc.c:1766 assert (from 0x80F7998E inside
  0x80F79C1C/0x80F79C62) I did not analyse (pre_num / w_ptr / r_ptr not examined).
- Second missing boot piece (V): `0x8121566C` creates the timer `[0x81C24110]` ("DoIdleOnPage", doidleonpage.c), also only
  called from 0x80F4E31C. Without it the first DSP "type 9" response handled in GL1 (`0x80ED2BDA -> 0x812155E2 ->
  SCI_GetTimerInfo(NULL)`) asserts (run9, ~15 s after start). `later:500:0x8121566C` returned 1 (OK).
- I: other pieces of 0x80F4E31C may still be missing for later stages (it initialises many modules: 0x80F3C564,
  0x80F4E210, 0x80F430F2, 0x80EA2634, 0x8165BA7C, ...). Not examined beyond the two above.

## 5. Notes

- `later` and `at` share a table of 16 entries in mocord (silent drop beyond that; more laters made the run look dead in
  run2 before I counted).
- The state reader trick: `later:MS:0x80E6A072:ADDR` prints the 32-bit word at ADDR as "returned" (kernel function
  `ldr r0,[r0]; bx lr`). `get:` only works before `txrun`.
- Remaining unknowns: the single DSP-reported assert of run8 (type-6 response, `dspintisr.c:0x24B`; ring dump code is in
  the private mocord, no repeat so far); whether paging/calls need the frame ISR (0x80FDE2CE) or the 113/115
  sleep-clock lines (not forwarded); LTE untouched (GSM-only mode).
