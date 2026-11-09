# Calls and SMS in WeaverOS (2026-11-09)

Static research only. Nothing was run on the phone and nothing was flashed.
Addresses are for the phone's own UserImg (sha256 `efb33902...e8cf`) unless
marked as the stock PAC build. Names in *italics* are guesses from arguments
and call context, not recovered symbols.

## Where the radio software lives

The strings in the stock PAC KernelImg (`EXEC_KERNEL_IMAGE.bin`, 12.7 MB)
show that the **whole protocol stack is inside the AP kernel**, on the same
Cortex-A7 that WeaverOS uses, under ThreadX:

| Source tree in the kernel | What it is |
| --- | --- |
| `PS/stack/las/rrc`, `las/l2` | LTE RRC and layer 2 |
| `PS/stack/was/wrrc`, `wrcc`, `wl2`, `wpdcp` | WCDMA RRC, layer 2, PDCP |
| `PS/stack/gas/rr`, `gas/sndcp` | GSM RR and SNDCP |
| `PS/stack/nas/emm`, `nas/mm`, `nas/sm`, `nas/rabm` | NAS: registration, sessions |
| `PS/stack/mn/mnm`, `mn/mn_al` | MN: calls, SMS (`mnm_sms_storage_*.c`) |
| `PS/stack/ims/*` | IMS (VoLTE) |
| `PS/layer1/glayer1`, `layer1/wlayer1` | Layer 1 control |
| `PS/sdi/osa/threadx` | The OS adaptation the stack is written against |

The GSM DSP and LTE DSP images (`GSMDSPCODE`, `LTEDSPCODE`) only do signal
processing for layer 1. The only SIPC/smsg channel in the kernel serves FM
(`fm_sipc_thread`) and the Wi-Fi/BT core. There is **no separate modem core
with an AT or IPC channel** that another OS could talk to.

Consequences:

- The WeaverOS-only image (docs/28, PR #10) stops the kernel, so it stops
  the radio software. It can never make calls or send SMS.
- Porting the radio into WeaverOS, or onto Linux (docs/26), would mean
  rewriting a certified 2G/3G/4G stack and the DSP protocol. That is not a
  practical project.
- **Calls and SMS need the stock kernel running**, with WeaverOS as the
  phone's only app on top: the hosted design of docs/27.

## The stock AT-command handler is in UserImg

UserImg (the partition we already rebuild) links the stock AT-command
interpreter: task `T_P_ATC`, queue `Q_P_ATC`, `atc_gsm.c`,
`atc_gsm_sms.c`, `atc_featurephone.c`, with the standard 3GPP 27.007/27.005
strings (`ATD`, `+CLCC`, `+CMGS`, `+CMTI`, `+CMT:`, `+CPIN`, `+COPS`,
`+CSQ`, `+CREG`, `RING`). The kernel's MN SMS callbacks route events to
`P_ATC` as well as to the MMI. If WeaverOS can feed ATC command lines and
read its replies inside the phone, it gets a documented call/SMS interface
instead of hundreds of undocumented stock structures. See "ATC mapping"
below.

## Radio bring-up, SIM, audio and SMS receive (UserImg)

The radio state machine is UserImg code (`mmiphone.c`), not the kernel. The
SIM, PS and PIN logic hang off one handler,
`MMIPHONE_HandlePsMsg(app, id, sig)` at `0x88387908`, reached through the
phone app struct `0x81CEE328` (docs/27 routing table). The safe design is to
keep this handler receiving its signals and not call raw kernel imports.

### Power-on chain

- `APP_RegisterPsService` (`0x88A5F8D0`) calls kernel `0x8110DFAD`
  (veneer `0x88B4A8D4`) nine times, e.g. `(7,0,0x72,0)`, `(8,0,0x44,0)`,
  `(0xA,0,0x18,0)`: *SCI_RegisterMsg*, routing PS signal ranges to the MMI
  queue. Without it the MMI task gets no radio signals.
- SIM power-on: `0x883896F0(1, flag)` loops over both SIMs calling kernel
  `0x8150868B(dual_sys, flag)` (veneer `0x8838BC04`, *MNPHONE_PowerOnSimEx*).
- SIM power-on confirm `0xA129` (handler `0x8838A05A`, present at +0x10,
  dual_sys at +0x14) → `HandlePowerOnSimCnf` (`0x88384C8E`).
- `BootPowerOnPs` (`0x88385750`) runs `InitTestMode` (`0x88385920`, RAT and
  PS mode, ~15 kernel calls), then `PowerOnPs` (`0x88384AC6`), whose only
  kernel call is `0x8150B3EF(dual_sys)` (veneer `0x8838BCCC`,
  *MNPHONE_PowerOnPsEx*).

### Signals handled by `0x88387908`

| Id | Handler | Meaning, payload |
| --- | --- | --- |
| `0xA10D` | `0x88386DCE` | SIM PIN required; dual_sys at +0x18 |
| `0xA10E` | `0x883864FC` | SIM ready; dual_sys at +0x10; calls BootPowerOnPs |
| `0xA10F` | `0x88385EE2` | SIM not ready |
| `0xA111` | `0x88386B2E` | PIN operation result |
| `0xA117` | `0x8838A0D6` | clears ps_ready; dual_sys at +0x10 |
| `0xA127` | `0x88387E36` | PS powered on (`SetIsPsReady(+0x10, 1)`) |
| `0xA128` | `0x88384F98` | PS powered off |
| `0xA129` | `0x8838A05A` | SIM power-on confirm |
| `0xA101` | `0x883875CC` | Network status; plmn_status at +0x10, dual_sys at +0x2C |
| `0xA114` | `0x883851C8` | Signal strength (rxlev, RAT) |
| `0xA137` | `0x88387D96` | Operator name ready (`MNSIM_GetOperatorNameEx`) |

### SIM PIN

All PIN operations use kernel `0x8150900F` (veneer `0x88604C08`):
`(dual_sys, func, pin_num, MN_BLOCK *pin, MN_BLOCK *pin2_or_NULL)`, where
`MN_BLOCK` is a u16 length and 100 bytes. Verify is at `0x88AAFE7C`, PUK
unblock (`func=4`) at `0x88AAFF42`, change PIN (`func=1`) at `0x88AAE146`.
The result comes back as `0xA111`.

### Call audio

No raw codec import is called on connect. The CC handlers (`0x880E3B5A`,
`0x880E3F4E`) call UserImg audio glue: `CC_OpenAudioTunnel(1)`
(`0x880E13B8`), `MMICC_ConstructVoiceCodec` (`0x8804BD60`, an MMISRVMGR
audio request), `MMICC_EnableMute` (`0x8804C054`) and
`MMICC_SetCallVolume` (`0x8804BB3E`). The voice band itself is DSP code in
UserImg (DSPVB, `vbc_process`, `AUDIO_VOLTE_EnableVoiceCodec` for VoLTE).
WeaverOS should call these stock functions, not drive the codec itself.
Where the incoming-call ringtone starts is not found yet (ring stop is
`0x880EAF4C`).

### Incoming SMS

`APP_MN_SMS_IND` (`0xA1C8`, handler `0x88AE99AC`): dcs at +0x1C, sender at
+0xD4 (length +0xDC, digits +0xE4), user data at +0x18C/+0x1A3, dual_sys at
+0x340, storage and record id at +0x18/+0x14. Decoding is UserImg code
`0x88080D14(dual_sys, dcs, +0x18C, +0x1B3, &out)`. No ack is sent on the
normal path.

## ATC mapping

ATC is a complete, independent MN client inside UserImg: its own thread,
queue and PS registration, a raw "AT bytes in" function and one "bytes out"
choke point.

| Item | Address | Notes |
| --- | --- | --- |
| Thread create | `0x88A575F0` (atc_main.c) | id 0x18, stack 0x3000, prio 0xE0, queue 200, entry `0x88B46605`; same create veneer as T_P_APP; no caller in UserImg (kernel static setup, *guess*) |
| Main loop | `0x88B46604`, loop `0x88B467C8` | `ATC_Init` `0x88B4623E`, then `SCI_GetSignal(0x18)`, dispatch `0x88B42780` |
| Raw AT input | **`0x88B3E52E`** (call `0x88B3E52F`) | `(link_id, len, buf)`; takes a mutex, fills the per-link line buffer, posts signal `0x1801` (ATC_MUX_RECV_NEW_AT) to thread 0x18 at the line end. Five stock callers already inject `"AT...\r"` this way |
| Input callback registration | `0x88B466C6` | `0x88B4A240(0xFF, 0x88B3E52F)` (kernel `0x81790211`, MUX/SIO) |
| Output writer | veneer **`0x8838BA9C`** → kernel `0x81790361` | `(buf, len, link)`; all 23 response/URC sites go through it |
| Response formatter | `0x88B3F292` | |
| Command table | `0x881BEF8C`, 711 × 16 bytes | `u16 index; u16 flags; ptr name; u32; ptr params`; handlers in RAM array `0x81C4483C` |
| PS registration | `0x88B45B66` (from ATC_Init) | `SCI_RegisterMsg` modules 7..0xD, like `APP_RegisterPsService` |

Command indices: `AT` 0, `D` 1, `A` 5, `H` 6, `+CPIN` 0x10, `+CREG` 0x16,
`+CLCC` 0x1A, `+COPS` 0x1B, `+CSQ` 0x1F, `+CMGF` 0x4C, `+CMGR` 0x4D,
`+CMGL` 0x4E, `+CMGD` 0x4F, `+CMGS` 0x50, `+CMGW` 0x54, `+CNMI` 0x5A,
`+CFUN` 0x84, `+CHUP` 0xAD, `+CNMA` 0xC0.

URC sources: incoming call `0xA165` → `0x886AF162` (RING/+CLIP), disconnect
`0xA163` → `0x886AE448` (NO CARRIER), connect `0xA161` → `0x88B43714`,
new SMS `0xA1C8` → `0x88B43D22` (+CMTI).

How WeaverOS would use it:

- **In:** call `0x88B3E52F(link, len, "AT...\r")` from the WeaverOS task.
  Links 1 to 6 map to SIM `(link-1)/3` (*guess*); 0x3B is the debug link.
- **Out:** re-point the veneer's target word at `0x8838BAA0` to a WeaverOS
  function `(buf, len, link)` that keeps WeaverOS's own link and passes
  every other link on to the kernel `0x81790361` (so a PC AT session still
  works). This is a one-word image patch.
- **Audio is not handled by ATC.** An AT-dialled call connects with no
  earpiece or mic. `CC_OpenAudioTunnel` (`0x880E13B8`) has six callers, all
  in the stock MMI call app. WeaverOS must open the voice path itself (the
  functions in "Call audio") or place calls through the stock call app.
- ATC skips its PS registration on alarm and charger boots (power-on
  reason 2 or 3).

## Plan

The owner chose this route on 2026-11-09: keep the stock kernel and radio,
WeaverOS is the only app on top. Each step is one UserImg image and a device
test; BOOT0, BOOT1 and KernelImg stay untouched.

0. **A hosted image that shows WeaverOS when flashed.** This is the open
   black-screen problem (docs/27, docs/28; the boot thread owns it). A new
   option from docs/28: the WeaverOS-only image shows WeaverOS's own LCD
   driver works after the stock kernel has set up the hardware. A hosted
   build could draw through that driver from a WeaverOS thread, with the
   stock screen flush switched off, instead of going through the stock
   layer path that kept going black. Nothing below can be tested before this
   step works.
1. **Radio status, read only.** Let the stock phone app keep its signals
   (SIM, network, PS power-on) and copy `0xA10D`, `0xA10E`, `0xA101`,
   `0xA114`, `0xA137` to WeaverOS for the status bar: SIM state, operator,
   signal bars. Add a SIM PIN screen on `0xA10D` using `0x8150900F`.
2. **SMS through ATC.** Install the output hook, then `AT+CMGF=1`,
   `AT+CNMI`, `AT+CMGS` to the test number, and `+CMTI` → `AT+CMGR` for
   incoming messages. The stock SMS app still stores messages; WeaverOS
   stops it opening pop-ups.
3. **Calls.** `ATD`, `ATA`, `ATH` through ATC, `RING`/`+CLIP`/`NO CARRIER`
   from the hook, plus the stock audio glue on connect
   (`CC_OpenAudioTunnel(1)`, `MMICC_ConstructVoiceCodec`, volume, mute).
   If the audio calls prove too tied to the stock call app's state, fall
   back to `MMIAPICC_MakeCall` (`0x880E1D24`) and hide its windows. The
   ringtone start point is still open.
4. **Data (4G)** stays later (docs/11).

Open questions for the first device tests: which link id is free for
WeaverOS; whether both ATC and the stock call app react to the same call
signals (`FilterMsgFromATCmdCall` at `0x880E4604` suggests the call app
knows about AT calls); where the ringtone starts.
