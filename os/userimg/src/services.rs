//! Stage 2 MOCOR Services & Telephony Integration for WeaverOS UserImg.
//!
//! Provides verified entry points, signal struct layouts, and safe FFI wrappers
//! for voice calls, incoming call alerts, audio routing, volume control, and FM radio.
//!
//! Strictly ARM Thumb-2 softfp ABI compatible, no_std compatible.
//! 0 mutable statics, 0 bytes in .data / .bss.

use alloc::string::String;
use alloc::vec::Vec;

// ----------------------------------------------------------------------------
// 1. Verified Entry Point Addresses (Thumb: Bit 0 = 1; ARM Veneer: Bit 0 = 0)
// ----------------------------------------------------------------------------

/// MMIAPICC_MakeCall: High-level voice call initiation (UserImg Thumb function)
pub const ADDR_MMIAPICC_MAKE_CALL: usize = 0x880e1d25;

/// MMIAPICC_HangUpCall: High-level call release with cause code (UserImg Thumb function)
pub const ADDR_MMIAPICC_HANG_UP_CALL: usize = 0x880e5507;

/// MMICC_AnswerCall: High-level call connect for ringing incoming call (UserImg Thumb function)
pub const ADDR_MMICC_ANSWER_CALL: usize = 0x880e6191;

/// MMIAPICC_SetCallVolume: Voice call volume level 1..7 (UserImg Thumb function)
pub const ADDR_MMIAPICC_SET_CALL_VOLUME: usize = 0x8804bb3f;

/// MMICC_EnableMute: Microphone uplink mute (UserImg Thumb function)
pub const ADDR_MMICC_ENABLE_MUTE: usize = 0x8804c055;

/// ARMVB_SetDownlinkMute: Receiver/speaker downlink mute (UserImg Thumb function)
pub const ADDR_ARMVB_SET_DOWNLINK_MUTE: usize = 0x8867faef;

/// FM_Open: Power on FM receiver chip (UserImg ARM veneer -> Kernel 0x811c7a3b)
pub const ADDR_FM_OPEN: usize = 0x8838be84;

/// FM_ManualSeek: Tune frequency in 100 kHz units (UserImg ARM veneer -> Kernel 0x811c7b25)
pub const ADDR_FM_MANUAL_SEEK: usize = 0x8838be94;

/// FM_PlayStop: Stop audio playback stream (UserImg ARM veneer -> Kernel 0x811c7a7d)
pub const ADDR_FM_PLAY_STOP: usize = 0x8838b6cc;

/// FM_Close: Power off FM receiver chip (UserImg ARM veneer -> Kernel 0x811c7ac3)
pub const ADDR_FM_CLOSE: usize = 0x8838be8c;

/// ARMVB_FM_SetVolume: FM radio hardware volume 0..7 (UserImg Thumb function)
pub const ADDR_ARMVB_FM_SET_VOLUME: usize = 0x8868252f;

/// ARMVB_FM_SetMute: FM radio stream mute (UserImg Thumb function)
pub const ADDR_ARMVB_FM_SET_MUTE: usize = 0x886820f3;

// ----------------------------------------------------------------------------
// 2. MOCOR Signal Codes & Constants
// ----------------------------------------------------------------------------

pub const SIGNAL_APP_MN_CALL_START_IND: u16 = 41311; // 0xa15f
pub const SIGNAL_APP_MN_ALERTING_IND: u16 = 41312;   // 0xa160
pub const SIGNAL_APP_MN_SETUP_COMPLETE_IND: u16 = 41313; // 0xa161
pub const SIGNAL_APP_MN_CONNECT_CNF: u16 = 41314;    // 0xa162
pub const SIGNAL_APP_MN_CALL_DISCONNECTED_IND: u16 = 41315; // 0xa163
pub const SIGNAL_APP_MN_CALL_ERR_IND: u16 = 41316;   // 0xa164
pub const SIGNAL_APP_MN_SETUP_IND: u16 = 41317;      // 0xa165 (Incoming Call)

/// 3GPP Release Cause: Normal call clearing (user hung up)
pub const CAUSE_NORMAL_CLEARING: u32 = 16; // 0x10

/// 3GPP Release Cause: User busy (incoming call rejected)
pub const CAUSE_USER_BUSY: u32 = 17; // 0x11

// --- SMS (Phase 2) -----------------------------------------------------------
// All addresses VERIFIED by disassembling the backup image (see
// /mnt/data/agent-scratch/phase2/sms-contacts/findings.md). Thumb bit set.

/// MMISMSAPP_SendSmsWithData (UserImg Thumb, prologue at 0x88089d24).
/// `(dual_sys, save_option, body_ptr, body_len, num_chars, callback)`.
pub const ADDR_MMISMSAPP_SEND_SMS_WITH_DATA: usize = 0x88089d25;
/// MMISMS_ClearRecipients (0x88b5c624): clears the module recipient list.
pub const ADDR_MMISMS_CLEAR_RECIPIENTS: usize = 0x88b5c625;
/// MMISMS_AddRecipient (0x88b5c630): `(dest_str, dest_len, recip_list)`.
pub const ADDR_MMISMS_ADD_RECIPIENT: usize = 0x88b5c631;
/// MMISMSAPP_ReadSms (0x88089240): async read; result via a read callback.
pub const ADDR_MMISMSAPP_READ_SMS: usize = 0x88089241;
/// MMISMSAPP_DeleteSms (0x880890f2): async delete via DeleteReqToMN.
pub const ADDR_MMISMSAPP_DELETE_SMS: usize = 0x880890f3;

/// APP_MN_SMS_IND — incoming SMS. Handler 0x88ae99ac; code PROVED 41416.
pub const SIGNAL_APP_MN_SMS_IND: u16 = 41416; // 0xa1c8
/// APP_MN_SEND_SMS_CNF — network accepted/rejected the MO SMS (result @+16).
pub const SIGNAL_APP_MN_SEND_SMS_CNF: u16 = 41413; // 0xa1c5
/// APP_MN_WRITE_SMS_CNF — a storage write finished (NOT an incoming message).
pub const SIGNAL_APP_MN_WRITE_SMS_CNF: u16 = 41414; // 0xa1c6
/// APP_MN_SMS_STATUS_REPORT_IND — a delivery report arrived.
pub const SIGNAL_APP_MN_SMS_STATUS_REPORT_IND: u16 = 41417; // 0xa1c9

/// SMS storage ids used by the read/delete APIs.
pub const SMS_STORAGE_ME: u32 = 1; // flash (ME)
pub const SMS_STORAGE_SIM: u32 = 2; // SIM card

// ----------------------------------------------------------------------------
// 3. Exact C Struct Layouts (repr(C))
// ----------------------------------------------------------------------------

/// Standard MOCOR OS signal header (16 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SignalHeader {
    pub signal_code: u16, // offset 0x00
    pub signal_size: u16, // offset 0x02
    pub pre_ptr: u32,     // offset 0x04
    pub suc_ptr: u32,     // offset 0x08
    pub sender: u32,      // offset 0x0c
}

/// Incoming Call Setup Indication (`APP_MN_SETUP_IND` 41317 / 0xa165).
/// Exact size: 264 bytes (0x108).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AppMnSetupInd {
    pub header: SignalHeader,      // offset 0x00..0x10 (16 bytes)
    pub call_id: u8,               // offset 0x10 (16)
    pub calling_num_present: u8,   // offset 0x11 (17): 1 = present, 0 = private
    pub reserved1: [u8; 2],        // offset 0x12..0x14 (18..19)
    pub number_type: u32,          // offset 0x14 (20): 1 = international ('+')
    pub reserved2: [u8; 12],       // offset 0x18..0x24 (24..35)
    pub bcd_len: u16,              // offset 0x24 (36): number of valid BCD bytes
    pub bcd_number: [u8; 20],      // offset 0x26..0x3a (38..57): 3GPP BCD digits
    pub reserved3: [u8; 58],       // offset 0x3a..0x74 (58..115)
    pub dual_sys: u32,             // offset 0x74 (116): 0 = SIM1, 1 = SIM2
    pub call_type: u32,            // offset 0x78 (120): 0 = CS, 2 = VoLTE
    pub reserved4: u32,            // offset 0x7c (124)
    pub is_ip_call: u32,           // offset 0x80 (128): 1 = VoLTE / IMS
    pub calling_uri: [u8; 128],    // offset 0x84..0x104 (132..259): SIP URI
    pub reserved5: [u8; 4],        // offset 0x104..0x108 (260..263)
}

/// Outgoing Call Start Indication (`APP_MN_CALL_START_IND` 41311).
#[repr(C)]
pub struct AppMnCallStartInd {
    pub header: SignalHeader, // 0..16
    pub call_id: u8,          // 16
    pub reserved: [u8; 183],  // 17..200
    pub dual_sys: u32,        // 200
    pub reserved2: [u8; 4],   // 204..208
    pub is_ip_call: u8,       // 208
}

/// Remote Alerting Indication (`APP_MN_ALERTING_IND` 41312).
#[repr(C)]
pub struct AppMnAlertingInd {
    pub header: SignalHeader, // 0..16
    pub call_id: u8,          // 16
    pub reserved: [u8; 3],    // 17..20
    pub alerting_type: u32,   // 20
    pub dual_sys: u32,        // 24
    pub reserved2: [u8; 100], // 28..128
    pub is_ip_call: u8,       // 128
}

/// Call Disconnected Indication (`APP_MN_CALL_DISCONNECTED_IND` 41315).
#[repr(C)]
pub struct AppMnCallDisconnectedInd {
    pub header: SignalHeader, // 0..16
    pub call_id: u8,          // 16
    pub reserved: [u8; 3],    // 17..20
    pub cause: u32,           // 20
    pub reserved2: [u8; 4],   // 24..28
    pub dual_sys: u32,        // 28
    pub diag_cause: u8,       // 32
}

// ----------------------------------------------------------------------------
// 4. Caller ID Information & BCD Decoder
// ----------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CallerInfo {
    pub call_id: u8,
    pub dual_sys: u32,
    pub number: String,
    pub is_ip_call: bool,
}

/// Decodes 3GPP semi-octet BCD digits into an ASCII phone number string.
///
/// In 3GPP BCD (TS 24.008):
/// - Low nibble (bits 0..3) represents the earlier digit.
/// - High nibble (bits 4..7) represents the subsequent digit.
/// - Nibble 0x0f signifies the end of digits (filler for odd digit lengths).
/// - If `number_type == 1` (international), a leading '+' is prepended.
pub fn decode_bcd_number(bcd: &[u8], bcd_len: usize, number_type: u32) -> String {
    let mut s = String::new();
    if number_type == 1 {
        s.push('+');
    }
    let max_bytes = bcd_len.min(bcd.len());
    for &b in &bcd[..max_bytes] {
        let low = b & 0x0f;
        if low <= 0x09 {
            s.push((b'0' + low) as char);
        } else if low == 0x0a {
            s.push('*');
        } else if low == 0x0b {
            s.push('#');
        } else if low == 0x0f {
            break;
        }

        let high = (b >> 4) & 0x0f;
        if high <= 0x09 {
            s.push((b'0' + high) as char);
        } else if high == 0x0a {
            s.push('*');
        } else if high == 0x0b {
            s.push('#');
        } else if high == 0x0f {
            break;
        }
    }
    s
}

/// Parses an incoming `APP_MN_SETUP_IND` (41317) signal buffer safely.
///
/// Returns `Some(CallerInfo)` with the parsed phone number or calling URI,
/// or `None` if the signal buffer is too short.
pub fn parse_setup_ind(raw: &[u8]) -> Option<CallerInfo> {
    if raw.len() < 38 {
        return None;
    }
    let call_id = raw[16];
    let calling_num_present = raw[17];
    let number_type = if raw.len() >= 24 {
        u32::from_le_bytes([raw[20], raw[21], raw[22], raw[23]])
    } else {
        0
    };
    let bcd_len = if raw.len() >= 38 {
        u16::from_le_bytes([raw[36], raw[37]]) as usize
    } else {
        0
    };

    let mut number = String::new();
    if calling_num_present == 1 && bcd_len > 0 && raw.len() >= 38 {
        let max_take = bcd_len.min(20).min(raw.len() - 38);
        let bcd_bytes = &raw[38..38 + max_take];
        number = decode_bcd_number(bcd_bytes, bcd_len, number_type);
    }

    // Fall back to SIP URI if number is empty and URI is present
    if number.is_empty() && raw.len() >= 260 {
        let uri_slice = &raw[132..260];
        let end = uri_slice.iter().position(|&c| c == 0).unwrap_or(uri_slice.len());
        if end > 0 {
            if let Ok(uri_str) = core::str::from_utf8(&uri_slice[..end]) {
                let trimmed = uri_str.trim();
                if !trimmed.is_empty() {
                    number = String::from(trimmed);
                }
            }
        }
    }

    if number.is_empty() {
        number = String::from("Private");
    }

    let dual_sys = if raw.len() >= 120 {
        u32::from_le_bytes([raw[116], raw[117], raw[118], raw[119]])
    } else {
        0
    };

    let is_ip_call = if raw.len() >= 132 {
        u32::from_le_bytes([raw[128], raw[129], raw[130], raw[131]]) != 0
    } else {
        false
    };

    Some(CallerInfo {
        call_id,
        dual_sys,
        number,
        is_ip_call,
    })
}

// ----------------------------------------------------------------------------
// 4b. Incoming SMS (APP_MN_SMS_IND, 41416)
// ----------------------------------------------------------------------------
//
// Layout confirmed by disassembling the stock handler 0x88ae99ac (every offset
// below is read by `ldr`/`ldrb`/`addw` there):
//   +20  u16  record_id   (`ldrh r0,[r4,#20]`)
//   +24  u32  storage      (`ldr  r1,[r4,#24]`,  1 = ME, 2 = SIM)
//   +28  u8   dcs          (`ldrb r3,[r4,#28]`)
//   +212 address180 sender (`ldr r0,[r4,#212]` number_type; +220 u8 bcd_len;
//                           +228 bcd digits  `add r1,r4,#228`)
//   +397 u8   concat_total (`ldrb r1,[r4,#397]`)
//   +400 u32  concat_index (`ldr  r0,[r4,#400]`)
//   +435 u8[] content      (`addw r3,r4,#435`, raw TPDU user data)
//   +832 u32  dual_sys     (`ldr  r0,[r4,#832]`)

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmsInfo {
    pub record_id: u16,
    pub storage: u32,
    pub dcs: u8,
    pub sender: String,
    pub dual_sys: u32,
    /// 0 for a single-part message, else the total number of concatenated parts.
    pub concat_total: u8,
    pub concat_index: u32,
}

/// Parse an incoming `APP_MN_SMS_IND` signal buffer. `raw` must already be
/// bounded by the signal size word at +2 (the caller clamps). Every field is
/// read only when the slice is long enough, so a short signal never faults.
pub fn parse_sms_ind(raw: &[u8]) -> Option<SmsInfo> {
    if raw.len() < 30 {
        return None;
    }
    let record_id = u16::from_le_bytes([raw[20], raw[21]]);
    let storage = rd_u32(raw, 24);
    let dcs = raw[28];

    // Sender address180 begins at +212: number_type (u32), bcd_len (u8 @+220),
    // BCD digits (@+228).
    let mut sender = String::new();
    if raw.len() >= 229 {
        let number_type = rd_u32(raw, 212);
        let intl = if number_type == 1 || (number_type & 0x70) == 0x10 { 1 } else { 0 };
        let bcd_len = raw[220] as usize;
        let take = bcd_len.min(10).min(raw.len().saturating_sub(228));
        if take > 0 {
            sender = decode_bcd_number(&raw[228..228 + take], bcd_len, intl);
        }
    }
    if sender.is_empty() {
        sender = String::from("Unknown");
    }

    let concat_total = if raw.len() >= 398 { raw[397] } else { 0 };
    let concat_index = rd_u32(raw, 400);
    let dual_sys = rd_u32(raw, 832);

    Some(SmsInfo { record_id, storage, dcs, sender, dual_sys, concat_total, concat_index })
}

#[inline]
fn rd_u32(raw: &[u8], off: usize) -> u32 {
    if raw.len() >= off + 4 {
        u32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]])
    } else {
        0
    }
}

// ----------------------------------------------------------------------------
// 4c. SMS text codecs (GSM 7-bit default alphabet + UCS2) — pure Rust
// ----------------------------------------------------------------------------
//
// GSM 7-bit default alphabet, 3GPP TS 23.038. Only the single-byte region is
// mapped here (the escape/extension table is treated as '?'), which covers the
// characters a feature-phone keypad can enter. Unmappable text falls back to
// UCS2, so nothing is ever silently corrupted.

const GSM7_BASIC: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞ\u{1b}ÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";

fn gsm7_char_to_septet(c: char) -> Option<u8> {
    if c == '\u{1b}' { return None; }
    GSM7_BASIC.chars().position(|g| g == c).map(|i| i as u8)
}

fn gsm7_septet_to_char(s: u8) -> char {
    if s == 0x1b { return '?'; }
    GSM7_BASIC.chars().nth(s as usize).unwrap_or('?')
}

/// True when every character maps to a single GSM 7-bit septet.
pub fn gsm7_representable(text: &str) -> bool {
    text.chars().all(|c| gsm7_char_to_septet(c).is_some())
}

/// Encode text to a vector of 7-bit septet values (one per byte, unpacked).
/// Returns `None` if any character is outside the basic alphabet.
pub fn gsm7_encode_septets(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for c in text.chars() {
        out.push(gsm7_char_to_septet(c)?);
    }
    Some(out)
}

/// Pack a septet vector into the 8-bit on-air representation (7 bits each).
pub fn gsm7_pack(septets: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &s in septets {
        acc |= ((s & 0x7f) as u32) << bits;
        bits += 7;
        while bits >= 8 {
            out.push((acc & 0xff) as u8);
            acc >>= 8;
            bits -= 8;
        }
    }
    if bits > 0 {
        out.push((acc & 0xff) as u8);
    }
    out
}

/// Unpack `n_septets` from the 8-bit packed representation to septet values.
pub fn gsm7_unpack(packed: &[u8], n_septets: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    let mut it = packed.iter();
    while out.len() < n_septets {
        while bits < 7 {
            match it.next() {
                Some(&b) => {
                    acc |= (b as u32) << bits;
                    bits += 8;
                }
                None => return out,
            }
        }
        out.push((acc & 0x7f) as u8);
        acc >>= 7;
        bits -= 7;
    }
    out
}

/// Decode packed GSM 7-bit user data (`n_septets` characters) into text.
pub fn gsm7_decode(packed: &[u8], n_septets: usize) -> String {
    gsm7_unpack(packed, n_septets).into_iter().map(gsm7_septet_to_char).collect()
}

/// Encode text to UCS2 (UTF-16 big-endian), the SMS wire order.
pub fn ucs2_encode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for u in text.encode_utf16() {
        out.push((u >> 8) as u8);
        out.push((u & 0xff) as u8);
    }
    out
}

/// Decode UCS2 (UTF-16 big-endian) bytes into text. Trailing odd byte ignored.
pub fn ucs2_decode(bytes: &[u8]) -> String {
    let units: Vec<u16> =
        bytes.chunks_exact(2).map(|c| ((c[0] as u16) << 8) | c[1] as u16).collect();
    char::decode_utf16(units).map(|r| r.unwrap_or('\u{fffd}')).collect()
}

/// A body encoded for `MMISMSAPP_SendSmsWithData`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmsBody {
    pub bytes: Vec<u8>,
    pub num_chars: usize,
    pub is_ucs2: bool,
}

/// Choose the narrowest encoding that preserves `text`: GSM 7-bit (packed) when
/// every character is in the basic alphabet, otherwise UCS2.
pub fn encode_sms_body(text: &str) -> SmsBody {
    if let Some(septets) = gsm7_encode_septets(text) {
        SmsBody { bytes: gsm7_pack(&septets), num_chars: septets.len(), is_ucs2: false }
    } else {
        let bytes = ucs2_encode(text);
        SmsBody { num_chars: bytes.len() / 2, bytes, is_ucs2: true }
    }
}

// ----------------------------------------------------------------------------
// 4d. Phonebook record parsing (SIM EF_ADN, 3GPP TS 51.011 §10.5.1)
// ----------------------------------------------------------------------------
//
// An EF_ADN record is  [ alpha_id (alpha_len bytes) ]
//                      [ length_of_bcd (1) ] [ TON/NPI (1) ]
//                      [ dialling number BCD (10) ] [ CCP (1) ] [ ext (1) ].
// The stock MMI phonebook is reached through the async MMIPB task (see
// findings.md); this pure parser decodes a raw record once one has been read.

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdnRecord {
    pub name: String,
    pub number: String,
}

/// Decode a GSM-alphabet or UCS2 SIM alpha-identifier field.
fn decode_alpha_id(field: &[u8]) -> String {
    // 0x80 prefix => UCS2 (TS 11.11 Annex B, scheme 1). Otherwise 8-bit GSM
    // default alphabet, 0xff padded.
    if field.first() == Some(&0x80) {
        let end = field[1..].chunks_exact(2)
            .position(|pair| pair == [0xff, 0xff])
            .map_or(field.len(), |i| 1 + i * 2);
        return ucs2_decode(&field[1..end]);
    }
    let mut s = String::new();
    for &b in field {
        if b == 0xff {
            break;
        }
        s.push(gsm7_septet_to_char(b & 0x7f));
    }
    s.trim_end().into()
}

/// Parse one EF_ADN record. `alpha_len` is the record's alpha-id width
/// (record_len - 14). Returns `None` when the record is empty (all 0xff).
pub fn parse_adn_record(record: &[u8], alpha_len: usize) -> Option<AdnRecord> {
    if alpha_len.checked_add(14).map_or(true, |len| record.len() < len) {
        return None;
    }
    if record.iter().all(|&b| b == 0xff) {
        return None;
    }
    let name = decode_alpha_id(&record[..alpha_len]);
    let len_byte = record[alpha_len] as usize; // bytes of TON/NPI + BCD
    let ton_npi = record[alpha_len + 1];
    let intl = if (ton_npi & 0x70) == 0x10 { 1 } else { 0 };
    // `len_byte` counts the TON/NPI octet plus the BCD octets.
    let bcd_bytes = if (1..=11).contains(&len_byte) { len_byte - 1 } else { 0 };
    let bcd = &record[alpha_len + 2..alpha_len + 2 + bcd_bytes.min(record.len() - alpha_len - 2)];
    let number = decode_bcd_number(bcd, bcd_bytes, intl);
    if name.is_empty() && number.is_empty() {
        return None;
    }
    Some(AdnRecord { name, number })
}

// ----------------------------------------------------------------------------
// 5. C Glue FFI Declarations
// ----------------------------------------------------------------------------

extern "C" {
    fn wos_mmi_make_call(dual_sys: u32, number_str: *const u8, number_len: u32);
    fn wos_mmi_hangup_call(cause: u32) -> i32;
    fn wos_mmi_answer_call();
    fn wos_mmi_set_call_volume(volume: u32);
    fn wos_fm_open() -> i32;
    fn wos_fm_manual_seek(freq_100khz: u32) -> i32;
    fn wos_fm_play_stop() -> i32;
    fn wos_fm_close() -> i32;
    fn wos_fm_set_volume(volume: u32) -> i32;
    fn wos_fm_set_mute(is_mute: i32) -> i32;
    fn wos_audio_set_mic_mute(is_mute: i32) -> i32;
    fn wos_audio_set_speaker_mute(is_mute: i32) -> i32;
    fn wos_mmi_send_sms(
        dual_sys: u32,
        number_str: *const u8,
        number_len: u32,
        body: *const u8,
        body_len: u32,
        num_chars: u32,
        is_ucs2: i32,
    ) -> i32;
}

// ----------------------------------------------------------------------------
// 6. Safe High-Level Rust API
// ----------------------------------------------------------------------------

/// Initiates an outgoing voice call via `MMIAPICC_MakeCall`.
pub fn make_call(dual_sys: u32, number: &str) -> bool {
    if number.is_empty() {
        return false;
    }
    unsafe {
        wos_mmi_make_call(dual_sys, number.as_ptr(), number.len() as u32);
    }
    true
}

/// Releases the active or incoming call via `MMIAPICC_HangUpCall`.
/// `cause`: `CAUSE_NORMAL_CLEARING` (16) or `CAUSE_USER_BUSY` (17).
pub fn hangup_call(cause: u32) -> bool {
    unsafe {
        wos_mmi_hangup_call(cause) == 0
    }
}

/// Answers the ringing incoming call via `MMICC_AnswerCall`.
pub fn answer_call() -> bool {
    unsafe {
        wos_mmi_answer_call();
    }
    true
}

/// Sets the voice call speaker volume level (1..=7) via `MMIAPICC_SetCallVolume`.
pub fn set_call_volume(volume: u32) {
    let v = volume.clamp(1, 7);
    unsafe {
        wos_mmi_set_call_volume(v);
    }
}

/// Powers on the FM radio hardware via `FM_Open`.
pub fn fm_open() -> bool {
    unsafe { wos_fm_open() == 0 }
}

/// Tunes the FM radio to a frequency given in kHz (87500..=108000) via `FM_ManualSeek`.
pub fn fm_tune_khz(khz: u32) -> bool {
    let freq_100khz = (khz / 100).clamp(875, 1080);
    unsafe { wos_fm_manual_seek(freq_100khz) == 0 }
}

/// Stops FM radio audio streaming via `FM_PlayStop`.
pub fn fm_play_stop() -> bool {
    unsafe { wos_fm_play_stop() == 0 }
}

/// Powers off the FM radio receiver chip via `FM_Close`.
pub fn fm_close() -> bool {
    unsafe { wos_fm_close() == 0 }
}

/// Sets the FM radio hardware volume (0..=7) via `ARMVB_FM_SetVolume`.
pub fn fm_set_volume(volume: u32) -> bool {
    let v = volume.clamp(0, 7);
    unsafe { wos_fm_set_volume(v) == 0 }
}

/// Mutes or unmutes FM radio audio via `ARMVB_FM_SetMute`.
pub fn fm_set_mute(mute: bool) -> bool {
    unsafe { wos_fm_set_mute(if mute { 1 } else { 0 }) == 0 }
}

/// Mutes or unmutes the uplink microphone via `MMICC_EnableMute`.
pub fn set_mic_mute(mute: bool) -> bool {
    unsafe { wos_audio_set_mic_mute(if mute { 1 } else { 0 }) == 0 }
}

/// Mutes or unmutes the downlink speaker/earpiece via `ARMVB_SetDownlinkMute`.
pub fn set_speaker_mute(mute: bool) -> bool {
    unsafe { wos_audio_set_speaker_mute(if mute { 1 } else { 0 }) == 0 }
}

/// Send an SMS through the stock MMI stack (`MMISMS_ClearRecipients` +
/// `MMISMS_AddRecipient` + `MMISMSAPP_SendSmsWithData`). The body is encoded
/// here (GSM 7-bit or UCS2). Returns `false` for empty inputs. The send is
/// asynchronous: `true` means it was handed to stock, not that it was
/// delivered — the `APP_MN_SEND_SMS_CNF` (41413) signal reports the result.
pub fn send_sms(dual_sys: u32, number: &str, text: &str) -> bool {
    if number.is_empty() || text.is_empty() {
        return false;
    }
    let body = encode_sms_body(text);
    unsafe {
        wos_mmi_send_sms(
            dual_sys,
            number.as_ptr(),
            number.len() as u32,
            body.bytes.as_ptr(),
            body.bytes.len() as u32,
            body.num_chars as u32,
            if body.is_ucs2 { 1 } else { 0 },
        ) == 0
    }
}

// ----------------------------------------------------------------------------
// 7. Unit Tests & Compile-Time Layout Verifications
// ----------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_struct_sizes_and_offsets() {
        assert_eq!(core::mem::size_of::<SignalHeader>(), 16);
        assert_eq!(core::mem::size_of::<AppMnSetupInd>(), 264);

        let dummy = core::mem::MaybeUninit::<AppMnSetupInd>::uninit();
        let p = dummy.as_ptr();
        unsafe {
            assert_eq!((&(*p).call_id as *const _ as usize) - (p as usize), 16);
            assert_eq!((&(*p).calling_num_present as *const _ as usize) - (p as usize), 17);
            assert_eq!((&(*p).number_type as *const _ as usize) - (p as usize), 20);
            assert_eq!((&(*p).bcd_len as *const _ as usize) - (p as usize), 36);
            assert_eq!((&(*p).bcd_number as *const _ as usize) - (p as usize), 38);
            assert_eq!((&(*p).dual_sys as *const _ as usize) - (p as usize), 116);
            assert_eq!((&(*p).call_type as *const _ as usize) - (p as usize), 120);
            assert_eq!((&(*p).is_ip_call as *const _ as usize) - (p as usize), 128);
            assert_eq!((&(*p).calling_uri as *const _ as usize) - (p as usize), 132);
        }
    }

    #[test]
    fn test_bcd_decoding_egypt_number() {
        // +201029914996
        // BCD semi-octets: 0x02, 0x01, 0x92, 0x19, 0x94, 0x69
        let bcd = [0x02, 0x01, 0x92, 0x19, 0x94, 0x69];
        let num = decode_bcd_number(&bcd, 6, 1);
        assert_eq!(num, "+201029914996");
    }

    #[test]
    fn test_bcd_decoding_odd_length_with_filler() {
        // "123" -> byte 0: 0x21 (low '1', high '2'), byte 1: 0xf3 (low '3', high 0xf)
        let bcd = [0x21, 0xf3];
        let num = decode_bcd_number(&bcd, 2, 0);
        assert_eq!(num, "123");
    }

    #[test]
    fn test_gsm7_pack_unpack_roundtrip() {
        for text in ["hello", "", "A", "1234567", "Test message 123!", "@$ ok?"] {
            let septets = gsm7_encode_septets(text).expect("ascii is representable");
            let packed = gsm7_pack(&septets);
            let decoded = gsm7_decode(&packed, septets.len());
            assert_eq!(decoded, text, "roundtrip for {:?}", text);
        }
    }

    #[test]
    fn test_gsm7_pack_known_vector() {
        // "hello" packs to the canonical 3GPP example E8 32 9B FD 06.
        let septets = gsm7_encode_septets("hello").unwrap();
        assert_eq!(gsm7_pack(&septets), [0xe8, 0x32, 0x9b, 0xfd, 0x06]);
    }

    #[test]
    fn test_gsm7_non_representable() {
        assert!(gsm7_representable("Hello"));
        assert!(!gsm7_representable("café ☕"));
        assert!(gsm7_encode_septets("☕").is_none());
    }

    #[test]
    fn test_ucs2_roundtrip() {
        for text in ["مرحبا", "café", "☕ x", "A"] {
            assert_eq!(ucs2_decode(&ucs2_encode(text)), text);
        }
        // Big-endian wire order for 'A' (U+0041).
        assert_eq!(ucs2_encode("A"), [0x00, 0x41]);
    }

    #[test]
    fn test_encode_sms_body_picks_encoding() {
        let ascii = encode_sms_body("hi");
        assert!(!ascii.is_ucs2);
        assert_eq!(ascii.num_chars, 2);
        let unicode = encode_sms_body("مرحبا");
        assert!(unicode.is_ucs2);
        assert_eq!(unicode.num_chars, 5);
        assert_eq!(unicode.bytes.len(), 10);
    }

    #[test]
    fn test_parse_sms_ind() {
        let mut raw = [0u8; 900];
        raw[0] = 0xc8; raw[1] = 0xa1; // code 41416
        raw[2] = (900 & 0xff) as u8; raw[3] = (900 >> 8) as u8;
        raw[20] = 7; // record_id = 7
        raw[24] = 2; // storage = SIM
        raw[28] = 0x08; // dcs = UCS2
        raw[212] = 1; // number_type international
        raw[220] = 6; // bcd_len
        // +228 BCD for +201029914996
        raw[228] = 0x02; raw[229] = 0x01; raw[230] = 0x92;
        raw[231] = 0x19; raw[232] = 0x94; raw[233] = 0x69;
        raw[397] = 0; // single part
        raw[832] = 0; // SIM1
        let info = parse_sms_ind(&raw).expect("parse failed");
        assert_eq!(info.record_id, 7);
        assert_eq!(info.storage, SMS_STORAGE_SIM);
        assert_eq!(info.dcs, 0x08);
        assert_eq!(info.sender, "+201029914996");
        assert_eq!(info.concat_total, 0);
    }

    #[test]
    fn test_parse_sms_ind_short_signal() {
        // A truncated signal must never panic and must still yield the header.
        let raw = [0u8; 30];
        let info = parse_sms_ind(&raw).expect("header-only parse");
        assert_eq!(info.sender, "Unknown");
    }

    #[test]
    fn test_parse_adn_record() {
        // alpha_len = 6: "Owner" padded with 0xff, then len=0x07, TON/NPI 0x91
        // (international), BCD for +201029914996, CCP/ext 0xff.
        let mut rec = [0xffu8; 20];
        rec[0..5].copy_from_slice(b"Owner");
        rec[6] = 0x07; // 1 (TON/NPI) + 6 BCD octets
        rec[7] = 0x91; // international, ISDN
        rec[8] = 0x02; rec[9] = 0x01; rec[10] = 0x92;
        rec[11] = 0x19; rec[12] = 0x94; rec[13] = 0x69;
        let adn = parse_adn_record(&rec, 6).expect("record parse");
        assert_eq!(adn.name, "Owner");
        assert_eq!(adn.number, "+201029914996");
    }

    #[test]
    fn test_parse_adn_record_empty() {
        let rec = [0xffu8; 20];
        assert!(parse_adn_record(&rec, 6).is_none());
    }

    #[test]
    fn test_adn_bounds_and_absent_number() {
        assert!(parse_adn_record(&[], usize::MAX).is_none());
        let mut rec = [0xff; 20];
        rec[..3].copy_from_slice(b"Ana");
        let adn = parse_adn_record(&rec, 6).unwrap();
        assert_eq!(adn.number, "");
        assert_eq!(adn.name, "Ana");
    }

    #[test]
    fn test_adn_ucs2_padding() {
        let mut rec = [0xff; 22];
        rec[..5].copy_from_slice(&[0x80, 0x06, 0x45, 0x06, 0x31]);
        assert_eq!(parse_adn_record(&rec, 8).unwrap().name, "مر");
    }

    #[test]
    fn test_gsm7_escape_is_not_a_basic_character() {
        assert!(!gsm7_representable("\u{1b}"));
        assert_eq!(gsm7_decode(&gsm7_pack(&[0x1b]), 1), "?");
    }

    #[test]
    fn test_send_sms_rejects_empty() {
        assert!(!send_sms(0, "", "hi"));
        assert!(!send_sms(0, "123", ""));
    }

    #[test]
    fn test_parse_setup_ind() {
        let mut raw = [0u8; 264];
        raw[0] = 0x65; raw[1] = 0xa1; // code 41317 (0xa165)
        raw[2] = 0x08; raw[3] = 0x01; // size 264
        raw[16] = 2; // call_id = 2
        raw[17] = 1; // calling_num_present = 1
        raw[20] = 1; // number_type = 1 (international '+')
        raw[36] = 6; // bcd_len = 6
        raw[38] = 0x02; raw[39] = 0x01; raw[40] = 0x92;
        raw[41] = 0x19; raw[42] = 0x94; raw[43] = 0x69;
        raw[116] = 0; // dual_sys = SIM1

        let info = parse_setup_ind(&raw).expect("parse failed");
        assert_eq!(info.call_id, 2);
        assert_eq!(info.dual_sys, 0);
        assert_eq!(info.number, "+201029914996");
        assert_eq!(info.is_ip_call, false);
    }
}

#[cfg(test)]
mod mock_ffi {
    #[no_mangle]
    pub extern "C" fn wos_mmi_make_call(_dual_sys: u32, _number_str: *const u8, _number_len: u32) {}
    #[no_mangle]
    pub extern "C" fn wos_mmi_hangup_call(_cause: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_mmi_answer_call() {}
    #[no_mangle]
    pub extern "C" fn wos_mmi_set_call_volume(_volume: u32) {}
    #[no_mangle]
    pub extern "C" fn wos_fm_open() -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_fm_manual_seek(_freq_100khz: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_fm_play_stop() -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_fm_close() -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_fm_set_volume(_volume: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_fm_set_mute(_is_mute: i32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_audio_set_mic_mute(_is_mute: i32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_audio_set_speaker_mute(_is_mute: i32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_mmi_send_sms(
        _dual_sys: u32,
        _number_str: *const u8,
        _number_len: u32,
        _body: *const u8,
        _body_len: u32,
        _num_chars: u32,
        _is_ucs2: i32,
    ) -> i32 { 0 }
}
