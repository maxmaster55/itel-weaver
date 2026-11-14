# SIM SMS and phonebook under mocord

## Problem

Under phoned, calls and GPRS worked but `AT+CSCA?` gave `+CMS ERROR: 313`,
`AT+CPMS?` gave 310, `AT+CPBR` gave `+CME ERROR: 65536014` (SIM busy) and
`AT+CPBF=?` gave `+CPBF: 0,0`.

## Cause

Stock's MNSIM layer reads the SIM files that SMS and the phonebook need (EF SMS,
SMSP, ADN, FDN, MSISDN ...) in a state machine of its own. Messages of type
0x1009 (4105) carry a step number to the MNSIM task (`0x80FB47F8(dual, step)`);
each answer posts the next step; the last one is `0x8101808E`. The chain is
started by `0x8101CFEE(dual)` (posts step 19 for a 2G SIM, 166/399 for a USIM and
sets the status byte to 1). Stock's MMI calls it at boot. mocord does not run the
MMI, and phoned's power-on replay (`sim_and_radio_on`, `attach`) only covers MNC
(SIM power, PIN, registration), so the chain never started:

- `P = word at 0x81C3B3AC` (MNSIM per-SIM state): byte `P+40357` stayed 0 (1 =
  running, 2 = done). `g_phonebook_adn_ptr` (`P+0x1B8` of the list entry) stayed NULL.
- the PB capacity words (`0x82C3BB00+...`) stayed 0, so `0x81044E64` (read entry)
  returned 0x400002 (index out of range) and the ATC mapped it to "SIM busy".
- the SMS state (`0x81C3B3D0 -> +0x354, +0xA2C`) stayed 0, so mnsms never sent
  EV_MN_APP_SMS_READY_IND (event 0xA00, sender `0x811CF208`, called from the
  SIM-info handler `0x81029234`, reached through veneer `0x80FC193C` from the
  mnsms dispatcher `0x80FC17BC`, signal 0xD6A). The ATC gates every SMS command on
  that indication.

## Fix

One call after registration: `!call:0x8101CFEE:0`, then wait until byte
`P+40357` is 2 (about 2 s). It only reads the SIM. The chain itself ends in
`0x8101808E`, mnsms then reads the SIM SMS records and SMSP and sends the ready
indication to the ATC on its own; no hand-made signal is needed (checked on a
clean restart). phoned does this in `sim_files` (`os/linux/modem/phoned`), right
after "ready: <operator>" and before the data attach.

## Proof (phone, read-only queries)

```
AT+CPMS?   +CPMS: "SM",0,30,"SM",0,30,"SM",0,30
AT+CSCA?   +CSCA: "2B3230313035393936353030",145   (hex of "+20105996500")
AT+CPBS?   +CPBS: "SM",53,250
AT+CPBR=?  +CPBR: (1-250),20,18
AT+CPBR=2,4 returns entries 2..4
AT+CPBF=?  +CPBF: 10,18
AT+CMGL=4  OK (SIM holds no messages)
```

phoned log: `sim files read (SMS, phonebook ready)` 2 s after registration, then
`data up`. Without the call the same queries fail as described above.

## Notes

- `AT+CPBR=1` still answers 65536014: entry 1 is empty, the ATC reports that
  as "SIM busy". Entries 2..4 read fine.
- `AT+CMGL="ALL"` in text mode gave `+CMS ERROR: 302` on the empty SIM; the PDU
  form (`AT+CMGL=4`) is OK. Not investigated further.
- Sending SMS (`AT+CMGS`) was not tried (owner tests that).
- Found with the decompiled corpus in agent-scratch/fulldec/modules
  (`mnsim_module.c`, `mnsms_module.c`, `mnphone_event.c`); the ATC trace module
  (m88) only shows AT lines, not the SIM chain.
