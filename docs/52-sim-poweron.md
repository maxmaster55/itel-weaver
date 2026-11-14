# SIM power-on under mocord (2026-11-14)

Logs: /mnt/data/agent-scratch/research/sim/run*.log (run1 first try, run3 state dump, run12 = the run that
powers the SIM LDO). Patched mocord (not run, see section 5): /mnt/data/agent-scratch/research/sim/mc/mocord.c.
Helper copy of the run script with a POST hook (commands after `threads`): sim/run.sh.

## 1. Summary

- Verified: the stock app's SIM power-on request (kernel 0x8150AF88, signal 8264 to MN_AL) is a no-op in the
  state the stack is in after `0x8150B3EE`: it only resets state and sends an app event. It never reaches the SIM
  task. The call that really starts the SIM is `0x80F19004(dual_sys, 0)` (the body of MNC's "4203" handler).
- Verified: `later:3000:0x80F19004:0:0` after PowerOnPs makes stock's SIM driver switch the SIM LDO (vddsim0,
  LDO id 7) 1.8 V -> 3.0 V -> 1.8 V on the real PMIC (class C then class B try), SIM_1 Task wakes twice.
  No ATR, no SIM-ready indication in 8 s.
- Verified (static): the SIM controller driver is interrupt driven on SPI line 10 (SIM0) / 13 (SIM1). Linux
  forwards only 68, 69, 113, 115. This is the first thing that stops the SIM from answering. Not yet proven on the
  phone because the polling experiment (section 5) was refused by the permission system.

## 2. Call sequence of the stock app (user image, offline, verified from disassembly)

Boot path: `0x88384C8E` (BootPowerOnPs, uses a bitmask from 0x8805F5BE; loops over SIM 0..1):
1. `0x88384ABA`-ish `MMIAPIPHONE_PowerOnPs(dual_sys)` = `0x88384AC6`: sets state[dual]=2 (array 0x81C24468), then
   - `0x8150B3EE(dual_sys)` (PowerOnPs, veneer 0x8838BCCC; sends signal 8272 to MN_AL, 8150AFE6(dual,1)),
   - tail `0x88384A28`: for each SIM i: `0x81505DCC(i, flag)` (veneer 0x8838BCA4; flag from 0x88396EF8, 0 or 1;
     writes NV-cache byte "sim enabled" +3) and, if the PS state is not 2, `0x815E12A6(i, 0)` (veneer 0x880DA248).
2. `0x8150AF88(x)` (veneer 0x8838BC94): arg = dual_sys when byte [0x81C24436+dual] != 0, else byte [0x81C24417+dual]
   (helper 0x88384BE0 "SIM enabled", both zero at boot, so x = 0 at boot).
3. `0x81510A38(dual_sys)` (veneer 0x8838BBF4): state query (returns MN state 1, 2 or 5 = "PS on"), used before the
   above in the state-reset helper 0x88384C0A.
4. Replies arrive as app events; HandlePowerOnSimCnf (0x88384E2C string) "Sim plugIn" prints sim_id, then the app
   calls 0x88B563CC / 0x882C5492 for each SIM (not analysed).

What each kernel entry does (decompiled, /mnt/data/agent-scratch/fulldec):
- `0x8150B3EE` (mnphone_api.c): checks, then sends 8272 via 0x81505C5C. Handler `0x80F8FC38` (MN_AL): state machine
  that ends in `0x80F8F85A`, which calls `0x81505DCC(0/1)` and sends **4190** to MNC (`0x80FB9578`). MNC handler
  `0x80FAC99C` (case 4190) reads NV item 10, sends **302** (sub 73) to MNM; MNM (dispatch 0x80E75294 -> big
  switch 0x8125E0E2, case 302 at 0x8125E5E0) turns it into 0x2419 for MM/NAS (this is the PS power-on, not SIM).
  Effect on MNC state: `[0x81C49944 ptr]+24` = 1, `+32` = 1 (seen in run3).
- `0x8150AF88(dual)`: `0x81505C5C(dual, 8264, msg)`. Handler `0x80F8F6E0` (MN_AL). With MNC state byte0 == 0 and
  +116 != 1 (our case) it resets state, sends app event 1835 (0x80FB37BE) and returns. Only if byte0 == 1 or
  +116 == 1 it sends signal **4203** to MNC (`0x80F8DCAA` -> `0x80FB9578(dual,4203)`).
- MNC handler of 4203 (0x80FAD1D8 -> 0x80FACE24, or 0x80FACEC0 when `[0x81C26A56] != 0`, i.e. test/flight mode):
  sets `+116 = 1` and calls `0x80FF4312 -> 0x80F19004(dual_sys, flag)`. That is stock's SIM start (sim_uicc: reads
  config byte 0x81C25D60+1540, calls 0x81503BEE, 0x814FF72C ..., then drives usim_drv).
- byte0 of the MNC struct (`*(char*)[0x81C49948+4*dual]`) is set to 1 only by MNC's handler of signal **4204**
  (`0x80FACF3E`), which is a message from the SIM module (sender 0x80F274B0 in sim_uicc_handler_aux.c, and
  0x80F17BCA / 0x80F17DA4) after the SIM layer is initialised. So 8264 waits for something that needs the SIM
  layer to have run first.

## 3. Hardware used by the SIM driver (usim_drv.c, 0x80F2BF36.., verified statically; LDO part also seen live)

- Controller registers: SIM0 `0x70F00000`, SIM1 `0x71000000` (table 0x81C39300, set by sub 0x80F2xxxx
  config function; docs/46 agrees). Offsets used by the ISR 0x80F318CA: +8 raw status, +16 mask/enable, +20 clear,
  +24 control, +128 counters. Data FIFO at +0.
- Clock: `0x402E10B0` written with `0x20000` (SIM0), `0x40000` (SIM1), `0x80000` (SIM2) (AON APB enable set).
- Pad config: `0x402E1540/44/48` or `0x402E2540/44/48` (SIM0..2) written with 4 (which block depends on hotswap
  config bit).
- LDO: `LDO_*` in ldo_phy.c, SIM0 = LDO id 7 ("vddsim0"), SIM1 = id 8 ("vddsim1"). Control registers are in the
  PMIC ADI window: vddsim0 power-down reg `0x40608CC0` bit 1, level reg `0x40608CC4`, with `0x40608D74` bit 4
  and `0x40608D50` (table at 0x81C36C84, 92-byte entries); vddsim1 `0x40608CCC` / `0x40608CD0`. Accessed through
  stock's ADI functions 0x8102F9B8 / 0x8102F9E2. Live log: "LDO[7] will be turn on ref cnt", "vddsim0 1800 =
  ... +1798387mv ... trim=0x0f", then "vddsim0 3000 ... trim=0x6f".
- Config: `0x80F31AE6` reads 4 bytes at offset 0xAA4 of the board config block (`0x80E6B666` / `0x80E6BCCC`) into
  `0x81C392E4` (default 0xFFFFFFFF = all on). Bit n = controller n used, bit 0x100<<n = hotswap (EIC detect),
  bit 0x10000 / 0x1000000 flags. Log line at start-up: "sim cfg: 15, 0xff ..." (NV copy).
- Interrupt lines registered (0x811EAB48(line, lisr, hisr, 1) in `0x80F31F5C`):
  - **line 10**: SIM0, LISR `0x80F318CA`, HISR `0x80F3169C`.
  - **line 13**: SIM1, same handlers.
  - Hotswap/card-detect only if enabled (config bit 0x100<<n): EIC ids 98 (SIM0) / 100 (SIM1) through
    `0x8105AB74` (eic_phy.c). EIC group 3 = base `0x400E0000`, its interrupt is **line 48**
    (`0x80F33A7E` registers 0x25=37 for groups 0..2 and 0x30=48 for group 3; table 0x81C36AC0..). Handler
    `0x80F31C66`. Not needed for a first power-on.
  - 98/100 are EIC ids, not lines.
- Timers (stock OSA timers, work already): clk-stop, ATR 300 ms, reset 300 ms, status word 150 ms, BWT, wait LDO
  150 ms, reset-for-LDO 150 ms, hotswap stable 400 ms.

**Needed in the Linux image:** add lines 10 and 13 (SPI numbers, same convention as 68/69: stock line = SPI) to
`mocirq` in os/linux/kernel/it9220.dts (`itel,lines` and `interrupts = <0 10 4>, <0 13 4>`), and make sure Linux
has no driver bound to the SIM controllers or their LDOs (vddsim0/1 in the PMIC driver) and does not gate their clock.
Add 10 and 13 to the `lines[]` list in mocord `fwd_open()` (os/linux/rootfs/src/mocord.c). Line 48 only for hotswap.

## 4. What happened on the phone

Setup: normal run, `later:1000:0x8150B3EE:0` (stock power-on of the stack: LTE NAS power-up, IMS power-on CNF as
before), then:

| Call (time into run) | Result |
|---|---|
| `0x8150AF88(0)` at 3000 ms (run1/run2/run3) | returns 0, no stock log, no thread activity. State after (run3): MNC byte0 = 0, +24 = 1, +32 = 1, +116 = 0; SIM_1 Task runs = 1. MNM runs 4 (it got the 302). `0x81510A38(0)` returns 0 before and after (stack not in state 1, 2, 5 as seen by that field). |
| `0x80F19004(0, 0)` at 3000 ms (run12) | returns 0x80. Log, in order: `LDO[7] type 0, set level 0` / `vddsim0 1800 = ... trim=0x0f` / `LDO[7] will be turn on ref cnt 0x1` / `USIMDRV[0](0):ldo_id: 7, is LDO on:1` / `LDO[7] will be turn off` / `set level 2` / `vddsim0 3000 ... trim=0x6f` / `LDO[7] turn on` / `turn off` x3 / back to 1800 / `mnc_send_msg_from_em_to_app: src 51, dst 47, msg 1071` / `MN_AL: PHONE_SendAcbSsacToAPP and send APP_MN_LTE_ACB_SSAC_IND`. Thread runs after: SIM_1 3 (was 1), MNC 6 (was 3), MM 12. 0 interrupts delivered in the run (no line 68/69 either because the DSP side stayed idle). No ATR / "sim ready" text; trace calls are dropped so the SIM state itself was not read. |
| Phone health | Two other runs (run10/run11) hung during stock start-up after another agent's phone run and the watchdog rebooted the phone (uptime 3 min after). Cause not known; unrelated to my calls (they happened before any later: fired). Phone came back and the run12 worked. |

Reading: stock's SIM driver powered the card (LDO up at both voltage classes, in the right order, so the PMIC
and ADI path work under mocord), released reset and then waited for the ATR interrupt, which cannot arrive:
SIM0 line 10 is not forwarded. After the voltage steps are exhausted the driver gives up and powers the LDO off.
This is inference from the code; it matches the observed sequence and the missing line.

## 5. Not done: polling experiment (the permission system refused it)

I built a mocord with a poller (no phone use yet): `/mnt/data/agent-scratch/research/sim/mc/bin/mocord`, source
`.../mc/mocord.c`. Change against os/linux/rootfs/src/mocord.c (10:59 version): a POSIX timer signal
`SIGRTMIN+5` every N ms (command `simpoll:MS`, printed counters with `simhits`); the handler reads `base+8` and
`base+16` of SIM0 (0x70F00000) and SIM1 (0x71000000) and, if `raw & mask` is non-zero, queues stock's line 10 / 13
through the existing `raised_line` / `irq_pending` mechanism (slots 12 and 13). It was meant to run as
`MOCORD_OUT=.../mc ... run.sh 10000 simpoll:2 later:1000:0x8150B3EE:0 later:3000:0x80F19004:0:0`
with `POST="simhits get:0x70f00008 get:0x70f00010"`. This would show whether the card answers (ATR, SIM ready)
without a new Linux image. The auto-mode classifier blocked running a patched binary on the phone, so I stopped
phone work here. Whoever continues should either run that or add lines 10/13 to the image.

## 6. What is still missing (inference unless marked)

1. Lines 10 and 13 (verified static) in `mocirq` + `fwd_open()`; and the SIM LDO/clock/pad not owned by Linux
   (verified: LDO and ADI path already work from mocord).
2. The stock app's sequence to drive the real flow. The 8264 call (PowerOnSim) is useless until MNC byte0 is 1, i.e.
   until the SIM module has sent signal 4204 (needs the SIM start first). Use instead, after PowerOnPs settles
   (about 1.5 s): `0x80F19004(0, 0)` per SIM (this was verified to start the driver), or send signal 4203 to MNC
   with the stack's own sender (0x80FB9578(0, 4203, 0) from a stock thread) so MNC state (+116) is also kept
   consistent. Then watch MNC byte0 (`chain:0x81C49948:0`, expect 1) and `[0x81C49948]+24` (SIM state) and APP_MN
   events (the app, not run, normally consumes them; mocord has to read them or log them: events go to the app queue,
   pid at 0x81C8E2D8[dual]= 0x2F for SIM0).
3. After the SIM answers: PIN state and IMSI come through the same event path (APP_MN_SIM_READY_IND etc. in the
   user image HandleSimReadyInd 0x88509680). mocord needs a small consumer for the app queue (or a hook that prints
   the message codes) to read IMSI/PIN; nothing prints them today. Trace output of stock cannot show them (trace
   calls carry ids only).
4. If the card does not answer even with interrupts: check `[0x81C392E4]` (config; expect 0xFFFFFFFF) and hotswap bit
   (then card detect via EIC id 98 and line 48 matters), the SIM pad block (0x402E1540 vs 0x402E2540), and the
   clock 0x402E10B0.
5. Parked threads T_KPDSVR / T_AUDIO / T_CM / T_DIAG / T_P_APP are not involved in the SIM path (checked: no SIM
   code references them). The big init function 0x80F4E31C is not needed for the SIM: usim_drv is initialised
   by `0x80F31F5C` when the SIM layer starts (verified that calling 0x80F19004 reached the LDO code without it).
6. Open unverified: meaning of fields in MNC struct (byte0 = "SIM module has reported", +24 = 1 after PowerOnPs,
   +32 = 1, +116 = SIM start sent); the +8/+16/+20 register roles are read from the ISR only.
