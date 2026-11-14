# mocord control interface: Route A (AT) vs Route B (MN API)

Offline analysis of stock MOCOR (itel IT9220, UMS9117). Thumb addresses are given as even entry addresses; call with +1. Kernel image base 0x80E65000, user image base 0x88000000.

## Recommendation

Use Route A (AT commands) as the primary control interface. The ATC task (T_P_ATC) initialises itself, already subscribes to every MN event service, and contains the parsers and formatters for +CFUN/+CPIN/+COPS/+CREG/+CGREG/+CEREG, D/A/H, +CLCC, +CMGF/+CMGS/+CNMI and +CGDCONT/+CGACT/+CGDATA. Inject text lines into the ATC receive callback and capture output by hooking the kernel MUX_Write. Use Route B (direct MN calls) only as fallback or for functions AT lacks.

## Verified facts (by disassembly)

### ATC task
- T_P_ATC is not in the kernel static task table (0x80F473F8). It is created by user function 0x88A575F0 (atc_main.c) via kernel SCI create-thread 0x8151A974: id 24 (0x18), entry 0x88B46604, stack 0x3000, prio 224, queue "Q_P_ATC" length 200.
- Entry 0x88B46604: creates a mutex, calls MUX_Set_Atc_CallbackFunc 0x81790210(0xFF, cb 0x88B3E52E), sets SIO ATC callback (0x80F367B2), runs init 0x88B4623E (must return 1; calls 0x88B45B66 which registers for MN events), then loops SCI_GetSignal 0x8151A402(24) -> dispatcher 0x88B42780 -> free signal 0x8151EBE2. No app trigger is needed.
- 0x88B45B66 calls SCI_RegisterMsg 0x8110DFAC for services 7 (0..0x72), 13, 9, 10, 8, 12, 11, 14. T_P_APP registers the same only when its init runs (it is parked), so ATC is the only subscriber.

### Receive path (injection)
- UART/SIO -> "Mux RECV TASK" (entry 0x80F65DB0) -> MUX_Forward_Up 0x80F65C0C(link_id, len, data). Link table 0x81E97CD0, 60 bytes per entry: +0 dlci, +1 type (1 ATC, 2 DTI data), +2 port id, +4 state (0 closed, 1 connecting, 2 open, 3 closing, 5 flow stopped), +0x30 "+++" timer, +0x34 ATC callback, +0x38 DTI callback. Type 1 calls the callback at +0x34, else logs "ATC task Not Ready, Discard Recv Data!".
- ATC receive callback 0x88B3E52E(link, len, data): assembles bytes until S3 CR (or 0x1A/0x1B), then sends a 24-byte signal, code 0x1801, to the ATC task (+0xC sender thread id, +0x10 line count, +0x14 link id). Handler 0x88B42F82 -> 0x88B3D912 -> parser 0x88B4189A (atc_yacc) -> 0x88B4152C. Drops if 16 or more lines are pending. ATC context global 0x81C37878.
- Injection options: (1) call 0x88B3E52E(link, len, "AT...\r") from a stock thread; (2) app-channel API 0x88B48546(unused, chan 0..24, data, len) which calls the callback with link = chan + 0x22.

### Output path (capture)
- Central writer 0x88B3BCE6(link, str), about 50 callers. Link 0x3B -> 0x80F36518; link == ctx[7] -> MUX_Write(str, strlen, ctx[8]); link-0x22 < 0x19 -> channel callback in ctx+0x2C (0x81C378A4, registered by 0x88B48536) with buffer 0x81E6361C; else MUX_Write.
- Kernel MUX_Write 0x81790360(data, len, link) is the single choke point for text and PPP bytes (non-MUX: UART write 0x8125D11E; MUX: 07.10 framing 0x816A4016). Hook it, or register a callback through 0x88B48536.

### AT command keyword records (user.bin)
+SFUN 0x88A375CC, +CFUN 0x886FB9A0, +CPIN 0x88A36CD4, +COPS 0x881BD9B0, +CREG 0x8848CC08, +CGREG 0x886FB708, +CEREG 0x8848D9A0, +CLCC 0x88C50880, +CMGF 0x88A36F14, +CMGS 0x88A36F34, +CNMI 0x8848CE30, +CGDCONT 0x88A36DCC, +CGACT 0x88C50A40, +CGDATA 0x88C50A88, +CGATT 0x886FB6C0, +CGPADDR 0x88C50A80, +CSQ 0x8848CC40, +CHUP 0x88A37234, +CHLD 0x886FB5C8, +VTS 0x881BD9A8, +CMGR 0x881BDB68, +CMGL 0x88A36F1C, +CSCA 0x88A36F64, +CLIP 0x88A36CDC, +CPMS 0x886FB760, +CSMS 0x881BDB58, +CGEREP 0x881BDAE8, +CIMI 0x88C50930, +CPAS 0x8848CBD8, +CGSN 0x886FB648, +CGMR 0x88A36D94. ATC handlers call the MN API through user veneers, e.g. power-on veneer 0x8838BCCC -> 0x8150B3EE, PDP activate at 0x88BD527E -> 0x815DFFE8.

### MN event delivery (Route B)
- Kernel server.c registry: SCI_RegisterMsg 0x8110DFAC(service, start_bit, end_bit, 0) from the receiving thread; notify 0x8110DEE4(service, event_id, argv) builds a signal (+0 code u16, +2 size u16, +12 sender, params at +16) and sends via SCI_SendSignal 0x8151AD70. Event id = (service<<8)+bit. Default callbacks: svc 7 0x80FB2EAC, 10 0x811CF394, 8 0x80FD4F36, 12 0x816F3612, 9 0x80FAC35E, 14 0x81017BD0, 11 0x80FE2258, 13 0x8156670C. A replacement task would create a thread with a queue, register, then SCI_GetSignal 0x8151A402 / free 0x8151EBE2.
- Phone events -> signals: 0x700->0xA101 (NETWORK_STATUS_IND), 0x701->0xA10E, 0x702->0xA10F (SIM_NOT_READY_IND), 0x70E->0xA102 (PLMN_LIST_CNF), 0x70F->0xA103, 0x728->0xA127, 0x729->0xA128 (PS_POWER_OFF_CNF), 0x72A->0xA129, 0x72B->0xA12A, 0x707->0xA117. Call: 0xA15F START_IND, A160 ALERTING, A161 SETUP_COMPLETE_IND, A162 SETUP_COMPLETE_CNF, A163 DISCONNECTED_IND, A164 CALL_ERR_IND, A165 SETUP_IND. SMS: 0xA1C5 SEND_SMS_CNF, A1C6 WRITE_SMS_CNF, A1C8 SMS_IND, A1C9 STATUS_REPORT_IND. GPRS events 0x900..0x917 -> 0xA1AA, A1A7, A1A6, A1A5, A1AC.. A1BB (0x916 -> 0xA1BA MODEM_ACTIVATE_PDP_CONTEXT_IND).

### MN request functions (kernel)
- Power on PS: 0x8150B3EE(dual_sys) (request 0x2050); SIM power on 0x8150B7C0(dual_sys) (0x2051).
- Calls: CC_MakeCallReq 0x8174C635(sim, call_type, address180*, subaddr*, ...); CC_ConnectCallReq 0x8174CE43(dual_sys, call_id, 0); CC_ReleaseCallReq 0x8174CE89(dual_sys, call_id, cause, 0); DTMF 0x8174D1A3 / 0x8174D231.
- SMS: MNSMS_SendSmsEx 0x8119662D(dual_sys, smsc, tpdu254, flag); MNSMS_ReadSms 0x81195CFD.
- PDP: SetInteralPdpContextEx 0x815DF838 (request 0x2075, ctx 1..11, APN <= 100); SetPdpContextPcoCipherEx 0x815E138C; Activate 0x815DFFE8(dual_sys, is_all, u32 pdp_id[], handle < 9, callback, flag) (request 0x2079); Deactivate 0x815DFB6C; GetPdpContext 0x815E0E3C. Return 0 = accepted.

### Data path
- The TCP/IP stack (InterNiche, tcpip_main) is in the USER image, not the kernel. TCPIPPS adapter init 0x882B6166 registers receive/tx-check pointers in kernel mngprs_data.c (0x80FABCC6 -> 0x81C3AF50, 0x80FABCF8 -> 0x81C3AF54, 0x80FABC94 -> 0x81C3AF4C, 0x80FAB3D8 -> 0x81C3AF5C). Transmit is kernel 0x80FABB5A (veneer 0x8838A87C).
- PPP over MUX in the user stack: link registered via MUX_DTI_Create 0x8179030C(link, cb) (veneer 0x88B4A250), destroyed by 0x817902C0; MPPP_SetPPPInterface at 0x88512C90.

## Inference (not verified)
- Handler 0xA127 is PS_POWER_ON_CNF (ATC waits on it after PowerOnPs); 0xA12A is SIM power-off.
- A Linux pppd could be attached by faking a MUX link (type 2, state 2 in table 0x81E97CD0), hooking MUX_Write 0x81790360 into a pty and feeding MUX_Forward_Up 0x80F65C0C. Needs ATD*99# / +CGDATA to make ATC set up MPPP_SetPPPInterface.
- Kernel DsmPpp.c (0x812372BA..0x81237582) is a DSM net interface and probably not reachable from AT data mode.

## Not determined
- Mapping of AT command table entries to handler functions.
- Which link receives URCs (+CREG, RING, +CMTI etc.).
- Exact names of GPRS signal codes (attach, activate CNF).
- Kernel consumer of the TCPIPPS RX pointers; who creates tcpip_main.
- Whether ATC depends on app state (for example MMIAPIPHONE_IsAllowPowerOnPs, 0x88B32A52).
- Voice audio under the AT route needs T_AUDIO, which is parked in mocord: unverified risk.
- Whether PPP is actually available (some "no ppp supported" log strings at 0x882B6D50, 0x882B6DC4, 0x885934CC; referenced from 0x882B6A58, 0x882B6B04, 0x8859311E; condition not analysed).
- Meaning of 0x81505DCC(dual_sys, 0/1) and 0x815E12A6(dual_sys, 0) in the power-on sequence.
- Fields of the 328-byte NETWORK_STATUS_IND struct.
