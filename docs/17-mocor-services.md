# Stock MOCOR OS Services & Signal Structures for WeaverOS

Verified statically from phone dumps (`dump/hello-20261106-092734/kernel.bin` and
`dump/backup-20261106-093440/user.bin`) on 2026-11-06.

This document specifies the exact stock MOCOR entry points, parameters, and
asynchronous signal structures required for **WeaverOS Stage 2** on the
itel IT9220 (Unisoc UMS9117, Cortex-A7).

The machine-readable definition file is located in `/mnt/data/agent-scratch/radio-re/services.json`.

---

## 1. Image Bases & Calling Conventions

- **KernelImg Base**: `0x80E65E00` (file offset 0, DHTB header); code payload starts at `0x80E66000`.
- **UserImg Base**: `0x88000000` (file offset 0, DHTB header); code payload starts at `0x88000200`.
- **ARM Veneer Format**: 8 bytes per import in UserImg:
  ```arm
  ldr pc, [pc, #-4]
  .word <kernel_target_address>   ; Bit 0 set for Thumb
  ```
- **Thread Context**: All high-level MMI APIs and signal handlers must be marshaled onto
  or called from the `T_P_APP` thread (`APP_Task`). Low-level kernel veneers interact
  directly with the modem/audio queues.

---

## 2. Voice Calls

### 2.1 Function Entry Points

| Operation | Level | Symbol / Address | Veneer | Kernel Target | Parameters / Prototype |
|---|---|---|---|---|---|
| **Dial (Make Call)** | High-Level MMI | `MMIAPICC_MakeCall`<br>`0x880e1d24` | — | — | `(dual_sys, number_str, number_len, call_type, call_origin, sim_account, flag1, flag2)` |
| **Dial (Low-Level)** | Kernel Import | `CC_MakeCallReq`<br>`0x8174c635` | `0x880d9c20` | `0x8174c635` | `(sim, call_type, address180, subaddr32, arg5, arg6, arg7, arg8, arg9)` |
| **Answer** | High-Level MMI | `MMICC_AnswerCall`<br>`0x880e6190` | — | — | `void MMICC_AnswerCall(void)` |
| **Answer (Low-Level)** | Kernel Import | `CC_ConnectCallReq`<br>`0x8174ce43` | `0x880da008` | `0x8174ce43` | `(dual_sys, call_id, 0)` |
| **Hangup** | High-Level MMI | `MMIAPICC_HangUpCall`<br>`0x880e5506` | — | — | `int MMIAPICC_HangUpCall(uint32_t cause)` |
| **Release Active** | Mid-Level MMI | `CC_ReleaseActiveCall`<br>`0x880e18f2` | — | — | `int CC_ReleaseActiveCall(void)` |
| **Release (Low-Level)**| Kernel Import | `CC_ReleaseCallReq`<br>`0x8174ce89` | `0x880da0a8` | `0x8174ce89` | `(dual_sys, call_id, cause, 0)` |

### 2.2 Dialing Semantics (`MMIAPICC_MakeCall`)

Ordinary outgoing calls call `MMIAPICC_MakeCall` (`0x880e1d24`):
```c
void MMIAPICC_MakeCall(
    uint32_t dual_sys,            // 0 = SIM1, 1 = SIM2
    const uint8_t *number_str,   // ASCII digits (e.g., "01029914996" or "+201029914996")
    uint32_t number_len,         // Length of string (e.g., 11)
    uint32_t call_type,          // 0 = Normal voice call
    uint32_t call_origin,        // 0
    uint32_t sim_account,        // dual_sys (0 or 1)
    uint32_t flag1,              // 0
    uint32_t flag2               // 0
);
```
`MMIAPICC_MakeCall` automatically handles ASCII-to-BCD conversion via `0x88b2d280` into the
180-byte `address180` structure and invokes kernel veneer `0x880d9c20`.

### 2.3 Answer Semantics (`MMICC_AnswerCall` / `CC_ConnectCallReq`)

When an incoming call is ringing (call state 4), `MMICC_AnswerCall` (`0x880e6190`) invokes
`CC_ConnectCallReq` (`0x880e1678` -> veneer `0x880da008`):
```c
int CC_ConnectCallReq(
    uint32_t dual_sys,  // SIM index (0 or 1)
    uint8_t call_id,    // Call ID assigned in SETUP_IND (0..6)
    uint32_t param3     // 0
);
```
Returns `0` upon queuing to the modem, or `1` on error.

### 2.4 Hangup Semantics (`MMIAPICC_HangUpCall` / `CC_ReleaseCallReq`)

```c
int MMIAPICC_HangUpCall(uint32_t cause);
```
Standard cause codes:
- `16` (`0x10`): Normal call clearing (user pressed End / red key during active call).
- `17` (`0x11`): User busy (reject incoming call).

The underlying kernel call is:
```c
int CC_ReleaseCallReq(
    uint32_t dual_sys,  // SIM index (0 or 1)
    uint8_t call_id,    // Call ID (0..6)
    uint32_t cause,     // 16 = normal, 17 = busy
    uint32_t unused     // 0
);
```

---

### 2.5 Call State Signals (Received by MMI Task)

All call signals are routed through `MMICC_HandlePsMsg` (`0x880e467c`).

#### Signal 41311 (`0xa15f`): `APP_MN_CALL_START_IND`
Fired when outgoing call initiation starts.
- **Handler**: `0x880e4226` (`CC_CallStartInd`)
- **Structure offsets**:
  - `+16` (`uint8_t`): `call_id` (0..6)
  - `+200` (`uint32_t`): `dual_sys` (0 or 1)
  - `+208` (`uint8_t`): `is_ip_call` (1 = VoLTE/IMS, 0 = CS)

#### Signal 41312 (`0xa160`): `APP_MN_ALERTING_IND`
Fired when the remote end is alerting (ringing / ringback).
- **Handler**: `0x880e4128` (`CC_CallAlertingInd`)
- **Structure offsets**:
  - `+16` (`uint8_t`): `call_id` (0..6)
  - `+20` (`uint32_t`): `alerting_type` (0 = remote alerting)
  - `+24` (`uint32_t`): `dual_sys` (0 or 1)
  - `+128` (`uint8_t`): `is_ip_call`

#### Signal 41313 (`0xa161`): `APP_MN_SETUP_COMPLETE_IND` / 41314 (`0xa162`): `CNF`
Fired when call connects and speech channel opens.
- **Handler**: `0x880e3f4e` / `0x880e3b5a`
- Activates voice codecs and audio routing.

#### Signal 41315 (`0xa163`): `APP_MN_CALL_DISCONNECTED_IND`
Fired when a call is disconnected / terminated by network or peer.
- **Handler**: `0x880e3928` (`CC_CallDisconnectedInd`)
- **Structure offsets**:
  - `+16` (`uint8_t`): `call_id` (0..6)
  - `+20` (`uint32_t`): `cause` (Disconnect cause code, e.g. 16)
  - `+28` (`uint32_t`): `dual_sys` (0 or 1)
  - `+32` (`uint8_t`): `diag_cause`

#### Signal 41316 (`0xa164`): `APP_MN_CALL_ERR_IND`
Fired on call error.
- **Handler**: `0x880e3928`

#### Signal 41317 (`0xa165`): `APP_MN_SETUP_IND` (Incoming Call)
Fired when the network indicates an incoming call.
- **Handler**: `0x880e27d4` / `0x880e2178` (`CC_CallSetupIndEx`)
- **Total Payload Size**: 264 bytes
- **Structure offsets**:
  - `+16` (`uint8_t`): `call_id` (0..6)
  - `+17` (`uint8_t`): `calling_num_present` (1 = number present, 0 = private/withheld)
  - `+20` (`uint32_t`): `number_type` (1 = international with leading `+`)
  - `+36` (`uint16_t`): `bcd_len` (Number of valid BCD bytes)
  - `+38` (`uint8_t[20]`): `bcd_number` (BCD nibble-swapped phone number)
  - `+116` (`uint32_t`): `dual_sys` (0 = SIM1, 1 = SIM2)
  - `+120` (`uint32_t`): `call_type` (2 = VoLTE, 0 = CS)
  - `+128` (`uint32_t`): `is_ip_call`
  - `+132` (`char[128]`): `calling_uri` (SIP / IMS URI if available)

---

## 3. Short Message Service (SMS)

### 3.1 Function Entry Points

| Operation | Level | Symbol / Address | Veneer | Kernel Target | Parameters / Prototype |
|---|---|---|---|---|---|
| **Send SMS (High-Level)**| MMI API | `MMISMSAPP_SendSmsWithData`<br>`0x88089d24` | — | — | `(dual_sys, save_option, body_ptr, body_len, num_chars, callback)` |
| **Add Recipient** | MMI Helper | `MMISMS_AddRecipient`<br>`0x88b5c630` | — | — | `(dest_str, dest_len, recip_list)` |
| **Clear Recipients** | MMI Helper | `MMISMS_ClearRecipients`<br>`0x88b5c624` | — | — | `void MMISMS_ClearRecipients(void)` |
| **Send TPDU (Low-Level)**| Kernel Import| `MNSMS_SendSmsEx`<br>`0x8119662d` | `0x8838a9f4` | `0x8119662d` | `(dual_sys, smsc, tpdu254, opaque_flag)` |
| **Send Native** | Kernel Import| `MNSMS_SendSms`<br>`0x81195fcd` | `0x8838b98c` | `0x81195fcd` | `(dual_sys, native576, storage, arg4, arg5)` |
| **Read SMS (High-Level)**| MMI API | `MMISMSAPP_ReadSms`<br>`0x88089240` | — | — | `(dual_sys, storage, record_id, ...)` |
| **Read SMS (Low-Level)** | Kernel Import| `MNSMS_ReadSms`<br>`0x81195cfd` | `0x880d9aac` | `0x81195cfd` | `(dual_sys, storage, record_id)` |

### 3.2 High-Level Send Procedure (`MMISMSAPP_SendSmsWithData`)

Sending an SMS through the MMI stack:
```c
// 1. Clear recipient list
MMISMS_ClearRecipients(); // 0x88b5c624

// 2. Add destination number (ASCII, e.g. "+201029914996")
MMISMS_AddRecipient(dest_num, strlen(dest_num), recip_list); // 0x88b5c630

// 3. Send SMS content
MMISMSAPP_SendSmsWithData(
    dual_sys,     // 0 = SIM1, 1 = SIM2
    save_option,  // 1 = Save copy to Sent folder, 0 = Do not save
    body_ptr,     // Pointer to UCS2 / text payload
    body_len,     // Length in bytes
    num_chars,    // Number of characters
    0             // Callback pointer (or 0)
); // 0x88089d24
```

### 3.3 Low-Level Read Procedure (`MNSMS_ReadSms`)

```c
int MNSMS_ReadSms(
    uint32_t dual_sys,   // 0 = SIM1, 1 = SIM2
    uint32_t storage,    // 1 = ME (flash storage), 2 = SIM storage
    uint16_t record_id   // SMS record index
);
```
Sends modem request `8286` (`0x205e`). Result arrives asynchronously via signal `41391` (`APP_MN_READ_SMS_CNF`).

---

### 3.4 SMS Signals (Received by MMI Task)

#### Signal 41416 (`0xa1c8`): `APP_MN_SMS_IND` (Incoming SMS)
Fired whenever an incoming SMS arrives from the network.
- **Handler**: `0x88ae99ac`
- **Structure offsets**:
  - `+20` (`uint16_t`): `record_id` (Index in storage)
  - `+24` (`uint32_t`): `storage` (1 = ME, 2 = SIM)
  - `+28` (`uint8_t`): `dcs` (Data Coding Scheme: 7-bit GSM, 8-bit, UCS2)
  - `+212` (`struct address180`): Sender phone number structure:
    - `+220` (`uint8_t`): `bcd_len` (Number of sender BCD bytes)
    - `+228` (`uint8_t[20]`): `bcd_digits` (Sender BCD digits)
  - `+397` (`uint8_t`): `concat_total_parts` (Total parts if multipart SMS; 0 if single)
  - `+400` (`uint32_t`): `concat_part_index` (Current part index)
  - `+416` (`uint32_t`): `message_ref`
  - `+428` (`uint8_t[7]`): `scts` (Service Center Time Stamp: YY MM DD HH MM SS TZ)
  - `+435` (`uint8_t[]`): `content` (SMS body text payload)
  - `+832` (`uint32_t`): `dual_sys` (0 = SIM1, 1 = SIM2)

#### Signal 41413 (`0xa1c5`): `APP_MN_SEND_SMS_CNF`
Fired when the network acknowledges SMS transmission.
- **Handler**: `0x88b5c3ec`
- **Structure offsets**:
  - `+16` (`uint32_t`): `result` (`0` = Sent successfully, nonzero = error)
  - `+24` (`uint32_t`): `dual_sys` (0 or 1)

#### Signal 41414 (`0xa1c6`): `APP_MN_WRITE_SMS_CNF`
Fired when an SMS storage write finishes.

#### Signal 41417 (`0xa1c9`): `APP_MN_SMS_STATUS_REPORT_IND`
Fired when an SMS delivery report arrives.
- **Handler**: `0x88ae9d00`

---

## 4. Audio & Volume Control

| Operation | Symbol / Address | Veneer | Parameters / Notes |
|---|---|---|---|
| **Set Call Volume** | `MMIAPICC_SetCallVolume`<br>`0x8804bb3e` | — | `volume` (1..7). Sets active voice call volume. |
| **Microphone Mute** | `MMICC_EnableMute`<br>`0x8804c054` | — | `is_mute` (1 = mute mic, 0 = unmute). Calls audio_service command 18 (`0x88a8f150`). |
| **Speaker Mute** | `ARMVB_SetDownlinkMute`<br>`0x8867faee` | — | `is_mute` (1 = mute receiver/speaker, 0 = unmute). |
| **Play Tone** | `AUD_GenericTonePlay`<br>`0x88166976` | — | `(dev, tone_id, volume, duration_ms)`. `tone_id` (0..11), `volume` (0..7), `duration_ms` (-1 for continuous). |
| **Stop Tone** | `AUD_GenericToneStop`<br>`0x881667c8` | — | `void AUD_GenericToneStop(void)` |
| **Play Audio/Ring File**| `MMISRVAUD_Play`<br>`0x88b79262` | — | Plays MP3 / AMR / WAV audio / ringtone files. |
| **Set Profile Volume** | `SetEnvSetOptValue`<br>`0x8837dd02` | — | `(opt, value, 0)`: opt 0 = Call Ring (0..7), opt 2 = SMS Tone (0..7), opt 4 = Key Tone (0..7), opt 14 = FM Radio (0..7), opt 15 = Media Volume (0..7). |

---

## 5. FM Radio

All FM Radio hardware control routes through Spreadtrum / Unisoc kernel drivers with direct UserImg veneers:

| Operation | Symbol / Address | Veneer | Kernel Target | Parameters / Notes |
|---|---|---|---|---|
| **FM Driver Init** | `FM_Init`<br>`0x811c76a9` | `0x8838be7c` | `0x811c76a9` | Initializes chip interface. |
| **FM Power On** | `FM_Open`<br>`0x811c7a3b` | `0x8838be84` | `0x811c7a3b` | Powers on FM receiver chip. |
| **FM Power Off** | `FM_Close`<br>`0x811c7ac3` | `0x8838be8c` | `0x811c7ac3` | Powers off FM receiver chip. |
| **FM Stop Stream** | `FM_PlayStop`<br>`0x811c7a7d` | `0x8838b6cc` | `0x811c7a7d` | Stops audio playback stream. |
| **Set Frequency (Tune)**| `FM_ManualSeek`<br>`0x811c7b25` | `0x8838be94` | `0x811c7b25` | `(freq_100khz, 1, 0, 0)`. Valid range: `875`..`1080` (87.5 MHz to 108.0 MHz, 100 kHz units). |
| **FM Auto Seek** | `FM_AutoSeek`<br>`0x811c7b7f` | `0x8838b6c4` | `0x811c7b7f` | `(start_freq, direction, step, callback)` |
| **FM Soft Mute** | `FM_Softmute`<br>`0x811c7c4d` | `0x8838aa94` | `0x811c7c4d` | Mutes FM audio stream. |
| **FM Unsoft Mute** | `FM_UnSoftmute`<br>`0x811c7c6f` | `0x8838aa9c` | `0x811c7c6f` | Unmutes FM audio stream. |
| **FM Volume** | `ARMVB_FM_SetVolume`<br>`0x88682518` (corrected 2026-11-09; `0x8868252e` is inside it; takes 2 args) | — | — | Sets FM audio hardware volume (0..7). |
| **FM Mute** | `ARMVB_FM_SetMute`<br>`0x886820ca` (corrected 2026-11-09; `0x886820f2` is inside it) | — | — | `(is_mute)`: 1 = mute, 0 = unmute. |

---

## 6. Battery & Fuel Gauge (Reference)

- **Battery Reading**: `CHGMNG_GetModuleInfo` (Kernel `0x80ea8073`, User veneer `0x8838bb44`).
  Returns pointer to persistent 52-byte struct `CHGMNG_STATE_INFO_T`:
  - `+0x00`: `uint32_t vbat_vol` (Battery voltage in mV, e.g. 3850)
  - `+0x04`: `uint32_t charging_current` (Charging current in mA)
  - `+0x08`: `uint32_t charger_type`
  - `+0x0c`: `uint32_t charger_state` (0 = Unplugged, 1 = Charging, 2 = Full)
  - `+0x10`: `uint32_t bat_remain_cap` (Battery remaining percentage: 0..100 %)
  - `+0x14`: `int32_t battery_temp` (Battery temperature in °C)
- **Charging Signals**:
  - `41985` (`0xa401`): `CHR_CAP_IND` (Battery percentage changed)
  - `41986` (`0xa402`): `CHR_CHARGE_START_IND` (Charger connected)
  - `41987` (`0xa403`): `CHR_CHARGE_END_IND` (Charger disconnected / charge complete)
  - `41992` (`0xa408`): `CHR_WARNING_IND` (Low battery alert)

---

## 7. RTC / Real-Time Clock (Reference)

- **Read System Time**: `TM_GetSysTime` (Kernel `0x8127e5cf`, User veneer `0x880da1b8`)
  - Argument: `SCI_TIME_T *time_ptr` (3 bytes: `sec`, `min`, `hour`).
- **Read System Date**: `TM_GetSysDate` (Kernel `0x8127e54f`, User veneer `0x880da1c0`)
  - Argument: `SCI_DATE_T *date_ptr` (6 bytes: `year` uint16, `mon` uint8, `mday` uint8, `wday` uint8).
- **Set System Time**: `TM_SetSysTime` (Kernel `0x8127e105`, User veneer `0x88604cc0`)
- **Set System Date**: `TM_SetSysDate` (Kernel `0x8127e2c3`, User veneer `0x88604cb8`)
- **Hardware Register Read**: `RTC_GetTime` (Kernel `0x80f4ec03`).

---

## 8. Summary Checklist for WeaverOS Stage 2 Integration

1. **Incoming Call Interception**:
   - Filter signal `41317` (`0xa165` `APP_MN_SETUP_IND`) in WeaverOS signal hook.
   - Extract `caller_number` from `+38` (length at `+36`) and `call_id` from `+16`.
   - Present WeaverOS Call UI; trigger `MMICC_AnswerCall` (`0x880e6190`) on green key or `MMIAPICC_HangUpCall(17)` (`0x880e5506`) on red key.
2. **Call Progress Tracking**:
   - Track `41311` (started), `41312` (alerting), `41313`/`41314` (connected/audio active), `41315` (disconnected).
3. **Outgoing Calls**:
   - Call `MMIAPICC_MakeCall(sim, ascii_number, strlen(ascii_number), 0, 0, sim, 0, 0)`.
4. **SMS**:
   - Receive: Intercept `41416` (`0xa1c8` `APP_MN_SMS_IND`), extract sender at `+212`, body at `+435`.
   - Send: Add recipient via `MMISMS_AddRecipient(dest, len, list)` and invoke `MMISMSAPP_SendSmsWithData(...)`.
5. **FM Radio**:
   - Open via `FM_Open` (`0x8838be84`), tune via `FM_ManualSeek(freq, 1, 0, 0)` (`0x8838be94`), close via `FM_Close` (`0x8838be8c`).

---

## 9. Stage 2 UserImg Struct Layouts & C/Rust Declarations

Verified and implemented in `os/userimg/src/services.rs` and `os/userimg/src/glue.c`.

### 9.1 Signal 41317 (`APP_MN_SETUP_IND`) Layout (264 bytes)

```c
typedef struct __attribute__((packed)) {
    uint16_t signal_code;         // offset 0x00 (41317 / 0xa165)
    uint16_t signal_size;         // offset 0x02 (264 bytes)
    void*    pre_ptr;             // offset 0x04 (ThreadX queue link)
    void*    suc_ptr;             // offset 0x08 (ThreadX queue link)
    uint32_t sender;              // offset 0x0c
    uint8_t  call_id;             // offset 0x10 (16): Call ID 0..6
    uint8_t  calling_num_present; // offset 0x11 (17): 1 = present, 0 = private
    uint8_t  reserved1[2];        // offset 0x12 (18..19)
    uint32_t number_type;         // offset 0x14 (20): 1 = international ('+')
    uint8_t  reserved2[12];       // offset 0x18 (24..35)
    uint16_t bcd_len;             // offset 0x24 (36): number of valid BCD bytes
    uint8_t  bcd_number[20];      // offset 0x26 (38..57): 3GPP BCD digits
    uint8_t  reserved3[58];       // offset 0x3a (58..115)
    uint32_t dual_sys;            // offset 0x74 (116): 0 = SIM1, 1 = SIM2
    uint32_t call_type;           // offset 0x78 (120): 0 = CS, 2 = VoLTE
    uint32_t reserved4;           // offset 0x7c (124)
    uint32_t is_ip_call;          // offset 0x80 (128): 1 = VoLTE / IMS
    char     calling_uri[128];    // offset 0x84 (132..259): SIP URI if VoLTE
    uint8_t  reserved5[4];        // offset 0x104 (260..263)
} app_mn_setup_ind_t;
```

#### Verification via Static Assertions
Both `glue.c` (`_Static_assert`) and `services.rs` (`#[test]`) assert:
- `sizeof(app_mn_setup_ind_t) == 264`
- `offsetof(app_mn_setup_ind_t, call_id) == 16`
- `offsetof(app_mn_setup_ind_t, calling_num_present) == 17`
- `offsetof(app_mn_setup_ind_t, number_type) == 20`
- `offsetof(app_mn_setup_ind_t, bcd_len) == 36`
- `offsetof(app_mn_setup_ind_t, bcd_number) == 38`
- `offsetof(app_mn_setup_ind_t, dual_sys) == 116`
- `offsetof(app_mn_setup_ind_t, is_ip_call) == 128`
- `offsetof(app_mn_setup_ind_t, calling_uri) == 132`

### 9.2 3GPP BCD Semi-Octet Decoding Specification
In 3GPP TS 24.008 (Section 10.5.4.7 Calling Party BCD Number):
- Digit 1 is encoded in the low nibble (`b & 0x0f`).
- Digit 2 is encoded in the high nibble (`(b >> 4) & 0x0f`).
- Nibble `0x0f` denotes the end of number digits (filler for odd digit lengths).
- When `number_type == 1` (TON = 001 international number), a leading `+` is prepended.

Example: `+201029914996` (Egypt test number)
- Raw BCD bytes: `[0x02, 0x01, 0x92, 0x19, 0x94, 0x69]`
- Byte 0 (`0x02`): low `2`, high `0` -> `"20"`
- Byte 1 (`0x01`): low `1`, high `0` -> `"10"`
- Byte 2 (`0x92`): low `2`, high `9` -> `"29"`
- Byte 3 (`0x19`): low `9`, high `1` -> `"91"`
- Byte 4 (`0x94`): low `4`, high `9` -> `"49"`
- Byte 5 (`0x69`): low `9`, high `6` -> `"96"`
- Result: `"+201029914996"`

---

## 10. C Glue & Rust FFI API Signatures

### 10.1 C Glue Prototypes (`os/userimg/src/glue.c`)

```c
// Voice Calls
void wos_mmi_make_call(uint32_t dual_sys, const uint8_t* number_str, uint32_t number_len);
int  wos_mmi_hangup_call(uint32_t cause);
void wos_mmi_answer_call(void);

// Audio & Volume
void wos_mmi_set_call_volume(uint32_t volume); // 1..7
int  wos_audio_set_mic_mute(int is_mute);       // 1 = mute, 0 = unmute
int  wos_audio_set_speaker_mute(int is_mute);   // 1 = mute, 0 = unmute

// FM Radio
int  wos_fm_open(void);
int  wos_fm_manual_seek(uint32_t freq_100khz);  // 875..1080 (87.5..108.0 MHz)
int  wos_fm_play_stop(void);
int  wos_fm_close(void);
int  wos_fm_set_volume(uint32_t volume);        // 0..7
int  wos_fm_set_mute(int is_mute);             // 1 = mute, 0 = unmute

// Signal router callbacks from C to Rust
int  wos_incoming_call(void* os_ptr, const uint8_t* sig);
void wos_call_signal(void* os_ptr, uint16_t code, const uint8_t* sig);
```

### 10.2 Rust Services Module (`os/userimg/src/services.rs`)

```rust
pub fn make_call(dual_sys: u32, number: &str) -> bool;
pub fn hangup_call(cause: u32) -> bool;
pub fn answer_call() -> bool;
pub fn set_call_volume(volume: u32);
pub fn set_mic_mute(mute: bool) -> bool;
pub fn set_speaker_mute(mute: bool) -> bool;

pub fn fm_open() -> bool;
pub fn fm_tune_khz(khz: u32) -> bool;
pub fn fm_play_stop() -> bool;
pub fn fm_close() -> bool;
pub fn fm_set_volume(volume: u32) -> bool;
pub fn fm_set_mute(mute: bool) -> bool;

pub fn decode_bcd_number(bcd: &[u8], bcd_len: usize, number_type: u32) -> String;
pub fn parse_setup_ind(raw: &[u8]) -> Option<CallerInfo>;
```

### 10.3 ABI & Architecture Guarantees
- **Target**: `armv7-linux-androideabi` (Thumb-2, softfp float ABI).
- **Function Entry Addresses**:
  - Thumb functions (`MMIAPICC_MakeCall`, `MMIAPICC_HangUpCall`, `MMICC_AnswerCall`, `MMIAPICC_SetCallVolume`): bit 0 set to 1.
  - ARM veneers (`FM_Open`, `FM_ManualSeek`, `FM_PlayStop`, `FM_Close`): bit 0 set to 0.
- **Demand-Paged Flash Safety**: Zero mutable statics, 0 bytes in `.data`, 0 bytes in `.bss`. Verified by linker script assertions `ASSERT(SIZEOF(.data) == 0)` and `ASSERT(SIZEOF(.bss) == 0)`.

