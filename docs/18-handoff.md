# Latest handoff — 2026-11-14 (late night), RT kernel + wasm apps, image 57c74343 awaiting flash (supersedes c7af0b2d/0803cd4c: app services + LTE hand-off snapshot)

- **Image c7af0b2d** (`/mnt/data/agent-scratch/linux/user-linux-c7af0b2d.bin`, sha256
  c7af0b2d581eefca35ebab639f5132fe1d5294cd56a477c0fe09afcda479c181), alert sounded, NOT yet
  flashed. PREEMPT_RT kernel (v6.12 + 6.12.8-rt7, `scripts/linux-rt-tree.sh`, HZ 250), mocirq
  IRQ thread at FIFO 80, raw LCD lock, ADI with preemption off; USB modes (`usbmode`); LCD
  shadow buffer + wake-on-dirty + FBIO_WAITFORVSYNC; wtui runs wasm apps itself (wasmi +
  weaver-rt, vendored); old `/bin/weaveros` removed.
- **Modem drops:** `dsp assert 0x1c20` (GSM DSP deadline) recurred, partly from the LTE agent's
  tests (stopped), but also without them. Two fixes: the RT kernel (above) and mocord now
  locks its own code and the touched part of user.bin (both file-backed from the SD card),
  installed on the card (`mocord` 3d55c587, `.bak` kept). After the flash, watch
  `grep stopped /tmp/phoned.log` for asserts over 30+ min.
- **Memory:** stock's pool region 0x826B7000..0x83FE0000 is 25 MB, almost all touched (a
  free-list pointer in every page); it sits in zram (fast). MemAvailable ~3-6 MB.
- **LTE snapshot (image 57c74343):** the launcher copies the LTE power/clock registers,
  0x80467E00..FFF and 0xE400.. to 0x83FFF000 at hand-off (reads only). After boot:
  `scripts/with-phone.sh python3 scripts/lte-snapshot.py --live` shows hand-off vs Linux values.
- **LTE:** PMU 0xC0 is read-only status (closed); the DSP still writes nothing. Next: a
  control run to see whether any 0xE400 ring bytes are LTE's (docs/55).
- Wasm app host: `os/linux/tui/src/wasm.rs`; services the old host had (Wi-Fi, BT, media,
  agent, power/USB status) are stubs returning 0. Bundled apps: os/linux/wapps.

# Latest handoff — 2026-11-14 (late night), CALLS AND MOBILE DATA WORK on image 1bad9998

- **Image 1bad9998 is flashed** (zram, TUN, line 93). Its init's `swapon -p` failed (busybox has
  no -p); fixed in bcd53c8 (next image). Until then, after boot: `swapon /dev/zram0; swapon
  /sdcard/.weaveros/swap` (zram first = higher priority).
- **Data:** `EXTRA=tun:1` session (mocord `tun:1`), then `scripts/phone-gprs-data.sh`: attach,
  stock helper `0x815E01F8(0, apn, 0)` (defines + activates context 1), address/DNS from stock's
  tcpip record 0x81E70BEC, mdm0 up, default route. Result: ping 8.8.8.8 4/4 (265-765 ms),
  nslookup and `wget http://example.com` work.
- **Attach fix:** the SIM-ready replay set MNC's app-present byte 0x81C26A56; while set, the SIM
  layer's GMM auth entry 0x80F177E0 fails every PS authentication (signal 0x244A). The attach
  script now restores it; attach succeeds every time.
- **ATC quirks:** AT+CGACT=1,<cid> becomes MN_GPRS_PDP_DEACTIVATE_REQ; cid 1 and 11 rejected by
  the parameter check (sub_88B4112C, "AT command type mismatch"); the AT side never shows the
  address. Hence the direct calls.
- **Stability:** mocord now runs stock at SCHED_FIFO 50 (`MOCORD_RT`, 0 = off). Before that the
  DSP deadline assert (`dsp assert 0x1c20`, dspintisr.c:0x24b) hit under load even with zram
  (logging, a 39 MB /proc/pid/mem read). Also don't run MOCORD_TRACE=92 unlimited (100% CPU).
- **Call 5** (AUDIO=1, test number, alert first): dialled, alerting, connected at 8 s, held 30 s,
  ATH, "normal clearing", no assert. Voice opened with `!call:0x8174EA48:0` at alerting.
  **Owner answered: voice was good.** Log: 1528 downlink / 1527 uplink speech frames through
  stock's voice processing (Handset, volume 4), main mic + line out, 8 kHz.

# Latest handoff — 2026-11-14 (night), GPRS attached once; PDP context defined on cid 2

- **GPRS attach worked once** without a flash (+CGATT: 1, CGREG 2,1 on cell 8BF5, ARFCN 70):
  mocord polls the GEA cipher engine on the tick (857c7e3), and the attach script replays MNC's
  SIM-init handler so the AT side reports +CPIN: READY. Not reliable: later runs camped on ARFCN
  878 (cell 8C76), where GMM auth runs but LLC ciphering never starts and T3310 keeps expiring.
- **CGDCONT:** cid 1 (stock's IPV4V6 default) and cid 11 (IMS) are rejected by the ATC
  parameter check (sub_88B4112C in user, code 3 "AT command type mismatch", found by logging
  the caller of stock's Error printf). Use **cid 2**: `AT+CGDCONT=2,"IP","internet.vodafone.net"`
  gives OK, then `AT+CGACT=1,2` (answers ^CEND ...,29 "PDP deactive" while not attached).
- **Sessions die** to `dsp assert 0x1c20` (stock pages in the SD swap file) and once to an ADI
  read assert in "NVM Idle task" (adi_phy.c, likely a race with Linux's PMIC driver). Testing
  `swapoff -a` before start: DON'T. Mocord plus stock don't fit in 42 MB without swap, and the phone
  hung off USB (the watchdog didn't recover it; it needed a power-cycle). Flash 1bad9998 (zram).
- IDA: headless analysed DB /mnt/data/agent-scratch/ida-work/fresh/user.elf.i64 (bin/q). The ida
  MCP needs `/mcp` reconnect (uv path fixed in .mcp.json).

# Latest handoff — 2026-11-14 (late), GPRS goes over the air, image 1bad9998 awaiting flash

- **Image 1bad9998** (`/mnt/data/agent-scratch/linux-blockb/user-linux-1bad9998.bin`, sha256
  1bad99980c70ad75cfeb18774e3f988992830fedf087822540c4959d77fff9f9), alert sounded, NOT yet
  flashed: CONFIG_TUN, zram swap first (init; card swap file as overflow), interrupt line 93
  (GPRS LLC GEA cipher engine 0x21C00000) in the mocirq node and claimed by mocord, wtui as
  the default screen UI (`ui=gui` for the old GUI; `touch /tmp/wtui.off; killall wtui` frees
  the screen and mocord's single AT client slot), TZ=EET-2.
- **Why zram:** during a session 12.9 MB of stock's pools/thread stacks (826b7000-83fe0000)
  sat in the SD-card swap file; a cold page touched in a layer-1/audio path is a slow SD read,
  past the GSM DSP's 4.6 ms deadline (call 4 died with `dsp assert 0x1c20` right when the
  voice path opened). Not enough RAM to mlock it all (7 MB available).
- **GPRS:** `scripts/phone-gprs-attach.sh` forces GMM's local gates (comments in the script:
  config byte `[[0x81C3B374]+12]`, GMM PS-available/sub-state, RAT field). With them the attach
  goes out: PACKET_CHAN_REQ, TBF, PACKET_TRANSFER, Authentication & Ciphering Request/Response
  (traces MOCORD_TRACE=48,92). Then ciphered (GEA3) downlink frames fail: the cipher engine's
  completion interrupt 93 was never forwarded (research/gprs/stall.md). Next: flash 1bad9998,
  run `scripts/phone-gprs-attach.sh`, then `AT+CGDCONT=1,"IP","internet.vodafone.net"`,
  `AT+CGACT=1,1`, mocord `tun:1`. Root cause of the gates (first cell info sent while the SIM is
  still busy) is a workaround only.
- **LTE:** mailbox core-3 slot fixed (i=2, 0x82665324; was the unused i=1 slot). LTE DSP still
  silent (no memory writes). research/lte/power.md: no Linux-side gating found; next is a
  read-only PMU 0xC0/AON 0x244 snapshot diff around the LTE power-on, then a stock-call-only
  LTE release test.
- **Calls:** ATD works; audio path opens with AUDIO=1 (PROD_InitProdParam + audio init). Call 4
  died at the DSP deadline (see zram). Retest on 1bad9998 (alert first, test number only).
- **wtui** checked on the phone from RAM: home screen draws correctly at 240x320.

# Latest handoff — 2026-11-14 (evening), DSP crash fixed, SIM ready, attach blocked in GMM

- **DSP assert fixed (4/4 starts clean):** the GSM DSP's own assert (`dspintisr.c:0x24B`,
  `dsp assert 0x1c20,...`) followed ~27 major page faults right after stack power-on (RAM:
  mocord needs ~35 MB of 43). mocord now mlock2(ONFAULT)s CODE_VA..DATA_HI (e347682);
  mlockall OOM-kills it. Owner allows stopping the WeaverOS GUI during modem tests.
- **Live commands** on the AT socket: `scripts/phone-at.py '!call:ADDR:A..' '!get:A' '!set:A:V'`.
- **SIM ready reaches the AT layer:** set MNC field `[[0x81C49948]+0x74]=1` before
  `0x80F19004(0,0)` -> `+CPIN: READY`, IMSI readable (start with `SIM_AT=0 PS_AT=0`, then
  the live calls, then `!call:0x8150B3EE:0`). IMEI in NV is valid.
- **GPRS attach:** `!call:0x8150A118:0:0` reaches GMM (MM msg 0x2410, handler 0x817B217C) but
  GMM is in main state `[gmm+2144]=5`, sub-state `[gmm+2148]=7` (gmm=[0x81C49E40]) and
  0x81816F48 refuses (case 7). PS enabled (+2229=1), IMSI cached, cell-PS byte 1. Next: what
  moves sub-state 7 on (agent researching; suspect missing RR/GRR "GPRS cell" indication / SI13).
  Research: /mnt/data/agent-scratch/research/gprs/.
- **Calls:** `AUDIO=1 scripts/phone-mocord-serve.sh start` runs stock audio init (user 0x88B738C5)
  and un-parks T_AUDIO; starts and registers cleanly. Plan: /mnt/data/agent-scratch/research/calls/report.md.

# Latest handoff — 2026-11-14, LTE clean reload tested

- Readback retains the tested IRAM clock-initializer bits; E4DC bit 0 is a
  stock sleep veto, not LTE-ready. Missing NV type 55 expects 72 bytes in
  0x80F37B60; downstream effects remain to trace. Details in docs/55 §0.

- Phone recovered after owner reconnected it; setup diagnostic passed.
  Verified CPU-awake LTE test still produced no VERSION (docs/55 §0).
  Temporary busy-loop worker killed; phone responsive. Continue LTE hardware
  investigation, with no probe of CM4 vectors until setup/run markers are clear.

- Fixed assert formatter hook 0x815224AC: IDA shows `fmt, ...` returning
  buffer 0x81C90751, whereas the old hook cleared its first argument as if
  it were sprintf's destination. Hook now formats into stock's buffer;
  asserts print the detail string. QEMU proved original format unchanged,
  correct return pointer and `LTE diag 2a 7` detail. Build 1cbded79b192b8f5…
  deployed; one phone run reached LTE's original VERSION wait.

- mocord now logs NV-load, hook-installation and ready stages, plus a marker
  before `get`/`pr` accesses, to distinguish setup stalls from probe failures.
  Built `af54433ef2514bc9…`; fake-memory QEMU run reached all stages and read
  both a DSP RAM word and a physical register alias. Not deployed to phone.
  Existing build warnings in mocord_trace.h and hook-name truncation remain.

- Offline IDA work identified the IRAM clock initialization behind
  0x813EF180; disassembly and candidate comparison registers in docs/55 §0.
  This is a lead, not a verified LTE fix. Phone still offline at last check.

- **Phone currently unresponsive:** planned CM4 probe timed out during mocord
  setup, before its hook-installation marker. There is no evidence that the
  CM4 read executed; earlier causal attribution was premature (docs/55 §0).
  Watchdog request did not restore networking. Battery reinsertion requested;
  check setup/storage before further probes. Argon High research still running.

- Fresh Linux boot + clean LTE firmware + cleared shared handshake word also
  failed to elicit VERSION (`lte-clean/fresh-zero.log`), with no GSM assert.
  Opus hit quota; Antigravity Argon High research was started. No LTE success.

- Follow-up: post-start queue is empty; adding stock's missing power-domain
  initializer did not fix LTE. Details and logs in docs/55 §0. IDA database
  `/mnt/data/agent-scratch/net-re/k/phonek.i64` opened through IDA MCP.
  Antigravity CLI read-only investigation runs with Opus 5.5 High; collect
  its findings before choosing another register experiment.

- User asked to prioritize 4G. A clean reload of the phone's LTE DSP image
  with boot disabled and reset held did not make the DSP version response
  arrive; LCONTROL remained waiting. Details and limitations in docs/55 §0;
  log `/mnt/data/agent-scratch/lte-clean/run.log`. Phone reachable. No flash.
- Next investigate stock boot-time clock/power state and CM4 dependency, and
  capture post-start LTE queue and shared-word state. LTE is not working.

# Latest handoff — 2026-11-14, REGISTERED on the GSM network under Linux

- `scripts/with-phone.sh scripts/phone-mocord-serve.sh start`, wait 30 s, then
  `scripts/phone-at.py 'AT+CREG?' 'AT+COPS?' 'AT+CSQ'` -> `+CREG: 2,1,...`,
  `+COPS: 0,2,"60202",3`, `+CSQ: 24,5` (image 5151593f, reproduced twice).
  Fix that made it work: docs/56 (mailbox HAL state + DoIdleOnPage timer, now
  in both run scripts as $MBOXHAL). GSM-only mode by default (docs/53).
- **Next 1, data:** `AT+CGATT=1` answers OK but `+CGATT?` stays 0 and
  `+CGREG: 2,0`; `AT+CGDCONT=2,"IP","internet.vodafone.net"` OK;
  `AT+CGACT=1,2` -> `^CEND: 2,,29,16,2`, no address. So GPRS attach does not
  complete yet: find why (GMM/GRR/GRLC traces, line 93 = GPRS LLC cipher
  engine is not forwarded, docs/55). Data bridge is coded in mocord
  (`tun:CID`, interface mdm0, docs/54) and needs the kernel with CONFIG_TUN:
  image `/mnt/data/agent-scratch/linux-blockb/user-linux-fc0886a6.bin`
  (sha256 fc0886a69faf8c7ba29655422caca4f7b4d7a402fe66c9bc2c1dcb02e2e02413),
  built, checks pass, NOT flashed, alert not yet sounded
  (`scripts/alert-flash.sh`). Consider adding line 93 to the mocirq node
  before asking for the flash.
- **Next 2, calls:** ATD/ATA through the AT channel; only to the test number
  and only when the owner expects it. Audio: T_AUDIO is parked; plan in docs/54.
- `AT+CPIN?` still answers CME ERROR 14 although the SIM is read and the
  phone registers. About 1 run in 6 hangs in start-up (watchdog reboots).

# Latest handoff — 2026-11-14, GSM layer 1 activates but the DSP's answers are never read

- Tools: `scripts/phone-mocord-serve.sh start|log|stop` + `scripts/phone-at.py`
  (live AT session), `scripts/phone-mocord-run.sh` (timed runs; env
  `MOCORD_TRACE=96,24` traces, `MOCORD_WHERE=1` thread positions),
  `scripts/alert-flash.sh` (loud alert when the owner must flash). Reports:
  docs/49..55.
- GSM-only mode: `at:3000:AT+SPTESTMODEM=10,254` after the SIM power-on and
  before `later:MS:0x8150B3EE:0` (docs/53). Then GRR activates GSM layer 1
  ("s_is_layer1_active is changed from 0 to 1!") and "GLAYER1 Task" asserts
  "L1:event fail Act" (layer1_main.c:9897, 0x814A6058): it sent DSP commands
  2 and 27 and waited (120 ticks) for event bit 2 of "GL1 EVENT".
- Cause found: event bit 2 is set by the DSP response handler 0x8117F9F6 on
  response type 0 / 0xE00. The DSP does answer (after the assert: response
  queue in = 7, out = 0; frame queue 9/9), but nobody reads the answers:
  the mailbox LISR runs (trace 0xFE10BB core 2) and the per-core callback
  returns 0 (trace 0xFE10FF) because layer 1's core-2 mailbox callback is
  unregistered. Start-up's `0x80F79E3A` always takes the "inactive" branch
  (`0x81506C24()` is a constant 1) and calls `0x80FDF5F2` (unregister, mode
  word 0x81ECD9BC = 2). Re-registration is `0x80FDF5B6` (frame ISR
  0x80FDE2CE) inside `0x80F79C62` / `0x80F79C1C`, reached from the L1C
  dual-mode handler `0x80FDF9AC` (message types 10/12/14, from 0x80F790D0,
  the "L1C Task" config handler). Under mocord "L1C Task" never runs (runs
  1) and no trace of 0x80FDF9AC appears (module 24). Calling 0x80F79C62
  directly asserts in L1c_ShareMemoryProc.c:1766 (state not prepared).
- Open question: in GSM-only operation on this firmware, who is supposed to
  send the L1C config that re-registers the frame ISR (which task, which
  message), or which other path registers the core-2 callback. Traces seen
  at activation: `L1c_Export.c | 20` then `| 19` (id 0x1800074).
- LTE (docs/55): the LTE DSP never answers after stock releases it; cause
  unknown; GSM first.

# Latest handoff — 2026-11-14, SIM read under Linux; LTE power-on confirm is the next blocker

- Phone: image **5151593f** (owner flashed; lines 10/13 forwarded). Everything
  through `scripts/with-phone.sh scripts/phone-mocord-run.sh MS ...`.
- **SIM works:** `later:1000:0x80F19004:0:0` powers the SIM (vddsim0 stays
  1.8 V), line 10 fires several hundred times, stock logs
  `Merge SIM delta nv: card:0 mcc:602 mnc:2` (the SIM's home network).
  Needed two stubs: freq_hal.c set/restore ARM clock (0x812DA8AC, 0x812DAAFA).
- **Do not call 0x8150AF88** after that: it power-cycles the SIM (CPIN then
  says "not inserted", CME ERROR 10). 0x81505DCC and 0x815E12A6 return 0 and
  show no effect.
- After `later:5000:0x8150B3EE:0` (stack power-on): GSM layer-1 traces appear
  (`MOCORD_TRACE=96`: layer1_main.c, mphhandle.c), SIM files are read, IMS
  confirms, then about 20 s later stock asserts in "MM Task":
  `NAM_IND_AS_AL_powerOn_Confirm failure` (nam.c:14331). The LTE access
  stratum never confirms power-on: the LTE DSP path is not served under
  Linux (stock also registers lines 71 and 93, not forwarded; LTE DSP image
  and its mailbox core unverified).
- `AT^SYSCONFIG?` -> `17,5,1,2`; `AT^SYSCONFIG=13,3,2,4` (GSM only) ->
  CME ERROR 65536014. `AT+CPIN?` stays CME ERROR 14, `AT+CREG?` 2,0.
- Next: (1) get the stack into GSM-only mode before power-on (find the
  accepted ^SYSCONFIG / +SPTESTMODEM form or the work-mode NV/API:
  "lte GetWorkMode is 2", `MNPHONE_GetWorkMode` near 0x80F3949E), or
  (2) serve the LTE side: forward lines 71 and 93, check the LTE DSP image
  in RAM (0x80468000) and its mailbox. Then expect RR to activate GSM layer 1
  (frame ISR 0x80FDE2CE installed, mailbox line 69 counting up).
- Unknown start-up hangs: about 1 run in 6 freezes during start-up and the
  watchdog reboots the phone.

# Latest handoff — 2026-11-14, image 5151593f built (SIM interrupt lines)

- SIM finding (docs/52): stock's SIM driver starts with
  `later:1000:0x8150B3EE:0 later:3000:0x80F19004:0:0` and switches vddsim0
  1.8 V / 3.0 V / 1.8 V, but the card's answer comes by SIM controller
  interrupts 10 (slot 1) and 13 (slot 2), which Linux did not forward.
- **Built, not flashed:** `/mnt/data/agent-scratch/linux-blockb/user-linux-5151593f.bin`
  (sha256 5151593f89712a5f21e8c6477c39cb8f9977dc00e65eb837bcd63994725cdc25):
  e8c24538 plus lines 10 and 13 in the mocirq node. Launch emu ALL PASS,
  loader 9 PASS, dual-boot 8/8. mocord already claims 10 and 13.
- After the flash: `scripts/with-phone.sh scripts/phone-mocord-run.sh 15000
  later:1000:0x8150B3EE:0 later:3000:0x80F19004:0:0 at:8000:AT+CPIN?
  at:10000:AT+CREG? at:12000:AT+CSQ`; expect lines 10/13 to count and
  +CPIN to change. An agent's SIM-polling mocord was refused by the
  permission system; do not run it.

# Latest handoff — 2026-11-14, AT commands work against stock's stack under Linux

- Read docs/48 (how stock runs in mocord), docs/50 (control interface), docs/51
  (modem timers), docs/49 (trace decoding). Owner: get calls and internet
  working; Sonnet agents allowed, phone only through `scripts/with-phone.sh`
  (agent rules: `/mnt/data/agent-scratch/research/README.md`).
- Phone: image e8c24538 (48 MB RAM, /dev/mocirq, swap, watchdog). One command
  runs everything: `scripts/with-phone.sh scripts/phone-mocord-run.sh MS
  [at:MS:AT+CMD] [later:MS:ADDR:ARGS]` (stock's normal start-up 0x80F33EF2,
  109 threads, AT task). Build first: `scripts/build-mocord.sh`.
- Works: `AT` -> OK, `AT+CGMR` -> stock version, `AT+CFUN?` -> 1,
  `AT+CFUN=1` -> OK, `AT+CREG?` -> 2,0, `AT+CSQ` -> 0,99, `AT+SFUN=?` -> (0-5).
  Not yet: `AT+CPIN?` -> CME ERROR 14 (SIM busy), `AT+SFUN=2/4` -> CME ERROR 3.
- Blocker now: the SIM is not powered on / read, so no network search and
  GSM layer 1 is not activated (its frame ISR is installed only on
  activation, docs/51). A Sonnet agent is on the SIM power-on
  (`/mnt/data/agent-scratch/research/sim-poweron.md` when done).
- Keep lines 113/115 claimed but never serviced or unmasked (unmasking 113
  froze the phone; mocord holds them). Stale mailbox messages are dropped
  before the mailbox line is taken.

# Latest handoff — 2026-11-14, stock's modem start-up runs on the phone; image e8c24538 built

- Read docs/48 first. Owner: "do whatever you want, get calls and internet".
- **On the phone (image 0cd64906 + swap):** stock's whole modem start-up
  list ran in mocord with real hardware, no assert, no freeze:
  `native:alloc native:sci_alloc native:free call:0x810105A4 txinit
  call:0x8151A9AA call:0x80F473F8 call:0x80F2B98C call:0x815A392C
  call:0x80feddd8 set:0x81c3d43c:2 call:0x8104B65E call:0x815A3B9A:0
  call:0x8154400E call:0x8105DC5A acall:0x813EF820 call:0x80FB241E
  call:0x811F5C3A`. Not run yet: the threads (`txrun`), because they use the
  mailbox and need the interrupt lines.
- **Swap:** 64 MB file `/sdcard/.weaveros/swap` (made 2026-11-14, on). Stock's
  pools need about 25 MB; without swap mocord is killed (OOM).
- **Built, not flashed:** `/mnt/data/agent-scratch/linux-blockb/user-linux-e8c24538.bin`
  (sha256 e8c24538044f9c545de1d7ce95592ee2be093f7661c6e378d98c2915f96d308c):
  0cd64906 plus `/dev/mocirq` (lines 68, 69, 113, 115), gsmdsp taking the
  mailbox lines at open, Linux RAM 0x81000000..0x83fe0000 (48 MB instead of
  22; a 20 s checksum watch showed no writer in the added range), swapon at
  boot. Launch emu ALL PASS, loader 9 PASS, dual-boot 8/8. Supersedes
  32448001. The irqfwd driver and the bigger RAM have never run.
- After the flash: `free`, `cat /sys/devices/platform/mocirq/lines`; push
  mocord + hooks.txt to /tmp (user.bin is on the card); gsmdspd `close`;
  then the list above + `call:0x815252C2` (stock's mailbox init) + `irqfwd`
  + stock's DSP start + `txrun:MS`, watchdog armed, live output.

# Latest handoff — 2026-11-14, stock's scheduler runs in mocord; irqfwd image built

- Owner: "do whatever you want, just get the phone working: calls and
  internet". Plan and facts: **docs/48** (read it first), docs/47 §9.
- Done: mocord runs stock's ThreadX scheduler (`txinit`, `txrun:MS`,
  `txtest`; PC and phone), stock's own allocators and SCI/OSA init natively
  (`native:alloc native:sci_alloc native:free call:0x810105A4 txinit
  call:0x8151A9AA call:0x80F473F8 ...`). Build: `scripts/build-mocord.sh`;
  PC runs: `qemu-arm -B 0x100000000 OUT/bin/mocord --fake OUT/fakemem -d OUT CMD...`
  in `.#kernel`.
- Built, **not flashed**: `/mnt/data/agent-scratch/linux-blockb/user-linux-32448001.bin`
  (sha256 324480014122876bbaa72f6e8cdc73935cf7df74a778b3d303f049d9b1ab96e1):
  image 0cd64906 plus `/dev/mocirq` (ums9117-irqfwd.c: lines 68, 69, 113,
  115 to mocord) and gsmdsp taking the mailbox lines at open. Launch emu ALL
  PASS, loader 9 PASS, dual-boot 8/8, driver check 29/29. The irqfwd driver
  has never run.
- Next, in order: (1) owner flashes 32448001; `cat /sys/devices/platform/mocirq/lines`.
  (2) On the phone: gsmdspd `close` (frees the mailbox lines), then mocord:
  stock init list from docs/48 with real hardware, `call:0x815252C2`
  (mailbox), `irqfwd`, stock's own DSP start, `txrun`. Watchdog armed.
  (3) Map stock's user image (`dump/backup-20261106-093440/user.bin`,
  RAM `0x88000200` up): `0x813EF820` in the init list jumps into it
  (`0x88A575F1`). (4) An ARM-mode `call`. (5) Then follow what the tasks
  assert on.
- Phone now: image 0cd64906, mocord and hooks.txt pushed to /tmp (lost on
  reboot), SD FAT damaged (read-only after the first delete).

# Latest handoff — 2026-11-14, GSM DSP boots fully under Linux

- Phone runs Linux image **0cd64906** (owner flashed it). Watchdog proven
  (starve test: back in 23 s). `echo 10 > /sys/devices/platform/40600000.pmic/watchdog`
  before risky tests.
- `scripts/phone-mocord-driverstart.sh` now boots the GSM DSP completely:
  both markers, run word 0x5a5a, version string, two responses (0x4d, 0x72),
  no freeze (docs/47 §9). Needs mocord + hooks.txt in /tmp first (see below).
- Next: feed frame instructions = run stock layer 1 for real: interrupt
  forwarding to mocord (SPI 68/69/113/115) and stock's ThreadX scheduler.
- Note: this image's kernel is 6.12.0 (default LINUX_SRC ../linux), the
  previous flashed one was 6.12.16; it boots and USB/PMIC/SD work.

# Latest handoff — 2026-11-14 late night (watchdog + ready-word image built)

- Owner agreed to the docs/47 route (stock modem code inside Linux) and said
  "ok start" to: one new Linux image with the DSP ready-word fix and a freeze
  watchdog, flashed once by the owner.
- Built: `/mnt/data/agent-scratch/linux-blockb/user-linux-0cd64906.bin`
  (sha256 0cd64906166bbc4497807fc600c34a9d5d54f37515276b9695e80caf123f69c5).
  Contains: ready-word fix 006b7cc, block B clear 8f70e4d, gsmdspd's
  0xE0020000 refusal, PMIC freeze watchdog (docs/47 §8). Launch emu ALL
  PASS, loader emu 9 PASS, dual-boot 8/8, gsmdsp_driver_check 29/29.
  **Not flashed.** Owner flashes with `scripts/userimg-write.sh`.
- After the flash: (1) `echo 8 > /sys/devices/platform/40600000.pmic/watchdog`,
  then `echo 1 > .../watchdog_starve`: the phone must restart by itself and
  come back on 192.168.7.2 in about 25 s. (2) `scripts/phone-mocord-driverstart.sh`
  with the watchdog armed: expect marker 2 (0x87654321 at ram 0x20054) from
  the driver's own start, then probably the known freeze and an automatic
  restart. (3) Work on the freeze (sleep vote suspect).
- mocord lives in /tmp after each boot (push `/mnt/data/agent-scratch/mocord/bin/mocord`
  and hooks.txt, bind-mount hooks.txt): the SD card's FAT is damaged.

# Latest handoff — 2026-11-14 night (mocord: stock modem code running inside Linux)

- Owner goal: "get the mocor driver ready to use and make internet working",
  Linux only (never the hosted image). Route: docs/47, run stock MOCOR's
  modem code inside Linux at stock's own addresses (`mocord`).
- `os/linux/rootfs/src/mocord.c` + `src/re/mocord_prep.py` (files for
  /sdcard/.weaveros/mocord/), pushed with `scripts/phone-push.py`, run with
  `scripts/phone-sh.py`. Build and PC-test commands: docs/47 §7.
- On the phone (Linux image 5bdc8bd2): stock radio power-on 0x8106469a and
  all 22 steps of stock layer-1 init 0x8104b65e run natively (about 7,600
  modem register accesses emulated, no freeze). Step lists:
  `src/re/data/mocord-l1init.cmd`, `src/re/data/mocord-gsml1.cmd`.
- The next run (layer-1 init + stock mailbox init 0x815252c2 + GSM l1_init
  steps with stock DSP start 0x8119941e and calibration 0x810eeb6c) FROZE the
  phone. Every call returned; the freeze came a few ms after stock's DSP
  start (docs/47 §7).
- **DSP stall root cause found and confirmed on the phone (docs/47 §7.1 to
  7.3):** the Linux driver set the ready word 0x801b8000 to 1 before a cold
  start; the DSP then answers 2 and waits. With stock's layer-1 init run by
  mocord and the word left at 0, the DSP writes marker 2 (0x87654321) and
  boots on. Driver fix 006b7cc (29/29), not in any flashed image yet.
- **Open blocker:** the phone freezes 1 to 5 ms after that full DSP boot
  (3 of 3). Suspect: sleep vote with no AP-awake vote. Untested.
- The SD card's FAT is damaged (a freeze during a write): the kernel turns
  it read-only on the first delete. mocord and hooks.txt are run from /tmp
  (hooks.txt bind-mounted over the old copy). Needs fsck.
- Owner asked for a watchdog / self-update so freezes need no manual reset,
  and agreed to discuss the docs/47 route as the main plan (issue list given
  in chat). Phone runs Linux image 5bdc8bd2.

# Latest handoff — 2026-11-14 evening (MOCOR route: hosted image rebuilt and checked)

- Owner goal: "get the mocor driver ready to use and make internet working".
  The Linux GSM DSP is still stuck (docs/46 §14–14.3). The route that uses
  MOCOR's own modem stack is the hosted build (WeaverOS on the stock
  kernel): mobile data through the stock PDP manager and HTTP client
  (docs/35), calls through the stock call app (docs/43).
- Rebuilt from this branch (includes the 2026-11-13 clock-gate fix 294fc9c
  for the 2026-11-11 crash): `/mnt/data/agent-scratch/weaveros-userimg-host/user-host-48863f57.bin`
  (sha256 48863f57…). Offline checks on this exact image: `userimg_net_emu.py`
  33 ok / 0 problems, `userimg_calls_emu.py` 18/18, `calls_emu.py` 26/26,
  `fw_map_check.py --userimg` 153 entries 0 problems,
  `userimg_align_check.py --own-lcd --no-mem-hook` no unaligned access.
  Not run: `usbdbg_emu.py` (needs clang, not in the kernel shell).
- Not flashed. Owner test: write it, then Settings > Internet (link on,
  http test, https test), then a call to the test number (docs/43 list).
  If it crashes, note when and whether the cable was in (docs/38).
- Note: run the emulators without `python3 -I` inside `nix develop .#kernel`
  (-I hides the shell's unicorn); `userimg_calls_emu.py` takes only the image;
  `userimg_align_check.py` needs `--image`.
- Linux driver: `gd_hw_clear_shared` now zeroes 0xB0AC bytes of DSP block B
  before start, as stock's l1c_clear_td2 does (`gsmdsp_driver_check.py`
  29/29). Linux image with it (and gsmdspd's 0xE0020000 refusal):
  `/mnt/data/agent-scratch/linux-blockb/user-linux-0a27ed30.bin` (sha256
  0a27ed30…), launch emu ALL PASS, dual-boot 8/8. Not flashed yet.
- Owner rule 2026-11-14: Linux only. The hosted image 48863f57 was flashed
  and hung after the WeaverOS screen; do not offer the hosted route again. The phone was
  frozen by a 0xE0020000 read and is off USB; it needs a battery pull.

# Latest handoff — 2026-11-14 later (GSM DSP: other projects, 3 suspects ruled out)

- Owner: continue RE on calls/driver/LTE, look at similar online projects.
- docs/46 §14: ruio-f286 / f286-bringup (same SoC, Linux, their LTE DSP
  stalls like our GSM DSP), Nokia-2660-Emulator (fakes the DSP; GPTA
  `0xE0020000`, RF SPI `0x40070000`). Ruled out: ECC-corrupted image (PAC
  identical), clock/power/INTC enables (all as stock), `0xFF` tail
  (zeroed, still no progress). Next: stock-order table download, mode
  `0xAA`, PMU `0x0CC` bit 1, GPTA; a stock-side trace is the reliable way.
- phone-dsp.py: port numbers now hex like gsmdspd.

# Latest handoff — 2026-11-14 (fastest calls + internet: dual boot built)

- Owner: "find out how to get internet and calls working fast", "add any
  missing thing to it".
- Fastest working calls, SMS and mobile data = the stock phone. Fastest
  Linux internet = USB cable sharing (works, docs/40). The missing piece was
  that the Linux image had no way back to the stock phone: the dual-boot key
  (docs/43 route B) existed but was off. It is now on by default in
  `scripts/build-linux.sh` (`STOCK_KEY=0x30`, `LAUNCHER_ONLY=1` relinks only
  the launcher).
- Image: `/mnt/data/agent-scratch/linux-dualboot/user-linux-8f7d0e5f.bin`,
  same Linux as the flashed 5bdc8bd2. Checks pass (dual-boot 8/8, launcher
  hand-off). Not flashed; the owner writes it.
- Phone test: power on, tap 0 a few times on the logo → stock phone (call
  the test number, mobile data in the stock browser). Press nothing → Linux
  about 8 s later than before.
- Linux GSM: still blocked at "DSP runs nothing after ready" (docs/46).
  Hosted WeaverOS calls are still untested on the phone (docs/43).

# Post-flash hardware checks — 2026-11-13

- New kernel confirmed over USB telnet: Linux 6.12.16-itel #10 built
  Nov 13 16:02:19. tail_mode=1. WeaverOS GUI process is running.
- USB Ethernet works: standard ping 3/3; payload sizes 6,7,10,11 each
  2/2, no loss. These are initial checks, not a sustained-transfer proof.
- SD mounted. FAT reports previous unclean unmount; no fsck/repair run.
- Command ioctl recognized: command 0 0 2 0 0 returns ENXIO with driver
  running=0, as intended, rather than ENOTTY. No DSP start/load/stop issued.
- Stock DSP snapshot saved BEFORE experiments via daemon TCP 4729:
  work/gsm-postflash-stock-20261113-161327.txt. Parameter range now 0x800,
  tables 0x3000 and scratch 0xB30. Includes word477=1, word476=0x870133.
- Read-only logs: work/linux-postflash-health.txt and linux-postflash-log.txt.
- Desktop status window repaired for this session by launching view with
  absolute WAYLAND_DISPLAY; MCP server itself lacks display environment.

# Phone flashed and readback verified — 2026-11-13

- Owner explicitly asked agent to flash this prepared image (overriding
  the earlier owner-only execution instruction for this exact flash).
- UserImg only written with scripts/userimg-write.sh; all 18350080 bytes
  read back and SHA256 matched:
  5bdc8bd2b68fa87f8067a1de14a6341a537da0827b129449f5b95f3cad5ab84d.
- Readback/log: /mnt/data/agent-scratch/userimg-verify-20261113-161025.bin
  and matching .log. BOOT0, BOOT1 and KernelImg untouched.
- Owner told to unplug and power on. Boot/new USB tail/command ioctl
  hardware checks pending. DSP run blocker remains; this is a development
  Linux image, not working telephony.
- genui tools reported open success but user confirms no window appeared;
  subsequent patch says window absent. Investigating desktop launch.

# Linux test image and additional DSP results — 2026-11-13

- Prepared image user-linux-5bdc8bd2.bin, full hash and owner-only write
  command in docs/47-linux-readiness.md. Build, loader/decompression,
  29 driver comparisons, 23 GUI unit tests, 4 ARM GUI checks pass.
- Not flashed. Installed phone still has old driver and no USB tail_mode.
- Two new RAM tests FAILED to unblock DSP: clear stock's extra regions;
  then parameter command 0 with params [0,2,0,0] + kick. Run word stays 0,
  command unread. DSP stopped at end. See docs/46 section 12.
- IDA verified target core2/zero payload. Suspected startup callee
  0x815B903C is a no-op, not a timer initializer. Boot callback only sets
  an AP byte on its unconditional path; its conditional path needs study.
- Linux health: SD mounted, RTC responds but date wrong, battery/charging
  readings present, ALSA playback node exists. Full OS/telephony NOT ready.

# Linux driver continuation — 2026-11-13

- Added GSMDSP_IOC_COMMAND (6): stock-format 12-byte command queue, seven
  usable slots. Queues only; KICK is separate so a failed kick can be
  retried without duplicating a command. gsmdspd: command NUMBER P0 P1 P2 P3.
- Reject invalid FrameInst/command/RespQ indices; serialize KICK, FRAMES,
  COMMAND against STOP/START. gsmdspd uses the shared UAPI header; fixed
  its 40-token parser's missing terminator slot.
- PC stock/driver comparison 29/29; ARM driver W=1 compile and static
  gsmdspd compile pass. Linux GUI host tests 23/23. Not on phone yet.
- DSP execution still blocked. No new image flashed; no call attempted.

# DSP continuation result — 2026-11-13

- Fresh restart capture completed at uptime 1 min on ttyACM1; committed
  docs/research/gsm-dsp-stock-20261113.txt preserves all 628 memory rows.
- Exact captured parameter block tested from RAM: ready=2 after 1 ms,
  run word remains 0 over ~8 seconds; DSP stopped afterward. See docs/46.
- Next: investigate boot mailbox/shared counter handling and frame timer.
  Core 2 / zero payload already matches stock decompilation.
- Note captured parameter range is only 0x700: word 477 lies outside it.
  Obtain remaining bytes on a fresh boot if needed; do not claim full
  parameter-block equivalence from this test.

# Continuation — 2026-11-13 (DSP baseline capture)

- Serial works. Two complete captures saved in work/, but uptime 40 min
  proves neither is a fresh restart baseline. Plain reboot did nothing;
  sync; reboot -f sent next. Check re-enumeration and uptime, then capture
  the three regions from docs/46 before any stop/load/start.
- Mailbox audit: stock mbox_kick_core(0,2) uses second argument as target;
  target 2 / zero payload matches our driver. See docs/46 section 10.
- No flash, DSP load/start, or calls performed in this continuation.

# Latest handoff — 2026-11-13 (USB on the phone: first test results, fix)

- GSM DSP BOOTS UNDER LINUX on the phone (ready word 2 after 1 ms), see
  docs/44 "Phone results". Idle frames are queued but NOT consumed: the
  DSP never sets its "run" word (0x80119CA4). docs/46-gsm-dsp-spec.md is
  the hand-off spec: stock bring-up order, what our driver skips, the
  AP->DSP command queue (dp 0x70C) and parameter-table protocol, the
  experiments to try next, and where each call step is in the research.

- Image d87b568f ran on the phone: boots, SD mounted, serial shell on
  ttyACM0 works, usb0 up at 192.168.7.2, gsmdspd running.
- Fault 1: IN data (phone to PC) often only left when the PC sent
  something: TX-complete interrupts are missed, and every interrupt also
  reads INTRTX. Fault 2: data into CDC ECM (hw endpoint 1, which carried
  bulk IN and bulk OUT) arrived damaged: ICMP InCsumErrors on every reply,
  ARP requests from the PC never answered, so PC to phone networking fails.
  Phone to PC ping works. Serial input (endpoint used one way) was intact.
- Fix in ums9117-musb.c: 1 ms hrtimer poll of the status registers, and
  every endpoint one direction only (FIFO_RXTX, endpoints 1..7), as os/usbdbg
  does. Image 13a79c98 (copy user-linux-13a79c98.bin); launch and loader emu
  PASS; NOT yet phone-tested. Restore image: user-linux-d87b568f is the
  previous one (rebuild from 9a367c7 if needed).
- Kernel has no CONFIG_PACKET (raw sockets fail with EAFNOSUPPORT).
- 13a79c98 on the phone: real cause found. Byte reads of the RX FIFO give
  a wrong LAST byte when the packet length is 2 or 3 mod 4 (lengths 0/1 mod
  4 fine); this broke ECM and also serial commands (a final \r read as 'z'
  left the shell in PS2). Fix: tail of 2-3 bytes read with one 32-bit read;
  /sys/module/ums9117_musb/parameters/tail_mode 0/1/2 switches the method
  at run time. Image f68a3751 (copy user-linux-f68a3751.bin), emu PASS, not
  phone-tested. Serial upload helper: scratchpad rup.py (answers ash's
  ESC[6n, raw head -c chunks, md5 per chunk).

# Latest handoff — 2026-11-13 (Linux drivers, branch claude/drivers-takeover)

- Took over from agy (out of quota). Linux 6.12 image now has: microSD
  (ums9117-mmc), PMIC (RTC, battery, charger, torch, key light, vibrator,
  power off/restart), LCD backlight, USB device port (ums9117-musb: serial
  shell on ttyACM0, network 192.168.7.2 + telnet), loudspeaker (ums9117-audio,
  ALSA, docs/42). Details: docs/40, docs/41, docs/42.
- Codex review findings (ADI error handling, RTC epoch window 2024..2033,
  contacts safety, clock_settime64, SD mount order) fixed in 772dd5e; the
  same RTC fix went into the hosted build (os/phone/src/lib.rs).
- Build: `nix develop .#linux -c env LINUX_SRC=… BUSYBOX=tools/busybox-armhf
  CROSS=armv7l-unknown-linux-gnueabihf- scripts/build-linux.sh` →
  /mnt/data/agent-scratch/linux/user-linux.bin (about 1.8 MB free in the
  partition). Kernel W=1 clean, GUI tests 14/14, linux_gui_check 4/4 under
  qemu-arm. NOTHING here has run on the phone; only the owner writes it
  (scripts/userimg-write.sh).
- Phone-test risks: USB bulk by PIO (stock uses DMA); USB bring-up on a cold
  controller (drop the usb@20200000 node if boot hangs); speaker gain and PA
  set-up byte guessed (sysfs spk_gain, pa_cfg).
- Calls: impossible under Linux as is (the GSM stack lives in the stock
  ThreadX kernel). They go through the hosted build: see the next entry
  and docs/43.

# Latest handoff — 2026-11-13 (calls: routes studied, hosted call path audited)

- `docs/43-calls.md`: the four ways to get calls (hosted, dual boot, stock
  beside Linux, the stack as a Linux program) with firmware evidence, and
  the owner's test list. Chosen: hosted for calls, dual boot for Linux.
- Hosted call path audited against the stock call app and fixed: SIM slot,
  return values (`MakeCall` returns 0 when sent), a 4 Hz check against
  stock's call table (`call_state.rs`, `sync_call`), `SETUP_IND` call_form,
  DTMF and loudspeaker through stock functions.
- New PC checks: `src/re/calls_emu.py` (stock call app alone, 26 checks) and
  `src/re/userimg_calls_emu.py IMAGE` (the built image, keys to modem
  requests, 18 checks). `userimg_align_check.py` needs `--no-mem-hook` for
  the live path and now models the bus clock bits.
- Launcher: `-DWOS_STOCK_KEY=0x30` keeps the stock phone for a boot when 0
  is pressed during the logo (`src/re/userimg_dualboot_emu.py`). Off by
  default; the default launcher code is byte-identical.
- Route C first step: `src/re/secure_state_scan.py` (the boot chain never
  leaves the Secure state) and the stock memory table in docs/43. Next step
  is two `itel-debug peek` reads on the phone.
- Nothing ran on the phone. No call has been made yet.

# Latest handoff — 2026-11-11 (A 20ae7a96 and B f48dd522 crashed on the phone)

- Owner: "it crashed both of them" (no detail yet: when, what was on screen,
  cable in or not).
- Shared by both and never run on a phone: the blend veneer gate (PR #33),
  the USB link changes of PRs #34 to #36, sound/mic (dormant until used).
- Prime suspect: since PR #35 `wos_usb_poll` reads the MUSB DEVCTL register
  (0x20200060) on every 10 ms poll, cable or not. PR #32 only touched the
  controller when the charger bit was set, and that image (cd98d39e) ran.
  If stock gates the USB controller clock with no cable in, that read
  faults in timer context.
- The gate was re-checked on paper: all six stock callers pass exactly five
  arguments (one on the stack), the kernel entry reads one stack argument.
- Test images (USB link off with `-DWOS_NO_USBDBG`, which had stopped
  compiling: `usb_cb` unused): 1 own path, 2 stock flush path, 3 own path
  without the veneer patch (`WOS_NO_BLEND_VENEER=1` for
  userimg_patch_plan.py, diagnostic only). Order: 1; if it crashes, 3; if 1
  is mangled, 2.

# Latest handoff — 2026-11-10 night (voice typing)

- Agent screen: hold `#` records the request, the hub's new `/api/dictate`
  turns it into words (docs/39, apps/itel-hub/README.md). The hub needs
  `STT_API_KEY` or `OPENAI_API_KEY`; until the owner sets one the phone says
  speech-to-text is not set up. Untested on a phone and against a real key.

# Latest handoff — 2026-11-10 night (sound and microphone, hosted)

- New: sound and microphone in the hosted build through the stock audio
  service, `docs/39-hosted-sound-and-microphone.md`. Tones (one per melody
  note) for ringtones, message tones, alarm, key clicks; AMR recording to the
  SD card. Untested on a phone.
- Sound is off after boot until Settings > Hardware test > Sound is tried
  once (`sound_armed` in os/userimg/src/lib.rs). Remove that once proven.
- Corrected: ring-buffer format 8 is AMR, not WAV (the TTS data is `#!AMR`).
- Screen: the other kernel LCD imports in module 0x882dccxx belong to
  autotest_device.c (factory test), not to normal running. Nothing to gate.
- Next: device result for images A/B; voice typing needs speech-to-text on
  the hub (provider and key are the owner's choice).

# Latest handoff — 2026-11-10 (third hosted device result: mangled; blend gate)

- PR #31 image: picture mangled with no pattern, strip unreadable. So stock
  still reaches the screen hardware while WeaverOS drives it.
- Found: the kernel blend 0x80fb83cd (programs LCDC + SPI, starts a
  transfer) is imported through ONE veneer, 0x8838bb94, with six stock
  callers. Only the GUILCD core and the ui_layer wrapper 0x88af6ba4 were
  gated; ui_layer.c 0x88af67ce / 0x88af67f4 / 0x88af6840 call the veneer
  directly. host() also returns NULL off the UI task, so any other task's
  blend passed too.
- Fix: `userimg_patch_plan.py` VENEERS re-points that veneer's address word
  to blob entry 4 `blend_gate` (entry.s; weak pass-through for the other
  builds). Own path live: drop (UI task via Host, other tasks via the LCDC
  marker, read only when the LCDC clock gate bit is set). Stock flush builds
  (`-DWOS_STOCK_FLUSH`): refill the main buffer, then pass.
- Strip now ends `B<n> U<n>` (blends handled, USB link state). The debug
  link shows `lcd.fail_*` and logs one line per panel repair.
- Two images delivered: A own path, B stock flush path (README-complete.md).
- Other kernel LCD imports not gated (seen in the veneer list): 0x80eaa0b7
  LCD_InvalidateRect (1 caller, 0x882dcc32, sleep/wake code), 0x80eaa455 and
  0x80eaa4f5 (sleep/wake module 0x882dccxx), 0x80ea8073 (24 callers, not a
  draw call by its body). Look here next if B still shows stock.

# Latest handoff — 2026-11-10 (USB debug link)

- New: a live debug channel over the phone's USB cable, in both builds.
  Phone side `os/usbdbg/` (polled MUSB, PIO, no interrupts, no DMA), PC side
  `src/dumper/itel_debug.py` (`itel-debug watch/log/peek/poke/screenshot/key`).
  Details and unknowns: `docs/38-usb-debug.md`.
- Hosted C logs with `wos_log(fmt, ...)`; counters go in
  `wos_dbg_port_stats` (host.c). Rust log lines and panics land in the ring.
- Tested end to end against a register model of the controller only; the
  first phone run decides whether soft-disconnect and FIFO PIO work here.
- The compiled hosted blob's USB code also runs under unicorn against the
  model (`src/re/usbdbg_emu.py host.elf`): all commands pass at both speeds,
  no unaligned or stray accesses, one poll ~22k instructions.

# Latest handoff — 2026-11-10 (second hosted device result: glitching)

- With PR #30 the phone no longer froze, but the owner saw glitching and the
  strip was unreadable. PR #30 re-ran the panel set-up (with a panel reset)
  after only 3 late frames, and late frames are common on the device.
- Now: a frame may take 150 ms before it counts as late, only 20 late frames
  in a row re-run the set-up, and the strip is drawn double size.
- Still unknown: why frames are late at all (bus slower than 48 MHz under
  stock? raw bit cleared by stock?), and whether stock re-programs the panel
  path repeatedly (R keeps rising). Ask for a photo of the strip.

# Latest handoff — 2026-11-10 (first hosted device result: freeze after takeover)

- Owner flashed a hosted image: WeaverOS took the screen over (the own-LCD
  path works), then froze with the strip `F66 T0/10 I2 R1 W0 E1 K0`.
- Reading: 10 late frames while stock still touched the panel, then
  `lcd_own.c` switched the LCDC interrupt on (its 3-late-frames fallback) and
  the stock kernel's handler took it. Fix: never enable that interrupt; three
  late frames in a row now re-run the panel set-up (counted in R). This is
  the best explanation, not proven until the next device run.

# Latest handoff — 2026-11-10 (complete test image)

- The hosted build now also has the SD card (stock file system, drive E:)
  and the flashlight, so one image carries everything merged so far:
  Glowgrid, apps, Agent app building, calls/SMS, mobile data, vibration, key
  light. `docs/37-hosted-sd-card-and-flashlight.md`. Not device-tested.
- Image and the single test list: project files weaveros-builds/
  `README-complete.md`.
- Found but not used yet (for sound and the mic in the hosted build): the
  stock audio service. `MMISRVMGR_Request("audio service", req, type)`
  0x882df046, `MMISRVAUD_Play(handle, 0)` 0x88a8eb76, `MMISRVAUD_Stop`
  0x88a8ebc8, `MMISRVMGR_Free` 0x882df0f0. Worked examples: stock TTS plays a
  WAV buffer at 0x883a40e4 (type 2, fmt 8, data, len); the recorder records
  to a file at 0x88ad1222 / 0x88ad0f84 (type 4, fmt, source, name at +0x14,
  name_len at +0x18; volume at +0xcc, route mask at +0xca).
- Next: device result; sound and mic through that audio service.

# Latest handoff — 2026-11-10 (the phone builds and installs apps)

- Agent screen: type an app, Build. With mobile data (hosted build) the
  phone logs in to the itel hub once (password -> `hub_key` in settings),
  has the hub build the app, downloads it into the apps folder and opens
  it. Hub side: `POST /api/login`, JSON 401 on `/api/*`. Details in
  `docs/34-weave-apps.md`. Tests: `cargo test -p wp-shell agent`,
  `python3 -m unittest test_builder` in apps/itel-hub.
- Checked end to end in the simulator against a local hub with a fake AI
  (`WOS_SIM_NET=1 WOS_SIM_HUB=...`). Not device-tested.
- Next: device test of the hosted image; mic dictation waits on a mic
  driver; "change this app" from the phone.

# Latest handoff — 2026-11-10 (vibration and keypad light)

- New drivers for both builds: vibration motor and keypad light, PMIC
  registers over ADI (`os/phone/haptics.c`; hosted in `os/userimg/src/glue.c`
  with the registers in the firmware map). `Platform::vibrate` /
  `set_key_light`, Settings > Hardware test. Details:
  `docs/36-vibration-keypad-light.md`. Not device-tested.
- Cloud build of the launcher image without the stock .pac tools: the
  pinmap (288 pairs + 64 bytes) and keymap (128 bytes) can be cut out of any
  delivered WeaverOS-only image (they sit together in the embedded RAM image
  and equal the stock KernelImg tables at 0xaeb9c0 / 0xaeb940); a `nix` shim
  that runs the `-c` command with the fetched gcc-arm-embedded, xxd and make
  on PATH is enough for `scripts/build-weaveros-launcher.sh`.
- Next: sound output and microphone (needed for dictation on the phone).
# Latest handoff — 2026-11-10 (mobile data and HTTPS)

- The modem cannot be extracted from stock: the protocol stack is part of
  the stock KernelImg (docs/29, docs/35). Internet is therefore in the hosted
  build: `os/userimg/src/net.c` drives the stock PDP manager and HTTP client,
  `Platform::net_*` / `http_*` expose it, Settings > Internet tests it.
  Details: `docs/35-mobile-data-http.md`.
- Checked offline against the real stock code with
  `src/re/userimg_net_emu.py` (33 checks pass). Not device-tested. Image and
  test list in project files weaveros-builds/ (README-internet.md).
- Simulator: `WOS_SIM_NET=1` gives it a real network through curl.
- Next: device result; then audio/mic/vibrator/keypad light bare-metal for
  WeaverOS-only; custom HTTP headers.
# Latest handoff — 2026-11-10 (apps and the voice app builder)

- WeaverOS now runs apps: Weave scripts (`.wapp`) from `/sdcard/apps` and
  six built-ins, via the new Apps tile. Language, runtime and the hub's
  voice builder (`/build`): `docs/34-weave-apps.md`; language reference
  (also the builder's prompt): `apps/itel-hub/weave_spec.md`.
- Phone and hub interpreters are kept equal by shared tests in
  `apps/weave/tests/` (cargo test -p wp-shell; python3 -m unittest
  test_weave test_builder in apps/itel-hub).
- Installing from the phone and dictating on it wait on internet and mic
  drivers ("Port stock drivers into WeaverOS" thread).
- Image `user-weaveros-apps-f61bcb76.bin` + `README-apps.md` +
  `sdcard-apps.zip` in project files weaveros-builds/ (built from the
  Glowgrid line; stock region byte-identical). Not device-tested yet.
- Cloud build that worked (no full nix shell): worktree, stock .pac from
  the androiddatahost zip, user.bin from uploads/hearth, gcc pack_reloc,
  `nix build --inputs-from path:<tree> nixpkgs#gcc-arm-embedded nixpkgs#xxd
  nixpkgs#gnumake`, maps via `unpac` + `fphelper_t117 unpack`, a `nix`
  shim that runs the `-c` command, then scripts/build-weaveros-launcher.sh.

# Latest handoff — 2026-11-10 (Glowgrid restyle)

- The whole UI now follows the owner's design system, Glowgrid
  (github.com/maxmaster55/pixal_design_system): `docs/33-glowgrid-design.md`.
  Themes Ember/Forge/Frost in Settings > Display > Theme; Plex/Silkscreen/
  Pixelify/VT323 bitmap type; cave scenes on home and lock.
- WeaverOS-only image `user-glowgrid-5f652d44.bin` in project files
  weaveros-builds/ (README-glowgrid.md). Same stock region as the
  device-proven `1923dd00`; only the WeaverOS blob differs. Not device-tested.
- Cloud recipe for the launcher image: `OUT=... NIX_DEVELOP_ARGS="--override-input
  rust-overlay git+file://<local rust-overlay checkout>?rev=<flake.lock rev>"
  scripts/build-weaveros-launcher.sh`, with an `xxd` on PATH (the kernel
  shell has none) and the device inputs (pinmap/keymap from the stock .pac
  KernelImg via `fphelper_t117 unpack`, the user.bin backup).

# Latest handoff — 2026-11-09 (hosted calls and SMS)

- Hosted build with its own panel path, radio status, SMS send/receive, power
  menu, real battery and clock: `docs/31-hosted-calls-sms.md`. First image
  `user-calls-sms-362446bd.bin` in project files weaveros-builds/, waiting
  for the owner's device test (README-calls-sms.md).
- 15:43 check-in: SIM PIN/PUK screen (docs/31). Image
  `user-calls-sms-35d48afa.bin` supersedes 362446bd.
- Device result 362446bd: stock drew over WeaverOS, glitch, no response.
  Cause found: stock's ESD check task (docs/31). Fix image
  `user-calls-sms-88c4a9ad.bin` stops it, repairs the panel path, shows a
  diag strip and a panic screen.
- 20:43 check-in: no device result yet. Internet/browser research in
  `docs/32-internet-and-browser.md` (stock has PDP, sockets, TLS, HTTP and
  a WAP browser; suggested: open stock browser first, then own text browser).
- Cloud build: `scripts/build-weaveros-host-cloud.sh` (no Nix).

# Latest handoff — 2026-11-09 (WeaverOS-only boot works)

- The owner confirmed `user-weaveros-only-f1c9ee80.bin` (merge `585ef44`)
  "is now working fine": the WeaverOS-only flashed boot is solved.
- The three device fixes after launcher v2 (details in docs/28 "Device
  fixes"):
  1. The panel is always reset, which cured the 2x stretched picture.
  2. The ADI and LCD/SPI waits are bounded.
  3. The stock AP watchdog (APB `0x40310000`) is stopped. It caused the
     freeze at ~14 s.
- Next steps, owned by other threads:
  - calls and SMS through a hosted build that uses the fpdoom LCD path;
  - RTC and the SD card ("card does not contain a supported filesystem").
- The diag overlay (5 numbers at the bottom) and the start blinks are still
  in the image. They can be removed once nothing more needs debugging.

# Latest handoff — 2026-11-09 (calls and SMS research)

- The whole radio protocol stack is inside the stock KernelImg on the AP
  (ThreadX); there is no separate modem to talk to. Calls and SMS therefore
  need the stock kernel running. The owner chose the hosted route
  (stock kernel + radio, WeaverOS as the only app). Details and the step
  plan: `docs/29-calls-and-sms.md`.
- New lead: the stock AT-command task (T_P_ATC) in UserImg can be used as an
  internal call/SMS API: input `0x88B3E52F(link, len, buf)`, output through
  the veneer at `0x8838BA9C`. ATC does not open call audio.
- Step 0 of that plan is the flashed hosted black screen, which the boot
  thread owns. No image was built for calls/SMS yet.

# Latest handoff — 2026-11-09 (WeaverOS-only boot)

- Owner: every hosted image now ends at "logo, then blank, backlight on",
  even `edc9189b` written with itel-flash. Agent reviews found the itel-flash
  write byte-identical to spd_dump's and no persistent state in any image, so
  the cause is unproven. The owner asked for the flashed image to work the way
  RAM mode does.
- New: the launcher UserImg v2 (`os/userimg/src/launch.c`,
  `scripts/build-weaveros-launcher.sh`, docs/28). The stock kernel boots, and
  on the first UI update the whole phone goes to the standalone RAM WeaverOS
  at `0x81000000`, inside the dead AP kernel area. MMU off, then a jump, the
  way FDL does it. No radio. Unicorn check: `src/re/userimg_launch_emu.py`
  (4/4 pass).
- fpdoom changes, STANDALONE only:
  - RAM window `0x80F00000..0x81B00000`;
  - `os/phone/standalone.ld`;
  - `start.s` moves `sp` with the image (no effect when loaded at the link
    address).
- itel-flash now tells the owner to pull the battery after a write. The phone
  is otherwise left running FDL2, which looks blank with the backlight on.

# Latest handoff — 2026-11-09 (itel-dump)

- New `src/dumper/`: `itel-dump`, a single read-only program (Windows .exe and
  Linux binary, built by the `itel-dump` GitHub Actions workflow) that copies
  the phone's UserImg to `user.bin`. It is `scripts/userimg-readback.sh` in one
  program: run-mode 0x82, stock FDL1/FDL2 into RAM, `READ_FLASH 0x80000004`.
  It has no write/erase code; the test asserts that. Tested against a simulated
  phone only, not yet on the device.
- Purpose: the owner can produce `user.bin` from any machine, so the flicker fix
  (ui_layer.c wrapper, docs/24) can get the phone build's addresses.

# Latest handoff — 2026-11-07

This section supersedes the historical notes below. Read
`docs/22-hosted-reboot-findings.md` for the verified boot-loop diagnosis.

- The owner reported hosted image `90c850d6` boots, draws and navigates.
  Strict alignment must apply to Rust **and rebuilt core/alloc**, as well
  as C. Use `scripts/build-weaveros-host.sh` and its pinned flake toolchain.
- Image `073bd2cc` subsequently produced a black screen with WeaverOS alive.
  The stock idle path sleeps the panel; image `edc9189b` adds wake/keep-awake,
  key ownership, a preallocated tick signal and panic hand-back. The previous
  agent recorded a clean alignment verifier. The owner now confirms this
  image works; this does not establish working calls or SMS.
- This continuation fixes the emergency *+# hold: poll on periodic MMI
  updates, require both keys held for three seconds, preserve timestamps on
  repeats, and handle the millisecond counter wrapping. It does not change
  the Home/Lock-only hold-0 flashlight shortcut.
- Host regression test: `cc -Wall -Wextra -Werror
  os/userimg/tests/host_controls.c -o /mnt/data/agent-scratch/weaveros-host-controls-test`
  followed by running that executable. Passed.
- No phone writes performed in this continuation. The latest Claude log also
  contains a stock-restore request; current installed image is not independently
  read back. Owner confirms the stability image worked.
- Owner explicitly requested a GitHub push, overriding the old no-push
  preference for this task. Created private repository `https://github.com/maxmaster55/itel-weaver`
  at the owner's request; configured origin. Initial push completed at `fc68f5f`; `master` tracks `origin/master`.
  Owner now requests a push after each completed change, with the handoff
  updated alongside each commit.
- Untracked tools, local agent configuration and IDA databases remain
  untouched. `docs/19-heap-evidence.md` contains an earlier agent's unsaved
  historical addition; preserve it without treating its old hypotheses as
  the current diagnosis.
- Design work remains in `.claude/worktrees/agent-a304aa896442e8387`, report
  `/mnt/data/agent-scratch/design/REPORT.md`; review separately after device
  takeover is confirmed. Calls/SMS/data/audio integration is not yet proven.

### Current build / next work

- Rebuilt hosted image SHA-256:
  `b3f66d8c0d607a06ace776fe6271a59f8ed8f7885d34b4b5428c4c4d033bfd15`.
  File `/mnt/data/agent-scratch/weaveros-userimg-host/user-host-b3f66d8c.bin`.
  FP check: 75,173 instructions, 1,471 functions, zero violations/decode gaps.
  Alignment verifier passed: zero unaligned accesses through startup, six live
  frames and four key events; peak emulated stack 2,056 bytes. Log
  `align-b3f66d8c.log` in that directory.
  This new shortcut fix has not been device-tested.
- Read Claude session `c708d997-bc4b-4d2c-bd53-30ad32b05028`: Phase 2
  workers stopped at an API usage limit. SMS worktree
  `agent-a76cf6efc14c95f48` has unfinished changes in `lib.rs` / `services.rs`;
  status worktree `agent-a4e0f4ffd667936e0` has no saved changes. Reviewing
  SMS and existing calls bindings before integration; no modem success claimed.
- Phase 2 continuation: `docs/23-phase2-continuation.md` records recovered
  Claude work, native ABI uncertainties and the next verification steps.
  Integrated honest pending-answer state, failure-aware hangup UI and disabled
  the incorrect speaker-to-mute mapping. Three call UI tests passed and the
  Answering screen was inspected. Recovered the independent SMS text codec
  with nine passing tests; native SMS sending remains unwired.

### Phase 2 reviewed build

- Latest built image SHA-256:
  `683cec6271e1ff95e20a7b6f0bb95fcf7e40a94182dc022123a581ca7f0bd6aa`.
  Immutable file:
  `/mnt/data/agent-scratch/weaveros-userimg-host/user-host-683cec62.bin`.
- Includes the emergency shortcut fix, call-state/UI corrections and standalone
  SMS codec. No new native SMS sender or guessed modem API was added.
- Validation: all 19 shell tests and 9 SMS codec tests pass; C shortcut test
  passes; hosted build and FP instruction check pass. Alignment emulator:
  zero unaligned accesses across initialization, six live frames and keys;
  peak stack 2,056 bytes. Logs `build-phase2.log` and `align-phase2.log` in
  the same scratch directory. These checks do not exercise physical modem
  operations or prove all paths in the image are alignment-safe.
- Not flashed/device-tested. Next feature task is the explicit ABI verification
  checklist in `23-phase2-continuation.md`, followed by owner device tests.
- Reviewed helpers have finished; no subagent or device loader remains active
  from this continuation. Prior unrelated untracked files are preserved.
- README now describes the current hosted workflow instead of the obsolete
  KernelImg replacement plan and untracked tooling commands.

### Flicker report and bug fixes (2026-11-07, cloud session)

- Owner flashed the hosted image: WeaverOS runs, but the stock UI shows
  through and flickers. Analysis and the plan to stop running the stock MMI
  are in `docs/24-flicker-and-stock-removal.md`. Not fixed yet: needs the
  firmware backup to find the ungated flush paths.
- Fixed from code review (no image built, not device-tested):
  - host.c: if the tick's spare block cannot be allocated, the loop freed
    `tick_sig` while the host kept it, and `tick_cb` would then write to and
    re-post freed memory. The host now forgets `tick_sig` (animation stops)
    and the tick test runs before the `to_stock` test.
  - lib.rs: a SETUP_IND while not Idle (repeat, or call waiting) no longer
    stacks a second ring screen or overwrites the active call's state.
  - incall.rs: the call timer uses `wrapping_sub`, so it no longer freezes
    at 00:00 across the 49.7-day tick wrap.
  - services.rs: an international number with no digits decodes to empty,
    so the URI/"Private" fallback applies instead of showing "+".
- Known, not changed: the shell's sleep state (bit 2 of `wos_frame`) is not
  used by the host, so the panel never turns off; `wall()` jumps back after
  the 32-bit tick wraps.
### Portability: firmware map (2026-11-07, cloud session)

- All stock addresses used by `host.c`/`glue.c` moved to
  `os/userimg/src/fw/it9220-ls2404-20240815.h` via `fw.h`; objects are
  byte-identical before and after (clang Thumb-2 check). New checker
  `src/re/fw_map_check.py`, run by `build-weaveros-host.sh`. Porting steps:
  `docs/25-porting.md`. Duplicate unused address constants were removed from
  `services.rs`.

### Stock layer-blit gate (2026-11-09, cloud session)

- Flicker fix for the stock UI showing through: new `layer_gate` hook drops
  ui_layer.c blend+flush blits while WeaverOS is live (2 BL sites,
  `0xAF5228`, `0xAF5B68`). Details and checks in docs/24. Not device-tested.
  The owner rebuilds with `scripts/build-weaveros-host.sh` before any flash.
- Firmware map fix: `ARMVB_FM_SetMute` / `SetVolume` pointed inside their
  functions (docs/17 listed trace-call sites). SetMute is now at its real entry;
  SetVolume reports unavailable because its real entry takes 2 unverified args.
- `fw_map_check.py --userimg` is now clean on the backup (hand-checked leaf
  entries are listed in the script).

### Stock-free boot, Phase 1 and census image (2026-11-09, cloud session)

- Plan and Phase 1 findings: `docs/27-stock-free-boot.md` (owner wants the
  stock OS gone; radio start-up lives in stock apps, so the takeover point is
  the APP_Task main loop plus a signal filter). Tool: `src/re/userimg_map.py`.
- Census image `68d21f19…43e2` (Settings -> Signal census), copy and flash
  notes in the project files `weaveros-builds/`. Verifiers clean; the
  verifier's `fb.rs:152` panic is a Unicorn IT-state bug (docs/27). Not
  device-tested. Next: owner's census photos -> forward/handle/drop table.

- 2026-11-09: census image `68d21f19` was black on the device (backlight
  on). Cause and the two follow-up images (`dbfbe489` fix, `e505947d`
  pass-through fallback) are in docs/24 "Device result: black screen".
  Owner flashes with `itel-flash` (src/dumper, PR #8).

## Historical handoff (superseded)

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

### Stock Cloud Phone and the itel hub (2026-11-10, cloud session)

Stock "Cloud Phone" is CloudMosa's thin client: its app list is on their
servers, so firmware can't add apps to it (Developer Mode + IMEI can).
Built `apps/itel-hub` (chat, web simplifier, notes, to-do, calculator,
converter, weather, news; stdlib, no JS) and `src/re/stock_hub_plan.py`,
which points the stock Carlcare/e-warranty browser shortcuts (URL slots
0x13/0x14) at the hub. Details: docs/33.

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
