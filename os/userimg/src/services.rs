//! Stage 2 MOCOR Services & Telephony Integration for WeaverOS UserImg.
//!
//! Provides verified entry points, signal struct layouts, and safe FFI wrappers
//! for voice calls, incoming call alerts, audio routing, volume control, and FM radio.
//!
//! Strictly ARM Thumb-2 softfp ABI compatible, no_std compatible.
//! 0 mutable statics, 0 bytes in .data / .bss.

use alloc::string::String;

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
    if s == "+" {
        s.clear(); // no digits: let the caller fall back to the URI / "Private"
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
    fn test_bcd_international_without_digits_is_empty() {
        assert_eq!(decode_bcd_number(&[0xff], 1, 1), "");
        assert_eq!(decode_bcd_number(&[], 0, 1), "");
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
}
