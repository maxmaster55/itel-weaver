# SIM Toolkit (STK) - findings, 2026-11-15

Status: NOT working yet. No proactive command has reached the AT side. wtui
has no STK UI yet (nothing to drive it with).

## Stock ATC commands (strings in the stock UserImg, confirmed live)
Spreadtrum style, not STGI/STGR: `AT+SPUSATPROFILE` (set/get terminal profile),
`AT+SPUSATENVECMD` (envelope), `AT+SPUSATTERMINAL` (terminal response),
`AT+SPUSATAPREADY=0|1`, `AT+SPUSATCAPREQ`, `AT+SPUSATCALLSETUP`,
`AT+SPUSATCHECKFDN`, `AT+CUSATR/W/E/T`. URCs: `+SPUSATPROCMDIND:`,
`+SPUSATENDSESSIONIND`, `+SPUSATDISPLAY:`, `+SPUSATSMS:`, `+SPUSATSS:`,
`+SPUSATUSSD:`, `+SPUSATSETUPCALL:`, `+SPUSATREFRESH:`, `+SPUSATSMSERR:`.
Live: `AT+SPUSATAPREADY?` = 1 already; `AT+SPUSATPROFILE="<hex>"` sets the TE
profile and replies with the merged profile (e.g. FFFFFFFF7F0F00DFFF03FF1FE2
-> 89E1973F610F0058E303FF1FE2); `AT+CUSATR=1` (MT profile) is all zeros;
envelope (`AT+SPUSATENVECMD`) answers +CME ERROR 3 (no session).

## What was tried
- `!call:0x8102F892:0` (SIMAT profile download, simat_main.c 0x80F662E8): no URC.
- AT+SPUSATAPREADY toggle, `!call:0x80F19004:0:0` (SIM start) again: no URC.
- Profile set before SIM start (phoned now does this, STKPROFILE in
  modem.conf): installed and mocord restarted; still no +SPUSATPROCMDIND
  and CUSATR=1 stays zero. The SIM driver reads the profile in
  sim_uicc_handlers.c (0x80F143D8 -> 0x8170FEE6), so the download path is
  not firing, or the SIM has no STK menu (unverified; CRSM reads fail, CME 21).

## Next steps
1. Trace the SIM activation in mocord (MOCORD_TRACE) for the terminal-profile
   APDU (A0 10) and see whether SIM answers 91xx.
2. Check the SIM supports STK (EF UST/SST service) via stock MNSIM reads.
3. Once +SPUSATPROCMDIND appears: parse BER-TLV (D0: 81 cmd details,
   82 devices, 85 alpha, 8F items), answer with AT+SPUSATTERMINAL, menu
   selection = envelope D3; then add the wtui screens in simtools.rs.
