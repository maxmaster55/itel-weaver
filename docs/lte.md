# LTE

The LTE power-on path in stock MOCOR and what mocord must provide.

<a id="55-lte-path"></a>

## LTE power-on path in stock MOCOR (itel IT9220, UMS9117) and what mocord must provide

Date 2026-11-14. V = verified (decompiled code read and/or phone measurement), I = inference, U = not determined.
Sources: decompile /mnt/data/agent-scratch/fulldec, disassembly with research/tools, phone runs in
/mnt/data/agent-scratch/research/lte/ (run1..run6 logs, physsum*.raw, aon.log, pmu.log, helper scripts).
The last experiment (run7, forcing the work mode byte to 0) was refused by the permission classifier and NOT run.

### 0. Short answer

**2026-11-15, r44..r48 (LTE agent 5): the stalls that kill LTE are system-wide.** For 8..52 ms nothing on the CPU
runs, not even mlock'ed FIFO 90 probes. This happens only with the LTE stack running (GSM control: none), it is not mocord's switch path
(self-signal latency 99.8 % < 0.1 ms), not the LCD, not WFI, and not our drivers. The stall ends at a line-69 (LTE DSP)
interrupt. Likely a bus access held while the LTE DSP sleeps (I). Best run: 62 s, past the attach. Details in the last section.

**2026-11-15, r20..r38 (LTE agent 5): `CMD REGION IS FULL` explained.** The DSP takes one command per 1 ms
subframe and the ARM side has no flow control. The region overflows when mocord stands still for 10..50 ms: after it,
LGRANT issues 5..6 commands in one burst. After the attach the DSP even stops for good. The stand-stills are
mocord's own: first-touch **SD-card page faults on stock's user image** (V: kernel stacks `filemap_fault` /
`mmc_blk_rw_wait`) and **SIM0 interrupt storms** (line 10, about 7 ms of HISR). This is not Linux latency: FIFO 60/90
probes saw none. LTE **did register** (`+CEREG: 2,1,"3B10","04D8B53E",7`, `+CGEV: NW PDN ACT 1`, IP 62.240.110.198;
r20..r22), but no data passed. Fix in progress: `MOCORD_UPAGES` (prefault and lock the user-image working set).
Details in the last section.

**2026-11-15, r19 (LTE agent 5): THE LTE ATTACH COMPLETES.** The SEC engine stall was DMA into mocord-private
memory. Stock gives the engine link-list nodes and data in its heap (0x8327xxxx). Under mocord that is a private
mapping, so physically those addresses are Linux's RAM. The new mocord command `secbounce` copies each job into a
bounce area at physical 0x80FF0000 (unused: the first part of stock's kernel image as loaded by the boot) and copies
the output back on completion. With it, r19 ran this sequence: NAS SMC check -> SECURITY MODE COMPLETE (UL 29 B) ->
RRC SecurityModeCommand/Complete -> 28 B DL / 85 B UL -> RRCConnectionReconfiguration with ATTACH ACCEPT (229 B; T3410 stopped,
"EPS Registered Type" set) -> ATTACH COMPLETE on SRB2 (UL LCID 2, 51 B, acked). 11 SEC jobs bounced, 10 completions.
mocord then died on `LTE_ADX: CMD REGION IS FULL` (layer1_adx_api.c 0xdd), which is the next blocker. Details in
the last section.

**2026-11-15, later (LTE agent 5, runs r10..r15): correction and new blocker.** The AUTHENTICATION RESPONSE does
go up (UL SRB1, 17 bytes, RLC-acked). The attach stops one step later, at the NAS SECURITY MODE COMMAND (DL SRB1,
37 bytes, EMM msg 0x5D). EMM accepts it (HashMME check OK, scm.c result 0). It then asks the LRRC HAL to
integrity-protect the SECURITY MODE COMPLETE on the **LTE security engine "SEC" (0x60810000, sec_phy.c)**, and that
job never completes. The engine takes one command shortly after stack start-up (submit counter 0x81C5B6C0 = 1,
completion counter 0x81C5B6C4 = 0) and never processes it. Its interrupt line **54** is also not forwarded, though
that is secondary. Every later job waits behind it in the HAL queue. Details and
register dump in the last section. **LTE+GSM mode works**: `AT+SPTESTMODEM=21,254` removes WCDMA. r15 ran 70 s
without an assert and fell back to GSM registration (`+CREG: 2,1`) after the LTE attempts.

**2026-11-15 (LTE agent 5): the subframe real-time problem is solved; attach now stalls after AUTHENTICATION
RESPONSE** (corrected above: it stops after the SECURITY MODE COMMAND). Details in the section "real-time
measurements". Use
`MOCORD_PREFAULT=1` + `prio:LGRANT+Task:11`. With both, a 60 s LTE run (r9) had no assert: the subframe ring never
held more than 1 entry and 31005 interrupts were serviced. It made 5 attach attempts and got 5 network AUTHENTICATE
challenges. It ended on `+CEREG: 2,8,"3B10","04D8B520",7` (searching, not registered). Two causes were verified:
(1) first-touch page faults of stock code read from the SD card stalled stock threads for 3..12 ms; (2) the LTE DSP
sometimes goes quiet for 20/40 ms, then delivers a burst of 8+ subframe indications, and the ADX producer (prio 12)
outran LGRANT (prio 13).

**2026-11-15 (agent 3): THE LTE DSP RUNS UNDER LINUX. It answered VERSION once under the full stack, and the stack
camped on the LTE cell and started an attach. After that the result could not be reproduced.**
Image: kernel #15 PREEMPT_RT (Nov 14 21:56), installed mocord 88924841 (md5), no kernel change. Logs:
/mnt/data/agent-scratch/lte-agent3/ (v* = isolated release, f* = full stack; `f1-mocord.log` is the successful run).
Scripts now in the repo: `scripts/phone-lte-iso.sh` (isolated release), `scripts/phone-lte-test.sh` +
`os/linux/modem/lte-test.sh` (full LTE-mode stack run). Both stop phoned only for the run and restart it.

What happened, in order (one phone boot, uptime 1.5 h, phoned GSM-only running before):
| run | what | result |
|---|---|---|
| v0, v1 | isolated release (`phone-lte-iso.sh`): stack start-up 0x80F33EF2, hold reset, reload `ltedsp49.bin`, chip id, `0x81064F90(1)`, 100 ms, `0x815B90D8(1)`, vector 0x40234200, boot enable, release; no InitInterface | **DSP runs**: within 50 ms 0x80467E14 = 0xAAAAAAAA, resp ring 0xE478 index 1, slot type 7 (assert, code 0x14; expected, since the shared words were garbage), PMU 0xC0 bits 29:25 (LTE_P1) 7 -> 0, PMU 0x28 rewritten by the DSP (0x2010204 -> 0x1010204), LTE image data area changed |
| f1 | full stack, LTE mode (phoned's arguments without AT+SPTESTMODEM=10,254, clean image reload + chip id before start-up) | **"LTEDSP_Ver[64]: Dsp branch:117a, code svn info:ddaf, AON chip id:0000, chip version:0001"**, LCONTROL released, EMM state 1 -> 2 (attach), PLMN 602-02, RACH answered (RAR TA=2, temp C-RNTI 0x2e99), contention resolution, MAC UL/DL data, AT `+CEREG: 2`. About 5 s later stock asserted in LTE_layer1_adx: **"There is no idle subframeInd buffer!"** (mar_pal_mimoon.c:2380) |
| f4..f12, v2..v6 | every later attempt (same recipe; also with the domain powered first, a domain power cycle `0x81064F90(0)`/`(1)`, a PMU 0xB0 bits 0/2 reset pulse, 0x80467E04 = 0x8 / 0xAAC8, shared page 0x80467000 zeroed, LTE IRAM 0xE400..0x10BEF zeroed, a warm-up isolated release before the stack) | DSP silent again (no writes, 0x80467E14 stays 0x55555555, LCONTROL waits, 20 s NAS guard assert nam.c:0x37fb). **Two warm reboots (`reboot -f`, one freeze-watchdog reset) did not bring it back.** |

What changed between f1 and f4 is NOT identified. Candidates, with evidence:
1. **Something only a full power cycle clears.** The DSP never ran again after f2/f3. Those two runs used a mocord build
   with an I/O profiler, which shifted mocord's memory layout. Both died early with SIGBUS: stock's NVM Idle task
   (mta_settings.c, pc 0x812C37AC) read phys **0xE0010002** through a garbage pointer `**(*(0x81C25DA0)+740)`. A bus
   error into the modem's 0xE001xxxx block may leave the modem bus or a master port wedged. A warm reboot keeps
   DRAM and possibly that state; only the battery/power cycle is known to clear it. The profiler change was reverted,
   and the installed mocord never showed this read.
2. **DRAM outside the reloaded image keeps state across warm reboots** (verified: a region I zeroed in v5 was still
   zero after the reboot). The 0x80900000/0x80A00000 MiB hashes were 068b9efb/b5fee9f9 in the working runs. f1's DSP
   changed them, and v5 zeroed 0x80906000..0x80B00000. **v5 froze the phone: the freeze watchdog rebooted it. Don't
   repeat that zeroing.** The original content is lost. Most of that region is stock ARM buffers (signal records with
   sender 0x63).
3. The upper bits of 0x80467E04 (`|= *(0x81EB42B8) & ~0xF`, "dsp stub mode" from NV type 55 =
   NV_LTE_MODE_CFG, which is missing, so it comes from leftover DRAM) and bit 3 (`0x81118E60(v)`, where v is an
   uninitialised stack byte in PAL init 0x8134F480, written AFTER the release). f1 had 0xAAC8. Forcing 0xAAC8
   alone did not help in the failing state, so this is not sufficient on its own.
Ruled out by these runs: chip id, clean image (always reloaded), LTE domain power (PMU 0xC0 bits 14:10 go to 0 on power-on
in failing runs too), power-up race (pre-powered 200 ms), PMU/AON clock and PLL registers (PMU 0x60..0xBC, AON
0x000..0x07C, 0x3000 bank, 0x403E0008: identical in working and failing states), hwspinlock holders (all 0).

**LTE DSP facts learned:** LTE DSP VERSION branch 0x117a, svn 0xddaf. Response ring at 0xE478: u16 in-index, then
12 slots of 8 bytes (u16 type, u16 code, u32 pointer). PMU 0xC0 fields (5 bits): bits 14:10 = LTE DSP domain,
bits 29:25 = LTE_P1. The DSP powers LTE_P1 itself by writing PMU 0x28. Hand-off snapshot (launcher, image 57c74343):
stock never released the LTE DSP before hand-off (AON 0x130 = 0x10000, vector 0x18000000 = reset default, PMU 0x34
auto-shutdown). The hand-off register set equals Linux's apart from the radio power-on. `scripts/lte-snapshot.py`
now reads the page word by word (busybox dd cannot seek past 2 GiB in /dev/mem).

**Next blocker once the DSP answers: real time.** "no idle subframeInd buffer": the ADX task (prio 12) fills an
8-slot ring at `*(0x822F34DC)` per 1 ms subframe (0x812A67E0). The consumer `0x8167D982` (LGRANT, prio 13;
`0x812A682E` advances the read index) did not keep up: LGRANT and LCONTROL were ready but not running. Only 115
line-69 interrupts were serviced. Suspects: the cost of mocord's emulated I/O at 0xC0000000+ (one SIGSEGV per
access), the green-thread switch cost, and stdout logging per MAC PDU. Measure first, e.g. an emulated-access
histogram per stock pc. A first build of such a profiler moved mocord's memory layout and exposed the 0xE0010002
read above, so add it with care.

**Honest next steps:** (1) after the next real power cycle (the owner's flash, or a battery pull), run
`scripts/with-phone.sh scripts/phone-lte-iso.sh v0` FIRST. If it answers, run `phone-lte-test.sh f1 60` straight
after, and dump 0x80900000..0x80B00000 and 0x80467000 before and after for the record. (2) If it works again, keep
mocord alive past the DSP start (fix the subframe real-time problem) and exit cleanly, so the DSP is never left
running. (3) Only then make LTE mode the default in phoned.

**2026-11-14 (offline): static comparison of stock's LTE bring-up with our replay.** No phone use. Sources: decompile
(part1/2/3.c, 0x81118C7E, 0x8167FC82/FC98/FE36, 0x8171B334, 0x812BA378, 0x815B90D8), disassembly of 0x8167FD26..FE9C and the
image loader 0x80F4E04E..0x80F4E20E, plus the s3..s8 logs in /mnt/data/agent-scratch/lte-agent2/.

Stock path, in order (R = replayed identically, D = replayed differently, N = not replayed):
| # | stock step | us |
|---|---|---|
| 1 | Boot, before Linux: loader 0x80F4E04E reads the four partitions (CM4, CM4 AB, GSM DSP, LTE DSP) with raw page reads (ceil(size/page) pages, no header, no decompression, no checksum, no relocation) straight to their fixed RAM addresses; LTE DSP to 0x80468000 | R (state inherited; our reload of the first 0x49E000 bytes of ltedsp.bin is byte-identical, verified by cmp and SHA-256) |
| 2 | Boot: CM4 start 0x80F4E00C (PMU 0xCC clr 0x200000, 8 bytes to 0x50800000, PMU 0xB0 clr 0x100, AON 0x114 clr 1) | inherited; S1 readback consistent (0xCC=0xC0, 0xB0=2, 0x114=0) |
| 3 | Boot: IRAM 0x6E0/0x878 clock setup, 0x81064FB4 (let PMU domains auto-shutdown), DMC MPU 0x80F4DE7C | inherited; 0x6E0 outputs read back OK; 0x878 outputs and MPU never read back (N-verify) |
| 4 | Boot: mailbox HAL init 0x812BA320 (core 0..3 slots), idle timer 0x8121566C | D: mocord sets the slots by hand (core-3 slot fixed at 0x82665324) |
| 5 | Radio power-on 0x8106469A (PMU 0xCC, 0x44, 0x3C; AON 0x144/0xB0/0x244=0x10100; 0x210; E010/D15E registers) | R by running stock's 0x80F33EF2; AON 0x244 read back OK |
| 6 | LTE_adx_InitInterface 0x81118C7E: IRAM 0x10BF8 = mode, 0x80467E0C = 0, rings, sema, then 0x8167FE36 | R (full stock run) |
| 7 | 0x812BA378(3,..): register core-3 callback 0x81866EC4 | R |
| 8 | 0x8167FC98 first power-on: AON 0x24C &= ~1, AON 0x130 |= 0x10000 (0x8167FC82), 0x81064F90(1) (PMU 0x44 clr bits 25,24; 0xCC clr 0x20000; 0x34 clr 0x3000000), no wait | R (PMU 0x34/0x44 readback as written) |
| 9 | 0x8171B334: copy LTE NV items 34,21,26..29,40,44,49,51,52,... to 0x806B0000 (every length asserted) | R in full runs; skipped only in my stack-less tests (s5/s6) |
| 10 | 0x815B90D8(1): AON 0x6C |= 0x9620 | R |
| 11 | AON 0x24C &= ~1, 0x130 |= 0x10000, AON 0x248 = literal>>1 (0x40234200 = image+0x400), 0x24C |= 1, 0x130 &= ~0x10000 | R (readback AON 0x248/0x24C/0x130 as written; vector +0 also tried) |
| 12 | flags 0x81C8E47C/D = 1; LCONTROL waits on semaphore 0x81C8E498 for VERSION (resp id 5) | R; waits forever |
Shared handshake words stock writes: 0x80467E04=0xAAC0, 0x80467E0C=0, 0x80467E10=0xAAAAAAAA, 0x80467E18=chip id,
IRAM 0x10BF8=mode. Stock never writes 0x80467E14 (0x55555555 on the phone at every run; a zero written by us stays zero, so
the DSP never writes it either). On the non-first power-on path stock instead wakes the DSP (0x812BA3F4) and polls
0x80467E14 == 0x22222222 for up to 1 s: 0x55555555 is therefore neither "sleeping" nor "awake".

**Result:** every LTE-specific step of stock's path is replayed in the right order with the right values (and read back).
There is no image header, decompression, relocation or checksum step that we skip. What is left is state that stock had
before Linux and we cannot see: steps 2/3 (0x878 outputs, DMC MPU, CM4 actually executing) and the unknown
origin of 0x80467E14=0x55555555. Ranked suspects and the exact tests (not run):
1. **Hardware state changed between stock's hand-off and Linux's first register read (steps 2/3, AON 0x134 bit 9 set by
   our loader, any Linux-side touch).** Test: make the launcher (os/userimg/src/launch.c) store the section-3 register list
   of power.md plus 0x80467E00..FFF and 0xE400..0xE47F into a RAM page at hand-off, and read that page from Linux before
   anything else; diff against the Linux first-read values. Needs a UserImg flash (owner).
2. **0x878 outputs and DMC MPU never read back.** Test: `pr:` of 0x71400008, 0x71500008, 0x71600008, 0x71700008, 0x40200008,
   0x40500008, 0x404C0008..0x404F0008 and 0x300E31B4/0x300E32E8 after start-up, expect the 0x878 values listed in power.md.
   Low safety margin on the 0x7140 block: do these last with the watchdog armed.
3. **Origin of 0x80467E14=0x55555555 (a DSP boot-time write would mean the DSP ran once).** Test: same launcher snapshot as
   1; if it is already 0x55555555 at hand-off something at stock boot wrote it, otherwise Linux/loader did.
4. **CM4 does not really execute (WCN side).** Test: read the CM4 boot stub is unsafe (0x50800000 is forbidden), so only
   re-check PMU 0xCC bit 21, 0xB0 bit 8, AON 0x114 bit 0 (currently as stock writes them); low odds.
5. **NV type 55 mode config missing.** ARM-side defaults only; cannot explain a silent DSP. Test: inject a 72-byte item
   (needs NV image change); lowest odds.
Not worth testing again: image reload, vector +0, delays in the release, CPU kept awake, PMU 0x81064F90 pre-wait
(all done, no effect). PMU 0xC0 is a status register stock never uses beyond field 0.

**2026-11-14 (agent 2): register snapshot diff and isolated release tests.** Scripts/logs in
/mnt/data/agent-scratch/lte-agent2/ (snap.sh, s3..s7 .log/.run). All runs stopped phoned, used a private mocord copy
(/tmp/mocord-lte, /tmp/mcd with symlinks to the installed images, own hooks copy, mailbox slot 0x82665324 fix, clean first
0x49e000 bytes of ltedsp.bin), then restarted phoned.
- Snapshot S1 (after load + chip id, before LTE power-on) vs S2 (12 s after stock 0x8150B3EE), s3.log: only PMU 0x34
  (0x1010402 -> 0x10402, force-shutdown bit24 cleared by 0x81064F90), PMU 0x44 (bit24 cleared), AON 0x130 (0x10000 -> 0),
  0x248 (-> 0x40234200), 0x24C (-> 1) changed. PMU 0xC0 = 0x0E0380E0 in both: three 5-bit status fields (1, 3, 5) read 7
  ("off", the value stock's power wait treats as off) before and after. AON 0x244 = 0x10100, 0x134 = 0x3E300, 0x140, 0x524,
  AHB 0x20E00010 = 0x183B all as expected and unchanged. So the LTE power-on writes land, but no PMU status field ever
  changes. Field-to-register mapping stays a guess (0x38 has force-shutdown set yet its field 4 reads 0), so this is
  not proof that the LTE domain is off.
- Forcing stock's 0x81064F90(1) alone and waiting 300 ms (s4.log): 0xC0 unchanged, 0x34/0x44 cleared as written.
- Stock-call-only release with no protocol stack (0x812DAF50(0), 44(1), 0x81064F90(1), 100 ms, 0x815B90D8(1), vector,
  10 ms, boot enable, 10 ms, reset release, 1.5 s), s5.log: LTE image 0x49e000 bytes and shared words 0x80467E00..FFF
  byte-identical before/after, 0xE478 empty, 0x80467E14 still 0x55555555, loading byte 0. Same with vector
  0x40234000 (s6.log). The DSP produces no visible memory write in any variant. The image in RAM equals the partition.
- Not done: dump of DSP bss (0x80906000+) and the 0xE400 ring area before/after (s7): the phone rebooted during that run.
- Reboots: the phone rebooted about 20:3x and 20:4x. My s7 run (log stops during stock start-up 0x80F33EF2, before any
  of my dump commands; watchdog was armed at 10 s) is the likely trigger of at least one; I cannot rule out the other
  being the main session. The reboot also wiped /tmp, and I restarted phoned by hand afterward (running again).
  The earlier s1 run also truncated (phone shell line limit about 4 KB: pass long mocord command lines through a
  script file, as snap.sh does).
- **Offline PMU 0xC0 analysis (decompile, all of part0..3.c).** Stock only ever READS PMU 0xC0, and only its low field
  (&0x1F == 0 / == 7: "HU3G/WTLCP power status", drv_bb_misc_wcdma.c 0x8106408C/0x8106422C, plus trace prints at
  0x81063DB0/0x81064CE6). No code reads fields 1, 3, 5 or writes 0xC0, so 0xC0 is a read-only status register and the
  other fields are never consulted by stock before or during LTE power-on. Fields 1/3/5 = 7 is therefore not evidence that
  the LTE domain is off (they are probably unused domains, 7 = never powered). The only LTE-specific power writes are
  0x81064F90(1) (PMU 0x44 clr bits 25,24; 0xCC clr 0x20000; 0x34 clr 0x3000000), already replayed. AON 0x244 is written
  once (0x10100, radio power-on, 0x8106469A) and matches. AON 0x134 bit9 is only the SPI-hs clock enable
  (0x80EB310A/0x80EB3122, SPI init at 0x21500054=3), not LTE. Conclusion: no unreplayed power/clock write found for the LTE
  DSP; the 0xC0 lead is closed.
- **Small dump test s8 (4 KiB per region, after start-up, before/after release; s8.log/s8.cmp).** DSP bss 0x80906000 and
  0x80926000: identical (no DSP write). Rings 0xE400/0xF400 changed in 3356/2062 bytes and shared words 0x80467E00 in 4 bytes,
  but the GSM DSP and stock tick share these areas, so this is not attributable to LTE (no stack LTE power-on in this run,
  GSM DSP running). No reboot this time; phoned restarted.
- Next: (1) dump DSP bss/ring regions before/after release (smaller, one at a time); (2) identify the PMU 0xC0 field
  order from stock sleep code (DsmDsc.c, 0x81063FC0) or by toggling a domain whose function is known; (3) check CM4
  actually runs (0x50800000 is unsafe to read: use stock calls); (4) NV type 55 mode config.

**IRAM setup readback after recovery:** 0x20E00010=0x183B;
0x20E00088..0x20E000A0 (step 4)=0x30080; AON 0x140=0x44170000,
0x524=3; PMU 0x230=0x1F041D. These retain the bits set by IRAM 0x6E0,
so that subset is not missing. IRAM 0xE4DC=1; IDA at 0x81A8FFEA shows
bit 0 vetoes stock's sleep selection (returns 0 on that branch), rather
than being an LTE boot-ready response. Do not clear it as a guessed fix.

IDA located missing NV mode config handling at 0x80F37B60: type 55, id 0,
expected length 72 bytes. Failure is logged and execution continues with
defaults. Its downstream effects are still untraced; this is not proof that
the missing item causes the DSP startup failure.

**CPU kept awake, 2026-11-14:** `lte-clean/awake-confirmed.log` reached LTE
init with a continuously runnable shell loop. Its /proc/133/stat user ticks
increased from 3643 to 5809 across the run; it was then killed and `ps`
confirmed no worker remained. LTE loading stayed 1 and response ring 0.
Keeping the Linux CPU runnable did not fix startup. Earlier `awake.log`,
`fresh-awake.log` and `verified-awake.log` were interrupted by GSM asserts;
their LTE conclusions are invalid. The setsid launcher forked, so its initial
shell $! was not the actual worker PID; the confirmed run used observed PID 133.

**Assert details recovered:** 0x815224AC is stock's varargs assert formatter
(IDA-confirmed), not sprintf(dst, ...). Its old mocord hook zeroed the format
string and returned zero, losing the DSP diagnostic arguments. Corrected
hook returns stock buffer 0x81C90751 and h_assert prints its contents. This
does not establish the cause of intermittent GSM asserts, but future runs
can now expose their DSP error codes. `lte-clean/assert-detail.log` reached
LTE initialization without a GSM assert; loading still 1, response ring 0.

**Boot inheritance caveat (IDA + launcher source):** 0x80F4E31C calls
0x80F3C564 (including the IRAM initializer) and later calls 0x80F4E04E
(DSP image loads), immediately followed by 0x80F4E00C (CM4 start).
`os/userimg/src/launch.c` hands off only on stock's first UI update.
Thus an initializer omitted from mocord is not necessarily omitted from the
hardware boot before Linux. Its private AP globals may be lost when mocord
reconstructs stock memory, but proving a missing physical setup requires a
before/after hardware comparison. Do not treat the IRAM clock trace alone
as evidence that Linux needs the entire initializer called again.

**Offline clock trace (IDA):** stock full boot 0x80F4E31C -> 0x80F3C564
calls 0x813EF180 (thunk to IRAM 0x8F0), then clock-object initialization
0x812A9414. IRAM 0x8F0 calls 0x6E0 and 0x878. The former sets AHB aliases
0x20E01010=0x1803, 0x20E01088..0x20E010A0=0x20000 (step 4),
0x20E0100C=1, AON 0x402E1140=0x10000, 0x402E1524=3 and PMU
0x402B1230=0x1F0000, then clears bit 0 at IRAM 0xE4DC. The latter programs
0x71301000 and 0x71400008..0x71700008, clears PMU bit 27 at 0x402B2000,
sets AON 0x402E0000 bit 15, clears 0x402E05E4 and sets bus configuration
bits at 0x40200008/0x40500008/0x404C0008..0x404F0008.
These are candidates for a read-only comparison after recovery, not proof
of a missing LTE dependency; do not invoke the whole initializer blindly.
Disassembly saved at `lte-clean/iram-clock.txt`, IDA database at
`/mnt/data/agent-scratch/mocord/iram.bin.i64` (32-bit ARM, Thumb at 0x8F0).

**Setup timeout during planned CM4 probe, 2026-11-14:** A mocord command
intending to read `0x50800000`/`0x50800004` timed out and the phone stopped
answering pings. However, output ends at `user image mapped`, before
`38 stock functions replaced`. `main()` sets line-buffered stdout, calls
`setup()` and only then executes probe commands. Setup loads NV and hooks
from storage after the user-image marker. Thus there is no evidence that
the CM4 read executed, and the earlier attribution of the hang to this
address was premature. No vector value was obtained; Linux access safety
remains unknown. Investigate setup/storage after recovery before retrying.
The watchdog was requested but networking did not return; battery
reinsertion requested. Hardware probes remain stopped until recovery.

**Follow-up probes, 2026-11-14:** `lte-clean/post.log` captures state after
12 seconds: loading byte at 0x81C8E494 remains 1, LTE response ring at
0xE478 remains empty, handshake 0x80467E14 remains 0x55555555, boot vector
0x402E0248 remains 0x40234200. Read of 0x81C8E496 is a 32-bit word spanning
other fields; do not interpret the whole word as the ready byte.

IDA confirmed stock's full boot calls domain initializer 0x81064FB4 before
0x80F33EF2. Adding that initializer in `lte-clean/stock-power.sh` did not
produce VERSION: `stock-power.log` still shows LCONTROL state 6 and an empty
response ring after 12 seconds. Do not add this experimentally tested but
ineffective change to the normal run scripts.

Two other runs do not establish an LTE result: `power.log` stalled in stock
startup and timed out at 200 s; `isolated.log` entered LTE init directly
after a pristine reload but was interrupted by GSM DSP's own assert response
(dspintisr.c:587, response kind 6, verified in IDA at 0x8117F9F6).
Antigravity Opus 5.5 High is independently reviewing the startup prerequisites.

**Fresh Linux boot, shared handshake cleared:** `fresh-zero.log` is a valid
12-second run after a forced Linux restart (uptime verified at 13 seconds).
With LTE boot disabled/reset held, reloaded the clean image and cleared
0x80467E14 from its old 0x55555555 to zero before stock power-on. Afterward it
remained zero, loading byte stayed 1 and response ring stayed empty. Thus the
stale handshake word alone is also insufficient to explain the stall. The
earlier `shared-zero.log` was interrupted by a GSM DSP assert and is inconclusive.

Read-only power sample after the isolated run: PMU 0x28=0x02010204,
0x2C=0, 0xC0=0x0E038000, 0xC4=0, 0xD4=0x66, 0xA0=0x133;
0x403E0008=0x051ABEFD; AON 0x114=0, 0x134=0x3E300.
These are observations, not established working target values.
Opus investigation terminated at an Antigravity account quota error before
its final report; an Argon High read-only investigation was started next.

**Clean reload test, 2026-11-14:** With the previous GSM mocord stopped,
`0x812DAF50(0)` disabled LTE boot and `0x812DAF44(1)` held reset. We then
loaded the first `0x49e000` bytes of the phone's own `ltedsp.bin` into
`0x80468000`, called the chip-ID initializer, powered the SIM and started
the stock stack in its default LTE-capable mode. The transfer was verified
by SHA-256 (`c614c8bcfad8166f…`); the loader reported the full length.
Stock logged LTE DSP first power-on, but after a 12-second run LCONTROL was
still waiting (state 6) and LTE_layer1_adx had run only once. No DSP version
message was logged. A clean image alone therefore does not resolve startup.
The extra queue and loading-state reads in this run occurred **before** the
threads ran, so they cannot establish the post-start queue state. Full log:
`/mnt/data/agent-scratch/lte-clean/run.log`. The phone remained reachable.

The LTE access stratum never confirms because the task that powers LTE ("LCONTROL Task", prio 140) sits forever in
`LTE_adx_InitInterface` (0x81118C7E) waiting on a semaphore that only the LTE DSP's first VERSION response can post.
Stock released the LTE DSP from reset exactly as it does at a real boot, but on the phone the DSP produces no
memory writes and no mailbox message. So the missing piece is "the LTE DSP does not start/answer", not an interrupt line.
No extra interrupt line is needed for this handshake: the response comes through mailbox core 3 on line 69
(already forwarded). The cause of the DSP not running is NOT found (see section 6: candidates).

### 1. Trace from NAS power-up to the DSP wait (V unless marked)

1. App calls `0x8150B3EE(dual_sys)` (mnphone_api.c). NAS power-up function `0x810F710A` starts timer type 23
   ("AS_POWER_ON_GUARD_Timer", 20000 ms, set at emm_sm_timer.c:165 in the function near part1.c:90571:
   `*(0x81C49A6C+276)=20000`). This is the ~20 s.
2. `plm_lte_is_to_be_powerup` = `0x814F3900` logs `ue_prefer_rat[19]` -> LTE is powered (rat >= 16, section 5).
   `lte_nas_api_powerup()` -> LRRCA -> LRRC power-on handler -> PAL init `0x8134F480(a1, card)` (mar_pal_mimoon_rrc.c)
   which at its end calls `0x8116A9D2` (pal_sci_adx.c; decompiled line 470 of that function:
   `if ( sub_8116A9D2(v22) != 0 )`).
3. `0x8116A9D2`: `0x81118E06/0x81118E76` set mode bits in the shared word `0x80467E04`, then (once, flag 0x81C8E84C)
   `0x81118C7E(17)` = **LTE_adx_InitInterface, mode 0x11** (log: "LTE_ADX: LTE_adx_InitInterface, mode:0x11!").
4. `0x81118C7E` (layer1_adx_api.c):
   - `0x81118C18`: efuse slope/intercept (APC DAC) into `0x80467E1C..0x80467E28` (log "slope_p:0..." : efuse block 24 reads 0 under mocord);
   - `0x81118C58`: chip id `0x81C222B0` -> `0x80467E18` (log "chipid:0", see section 6);
   - clears/creates IRAM rings (command queue 0xE400, resp queue 0xE478, 12 slots) and creates semaphore
     "l1c_send_cmd_sema" (initial count 0) into `0x81C8E498`; sets `0x81C8E494 = 1` (IsDspLoadingCode);
     writes the mode to IRAM `0x10BF8` (= 0x11, read back on the phone);
   - `0x8167FE36` = **LTE_adx_dsp_init** (log "LTE_ADX:LTE_adx_dsp_init"):
       a. `0x812BA378(3, 0, 0x81866EC4, nullsub)` registers the **mailbox core 3** callback `0x81866EC4` (the DSP response handler);
       b. `0x8167FC98`: first power-on branch (`0x81C8E482 == 0`, log "LTE_ADX:1st poweron dsp"):
          `0x8167FC82` = `0x812DAF50(0)` (AON+0x24C bit0 = 0, boot enable off), `0x812DAF44(1)` (AON+0x130 bit16 = 1, DSP reset held);
          `0x81064F90(1)` powers the LTE DSP domain: PMU clr-alias writes `0x402B2044=0x1000000`, `0x402B20CC=0x20000`, `0x402B2034=0x3000000`
          (clear bits 24/25 in PMU 0x034, bit 24 in 0x044, bit 17 in 0xCC; +0x2000 is the clear alias, +0x1000 the set alias: I);
       c. `0x8171B334`: LTE calibration NV items (34, 21, 26, 27, 28, ...) copied to RAM starting at **0x806B0000** (V; not 0x80678000 as f286-bringup says: different firmware);
       d. `0x815B90D8(1)`: AON+0x6C |= 0x9620;
          `0x812DAF50(0)`, `0x812DAF44(1)` again, **`0x812DAF4C(0x40234200)`** = AON+0x248 boot vector, **`0x812DAF50(1)`** = AON+0x24C bit0 = 1 (boot enable),
          **`0x812DAF44(0)`** = AON+0x130 bit16 = 0 (**reset release**). Vector 0x40234200 << 1 = 0x80468400 = ltedsp.bin + 0x400 (I: same encoding as the GSM DSP's 0x250 value, docs/gsm-dsp.md).
          AON base: literal word at 0x815B91A4 = 0x402E0000 (V; armdis' Thumb literal comments are wrong).
       e. sets `0x81C8E47C = 1`, `0x81C8E47D = 1`.
   - then **`sub_812C954A()` = `0x8151DD8E(0x81C8E498, -1)`: take the semaphore with wait forever** (0x81118C7E, after `0x812C87F4(...,2)`), followed by a put (`0x812C9542`).
5. The semaphore is posted in only one place: the LTE_layer1_adx task `0x816140D6` (thread "LTE_layer1_adx", prio 12) on
   **response id 5 = DSP VERSION** (`0x816140D6`, `case 5u`): it prints "Dsp branch:..,code svn info:..,AON chip id:..,AON chip version:..",
   checks `IsDspLoadingCode == 1`, sets `0x81C8E494 = 0`, `0x81C8E496 = 1` and calls `0x8151DE7C(0x81C8E498)` (put).
   For mode 17 it also starts `g_LteDspAliveCheckTimer` (30 s, `0x8167FF4E`: "heart beat timeout and dsp lost connection" assert).
6. How the response reaches that task: DSP writes the response ring in on-chip RAM (resp queue at IRAM 0xE478: 12 slots, in/out indices; resp types
   0 downlink, 2, 5 VERSION, 7 assert, 0xA, 0xB, 0xF; payload addressed relative to 0xFBEC) and posts a **mailbox core 3** message ->
   AP receive HISR `0x81525194` (line 69) -> core handler `0x812D9DB2` -> callback `0x81866EC4` (core 3) walks the ring and sends signals
   (sender id 99) to the ADX task. Line 68 ISR `0x81525024` is the mailbox "send done" side.
7. After the semaphore take returns, `0x8116A9D2` returns 0, PAL init completes and LRRC goes on to confirm to NAS (the exact LRRC->NAS confirm sender
   after PAL init was NOT traced: U). NAS side: the failure message is `0x81109536` ("NAM_IND_AS_AL_powerOn_Confirm failure!", nam.c:14331), which asserts
   when the confirm's status word (msg+24) is non-zero; success sets bit (1<<msg+28) in `*(0x81C49A48)+164` and proceeds when the mask is 3. I infer the guard timer
   expiry (20 s) produces this failure confirm (U: the expiry path was not traced, but timing matches).

Where it blocks (V on phone, run1): `0x81C8E494 = 1` (still "loading"), `0x81C8E496 = 0`, `0x80467E14 = 0x55555555`, resp queue in/out at IRAM 0xE478 = 0,
mailbox out status `0x400A8014 = 0x5A5A0002` (nothing pending), thread "LCONTROL Task" prio 140 `state 6 runs 17` (suspended on a semaphore, ThreadX state 6),
"LTE_layer1_adx" `state 5 runs 1` (waiting for its first message). I: LCONTROL is the task that ran PAL init.

### 2. Interrupt lines registered by stock (calls to 0x811EAB44 = ISR register, 0x811EAB48 = HISR register)

Scanned every Thumb BL to these two entries in code.bin (research/lte/irqscan.py, output irqscan.out). Line = r0 at the call:

| Line | Kind | Registered at | Module (nearest index entry) | Meaning |
|---|---|---|---|---|
| 68, 69 | ISR 0x81525024 / HISR 0x81525194 | 0x815252C2 (`mbox`, table driven) | mailbox | **needed**: all DSP<->ARM mailbox cores, including core 3 = LTE |
| 71 (0x47) | ISR, handler 0x816F4A48 | 0x816F4CAA (called by 0x816F4D9E, `wl2_dma_link.c`) | WCDMA layer-2 DMA link done interrupt | not needed for LTE power-on (I) |
| 93 (0x5D) | HISR `0x81916673/0x8191667F` | 0x8191679E (`llc_cipher.c`) | GPRS LLC ciphering engine (register block 0x21C00000, only used in llc_cipher.c: V) | not needed for LTE power-on (I) |
| 113 (0x71), 115 (0x73) | HISR | 0x810693C8 / 0x810693E0 (`wl1c_rf_iram.c`, 0x810693B4) | WCDMA/LTE-side modem timer sub-controller (docs/modem.md) | keep claimed and masked; not part of the ADX handshake (the ADX code never uses them) |
| 10, 13 | HISR (0x80F31F5C) | usim_drv.c | SIM controllers | SIM, forwarded already |
| others | e.g. 0x13 LCD, 0x37 gx_udc USB, 0x24 keypad, 0x2D wrrc_cuu, 0x22/0x3D/0x7C/0x48/0x32/0x4F/0x51/0x36 (busmonitor, dmc_mpu, watchdog, tft, dma_phy, mm_timer), 0x8 gpio/spi/timer | | | not LTE |

Conclusion: the LTE ADX path (layer1_adx_*.c, LTE_Calibration_*.c) registers no interrupt of its own. It rides mailbox core 3 on 68/69. 71 and 93 are not
required for the LTE confirm (V that the ADX functions don't touch them; the roles of 71/93 are I from file names and register use).
The 0xE04xxxxx (XDSP) accesses in the decompile (part1.c 63207..63700, functions at 0x8115176E, 0x81151B6C) are in wl1c_fng.c = WCDMA layer 1: the stock LTE ADX path
does not touch 0xE0400000/0xE0480000 (V by grep over the decompile, the ADX/calibration files contain no 0xE04xxxxx literal; I that the f286 "XDSP" suspects are WCDMA-side).

### 3. LTE DSP image, RAM, what stock does to the DSP

Boot-time loader `0x80F4E04E` (init.c; V, reads literal pools):

| Partition | RAM destination | Length | Source file |
|---|---|---|---|
| BML CM4 Code (AB) | 0x80020000 | 0xD4000 | cm4.bin |
| BML GSM DSP Code | 0x80120000 | 0x300000 | gsmdsp.bin |
| BML LTE DSP Code | **0x80468000** | **0x49E000** (ends 0x80906000) | ltedsp.bin (partition is 8,126,464 bytes; only the first 0x49E000 are loaded) |

(0x80448000 from the task text is not a stock address: the shared block with the ARM-written words is 0x80467E00..0x80467FFF, just below the image.)
Other LTE RAM: calibration copy at 0x806B0000 (inside the image area), UL data memory 0x80926000..0x80A56000 (0x130000, `0x81680540`), 0x80D17500 (256 bytes cleared by InitInterface), IRAM rings 0xE400..0x10BFF.

What stock does at LTE power-on (code above): **no image reload**. It resets the DSP (boot enable off, reset held), powers the domain, writes calibration + shared words, sets vector, enables boot, releases reset.
The image is loaded once at boot by 0x80F4E04E. Mode 34 (not our mode 17) only resets the flag `0x81C8E482 = 0` so that the "1st poweron" branch runs again (still no reload). Later power-ons use the 0x80467E14 handshake (ARM writes 0x11111111, DSP answers 0xAAAAAAAA; 0x22222222 = "asleep") instead of a reset.

Measured on the phone (read-only; `mocord physsum` on RAM only, no 0xE0xxxxxx, no 0x4060xxxx):
- LTE image region vs ltedsp.bin, 16 KiB blocks (research/lte/physsum16k.raw, compared with FNV-1a as mocord computes it): 295 full blocks, **221 identical, 74 differ**
  (0x805C8000-0x805E8000, 0x805EC000-0x805F0000, 0x80600000-0x80604000, 0x8061C000-0x80620000, 0x80628000-0x80630000, 0x80688000-0x806A4000,
  0x806B0000-0x80734000, 0x80744000-0x8074C000, 0x80760000-0x8076C000, 0x80790000-0x80794000, 0x807A0000-0x807DC000). The code at the start (0x80468000-0x805C8000) and the tail are intact.
  The differing blocks are .data/.bss of a DSP that ran earlier (or calibration data at 0x806B0000, which matches ARM-written NV items). I.e. the image is still in RAM and is not corrupted at the start.
- CM4 area 0x80020000: hash differs from cm4.bin (data of a running/earlier-run CM4), but did not change over 5 s.
- Two stack power-on runs (run1, run2, 8 s each) followed by a re-hash: **no block of the LTE image or the shared words changed** (before vs after: identical), and the hashes
  did not change over 4 s idle. So after stock's release sequence the DSP wrote nothing to RAM: I: it does not execute (or is stuck before touching RAM). 
- AON after the runs (V): `0x402E0130 = 0` (reset released), `0x402E024C = 1`, `0x402E0248 = 0x40234200`, `0x402E006C = 0x80009620`, `0x402E0004 = 0x16BE0185`, `0x402E0134 = 0x3E300`;
  PMU: `0x402B0034 = 0x10402`, `0x0038 = 0x10501`, `0x003C = 0x10303`, `0x0044 = 0x10105`, `0x00B0 = 2`, `0x00CC = 0xC0`, `0xC0 = 0xE038000` (research/lte/pmu.log). Everything matches what stock writes.
- Shared words (V): `0x80467E04 = 0xAAC0`, `0x80467E10 = 0xAAAAAAAA` (set by PAL init), `0x80467E14 = 0x55555555` (not the 0x22222222 that stock tests at the sleep check; the meaning of 0x55555555 is U), IRAM `0x10BF8 = 0x11`.

Is a reload needed? U. Stock itself does not reload, and the code area is intact, so on paper no. But the data area is dirty from earlier runs (that is not what stock sees at its first
power-on), and no memory write at all happens after release, so a pristine reload of the first 0x49E000 bytes of ltedsp.bin (at 0x80468000, before release) is the cheapest thing to try (it can be done with mocord `load:`/dd of the partition file;
not done by me: no writes were allowed).

### 4. What did differ from stock in mocord (found, candidates for the stall)

1. **Chip id**: `0x80EAB256` (called from boot code 0x80F3C510; not part of 0x80F33EF2) copies AON `0x402E00FC` to `0x81C222B0` (and `0x402E00E0/E4`, `0x81C222BC=0xC0001`). Under mocord it never ran, so InitInterface wrote chip id 0 to `0x80467E18`.
   Tested: `call:0x80EAB256` before the power-on gives "LTE_ADX:chipid:98180001" and `0x80467E18 = 0x98180001`. **The DSP still did not answer** (run2, run3, run4, run6). So needed for fidelity, not sufficient.
2. Efuse block 24 reads 0 -> slope/intercept 0: only the PA power calibration (I), not a start condition.
3. `NV_LTE_READ read NV_LTE_MODE_CFG failed` (NV param_type 55) and `NVM ... param_type=55`: LTE mode config NV missing. The LTE calibration NV items 34/21/26/27/28 must exist
   with the exact lengths (0x8171B334 asserts on length) - they pass (no assert), so they exist.
4. The CM4: stock starts it at boot (init.c `0x80F4E00C`: PMU 0xCC clear 0x200000, copy 8 bytes to 0x50800000, PMU 0xB0 clear 0x100, AON 0x114 clear 1; docs/gsm-dsp.md). On the phone PMU 0xB0 = 2, 0xCC = 0xC0, AON 0x114 = 0 (consistent with started). Whether it runs: U. The LTE ADX code has no explicit CM4 dependency (U whether the DSP needs it).
5. PMU/AON setup for the LTE DSP beyond what `0x8167FC98`/`0x8167FE36` do (clocks, AON `0x010`, `0x134 = 0x200` per f286, DSP INTC enables): stock's own registers were written by stock code, but stock's **boot-time** register state (from Spreadtrum boot / `0x80F4xxxx` init and the Linux launcher) may differ from what Linux leaves. I did not find a stock function that sets a clock gate specific to the LTE DSP besides the ones above.

### 5. Can LTE be left out (GSM only)? (NAS / MN side)

- `plm_lte_is_to_be_powerup` is `0x814F3900(card)` (PS/stack/nas/plm). It copies `ue_prefer_rat` into the PLM structure (`+60`, via `0x81508990`) from the MN table byte `0x81C26A77 + 7*card`
  (V: phone reads `0x81C26A74 = 0x13000700`, so byte 0x81C26A77 = 0x13 = 19) and returns **true iff ue_prefer_rat >= 0x10** (16/17/18/19 are LTE modes: 17 LTE+GSM?, 19 = all; values 1 = GSM, 2 = UMTS, 3 = GSM+UMTS; I from `0x814F38D8`).
  So "GSM only" means ue_prefer_rat = 1 (or 3).
- The table byte is rewritten at power-on by `0x81506CE0(card, mode_type, &rat, ...)` (called from 0x81508738, 0x8150823A, 0x8150AFE6): for most request types it yields 16..19 when the per-card capability byte `[*(0x81C25D60)+15+card]` is non-zero, and 3 when it is 0 (label 48 in the decompile: I).
  Phone: `*(0x81C25D60) = 0x82C2508C`; `+12 = 0x05` (product_form, NV param_type 66 / 0x42), `+13 = 1`, `+15 = 0x03` (card0), `+16 = 0x00` (card1).
  `+15/+16` come from **NV item 80 (0x50)** bytes 0/1 through `0x81507170` (part0.c ~9889, stack_config): values {3,6,8,9,21,24,73} -> LTE class (3 if both `0x81507140` and `0x81507112`), {2,4} -> 2, {1,5,7} -> 1, other -> 0.
- Also: work mode byte `[*(0x81C25D60)+1542]` = 19 (V: `0x82C25692`), `lte GetWorkMode is 2`; it is set to 19 (or 20) at mnphone init (part0.c ~259813) when product_form `[+12]` is 5 or 2. Values 0x10..0x13/19/20 count as LTE modes in many places (`0x81505A08`).
- Experiments (V, run4 and run6): (a) overwriting the table word `0x81C26A74` with `0x01000700` after start-up, (b) clearing the card0 capability byte (`set:0x82c25098:0x00ff0105`): both were overwritten/ignored; the log still said `ue_prefer_rat[19]`, LTE_adx_InitInterface ran and the 20 s assert came. So these two bytes are not enough; the real inputs are NV item 80 / product form NV 66 read at start-up (before 0x80F33EF2 finishes) and the work mode byte. A run with the work-mode byte also forced was refused (permission), so U whether forcing `+1542` to a non-LTE value, or editing NV 80/66 in nv.bin before start, gets GSM-only to power up without the assert.
- Also U: success in `0x81109536` needs the mask `*(0x81C49A48)+164 == 3` (two AL confirms); which two ALs are required in a GSM-only configuration was not traced.
- The ^SYSCONFIG attempts (`AT^SYSCONFIG=13,3,2,4` -> CME ERROR 65536014) come from the user-image AT layer, not traced here.

### 6. What Linux/mocord must provide, in order of importance (and what I could not settle)

1. A running LTE DSP that answers: the VERSION response (resp id 5) on **mailbox core 3** through AP-target line 69 (and 68). Nothing but the DSP itself can produce it. U why the DSP does not run after the verified
   release sequence; remaining candidates: (a) dirty/stale DSP image data (try a clean reload of 0x49E000 bytes of ltedsp.bin to 0x80468000 before the power-on; the code part is intact);
   (b) a boot-time hardware state the stock kernel sets up that Linux/the launcher lacks (clock gate, AON 0x010/0x134 bits, DSP INTC/mailbox enables: f286 lists `0x402E0004 |= 0x16BE0000` (present), `0x010 |= 0x30400` (present: 0x386FF), `0x134 = 0x200` (phone: 0x3E300, differs));
   (c) CM4 not actually running; (d) ECC/bit flips in the RAM image (f286 suspect: the 221 intact blocks at least match the partition exactly).
2. Lines 68 and 69 forwarded and serviced (already done), mailbox drained of stale messages before taking the line (already in mocord `mbox_drain`). 113/115 keep claimed and masked. 71, 93: not required.
3. The shared RAM must stay intact and be at stock's addresses: `0x80467E00..0x80467FFF` (shared words written by ARM, read by DSP), LTE image `0x80468000..0x80906000`, calibration `0x806B0000..`, UL data `0x80926000..0x80A56000`,
   `0x80D17500` (256 B), and the DSP-visible on-chip RAM `0xE400..0x10BFF` (rings; `0x10BF8` = mode). All of these are outside Linux's RAM today (Linux uses 0x81000000.. only; checked by docs/modem.md), and the rings are mapped by mocord at physical 0xE400 (assumption from docs/gsm-dsp.md: virtual = physical).
4. Chip-id/revision globals: call `0x80EAB256` before the power-on (sets `0x81C222B0 = 0x98180001`, `0x81C222B4/B8/BC`). Cheap fidelity fix (tested: the id reaches `0x80467E18`).
5. LTE NV: items 34/21/26/27/28 (calibration, present) and NV_LTE_MODE_CFG (param_type 55, missing: log "NV_LTE_READ read NV_LTE_MODE_CFG failed"); efuse block 24 reads 0 (power calibration only).
6. Be aware of the blocking design: with no DSP answer the LRRC "LCONTROL Task" blocks forever (wait -1), and the NAS guard timer (20 s) then asserts; a stub that posts `0x81C8E498` would only move the failure
   (IsDspLoadingCode would stay 1, later commands "sending interrupt to DSP ... when DSP is loading" assert at layer1_adx_api.c:244). A GSM-only configuration (section 5) is the alternative way out, still U.

Files: /mnt/data/agent-scratch/research/lte/ (run1..run6 .log/.out, physsum16k.raw, physsum_after.raw, pmu.log, aon.log, irqscan.py/.out, run-lte.sh, run-rat.sh, run-flag.sh).
No repo files were edited; no mocord change was needed (the extra probes use `get:`, `pr:`, `chain:`, `physsum:`, `set:`, `call:` of the existing mocord).

#### 2026-11-15, after a reflash (download mode + fresh boot)

`phone-lte-iso.sh v0` as the first modem test after the owner's flash of d158ca3f (uptime under 2 min; phoned had
already started mocord at boot and was stopped by the script): **DSP still silent**, 0x80467E14 = 0x55555555, shared
0x80467E10 = 0xAAAAAAAA as written by stock. A flash with download mode is not a cold power cycle (the battery stays
in), so the "stuck state that only a power cycle clears" suspect is still open: next is a battery pull, then v0
before phoned starts (boot with `/sdcard/.weaveros/mocord/disable` or similar to keep phoned off).

#### 2026-11-15, run c0 (write image 2a063754, phoned kept off at boot)

Isolated release `phone-lte-iso.sh c0` as the first modem use after boot (uptime ~1 min; whether the battery was
pulled is not confirmed): **DSP silent** (0x80467E14 = 0x55555555, 0xE478 = 0x30002 unchanged, PMU 0xC0 LTE_P1 stays 7,
PMU 0x28 stays 0x2010204).
Outside reviews (/mnt/data/agent-scratch/lte-review/codex-screen.txt, agy.md):
- 0x55555555 appears once in ltedsp.bin (offset 0xB4EBA) next to the word address 0x40233F0A = 0x80467E14>>1: the
  DSP firmware writes it (codex, I strong). 0x11111111 -> 0xAAAAAAAA is the deactivation handshake; cold power-on success
  is VERSION only.
- PMU 0x34 before the power-on: working v0/v1 0x2010402 (bit 25 FORCE_SHUTDOWN set, domain off: 0xC0 bits 14:10 = 7);
  every failing run incl. c0 0x1010402 (bit 24 AUTO_SHUTDOWN_EN, domain already on: bits 14:10 = 0). But v4 forced the
  domain off (0x34 = 0x2010402, 0xC0 = 0xe039ce0) and powered it on again, and the DSP stayed silent: a fresh domain
  power-up alone is not enough.
- Codex: no verified safe extra LTE subsystem reset exists in the stock path it traced; 0x80EAB51A(1) (0x402B10CC,
  0x402B1044, 0x402B1034) is a stronger helper but its known caller passes 0.

#### 2026-11-15: the DSP comes back after a PMIC power-off (reproducible recipe)

**Cause of "never came back": state that survives warm reboots and download-mode reflashes, cleared only by a real
power-off.** Recipe (no owner needed while USB is connected: the PMIC powers the phone straight back on, ~6 s):
1. keep phoned from starting at the next boot: `mv /sdcard/.weaveros/mocord/phoned phoned.off`;
2. `sync; poweroff -f` (the pmic driver's power-down bit, stock POWER_PowerOff); the phone returns by itself with
   USB power; Linux clock starts at 00:00 (RTC reset or not yet read);
3. `mv phoned.off phoned` (phoned not yet running), then run the LTE test before anything else touches the modem.
Results on that boot:
- p0 (`phone-lte-iso.sh p0`): **DSP runs**: 0x80467E14 = 0xAAAAAAAA, PMU 0x28 0x2010204 -> 0x1010204,
  PMU 0xC0 0x380e0 -> 0x38000 (LTE_P1 on), 0xE478 = 1. Before release PMU 0x34 = 0x2010402 (domain forced off) as in
  the old working runs.
- n1 (`phone-lte-test.sh n1 60`, full stack, right after p0): "LTEDSP_Ver[64]: Dsp branch:117a, svn ddaf", then
  the same real-time assert as f1: mar_pal_mimoon.c 0x94c ("no idle subframeInd buffer"), this time before the
  cell search output.
Next: the subframe real-time problem (section 0 "Next blocker"). Every experiment that ends in an assert may leave the
DSP stuck again: repeat the power-off recipe before each attempt.

#### 2026-11-15: real-time measurements in LTE mode (LTE agent 5), runs r1..r9

Logs: /mnt/data/agent-scratch/lte/rN.log (script output) and rN-mocord.log (mocord's whole log). Each run followed the
power-off recipe above. Run with
`LTE_ENV="MOCORD=<test build> MOCORD_RTPROF=1 MOCORD_PREFAULT=1 MOCORD_LTEPOLL=1" scripts/with-phone.sh scripts/phone-lte-test.sh rN 60 prio:LGRANT+Task:11`
(the test binary must be named `mocord`: lte-test.sh checks `pidof mocord`, and a differently named binary let phoned
start a second mocord in r1). Images: r1..r5 on the old UserImg, r6..r9 on e0c9a9ff (wcn uapi 2, FM); no LTE
difference between the two.

**New mocord switches (all off by default; GSM path unchanged apart from the unaligned guard):**
- `MOCORD_RTPROF=1`: real-time profiler. Per stock thread: run time, longest run, where it ended. IRQ deferral and
  handler time histograms, timer lateness, interrupts-off stretches (`h_tx_intctl`), emulated I/O count/time per stock
  pc, printf count/time, subframe ring level (`*(0x822F34DC)`, byte 0 = write index, byte 1 = read index), and a
  4096-entry event timeline. Every run longer than 2 ms records page faults, voluntary/involuntary switches
  (getrusage), CPU time, end pc and the signals received. Report: on a stock assert, or the AT-port command `!rtprof`
  (lte-test.sh sends it at the end).
- `MOCORD_LTEPOLL=1`: the idle loop uses a 1 ms ppoll instead of sigsuspend. While idle it runs the core-3 callback
  0x81866EC4 if the LTE response ring has entries (`*(u16*)*(0x81C8E4A0)` != `*(u8*)0x81C8E47E` and 0x81C8E496 set).
  It found 0 waiting responses in r6..r9, so it is probably unnecessary (I).
- command `prio:NAME:N` (spaces as `+`): calls stock `_tx_thread_priority_change` 0x80E68871 (Thumb, the
  non-checking core). The error-checking entries 0x80E67F18/0x80E67EA4 return 0x13 when the caller is not a thread.
  `prio:LGRANT+Task:11` prints "LGRANT Task: priority 13 -> 11 (status 0)".
- Unaligned guard in `access_reg` (always on): an unaligned access to device space (>= 0x20000) reads 0 and drops
  writes, logging the first 8. Stock's NVM Idle task reads **0xE0010002** from pc 0x81519C3A and 0x812C37AC (390+
  times per LTE run, 8 logged in GSM mode too). It is an alignment fault (SIGBUS), not a bus wedge, which settles
  candidate 1 in section 0 (V). GSM verified with this build (c44e8fd7, installed 2026-11-15): COPS 602-02, data
  10.39.128.77, ping OK.
- signal/hook stacks aligned to 16 (a 4-aligned hook stack broke `%llu` in printf).

**Measurements (V):** steady connected mode, per 1 ms subframe: IRQ 69 -> hisr0 -> ADX -> LGRANT -> LDATA -> idle in
about 300 us. IRQ deferral max < 1 ms. Handlers 30..90 us. Emulated I/O about 3.7 us per trap (140..315 ms per run):
not the bottleneck. printf costs 40..78 us per line. The clocksource is 32 kHz (30.5 us resolution). Stock's
"cpu_percent:100%" means nothing.

**Cause 1, page faults (V, r2..r4):** stock threads (LCONTROL, LDATA, MM, ...) had "runs" of 3..12 ms with 0 us of CPU
time, 0 signals and 3..4 voluntary blocks. Each ended at a stock function entry (0x813D7FF4, 0x8162CFEE,
0x812D0ED4, 0x810FD156): first-touch page faults on code.bin, which is a file mapping read from the SD card. No signal
(IRQ 69) is delivered while the process waits for I/O, so 8 subframe indications queued and stock asserted
(mar_pal_mimoon.c:2380). Fix: `MOCORD_PREFAULT=1` (existing switch: touches all 12.7 MB of code at start).
MemAvailable stayed about 8 MB and swap was not needed.

**Cause 2, DSP bursts (V pattern, I cause):** with prefault there were still occasional 20/40 ms gaps. The AP was idle,
no IRQ arrived and the ring in-index did not move (checked every 1 ms by LTEPOLL). Then one IRQ came with 8 or more
subframe indications, and ADX (prio 12) filled the 8-slot ring before LGRANT (13) ran -> assert (r5, r7). Probably a
connected-mode DRX-like pause in the DSP (I). Fix: raise LGRANT above ADX with `prio:LGRANT+Task:11`. In r9 the ring
never held more than 1 entry.

**How far LTE got:**
- r2..r4 (profiler only): DSP VERSION, RAR, assert about 1 s into connected mode.
- r5 (+prefault): 48 s, RRC connected, network AUTHENTICATION REQUEST ("Receive usim_al_usim_api_AUTHENTICATE_ASYNC"),
  T3410 expiry "New EMM cause = 17", then a subframe assert after a 40 ms DSP gap.
- r6 (+LTEPOLL, 90 s): no subframe assert for about 70 s, 5 attach attempts. Died on the WCDMA fallback:
  `drv_rf_ic_comanche.c 0x633: wcdma apply GPTA fail, because gpta is busy!` (WTX Task ran 228 ms).
- r7 (NAS/SIM traces `MOCORD_TRACE=20,64,84,88,104,156`): the USIM got AUTHENTICATE APDU `00 88 00 81 22 10 <RAND> 10 <AUTN>`
  and EMM sent message 0x53 (AUTHENTICATION RESPONSE). Then the network was silent.
- r8: prio refused (0x13, checking entry), WCDMA GPTA assert at about 70 s.
- r9 (prefault + LTEPOLL + LGRANT 11, 60 s): **no assert, ran the whole time**. 31005 interrupts, 5 attach attempts,
  5 AUTHENTICATE, final `+CEREG: 2,8,"3B10","04D8B520",7`. PLMN 602-02, PCI 0x19A, CSQ about 40.

**Next blocker: attach stops after AUTHENTICATION RESPONSE.** After authentication, UL MAC carries only padding/BSR
(LCID 30/31, Long BSR 0): the UL NAS message (RRC ULInformationTransfer on SRB) apparently never reaches the network.
The network retransmits AUTH REQUEST about 4 times, then the attach fails (I). Next steps, in order:
1. Trace RRC/PDCP/RLC UL (find their trace modules) to see whether the RRC encodes the ULInformationTransfer and
   whether RLC queues it on SRB1. Also check if a security/integrity step (the SNOW/AES engine, an emulated I/O
   block) silently returns 0 under Linux.
2. Avoid the WCDMA fallback (GPTA assert): set an LTE+GSM network mode without WCDMA (AT+SPTESTMODEM or NV mode).
3. Timer lateness up to 300 ms (POSIX timers expire in the ktimers FIFO 1 thread, delayed while mocord runs at FIFO 50):
   consider a FIFO helper thread with clock_nanosleep for the tick. Interrupts-off stretches reach 5..14 ms
   (0x81567347, 0x81519DFF).
4. Only then put LTE mode (prefault + LGRANT priority) into phoned, behind an LTE-only switch.

**Power-off recipe caution:** a `mv phoned phoned.off` followed directly by `poweroff -f` once left phoned as a 0-byte
file after the reboot (FAT not flushed), and GSM stayed down until phoned was restored from the repo. Keep a copy
(`cp phoned phoned.keep`), `sync; sleep 3; sync` before the power-off, and check `[ -s phoned ]` after the boot.

#### 2026-11-15: attach stops at the SECURITY MODE COMMAND, the SEC engine never completes (runs r10..r15)

Logs: /mnt/data/agent-scratch/lte/r10..r15(.log, -mocord.log). Traces: `MOCORD_TRACE=64,104 MOCORD_TRACE_RATE=3000`.
The default rate of 100 lines/s suppressed exactly the EMM lines that matter (r7: "mod 104: 129 lines suppressed").

**What the air interface shows (V, every run r5..r15).** The UL MAC log line `MAC_SubHeader_UL_MSG: LCID=1` gives the SRB1 PDU size:
1. DL SRB1 46 bytes = AUTHENTICATION REQUEST; the USIM answers (AUTHENTICATE APDU, `DB` success, RES/CK/IK/Kc, 90 00).
2. UL SRB1 17 bytes = AUTHENTICATION RESPONSE, RLC-acked by the network (DL LCID 1, 2 bytes).
3. DL SRB1 37 bytes = NAS SECURITY MODE COMMAND (`nam.c | 5D`). In the first attempt of every run the UE sends nothing
   back (only RLC STATUS). The network repeats the SMC twice (3 in all), then T3410 expires (`New EMM cause = 17`). In later
   attempts the UE sends two 13-byte SRB1 PDUs, the network answers with a 9-byte DL (probably RRCConnectionRelease) and EMM
   goes back to state 1 (I: what the 13-byte PDUs are is not decoded).
The UL after authentication carries only padding and a Long BSR of 0 (LCID 30/31), as seen in r9.

**EMM side (V, r10 traces; decompile 0x811717BE = scm.c SMC handler).** The SMC is accepted. The UE security capability
replay is compared (`f0 f0 f0 f0` / `e0 e0 60 60`), and the HashMME check passes (`0x6801348 | 0`: byte +369 = 0). The handler's
result `0x6800bdb | 0` = success, and security parameters are configured (`CMD_SEC_AL_CFG_SECU_PARA`, sec_al `| 2` twice).
Then sec_al 0x812413AC (`CMD_SEC_AL_CIPHER_AND_INT_PROTECT`, trace `474 3` = security header type 3) builds a
`commonPDCP_Request` and posts it to the LRRC HAL (hal.c, 0x815A179A -> queue *(0x82664DB4), thread "HAL serve msg
queue" 0x815A1736). The reply handler 0x812409C0 (sec_al ids 0x6800644..) is never reached after the first SMC.

**HAL -> SEC engine (V by decompile).** 0x815A10EC: with keys set (+64/+68 != -1) the job state becomes 1 and
0x815A0DE2 queues it on the "PDCP HW Processing Request" queue *(0x82664D50). Completed jobs are popped by 0x8159F2F0
and passed to 0x812409C0. The hardware is `sec_phy.c` at **0x60810000**:
- command FIFOs at 0x60811000 / 0x60811800 (0x8183FCAE/0x8183FDBC, `++0x81C5B6C0` per submit);
- status 0x60810028 (bits 8/6/4/2/0, bit 31 = fifo full), acknowledged through 0x6081002C;
- enable 0x60810010 bit 0, interrupt enable 0x60810024 = 0x144, 0x60810210 = 0;
- AHB clock 0x60830034 bit 3 (set/clear aliases 0x60831034/0x60832034 = 8), reset 0x60830060 bit 14.
Init is 0x817F4DB4 (called by 0x817E9068 with the "Sec hal Event" group). It registers **ISR 0x8183FA61 on line 54 (0x36)**
and enables it. The ISR sets the event that the "SEC_FREQ" thread (entry 0x817EEC5D, prio 48) waits for; that thread calls the
HAL callback 0x8159ED9E (stored at 0x826B51FC+0x34), which posts the completion back to the HAL queue.
Section 2's table filed 0x36 under "not LTE"; that is wrong.

**Measured (V, r13/r15, new AT-port command `!sec`):** `sec: submitted 1 completed 0 state 0 ahb34 0x18 rst60 0:
10=1 24=144 28=0 2c=0 30=0 34=110000 38=f010000 3c=0 40=0 44=33300 210=0` from t=2 s (before any attach) to the end.
- One command was taken right after stack start-up. It sits in the buffer (0x34 = 0x110000, manager 0x38 = 0x0f010000) and
  no status entry or interrupt bit ever appears.
- The submit counter stays at 1, so the SECURITY MODE COMPLETE job is never even handed to the engine: it waits behind the
  stuck first job.
- `MOCORD_SECPOLL=1` (new) polls status while jobs are outstanding and runs stock's line-54 handler. It made 7371 checks
  and found 0 hits in r11.
- So the missing interrupt is not the cause. The engine does not run at all.

Not the cause (V): stock's heap is stock's own physical DRAM (`native:alloc` removes mocord's allocator hooks), clock bit 3
is on, reset is released, and the engine is enabled. Linux never touches 0x6081/0x6083 (no driver/DT user).
Candidates (U, ranked):
1. A bus/clock path the engine needs as an AXI master that the boot clock code (IRAM 0x878, 0x71400008..0x71700008)
   sets and that is different now. Stock's own SEC debug dump 0x8159ECEC prints `0x71500000` next to the SEC registers.
   docs/lte.md above warns that the 0x7140 block has a low safety margin; read 0x71500000..0x7150000C with the watchdog armed.
2. The first job is malformed under mocord (bad buffer pointer or key handle), and the engine stalls on it. Find who
   submits it before t=2 s (break on 0x8183FCAE/0x8183FDBC with `hook:`) and dump the descriptor (`*(r0)` 40 bytes).
3. Bit 4 of 0x60830034 / other modem AHB enables (0x60830034 = 0x18: only bits 3 and 4 set).
4. A SEC job needs a key load or "manager" start command first (0x60810210 is written 0; MANAGER_BUF_STAT 0x0f010000).

**LTE+GSM network mode (V, r14/r15).** `AT+SPTESTMODEM=21,254` after the SIM power-on and before the stack power-on
(lte-test.sh `LTE_MODE=21,254`). The query answers `+SPTESTMODEM: 21,254,0,19,3,1`. Decompile 0x81507C00: mode 21 ->
0x81507A6A(0, RAT 17, 3, 0, 255, sim). Mode 6 (default) = RAT 19 (LTE+WCDMA+GSM), 24 = RAT 18, 10 = GSM only (RAT 0).
In r15 (70 s, prefault + LTEPOLL + LGRANT 11 + SECPOLL) there was no WCDMA assert (r6/r8/r10 died on
`drv_rf_ic_comanche.c 0x633` GPTA busy or `wl1c_rf_iram.c 0x61d` WSLP_Get_FRC). After the failed LTE attaches, the stack fell
back to GSM and registered: `+CREG: 2,1,"57E5","00008C76",3` at t=54 s, `+CEREG: 2,0`. So an LTE-first phoned mode with GSM
fallback looks possible once the SEC engine works.

Other observations: `LTE_ADX: CMD REGION IS FULL` (layer1_adx_api.c 0xdd) killed 2 of 6 runs within 2 s of the
start (r12, r14; LTEPOLL off in both). r15 with LTEPOLL had none, so keep LTEPOLL on. One `mbox_phy.c 0x149` assert
happened in normal GSM operation (installed mocord c44e8fd7) at 00:23:05; phoned restarted the modem and GSM came back
in 30 s. Its origin is not known.

**Run recipe now:** `bash /mnt/data/agent-scratch/lte5/cycle.sh` (power-off recipe with phoned copy/restore), then
`LTE_ENV="LTE_MODE=21,254 MOCORD=<build> MOCORD_SECPOLL=1 MOCORD_LTEPOLL=1 MOCORD_PREFAULT=1 MOCORD_RTPROF=1"
scripts/with-phone.sh scripts/phone-lte-test.sh NAME 70 prio:LGRANT+Task:11`.

#### 2026-11-15: SEC engine fixed with bounce buffers, attach completes (runs r16..r19)

**Correction to the section above.** The `!sec` counters 0x81C5B6C0/0x81C5B6C4 read 1/0 from start-up on, before
any submit. That is their idle value, not a stuck first job. What was really going on:
- New mocord command `spy:ADDR` (up to 4): it logs the arguments and the descriptor, then runs the original. On
  0x8183FCAE (r17/r18) it showed the first SEC job only at SMC time.
- Descriptor (staging struct 0x826B51FC, 40 B): +4 COUNT, +8 bearer/direction, +12/+16 key pointers (FCAE copies the
  keys into the FIFO, so they need no DMA), +20..+27 packed flags, **+28 input node, +32 output node**.
- A node is 32 B: {0, 0, data, len, len, 0, ctx, 0}. First job: input data 0x83279E00, 27 B. It is the received DL SMC
  (`37 57f402a1 00 07 5d 22 ...`), so the job is the integrity check of the SMC with the new key. Output 0x8327C600, 21 B.
- All of these are in stock's heap (DATA_HI 0x826B7000..0x83FE0000), which mocord maps private and anonymous.
  Physically they are Linux RAM (Linux has 0x81000000..0x83FE0000), so the engine is told to DMA Linux's memory and
  never completes. It is probably stopped by a bus or memory-firewall error (I). It never wrote there as far as we know.
- LTE UL data buffers (0x80906xxx..0x80907xxx, "UL data memory") are physical already and were not the problem.

**Fix (V, r19): `secbounce` (mocord command, LTE only).** It hooks 0x8183FCAE. For each command it:
1. copies the input node and data into a slot at physical **0x80FF0000** (8 slots of 4 KB, /dev/mem, uncached) and
   prepares an output node there;
2. points +28/+32 at the bounce slot, runs stock's writer, then restores the descriptor;
3. when the engine raises a status bit (MOCORD_SECPOLL, before stock's line-54 handler), copies the outputs back.
The 0x80E65000..0x81000000 range is the start of stock's kernel image as the boot loaded it. mocord runs a private copy,
Linux's RAM starts at 0x81000000, and no DSP uses it.
Known limitation: on each completion every busy slot is copied back. That is right while jobs complete in order and
one at a time, as seen. A busier PDCP data path needs the per-job status entries (0x60813000/0x60813800,
`sub_8183FB5C`).

**r19 air log:**
- DL SMC (37) -> bounce 1 (check, 27 B) and 2 (protect, 19 B) -> UL SRB1 29 B = NAS SECURITY MODE COMPLETE.
- DL 10 B = RRC SecurityModeCommand -> bounces 3/4 (AS integrity) -> UL 9 B = RRC SMC Complete.
- DL 28 B -> bounces 5/6 -> UL 85 B (ESM INFORMATION / UE capability, not decoded).
- DL 229 B -> bounces 7..9 = RRCConnectionReconfiguration + ATTACH ACCEPT. EMM: `Timer type to be stopped = 19`
  (T3410), `EPS Registered Type 3 -> 2`. NV writes of the EPS context follow (fail as usual: no flash NV).
- bounces 10/11 -> UL SRB2 (LCID 2) 51 B = ATTACH COMPLETE, acked by the network (DL LCID 2, 2 B).
- Then `!! stock assert: LTE_ADX: CMD REGION IS FULL` (layer1_adx_api.c 0xdd), about 10 s after the stack power-on,
  before lte-test.sh's first status poll. So +CEREG 1 was never polled.

**Next blocker: `CMD REGION IS FULL`.** The ARM->LTE DSP command region has 6 slots (in/out index). It killed 4 of 9
runs in this session: r12, r14 and r16 within 2 s of the start, and r19 right after the attach, when the data bearer is
set up and more DSP commands are queued. The DSP did not take commands for a while; earlier runs showed 20/40 ms DSP
silences. Next: find the out-index consumer and what the DSP waits for (a mailbox ack, the LTE timer lines 113/115 that
mocord holds masked, DRAM latency), and measure with the RTPROF timeline around the assert.

**Static side (asked by the lead), for the record:** stock writes only 0x60810010/24/2C/210 of the SEC block, and the
0x6083 clock enable/reset through 0x6083x034/0x6083x060. No key-load or start step was missing. The 0x7150xxxx
interconnect was not read (not needed).

**Recipe:** `LTE_ENV="LTE_MODE=21,254 MOCORD=<build> MOCORD_SECPOLL=1 MOCORD_LTEPOLL=1 MOCORD_PREFAULT=1"
scripts/with-phone.sh scripts/phone-lte-test.sh NAME 60 prio:LGRANT+Task:11 secbounce` after cycle.sh.

#### 2026-11-15: CMD REGION IS FULL = mocord stalls of 7..50 ms (SD-card page faults), runs r20..r36

**The region (V, decompile):** `LTE_ADX` L2 command region in on-chip RAM. Header at `[0x81C8E4B4]` = 0xE444:
u16 usInIndex (ARM writes), u16 usOutIndex (the DSP writes). 6 slots of 440 bytes at 0xF160 + 440*i. Allocator
`0x812C8952` asserts at layer1_adx_api.c 0xdd when in+1 == out. Commit `0x812C89AE` writes {12, 440, 440*i},
advances in and rings mailbox core 3 (`0x812BA3F4(0, 3)`). There is no flow control and no semaphore on it:
stock assumes the DSP takes every command within the subframe. The other rings: 0xE400 = L3 command ring
(8 slots), 0xE478 = DSP response ring (12 slots, ARM advances out).
The producer is `LGRANT Task`, through pal_sci_adx.c `0x8116AF5E` (msg 33), **one command per 1 ms subframe** (V, r29..r31 history).

**New mocord tools:** `adxwait[:MS]` replaces the allocator. It logs the last 16 commands (time, in, out, thread)
and the ring headers, the DSP-shared flags 0x80467C00..0x80467E40 and the line-69 count when the region is full.
With MS > 0 it waits for the DSP in 1 ms stock sleeps before falling through to stock's assert.
With MOCORD_RTPROF, every non-raw hook that takes 3 ms or more is logged (`slow hook`), and a long thread turn
shows the printf/usleep time in it. Each first-touch device page is logged (`io page`), and the rtprof header gives CLOCK_MONOTONIC.

**What the DSP does (V):**
- Early deaths (r26, r29, r31, r32): commands go out at exactly 1/ms. Then mocord stands still for 13..23 ms (a
  "long run" of whatever thread is current, about 0 us CPU, 4..6 voluntary switches, timer 23..100 ms late). After it, LGRANT
  works through the backlog of subframe indications and issues 5..6 commands within 1 ms. The DSP takes one per
  subframe, so the region overflows.
- Post-attach deaths (r20..r24): the same 22 ms stand-still (in `MM Task`, just before `TCPIP_SetState` in the
  user image) right after ATTACH COMPLETE. Here the DSP **stops for good**: no line-69 interrupt, out index and
  0x80467C04 frozen for 6.6 s (r22, adxwait:5000). Still, r20..r22 got `+CEREG: 1,"3B10","04D8B53E",7` and
  `+CGEV: NW PDN ACT 1` (IP 62.240.110.198) from what had already arrived: **LTE registration was reported** (V, AT).
- Waiting in the producer does not help: in r28 the DSP itself asserted while LGRANT waited
  (`dsp assert:0x0,0xea,0x2222,0xa0a: LTEDSP: dsp assert, reason 0`). The DSP needs its per-subframe commands on time.

**Why mocord stands still (V):**
- Probes at SCHED_FIFO 90 and 60 (`rtlat`, wakes every 1 ms) ran alongside LTE runs r33/r34. They saw no stall
  while mocord saw 25..82 lateness events of 5 ms or more. So this is not system-wide latency, not RT throttling,
  and no other thread was competing. (The kernel is now 6.12 PREEMPT_RT; the mocirq threads run at FIFO 80.)
- A /proc/PID/wchan + /proc/PID/stack sampler (`wwatch`, FIFO 95) during r35/r36 shows mocord in **D state in
  `filemap_fault` -> `folio_wait_bit_common` / `mmc_blk_rw_wait`**: instruction (`do_PrefetchAbort`) and data
  (`do_DataAbort`) faults on **file-backed pages read from the SD card**, 4..11 ms each, back to back. r36 died
  right after a 7 ms `mmc_blk_rw_wait` plus a 7 ms `folio_wait` in `T_P_ATC` (15.4 ms turn).
  Those pages belong to stock's **user image** (0x88000000, mapped from user.bin on the card; MM, ATC, tcpip,
  MN code live there). lte-test.sh/phoned run with `MOCORD_LOCK=core`, which leaves that image pageable. Even when it is
  locked on fault (`MOCORD_LOCK=user`, r36), the first touch of a page still reads the card. Code that LTE
  reaches only after attach (AT, tcpip, NAS) is touched for the first time exactly then.
- Not the cause: printf (30 us), SCI_Sleep fallbacks (0), slow hooks (none at the stalls), polling by lte-test.sh
  (`LTE_QUIET=20`, r30: same stall), mocord priority (MOCORD_RT=70, r32: same).

**Fix being tried (r37/r38 below):** `MOCORD_UPAGES=FILE` keeps a bitmap of the user-image pages seen resident. They are saved on a stock
assert, on `!upages`, and by lte-test.sh at the end. On the next start they are touched before stock runs; with
`MOCORD_LOCK=user` they stay locked. Runs r37/r38 below.

**r37/r38 (MOCORD_UPAGES + MOCORD_LOCK=user, adxwait:50):** r37 collected 1153 of the 4480 user-image pages
(4.5 MB). r38 prefaulted and locked them (1313 after the run). Both runs still ended with
`dsp assert ... reason 0`, because adxwait:50 made LGRANT wait. Use plain `adxwait` (measure only) from now on.
In r38 the stand-still that started it was **not** a page fault (majflt flat). It was a **SIM0 interrupt storm**:
line 10 fired 25 times within 2 ms and `hisr1` (the SIM HISR) ran about 7 ms in 1 ms turns. A HISR is above every
thread, so LGRANT waited 10 ms and then issued 6 commands at once. Under mocord each forwarded interrupt costs
30..60 us (signal, LISR, HISR switch) where stock spends a few. A fast SIM byte stream (USIM reads/updates around the
attach) therefore eats the CPU.

**State and next steps (honest):**
- Verified: LTE registers (`+CEREG: 1/2,1 ... ,7`, r20..r22) and the default bearer is activated by the network
  (`+CGEV: NW PDN ACT 1`, IP 62.240.110.198), all after the DSP had already stopped. No data passed over LTE yet.
- The blocker is mocord's own real time: every stand-still of 10 ms or more in the first ~20 s of LTE kills the
  DSP's 1 ms command cadence. Known sources: (1) SD-card page faults on the user image (fix:
  `MOCORD_UPAGES` + `MOCORD_LOCK=user`, built, needs the page set to converge over a few runs and a memory check:
  +4.5..5 MB locked, MemAvailable was about 8 MB); (2) SIM0 bursts (fix idea: service line 10 from mocord's own
  poll with the SIM FIFO drained in one LISR call, or defer line 10 while a subframe indication is waiting;
  needs care, because a late SIM byte breaks the SIM); (3) start-up paging (PREFAULT covers the kernel image only).
- Estimate: 1..2 more sessions to make LTE stay up (UPAGES convergence + SIM fix), then the data path
  (SEC per-job status for PDCP, tun bridge on the LTE bearer).

**Tools (scratch, not in the repo):** `/mnt/data/agent-scratch/lte5/rtlat.c` (FIFO latency probe),
`/mnt/data/agent-scratch/lte5/wwatch.c` (samples /proc/PID/wchan and /proc/PID/stack at FIFO 95; prints blocking
waits of 3 ms or more with their kernel stack). Logs: /mnt/data/agent-scratch/lte/r20..r38*.log.
**Recipe now:** cycle.sh, then `LTE_ENV="MOCORD_UPAGES=/sdcard/.weaveros/lte/upages.bin MOCORD_LOCK=user
LTE_QUIET=20 LTE_MODE=21,254 MOCORD=/sdcard/.weaveros/lte/rt/mocord MOCORD_SECPOLL=1 MOCORD_LTEPOLL=1
MOCORD_PREFAULT=1 MOCORD_RTPROF=1" scripts/with-phone.sh scripts/phone-lte-test.sh NAME 90 prio:LGRANT+Task:11
secbounce adxwait`.

#### 2026-11-15: SIM coalescing, hot user pages, LTE_DATA (runs r39..r43)

- **`MOCORD_SIMCOAL=US`** (new): lines 10/13 are serviced at once but unmasked only US us later. Stock's SIM LISR
  (0x80F318CA -> 0x80F31782) drains the whole RX FIFO (264 bytes) per call, so nothing is lost; bytes that arrive
  in between are taken together. With 1000 us: at most 2 line-10 services per ms (r41), where r38 had 15
  (and 7 ms of SIM HISR). SIM still works with it (V): USIM AUTHENTICATE answered and the attach completed in r41
  (11 SEC jobs). lte-test.sh now also asks `AT+CPIN?`/`AT+CIMI` at the end. Those were not reached because mocord died before the final polls.
- **Hot user pages** (`MOCORD_UPAGES`, reworked): lte-test.sh sends `!upmark` right before the stack power-on.
  Only user-image pages that come in after it are saved. At start-up they are prefaulted and mlock'ed page by page
  while MemAvailable stays above 4 MB; if it ends below, everything is unlocked again. The old all-pages file
  is kept as upages-all.bin. Result (V): the hot set is tiny, 0..36 pages after 4 runs, and MemAvailable stayed at about
  17 MB. **So after power-on, user-image faults are not the main remaining stall source.** The faults seen in
  r35/r36 were mostly start-up paging.
- **Remaining stalls (V, cause U):** 10..22 ms with mocord neither computing nor in a wait the sampler sees.
  r42: `hisr0` turn of 12.4 ms, 0 blocked, 1 preempted, ending in the `syscall()` wrapper (the switch `tgkill`),
  with no `run -` and no line 69 in between. r39: `System Timer Thread` 19.6 ms, same pattern. r41: `MM Task` 22 ms
  just before `TCPIP_SetState` (6 voluntary switches). Candidates: a lost wake-up in mocord's own switch path
  (a ready thread not run until the next interrupt), or contention on the signal lock under PREEMPT_RT (siglock is
  a sleeping lock; mocirq threads at FIFO 80 send the signals). Not it: mocord at FIFO 85 (r43, above mocirq, died
  even earlier) or 70 (r32).
- **`LTE_DATA=1`** (lte-test.sh, new): mocord gets `tun:1`. Once stock's context-1 record (0x81E70BEC) has an address,
  mdm0 gets it with a host route for 1.1.1.1 only, and every full poll pings through it. Not reached yet.
- Also seen: `upages_save` on an assert closes a FAT file, which took 103 ms (vfat `flush`). Harmless after the
  assert, but do not save from the running stack.

**Next:** instrument mocord's switch path (log time spent in tgkill/sigsuspend per turn and whether TX_EXEC was set
when the idle loop slept). Then fix the lost wake-up or the signal-lock wait. After that, LTE_DATA ping. Estimate: 1 session for the
stall, 1 for data.

#### 2026-11-15: the remaining stalls are system-wide, LTE-only, and end with line 69 (runs r44..r48)

New in mocord (with `MOCORD_RTPROF`): `tgkill` -> handler latency of every self-signal (summary line
"self-signals"), the idle `ppoll(1 ms)` overrun (event "idle ppoll took", summary "idle waits overrun"), and with
both that and slow hooks the stock LTE DSP deep-sleep flag [0x80467C40] before and after. Latency probes
(scratch `rtlat`: `clock_nanosleep` ABSTIME every 400 us, mlockall, FIFO 90 and FIFO 70) ran beside mocord.

| run | setup | lived | what killed it |
|---|---|---|---|
| r44 | SIMCOAL 1000, hot pages, adxwait | 62 s (37130 line-69, past the attach) | idle `ppoll(1 ms)` took 11.7 ms -> CMD REGION FULL |
| r45 | + probes FIFO 90/70 | 28 s | idle ppoll 9.9 ms; **both probes late 8.4 ms at the same moment** |
| r46 | + LCD blanked (`fb0/blank` = 1: the driver pushes no frames) | 17.8 s | idle ppoll 12.8 ms; both probes late 11.6 ms; stall ended exactly when line 69 arrived |
| r47 | + SCHED_IDLE busy loop (CPU never enters WFI) | 50 s | one stall of 52 ms, both probes 52 ms late; mocord was inside `h_tr_e` (a trivial trace hook) at the first instruction of the LTE ADX response handler 0x81866EC4 (line 69 path) |
| r48 | no probes, new build | 14.6 s | `T_P_ATC` turn of 13.6 ms with 0 us CPU and 6 voluntary blocks (cause U, no probes) |
| control | GSM only (phoned), probes 150 s | - | worst wakeup 688 us FIFO 90, 350 us FIFO 70: **no stall** |

What this settles (V):
- **Not mocord's switch path and not signal-lock contention.** 104901 self-signals in r47: 99.8 % under 0.1 ms,
  max 22.8 ms (once, inside the 52 ms stall). The coordinator's futex suggestion would not help: the stalls stop FIFO 90
  tasks that take no lock of mocord's.
- **System-wide:** for 8..52 ms nothing runs, not even an mlock'ed FIFO 90 task. Each run has only one or two, and the first
  one kills the LTE DSP (CMD REGION FULL right after, because LGRANT sends the backlog in one burst).
- **Not the LCD** (r46 blanked), **not WFI/idle** (r47 busy loop; the kernel has no cpuidle driver), **not the
  pmic freeze-watchdog/ADI** (no locks, preemptible kworker), **not mmc** (mutex + usleep). All itel drivers
  request threaded IRQs, and their `spin_lock_irqsave` is a sleeping lock on PREEMPT_RT, so none can hold off FIFO 90.
- **LTE-only:** GSM with phoned for 150 s shows no stall at all.
- The stall ends at a line-69 (LTE DSP) interrupt or right before one (r46, r47).

Inference (I): the CPU itself is held on a bus access, so no interrupt is taken and nothing runs. The likely case is an access into the LTE
DSP's domain while the DSP sleeps (for example a buffered write followed by the kernel's GIC access in the timer interrupt), released
when the DSP wakes and raises line 69. Stock has a DSP sleep handshake: `layer1_adx_api.c` skips the DSP
interrupt (`sub_812BA3F4(0,3)`, mailbox core 3) while [0x80467C40] != 0 ("DSP is Deep Sleep Status"), and
0x8167FC98 waits up to 100 x 10 ms for [0x80467E14] == 0x22222222 ("dsp is still in sleep state"). But
[0x80467C40] read 0 in every dump (healthy and at FULL), so the DSP does not report sleep through it under mocord.
Which access stalls is U. The clocksource is `sprd_suspend_timer` (MMIO), so even `clock_gettime` touches the bus.

**Next:** find the stalling access. Options: (1) log the last N stock accesses to non-DRAM pages (mocord maps
I/O pages directly, so it needs a debug mode that maps 0x70xxxxxx/0x71xxxxxx/0x6083xxxx on demand and emulates
them, as the emulated-I/O path does); (2) compare with stock's sleep path (0x80467E14 = 0x22222222 handshake,
`ARM_FORCE_LTEDSPSleep_tmp`); (3) with probes, check whether the r48 `T_P_ATC` blocks are the same stall.
Estimate: 1..2 sessions to name the access, uncertain; no data over LTE until this is fixed.

#### 2026-11-15: I/O trap mode, SD-card load, the T_P_ATC block (runs r49..r51)

- **`MOCORD_IOTRAP=1 | LO-HI[,...]`** (new): pages in those physical ranges are never mapped, so each stock
  access traps, is emulated, and is timed (a write ends with a DSB). An access of 1 ms or more is printed with pc/lr
  and the DSP words [0x80467C40]/[0x80467E14]. A ring of the last 64 accesses is printed on a slow access, an
  idle-wait overrun and an assert. "1" means 0x33000000..0x34000000, 0x60800000..0x60900000 and 0x70000000..0x72000000.
  - r49: 16965 accesses, none of 1 ms or more (slowest 91 us). r50: 16564, slowest 396 us (0x70f00010).
  - **The LTE DSP command path does not touch these ranges.** In r50 the last trapped access was at 15.37 s
    (SIM block 0x70f000xx), and the DSP stopped at 20.49 s. The DSP's queues are in on-chip RAM
    (0x2000..0x20000, mapped directly) and DRAM. So the 52 ms stalls are not a slow register access in these ranges (V).
- **SD-card load:** probes during a 4 MB write+fsync with GSM only: worst 298 us. r51: LTE plus 256 KB+fsync every 2 s:
  worst 601 us at FIFO 90. **SD I/O does not cause the system stall, with or without LTE (V).** (r50's only
  stall came after the assert, during `upages_save`'s FAT write.)
- **r48, r49 and r51 all died at 14.6..15.1 s the same way:** `T_P_ATC` blocks for 10..15 ms (5..6 voluntary
  switches, 0 us CPU, no page faults). Its turn ends at pc **0x88bd9c28**, the entry (`stmdb`) of a user-image
  function. The probes stayed clean before the death, so this is a mocord-level block, not a system stall. Next: find what
  T_P_ATC blocks on at that point (wwatch stack at ~14.5 s, or hook 0x88bd9c28 and time its syscalls).
- The system-wide stall (r45..r47) did not appear in r49..r51. It is rarer than the T_P_ATC block, and its cause is still U.
- Phone hygiene: `phone-lte-test.sh` restarts phoned right after the LTE run, without a power cycle. phoned then loops on
  GSM DSP asserts (`dspintisr.c 0x24b`, `0x1c20`). A test round must end with the power-off recipe and then the phoned
  start (scratch cycle.sh now does both; runs.sh uses `NOPHONED=1` before LTE runs).

#### 2026-11-18 (offline, no phone use): the T_P_ATC block is an SD-card read on a fault; MOCORD_LTELOCK and MOCORD_ADXDROP

No phone runs were made in this session: the owner was using the phone. Everything below comes from the r48..r51 logs
(/mnt/data/agent-scratch/lte/), the user image (user.bin = /mnt/data/agent-scratch/ida-user2/user-analysis.elf), the
stock kernel image, and one read-only look at the phone's memory state (made before the no-phone order).

**What T_P_ATC blocks on.** The cause is a page fault that waits for the SD card. It is not a mocord semaphore and not a
priority inversion. Evidence:
- The "ends at pc" value is the thread's pc when the next switch signal is handled (`tx_save`). Both stopping pcs are the
  first instruction of a user-image function with a large stack frame:
  - 0x88bd9c28: `push.w {r4-r9,lr}; sub sp,#0x14c`.
  - 0x88bee42e (an earlier, shorter T_P_ATC block in r48/r49): `push.w {r4-r10,lr}; sub.w sp,sp,#0x9e0`.
  A function entry is where a fault happens, either on the instruction fetch of a code page or on the first store to a
  stack page.
- In these turns the CPU time is 0 us, with 5..6 voluntary sleeps and no printf, usleep, emulated I/O or interrupt. So the
  process slept in the kernel inside one instruction. getrusage counted 0 faults. That fits a fault that waits on a
  locked or in-flight folio and then returns VM_FAULT_RETRY while a signal is pending (mocord's switch signal). The
  kernel does not count such a fault (`mm_account_fault` returns early on RETRY), and the folio-lock or I/O wait cannot be
  interrupted. That is also why "no page faults" in r48..r51 misled the r51 notes.
- The ms before it: T_P_ATC (prio 224, runs in the gaps of each subframe) raised the process's major-fault count
  936 -> 939 -> 940 in r51 (rtev `majflt`) just before the 19.5 ms block. It was reading pages from the card.
- The pages it can fault on:
  1. **User-image code.** lte-test.sh runs with `MOCORD_LOCK=core`, so user-image pages touched at start-up can be
     evicted. The MOCORD_UPAGES hot set leaves them out on purpose, because they were resident at `!upmark`.
     The hot set did not grow in r48/r49 (36 -> 36) although the same pc stalled. So the stalling page was resident
     at the mark, was evicted later, and was read back.
  2. **Thread stacks in stock's pools** (anonymous, pageable). The phone, read-only, 2026-11-18 03:57, GSM only, up
     4 h 53 min: `/dev/zram0 32764 of 32764 kB used` and `/sdcard/.weaveros/swap 768 kB used`, mocord VmSwap 21 MB,
     MemAvailable 8 MB. When zram is full, pool pages go to the swap file on the card. A swap-in then takes milliseconds,
     not the microseconds that the lock_memory comment assumes.
  In a fresh LTE run zram has room again (phoned's mocord is gone), so (1) is the likely one for r48..r51 (I). (2) is a
  real risk in long runs and in phoned's GSM mode.
- Why a prio-224 thread stops LGRANT (prio 11): mocord runs every stock thread on one Linux thread, so a fault in any
  of them stops all of them. Stock's RTOS had the code in NOR/RAM and no fault could block this way.

**Fix 1: `MOCORD_LTELOCK=1`** (mocord env plus the new live command `!ltelock`; lte-test.sh sends it after `!upmark`,
just before the stack power-on). It does three things:
- `mlock2(user image, MLOCK_ONFAULT)`. Pages resident now are locked at once, so the start-up set can no longer be
  evicted, and every page touched later stays.
- `mlock` of every stock thread's stack (TX_THREAD +12/+16), which faults in from swap now and locks. Threads that first
  run later are locked in `tx_load`.
- Stacks are locked first, at most 8 MB in all (threads created later count too). The user image is then locked on
  fault only if MemAvailable leaves room for the whole image plus a 4 MB reserve; nothing is unlocked afterwards
  (review of bef153d: the old "undo below 4 MB" measured the stacks, not the image, and also dropped the UPAGES hot set).
  `MOCORD_ADXDROP` never drops outside a stock thread, and a value outside 1..5 is reported and replaced by 2. The log line is `ltelock: user image ..., N thread stacks locked (K kB), MemAvailable A -> B kB`.

**Fix 2, ADX flow control: `MOCORD_ADXDROP=N`** (N 1..5; 2 if unparsable). It replaces stock's slot allocator
0x812C8952 (the adxwait hook) and both commits, 0x812C89AE and 0x812C8A0C. The C copies of the commits match the
disassembly: descriptor {12, 440, 440*in} at header+4+8*in, then a barrier, `in = (in+1)%6`, and mailbox core 3
through 0x812BA3F4(0,3). The loading assert path goes back to stock.
- In steady state 0 commands are pending when LGRANT asks for a slot (r44: 60 of 63 sampled calls).
- After a stand-still, LGRANT used to burst 5..6 commands for subframes that had already passed. With N set, a command
  requested while N or more are pending is written to a scratch buffer, and its commit neither advances usInIndex nor
  rings the DSP.
- The DSP sees what it saw during the stand-still anyway: no command for that subframe. The region therefore never
  overflows from the ARM side. The drop count is in the interrupt summary (`dropped N`), and the first 20 drops are
  logged.
- Waiting instead of dropping is known to be wrong: r28 (adxwait:50) made the DSP assert.
- Whether the DSP tolerates a missing command in connected mode is not known (U). That is the first thing to check on the
  phone.
- Not done: raising ADX above LGRANT is the opposite of what r9 needed (`prio:LGRANT+Task:11` stays). A sleep that a
  real-time kernel would serve faster does not apply here, because the block is not a sleep.

Both switches are off unless set, and LTE stays off by default (phoned is unchanged). The test build is
/mnt/data/agent-scratch/lte6/bin/mocord (cross-built from this commit). It passed the qemu `txinit txtest` smoke test
with and without the flags. That does not exercise the hooks: the drop and lock paths are untested on hardware.

**Test plan for the next phone session.** Run it only when the owner is not using the phone and has said yes. Use at most
3 runs, all through `scripts/with-phone.sh`.
0. Before the first run:
   - Check `cat /proc/swaps; grep MemAvail /proc/meminfo`.
   - Make sure no call is active (phone-lte-test.sh checks this too).
   - Install the test binary as its own file, never over /bin or /sdcard/.weaveros/mocord:
     `/sdcard/.weaveros/lte/t6/mocord.new` -> `sync` -> `mv -f` to `/sdcard/.weaveros/lte/t6/mocord`.
     It must be named `mocord` because lte-test.sh uses `pidof mocord`.
   - The LTE DSP must be fresh. If any LTE run has happened since the last real power-off, the DSP may stay silent; then
     the power-off recipe (cycle.sh, `poweroff -f`) is needed first, with the owner's OK.
1. **t1, the lock alone, measuring only:**
   `LTE_ENV="MOCORD_LTELOCK=1 MOCORD_SIMCOAL=1000 MOCORD_UPAGES=/sdcard/.weaveros/lte/upages.bin LTE_QUIET=30 LTE_MODE=21,254 MOCORD=/sdcard/.weaveros/lte/t6/mocord MOCORD_SECPOLL=1 MOCORD_LTEPOLL=1 MOCORD_PREFAULT=1 MOCORD_RTPROF=1" scripts/with-phone.sh scripts/phone-lte-test.sh t1 90 prio:LGRANT+Task:11 secbounce adxwait`
   - Expect the `ltelock:` line with MemAvailable after >= 4 MB, and no `long run T_P_ATC` near 15 s.
   - Success means it lives past 20 s, the attach completes, and `+CEREG: ...,1`.
   - If it dies, check whether `long run` events still show 0 us CPU (then some other page is on the card) or CPU time
     (a different cause).
2. **t2, add flow control and data, 120 s:** the same as t1 plus `MOCORD_ADXDROP=2 LTE_DATA=1`.
   - Expect `full 0` and a small `dropped` count, `+CEREG 1`, then `data: mdm0 <ip>` and a ping line.
   - A DSP assert ("dsp assert ... reason 0") right after drops means the DSP does not accept missed commands. Then
     ADXDROP is wrong, and t3 is ADXDROP=4 to see whether a shallower drop helps.
3. **t3:** only if t1 or t2 leaves an open question, per the above.
After each run phone-lte-test.sh restarts phoned. **Then check:**
- `atc -q -t 5 AT+CREG?` gives `2,1`/`1`;
- `ip -4 addr show mdm0` has an address;
- `pidof mocord` returns the installed one, not t6.
If phoned loops on GSM DSP asserts (`dspintisr.c 0x24b`, `0x1c20`), GSM needs the power-off recipe (`poweroff -f`; USB
powers it back on; never `reboot -f`). Stop and ask the owner before that. Remove `/sdcard/.weaveros/lte/t6` after the
session if the build is not kept.

**Calls over LTE.** These need VoLTE: IMS on its own PDN (SIP/RTP, the IMS APN, IMS registration with ISIM/USIM AKA)
and operator provisioning for this device. Stock logs `LTE_ADX:pk_volte swith:0x0` (VoLTE switched off), and mocord
provides no IMS stack. Without VoLTE, a call on an LTE-camped phone needs CSFB (a combined EPS/IMSI attach, then a
fallback to GSM for the call) or simply GSM. GSM stays: phoned's default remains GSM-only (`AT+SPTESTMODEM=10,254`). The
LTE test mode is LTE+GSM (21,254), which r15 showed falling back to GSM registration.

**Honest estimate before LTE data works.**
- If LTELOCK removes the T_P_ATC block, the known remaining blocker is the rarer system-wide 8..52 ms stall (r45..r47,
  cause U). ADXDROP may let the DSP survive it, if the DSP tolerates missed commands (U).
- After that comes the data path: per-job SEC status for PDCP data (secbounce copies every busy slot back, which is
  only right for in-order single jobs) and the mdm0 bridge on the LTE bearer.
- 2..4 phone sessions, with real uncertainty at each step. Every failing run risks a GSM assert loop that needs a power
  cycle.

#### 2026-11-20 (offline, untested on the phone): secbounce copies back per job

The 2026-11-15 secbounce copied **every** busy bounce slot back on each SEC signal. With several PDCP jobs in flight,
that copies an unfinished slot's zeroed output into stock's buffer and frees the slot while the engine may still write
it. Found in the stock kernel image (decompile + disassembly of `dump/hello-20261106-092734/kernel.bin`); V = read
from code, I = inferred.
- (V) Each SEC module (0, 1; stock's channels A, B) has its own status FIFO: pop port 0x60813800 / 0x60813000,
  entry count in bits 0..4 of 0x60810043 / 0x6081003F (`0x81840038`).
- (V) The line-54 ISR `0x8183FA60` only acks 0x6081002C and sets event bits (0x0081 / 0x8100, one pair per module) on
  the group at [0x826B5224]. The SEC HAL task `0x817EEC5C` (created at `0x817E90AE`) waits on it. While a module's
  count is not 0 it does: `++0x81C5B6C4`, pop one entry with `0x8183FC0E(st, module)`, then call the callback at
  [0x826B5230] = `0x8159ED9E(ok, module, st[0])` (set at `0x81681270` through `0x817E90F8`). These 4 call sites are
  the only callers of `0x8183FC0E`. `sub_8183FB5C` (same decode, no fail check) has no callers.
- (V) st[0] (status bits 24..31) is the job's context index: the callback asserts that it is < 0x80 and looks up the
  job at 0x82664DF0 + ctx * 64. At submit (`0x815A0870` -> `0x817EEE86` -> `0x817EEEDE` -> `0x8183FCAE`), the
  same ctx is at descriptor +36 and goes into command word bits 16..23. +36 of the context struct is the module.
- (V) Completion is in submission order per channel. The callback asserts `ChannelA CB disorder!` /
  `ChannelB CB disorder!` (hal.c 1691/1705) unless ctx equals the next expected one (0x82664D59 /
  0x82664D89, advanced like the submit side). It also asserts that at most 6 jobs are in flight (hal.c 1849).
- (I) The engine copies the command's ctx byte into the status entry. Stock's callback only works if it does.
- (I) `0x8183FDBC` (command word without bit 31, no `++0x81C5B6C0`) gives no status entry. Otherwise the completed
  count would overtake the submitted one and hal.c 1668 would assert. secbounce does not touch these commands.

**Change (mocord.c).** `secbounce` records (module, ctx = descriptor +36) for each bounced job. A new hook on
`0x8183FC0E` runs the original pop, then copies back and frees only the slot whose (module, ctx) matches st[0]. That
happens in the HAL task just before stock's callback reads the output, and the ISR-time copy in `sec_check` is gone.
This also fixes a race the old code had: a job that finished after `sec_check` could be popped by the task before
its output was copied. Other changes:
- A free slot is searched instead of plain round-robin.
- A busy slot whose (module, ctx) comes up again (its status was never taken) is dropped with a log line.
- A status with no matching slot is logged and counted as `unmatched` in the exit report.
- `secbounce:all` keeps the old copy-all behaviour as the fallback.

PC check: build OK; `txinit txtest` OK. A synthetic qemu run (`--fake`) did this: two jobs (ctx 5, 6) were submitted
through the hooked `0x8183FCAE`, the bounce outputs and a status word for ctx 6 were written, and then `0x8183FC0E`
was called. Only job 6's output was copied back. Job 5's followed on its own status, and ctx 9 was reported unmatched.

**Phone test (when allowed):** the r19 attach recipe with plain `secbounce`. Expect `secbounce on: ... copy-back per
job (status FIFO)`, one `slot K ctx C module M done` line after each `secbounce N: slot K ctx C ...` line,
`0 unmatched` in the exit report, and the attach to reach ATTACH COMPLETE as in r19. If it fails where r19 passed,
rerun with `secbounce:all` to tell this change apart from the other causes.

Review fixes (Sonnet review, same day): the pop `0x8183FC0E` reads the port with no empty check, so an empty FIFO
reads as ctx 0 and would retire a ctx-0 slot early. The hook now reads the module's entry count first (0x60810043 for
module 0, 0x6081003F for module 1: the second byte of `0x81840038`) and retires nothing when it is 0, logging
`status pop on module M with an empty FIFO` (counted as unmatched). A second `secbounce` command is refused
(`already on`), because it would save the hook as the original. Not addressed: the unhook-call-rehook pattern is not
atomic if two stock threads enter the same hook at once (this is the same as every hook in mocord). Build:
/mnt/data/agent-scratch/lte8/bin/mocord (c1068262…), `txinit txtest` OK.

#### 2026-11-21: t1/t2 are one command each (prepared, not run)

`scripts/phone-lte-run.sh` wraps the 2026-11-18 plan for the lte8 build (per-job secbounce, sha256 c1068262...).
- Subcommands, each run through `scripts/with-phone.sh`: `install`, `t1`, `t2`, `check`, `clean`.
- `install` copies the binary to `/sdcard/.weaveros/lte/t8/mocord`: `.new`, then sync, then `mv`, then sha256 check.
  It is never copied over /bin or the card's mocord.
- `t1`/`t2` refuse unless that file matches the build. They print MemAvailable and swaps, then run
  `phone-lte-test.sh` with the env above (`MOCORD=.../t8/mocord`; t2 adds `MOCORD_ADXDROP=2 LTE_DATA=1`).
  Afterwards they grep the expected lines (`secbounce on`, `slot K ctx C module M done`, `unmatched`, `ltelock:`,
  CEREG, dsp assert, ADX drops, data/ping) and run `check`: CREG, mdm0 address, which mocord runs.
- The preconditions above still hold: the owner's OK, the phone not in use, and a fresh LTE DSP. lte8's data
  files are byte-identical to lte7's; the run uses the card's data dir, so only the binary changes.

