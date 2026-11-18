# Dual SIM under WeaverOS (2026-11-18)

The IT9220 has two SIM slots. Stock MOCOR runs them in dual standby (one
radio, both SIMs registered). Under Linux the stock modem stack runs in
mocord (os/linux/modem/README.md), and until now only SIM 1 was ever started.

## 1. What is in the phone

Slot 2 was **empty** on 2026-11-18 (or holds a card that does not answer):

- Stock's SIM driver for slot 2 (`0x80F19004(1, 0)`, after setting the
  "SIM start" flag at `[0x81C4994C] + 0x74`) powered `vddsim1` (LDO 8) at
  1.8 V, then at 3.0 V, then switched it off again after about 2 s. For SIM 1
  the same driver keeps `vddsim0` on at 1.8 V (its card answers the reset).
- Slot 2's controller interrupt (SPI 13, GIC 45, forwarded to mocord by
  `mocirq`) fired twice during that attempt; SIM 1's line (SPI 10) has fired
  thousands of times. So the interrupt path works and no card answered.
- On SIM 2's channel: `AT+CPIN?` = `+CME ERROR: 14` (the slot never reported
  a card), `AT+CIMI` = `+CME ERROR: 10` (SIM not inserted), `AT+CREG?` =
  `+CREG: 2,0`, `AT+CSQ` = `0,99`.
- SIM 1 kept working throughout: `+CREG: 2,1`, data up, ping fine.

Everything below is ready for a card in slot 2. With a card, phoned
powers on SIM 2's protocol stack and it should register (not yet seen).

## 2. How stock's AT task picks the SIM

Stock's AT task (ATC, user image) runs in MUX mode here (byte
`[0x81C37878 + 6]` = 1). Its link-to-SIM function `0x88B3D912(link)`:

- link 59 or 32: the "auto" SIM (`0x88B3D880`: the global `[0x81C38504]` if
  0 or 1, else the only ready SIM);
- link 20: SIM 1;
- in MUX mode, any other link: **the word `[0x81C37898]`** (ATC context + 32);
- outside MUX mode: links 1-3 = SIM 1, 4-6 = SIM 2 (with an optional swap
  byte at `0x81E5DA20`).

Every AT command handler gets its `dual_sys` from that function. So writing
`[0x81C37898] = 1` before a command line sends the command to SIM 2. Checked
on the phone: with 1, `AT+CPIN?` answers for slot 2 (`+CME ERROR: 14`), with 0
SIM 1 answers `READY` as before. The per-SIM state byte stock uses is
`[0x81E664FC + 58 + dual_sys]` (1 = SIM ready; slot 2 reads 0xFF, "no report").

`AT+SPACTCARD=1` and `AT+SSYS=1` answer OK but change nothing while SIM 2 is
not ready (stock refuses a card that is not there); they are not needed.

Unsolicited lines (RING, `+CMTI`, `+CREG`) come out on the same link for
both SIMs (sim-to-link `0x88B3CED0` returns ATC byte 7 in MUX mode): they do
not say which SIM. Clients therefore ask both SIMs (call list, messages).

## 3. What was built

### mocord (os/linux/rootfs/src/mocord.c)

- `!sim:N` (live command, answered "! sim: N"): this client's AT commands go
  to SIM N (0 = SIM 1, 1 = SIM 2). Each client starts on SIM 1, so phoned,
  `atc` and older clients behave as before. mocord writes `[0x81C37898]`
  right before each of the client's lines goes to stock (one command is in
  flight at a time, so this cannot mix clients). `at:` start-up commands go
  to SIM 1.
- `!datasim:N`: the SIM that mdm0's uplink goes to (`DSM_UPLINK(sim, ...)`).
  Downlink is not SIM-specific.
- `atc '!sim:1' 'AT+CPIN?' 'AT+CREG?'` asks SIM 2 from the shell.

The phone's card runs the 12cf2d0 + 09c92fb mocord (not HEAD, which has the
LTE experiments). The same patch was applied to that source
(`/mnt/data/agent-scratch/modem-fix/dep/mocord.c` -> `/mnt/data/agent-scratch/dualsim/dep/mocord.c`,
patch script `/mnt/data/agent-scratch/dualsim/patch_mocord.py`) and that
binary is the one installed.

### phoned (os/linux/modem/phoned)

- `SIM2=1` (default) in modem.conf: after SIM 1 is registered and data is up,
  phoned starts slot 2's driver, waits up to 24 s for `AT+CPIN?` on SIM 2,
  and only when a card answers READY powers on SIM 2's protocol stack
  (`0x8150B3EE(1)`), waits for registration and starts SIM 2's SMS/phonebook
  file init (`0x8101CFEE(1)`). State in `/tmp/phoned.sim2`: off, absent,
  pin, puk, searching, ready.
- `phoned sim2` shows the state, `phoned sim2 on` starts it now;
  `phoned status` adds SIM 2's lines.
- `DATASIM=2`: mobile data on SIM 2 when SIM 2 is ready (SIM 1 detached,
  AT attach and context 1 on SIM 2, address from `AT+CGPADDR=1`, DNS 8.8.8.8
  and 1.1.1.1, `!datasim:1`). Falls back to SIM 1 when that fails. The data
  watcher checks the SIM that carries data. **Not tried with a real SIM 2.**
- `at2` (the shell helper) refuses to run when mocord does not answer
  `! sim: 1`, so an older mocord never gets SIM 2 commands sent to SIM 1.

### wtui (os/linux/tui)

- `modem.rs`: one connection, switched with `!sim:N` before each command
  whose SIM differs. `Shared::status2` = SIM 2 (polled every 12 s, only when
  SIM 2 is on in Settings). The call list is read from both SIMs and each
  `Call` has `sim`; answer, hang-up, hold and DTMF go to the call's SIM.
  `SmsList` moves SIM 2's messages into the phone's store too. New requests
  `DialOn(sim, n)`, `SmsSendOn(sim, n, text)`, `RawOn(sim, ...)`; `SmsSend`
  without a SIM uses the default from Settings. PC tests in modem.rs.
- `apps/simcards.rs`: Settings > Network > SIM cards: SIM 1 state, names per
  SIM, SIM 2 on/off (modem.conf `SIM2`, `phoned sim2 on`), "Calls from" and
  "Messages from" (SIM 1, SIM 2, ask each time), "Mobile data on" (SIM 1, SIM
  2: modem.conf `DATASIM`, `phoned data on`). Built from the Settings page
  engine and the APN editor's layout.
- With "ask each time" and two SIMs, a "Call with" / "Send with" page opens
  before the call or message (Back cancels). The call screen's state pill
  says which SIM ("00:12 · SIM 2", or the SIM's name) when two SIMs are in
  use; the status bar shows SIM 2's signal bars right of SIM 1's.
- PC: `WTUI_FAKE_SIM2=1 wtui --fake ...` fakes a ready SIM 2.

## 4. Not done / limits

- SIM 1 cannot be switched off: phoned's start (SIM 1 driver, PS power-on,
  data) is built around it. The setting says "always on".
- SIM 2 off in Settings stops wtui using it and phoned starting it on the
  next modem start; its network stays until then (no PS power-off call yet).
- Data on SIM 2, SIM 2 registration, calls and SMS on SIM 2: code paths only;
  no card was in slot 2 to try them. No test calls or SMS were made.
- Incoming SMS on SIM 2 (`+CMTI` has no SIM): wtui reads both SIMs when any
  `+CMTI` comes, so they arrive; which SIM a message came to is not kept in
  the store.
- Not exposed to wasm apps, the SDK or the devlink MCP yet (devapi calls and
  `SmsSend` use the default SIM).
- No NV change is needed: stock's dual-SIM settings live in NV only for the
  MMI (parked here), and the driver config (NV 0x7E4 / 0x7E5 "sim cfg",
  `0xAA4`) already enables both slots.

## 5. Rollback

On the phone (`/sdcard/.weaveros/mocord/`):

```
cp mocord.bak-predual mocord; cp phoned.bak-predual phoned; ./phoned restart
```

Backups made 2026-11-18: `mocord.bak-predual` (md5 e4b6d200, the 12cf2d0 +
09c92fb build) and `phoned.bak-predual` (md5 eeeee02c, c6a2c83's phoned).
Installed: mocord md5 7c0413ba (`/mnt/data/agent-scratch/dualsim/mocord.dual`),
phoned from this branch.

wtui was only tested briefly (Settings > SIM cards showed "SIM 2 state: no
card", SIM 1 kept working) and the previous wtui was put back. The dual-SIM
wtui build is on the card as `bin/wtui.bak-tools2` (md5 73b409bb).

## 6. Lesson

Copying two 6 MB files to the card while the modem ran (00:48 UTC) came with
a GSM DSP assert 0x1c20 (mocord stalled behind the card writes; phoned
restarted the modem) and, with another agent writing at the same time on a
card left dirty, the card went read-only (FAT error). Install large files in
one lock, as X.new, `sync`, `mv -f X.new X`, `sync`, and avoid copying big
backups (`mv` instead of `cp`).
