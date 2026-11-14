# GSM-only power-on under mocord (itel IT9220, image 5151593f)

Logs: /mnt/data/agent-scratch/research/gsmonly/run1..run8.log (run5/run8 = the working mode switch).

## Result in one paragraph
`AT+SPTESTMODEM=10,254` (after the SIM power-on, before the stack power-on) switches the stack to GSM-only.
The LTE wait is gone (no NAM_IND_AS_AL_powerOn_Confirm assert any more); stock now activates GSM layer 1
("s_is_layer1_active is changed from 0 to 1!", baseline never does). New blocker, about 0.5 s later: the
"GLAYER1 Task" asserts `(SCI_SUCCESS == state)` layer1_main.c:9897 (0x26a9), text "L1:event fail Act" -
layer 1 waits for event bit 2 on its event group "GL1 EVENT" (0x81C27904) and it is not set in time.
So CREG/CSQ do not change yet; the stack dies at the L1 activation.

## Verified facts (observed on the phone)
- `^SYSCONFIG` is a facade in this build: stock runs with ps mode 5 (byte at [0x81C25D60]+12 == 5, LTE capable).
  `AT^SYSCONFIG?` always answers `17,5,1,2` (0x815092C8 returns 17 because the SIM is the "LTE sim").
  Accepted sets: first parameter 2 or 12 -> OK, but nothing changes (query stays 17,5,1,2; work-mode byte
  [0x81C25D60]+1542 stays 0x13). First parameter 0,1,3,13,14,15,16,17 -> `Error! AT command type mismatch.` ->
  `+CME ERROR: 65536014` (0x3E8000E). 65536014 is therefore NOT "SIM busy": it is stock's generic
  parameter/type error. `AT^SYSCONFIG=?` -> same error ("parameter number mismatch"). (run1, run2, run4)
  The tests I ran: 13/14/15/16/17,0,1,2; 17,5,1,2; 13,1,1,2; 13,0,2,2; 13,3,2,4; 3/1/0,0,1,2: all rejected. 2/12 with any
  of the other three fields tried (acqorder 0,1,5; roam 1,2; domain 0,2,4): OK.
  Why 13 is rejected I did not find (the range table at 0x8848D2A4 lists 2,12,13,14,15,16,17, so the
  rejection is not the plain range check; the handler 0x88432E66 looks like it would accept 13). Not needed.
- `AT+SPTESTMODEM?` -> `+SPTESTMODEM: 6,254,0,19,3,1` at start (also `AT+SPTESTMODE?` prints the same
  format but with 254,254,...). `AT+SPTESTMODEM=?` -> `(0-255),(0-255)`.
- `AT+SPTESTMODEM=10,254` -> OK; query then `0,254,1,19,3,1` (first field 6 -> 0). stock also logs
  nvm_write_sync for NVM types 61/55 (and later "nvm_write_to_flash failue" for 55/61/80, harmless as before).
  `=15,254` -> OK but query `5,254,0,19,3,1` and behaviour is the baseline (NAM assert after 20 s): not GSM only.
  (run5, run7, run8)
- With `=10,254`: stack power-on `later:9000:0x8150B3EE:0` -> L1 activation, then the GL1 assert above,
  at once (the AT at +500 ms is no longer answered). Layer-1 trace lines (MOCORD_TRACE=96) 26 vs 10 in the baseline.
  "line 69 free count" at the end of the log: 65 (run5) vs 83/89 (baseline); the number is not a clear signal.
- The first start-up of run8 died with a known flake (adi_phy.c assert / sdi msg assert); a rerun was fine.

## Code reading (disassembly/decompile; the mapping is inferred, the call chain is verified)
- +SPTESTMODEM set handler: user function at 0x88BFD9C8 (param count check via 0x8151484C, then kernel
  0x81510A5A(modeSim0, modeSim1, sim)). 0x81510A5A stores the modes and calls 0x81507C00(mode, sim), which
  turns a mode number into the per-sim RAT byte through 0x81507A6A(.., rat, ..). In ps mode 5 that function
  writes ctx(sim)+88 = rat ([0x81C3B2D4]/[0x81C3B2D8] are the two sim contexts). Mode 10 (and 15) go to
  `0x81507A6A(0, 0, 0, 255, 255, sim)` = RAT 0 = GSM; modes 11/12/18/19/64 -> RAT 1; 255/20 -> RAT 2;
  1..3 and 0 -> RAT 16 (LTE-ish), 4..9 -> RAT 19. (15 gave a different first field in practice, see above;
  only 10 changed behaviour.)
- RAT values 0/1/2 are below 0x10, and `plm_lte_is_to_be_powerup` (0x814F3900) answers false when ue_prefer_rat < 16
  (ctx+60 of [0x81C3B4C4], derived from 0x81508990) - this is the likely reason LTE power-on is no longer
  requested. Inference: I did not read ue_prefer_rat directly.
- "lte GetWorkMode is 2" (0x80F3915E) still prints (byte +1542 = 19), also in GSM-only mode: it is not the selector.
- Not found: where bit 2 of GL1 EVENT is set. 0x814A6058 (layer1_main.c) sends commands via 0x80EB032E/0x80EB0D8E
  (0x81478EA8, msg ids 2 and 27) and then waits `SCI_GetEvent(grp, 2, option 1, &act, 0x78 ticks)`; when
  [0x81C27862] != 0 it instead waits thread event on thread id 93 with wait -1. Setter not in the decompile
  (no sub_8151AAB8(...,2,...) on that group in the L1 files); probably an ISR/HISR or DSP-ack path.

## Working sequence (as far as it gets)
cd /mnt/data/proj/itel && MOCORD_TRACE=96 LOG=...run.log scripts/with-phone.sh scripts/phone-mocord-run.sh 20000 \
  later:1000:0x80F19004:0:0 'at:3000:AT+SPTESTMODEM=10,254' later:9000:0x8150B3EE:0
Result: GSM L1 activates, GL1 task asserts "L1:event fail Act" within 0.5 s. (SPTESTMODEM must be after the SIM
power-on; before it I did not test. It must be before the stack power-on.)

## What remains / next steps (suggestions)
1. Find the setter of GL1 EVENT bit 2 (activation ack). Look at the L1 message handler for msg id 27/2 queued by
   0x80EB0D8E/0x80EB032E (0x81478EA8) and at what the GSM DSP must answer; check whether the answer comes through
   mailbox line 69 / a line mocord does not forward (docs: stock also registers lines 71 and 93, 93 = the thread id
   used in the other wait variant is a coincidence to check).
2. If it is only the 120-tick timeout being too short under Linux (ticks vs the slow emulated I/O), try a private
   mocord that raises the wait (patch the immediate 0x78 at 0x814A60AC, `movs r0,#0x78`) - NOT tried.
3. As a stop-gap to see what happens next, hook 0x814A6082 (`cbz r0`) to treat the wait as success - NOT tried;
   no private mocord was built, nothing was changed in the repo.
4. Not verified: whether the LTE confirm would still block after L1 works; the mode 10 switch removed the
   NAM assert only because L1 died first. Re-check after fixing item 1.
