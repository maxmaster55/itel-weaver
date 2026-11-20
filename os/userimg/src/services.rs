//! Stage 2 MOCOR Services & Telephony Integration for WeaverOS UserImg.
//!
//! Provides verified entry points, signal struct layouts, and safe FFI wrappers
//! for voice calls, incoming call alerts, audio routing, volume control, and FM radio.
//!
//! Strictly ARM Thumb-2 softfp ABI compatible, no_std compatible.
//! 0 mutable statics, 0 bytes in .data / .bss.

use alloc::string::String;

// ----------------------------------------------------------------------------
// 1. Entry point addresses
// ----------------------------------------------------------------------------
//
// Firmware addresses live only in the C firmware map (`fw.h`, selecting a file
// in `fw/`); glue.c calls them and Rust reaches them through the `wos_*` FFI
// wrappers below. Keeping a second copy here let the two drift apart.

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
    fn wos_mmi_make_call(sim: u32, number_str: *const u8, number_len: u32) -> i32;
    fn wos_mmi_hangup_call(cause: u32) -> i32;
    fn wos_mmi_answer_call() -> i32;
    fn wos_cc_state() -> u32;
    fn wos_phone_sim_ok(sim: u32) -> i32;
    fn wos_cc_send_dtmf(key: u32) -> i32;
    fn wos_cc_set_speaker(on: i32) -> i32;
    fn wos_mmi_set_call_volume(volume: u32);
    fn wos_fm_open() -> i32;
    fn wos_fm_manual_seek(freq_100khz: u32) -> i32;
    fn wos_fm_play_stop() -> i32;
    fn wos_fm_close() -> i32;
    fn wos_fm_set_volume(volume: u32) -> i32;
    fn wos_fm_set_mute(is_mute: i32) -> i32;
    fn wos_audio_set_mic_mute(is_mute: i32) -> i32;
    fn wos_audio_set_speaker_mute(is_mute: i32) -> i32;
    fn wos_phone_status(sim: u32, out: *mut u32);
    fn wos_power_down(restart: i32);
    fn wos_sim_pin(sim: u32, op: u32, pin_num: u32, pin: *const u8, n: u32, new_pin: *const u8, n2: u32) -> i32;
    fn wos_battery(out: *mut u32) -> i32;
    fn wos_clock_get(out: *mut u32);
    fn wos_clock_set(year: u32, mon: u32, day: u32, hour: u32, min: u32, sec: u32) -> i32;
    fn wos_sms_send_pdu(sim: u32, tpdu: *const u8, len: u32) -> i32;
    fn wos_sms_decode(
        sig: *const u8,
        from: *mut u8,
        from_cap: u32,
        text: *mut u8,
        text_cap: u32,
        alphabet: *mut u32,
        scts: *mut u8,
    ) -> i32;
    fn wos_phone_network_name(sim: u32, buf: *mut u16, cap: u32) -> u32;
    fn wos_vibrate_set(level: u32) -> i32;
    fn wos_keylight_set(level: u32) -> i32;
    fn wos_torch_set(on: u32) -> i32;
    fn wos_torch_get() -> i32;
    fn wos_tone(hz: u32, ms: u32, volume: u32) -> i32;
    fn wos_tone_stop();
    fn wos_rec_start(name: *const u16, chars: u32) -> u32;
    fn wos_rec_stop(handle: u32);
    fn wos_fs_list(
        pattern: *const u16,
        cb: extern "C" fn(*mut core::ffi::c_void, *const u16, u32, u32),
        data: *mut core::ffi::c_void,
    ) -> i32;
    fn wos_fs_size(path: *const u16) -> i32;
    fn wos_fs_read(path: *const u16, buf: *mut u8, cap: u32) -> i32;
    fn wos_fs_write(path: *const u16, data: *const u8, len: u32, overwrite: u32) -> i32;
    fn wos_fs_mkdir(path: *const u16) -> i32;
    fn wos_fs_remove(path: *const u16) -> i32;
    fn wos_net_available() -> u32;
    fn wos_net_connect() -> i32;
    fn wos_net_disconnect();
    fn wos_net_status(out: *mut u32);
    fn wos_net_apn(dst: *mut u8, cap: u32) -> u32;
    fn wos_http_start(
        url: *const u8,
        url_len: u32,
        ctype: *const u8,
        ctype_len: u32,
        body: *const u8,
        body_len: u32,
        opt: u32,
        max_body: u32,
    ) -> i32;
    fn wos_http_status(out: *mut u32);
    fn wos_http_take(dst: *mut u8, cap: u32) -> u32;
    fn wos_http_cancel();
}

// ----------------------------------------------------------------------------
// 5b. Mobile data and HTTP(S) (net.c, docs/connectivity.md)
// ----------------------------------------------------------------------------

/// Vibration motor: 0 = off, 1..=7 drive strength.
pub fn vibrate_set(level: u32) -> bool {
    unsafe { wos_vibrate_set(level) != 0 }
}

/// One plain tone through the stock audio service; it ends by itself.
pub fn tone(hz: u32, ms: u32, volume: u32) -> bool {
    unsafe { wos_tone(hz, ms, volume) != 0 }
}

pub fn tone_stop() {
    unsafe { wos_tone_stop() }
}

/// Record the microphone to `name` (UTF-16, NUL-terminated). 0 = refused.
pub fn rec_start(name: &[u16]) -> u32 {
    match name.split_last() {
        Some((0, body)) if !body.is_empty() => unsafe { wos_rec_start(name.as_ptr(), body.len() as u32) },
        _ => 0,
    }
}

pub fn rec_stop(handle: u32) {
    unsafe { wos_rec_stop(handle) }
}

/// Keypad backlight: 0 = off, 1..=15.
extern "C" fn fs_entry(ctx: *mut core::ffi::c_void, name: *const u16, dir: u32, size: u32) {
    // Safety: ctx is the Vec passed by fs_list; name is a NUL-terminated
    // UTF-16 string of at most 256 units inside the caller's find record.
    unsafe {
        let entries = &mut *(ctx as *mut alloc::vec::Vec<wp_shell::DirEntry>);
        let mut n = 0;
        while n < 256 && name.add(n).read_unaligned() != 0 {
            n += 1;
        }
        let units: alloc::vec::Vec<u16> = (0..n).map(|i| name.add(i).read_unaligned()).collect();
        let name = alloc::string::String::from_utf16_lossy(&units);
        if name != "." && name != ".." {
            entries.push(wp_shell::DirEntry { name, dir: dir != 0, size });
        }
    }
}

/// `pattern` and every `path` below: NUL-terminated UTF-16 ("E:\\apps\\*").
pub fn fs_list(pattern: &[u16], out: &mut alloc::vec::Vec<wp_shell::DirEntry>) -> i32 {
    debug_assert_eq!(pattern.last(), Some(&0));
    unsafe { wos_fs_list(pattern.as_ptr(), fs_entry, out as *mut _ as *mut core::ffi::c_void) }
}

pub fn fs_size(path: &[u16]) -> Option<usize> {
    let n = unsafe { wos_fs_size(path.as_ptr()) };
    (n >= 0).then_some(n as usize)
}

pub fn fs_read(path: &[u16], buf: &mut [u8]) -> Option<usize> {
    let n = unsafe { wos_fs_read(path.as_ptr(), buf.as_mut_ptr(), buf.len() as u32) };
    (n >= 0).then_some(n as usize)
}

pub fn fs_write(path: &[u16], data: &[u8], overwrite: bool) -> i32 {
    unsafe { wos_fs_write(path.as_ptr(), data.as_ptr(), data.len() as u32, overwrite as u32) }
}

pub fn fs_mkdir(path: &[u16]) -> i32 {
    unsafe { wos_fs_mkdir(path.as_ptr()) }
}

pub fn fs_remove(path: &[u16]) -> i32 {
    unsafe { wos_fs_remove(path.as_ptr()) }
}

pub fn torch_set(on: bool) -> bool {
    unsafe { wos_torch_set(on as u32) != 0 }
}

pub fn torch_get() -> bool {
    unsafe { wos_torch_get() != 0 }
}

pub fn keylight_set(level: u32) -> bool {
    unsafe { wos_keylight_set(level) != 0 }
}

/// Plain words for a `WOS_NET_E_*` code from net.c.
pub fn net_error(code: u32) -> &'static str {
    match code {
        1 => "No usable SIM.",
        2 => "The phone would not start mobile data.",
        3 => "The network refused mobile data. Check the APN and your balance.",
        4 => "Mobile data did not come up in time.",
        5 => "Not enough memory.",
        6 => "The request could not be started.",
        7 => "The HTTP service did not start.",
        8 => "The connection failed.",
        9 => "No answer in time.",
        10 => "The server's certificate is not trusted by this phone.",
        11 => "The server asks for a login.",
        12 => "Mobile data is not connected.",
        13 => "Cancelled.",
        14 => "Still finishing the last request. Try again in a moment.",
        _ => "Unknown error.",
    }
}

pub fn net_available() -> bool {
    unsafe { wos_net_available() != 0 }
}

/// (state 0 off / 1 connecting / 2 on / 3 failed, error, stock detail).
pub fn net_status() -> (u32, u32, u32) {
    let mut o = [0u32; 5];
    unsafe { wos_net_status(o.as_mut_ptr()) };
    (o[0], o[1], o[2])
}

pub fn net_connect() -> bool {
    unsafe { wos_net_connect() == 0 }
}

pub fn net_disconnect() {
    unsafe { wos_net_disconnect() }
}

/// The APN the last connect used ("" = the network's default).
pub fn net_apn() -> String {
    let mut b = [0u8; 40];
    let n = unsafe { wos_net_apn(b.as_mut_ptr(), b.len() as u32) } as usize;
    String::from(core::str::from_utf8(&b[..n.min(b.len())]).unwrap_or(""))
}

/// 0 when the request started, else a `WOS_NET_E_*` code.
pub fn http_start(url: &str, body: Option<(&str, &[u8])>, trust_any: bool, max_body: u32) -> u32 {
    let (ct, ctl, bp, bl) = match body {
        Some((ct, b)) => (ct.as_ptr(), ct.len() as u32, b.as_ptr(), b.len() as u32),
        None => (core::ptr::null(), 0, core::ptr::null(), 0),
    };
    // An empty POST body still needs a non-null pointer to count as a POST.
    let bp = if body.is_some() && bl == 0 { url.as_ptr() } else { bp };
    unsafe { wos_http_start(url.as_ptr(), url.len() as u32, ct, ctl, bp, bl, trust_any as u32, max_body) as u32 }
}

/// [state 0 idle / 1 busy / 2 done / 3 failed, HTTP status, bytes, error,
/// stock detail, flags (1 untrusted, 2 truncated, 4 redirected)].
pub fn http_status() -> [u32; 6] {
    let mut o = [0u32; 6];
    unsafe { wos_http_status(o.as_mut_ptr()) };
    o
}

/// Collect the finished answer (also clears a failure) and go idle.
pub fn http_take(len: u32) -> alloc::vec::Vec<u8> {
    let mut v = alloc::vec![0u8; len as usize];
    let n = unsafe { wos_http_take(v.as_mut_ptr(), len) } as usize;
    v.truncate(n);
    v
}

pub fn http_cancel() {
    unsafe { wos_http_cancel() }
}

/// What the stock phone app knows about the network (stock getters).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RadioStatus {
    /// 0..5, as the stock status bar shows it.
    pub bars: u8,
    /// Stock plmn_status: 1, 2, 3 = in service; 4..7 emergency only; 0 none.
    pub plmn: u32,
    /// Stock sim_status: 0 ready, 7 no SIM, 8 not read yet, others not ready.
    pub sim: u32,
    /// The radio is powered on.
    pub ps_ready: bool,
}

impl RadioStatus {
    pub fn registered(&self) -> bool {
        self.ps_ready && (1..=3).contains(&self.plmn)
    }
    pub fn emergency_only(&self) -> bool {
        self.ps_ready && (4..=7).contains(&self.plmn)
    }
}

pub fn radio_status(sim: u32) -> RadioStatus {
    let mut o = [0u32; 4];
    unsafe { wos_phone_status(sim, o.as_mut_ptr()) };
    RadioStatus { bars: o[0].min(5) as u8, plmn: o[1], sim: o[2], ps_ready: o[3] != 0 }
}

/// Queue an SMS (split into concatenated parts when long). Returns the
/// number of parts queued, or an error the UI can show. Delivery to the
/// network is reported later by APP_MN_SEND_SMS_CNF (0xA1C5).
pub fn send_sms(sim: u32, number: &str, text: &str, reference: u8) -> Result<usize, &'static str> {
    let pdus = crate::sms_codec::sms_submit_pdus(number, text, reference).ok_or("Check the number and the length.")?;
    for (i, p) in pdus.iter().enumerate() {
        let r = unsafe { wos_sms_send_pdu(sim, p.as_ptr(), p.len() as u32) };
        if r != 0 {
            return Err(match (r, i) {
                (-2, _) => "No message centre number on the SIM.",
                (_, 0) => "The network did not take the message.",
                _ => "Only part of the message was sent.",
            });
        }
    }
    Ok(pdus.len())
}

/// A received SMS as stock decoded it (APP_MN_SMS_IND).
pub struct IncomingSms {
    pub from: String,
    pub text: String,
    /// yy mm dd hh mi ss tz, decimal.
    pub scts: [u8; 7],
}

pub fn decode_sms_ind(sig: *const u8) -> Option<IncomingSms> {
    let mut from = [0u8; 64];
    let mut ud = [0u8; 256];
    let mut alphabet = 0u32;
    let mut scts = [0u8; 7];
    let n = unsafe {
        wos_sms_decode(sig, from.as_mut_ptr(), 64, ud.as_mut_ptr(), 256, &mut alphabet, scts.as_mut_ptr())
    };
    if n < 0 {
        return None;
    }
    let ud = &ud[..n as usize];
    let text = match alphabet {
        0 => crate::sms_codec::gsm7_decode_septets(ud),
        2 => crate::sms_codec::utf16be_decode(ud),
        _ => ud.iter().map(|&b| b as char).collect(),
    };
    let flen = from.iter().position(|&b| b == 0).unwrap_or(from.len());
    let from = String::from(core::str::from_utf8(&from[..flen]).unwrap_or("?"));
    Some(IncomingSms { from, text, scts })
}

/// Answer the SIM's PIN request: verify `pin`, or with `new_pin`, unblock
/// with the PUK in `pin`. True when stock queued it.
pub fn sim_pin(sim: u32, pin_num: u32, pin: &str, new_pin: Option<&str>) -> bool {
    let (op, np, nn) = match new_pin {
        Some(n) => (4, n.as_ptr(), n.len() as u32),
        None => (0, core::ptr::null(), 0),
    };
    unsafe { wos_sim_pin(sim, op, pin_num, pin.as_ptr(), pin.len() as u32, np, nn) == 0 }
}

/// Radio off, then power off or restart the way stock does. Only returns if
/// the kernel refused.
pub fn power_down(restart: bool) {
    unsafe { wos_power_down(restart as i32) }
}

/// (percent 0..=100, charging) from the stock charge manager.
pub fn battery() -> Option<(u8, bool)> {
    let mut o = [0u32; 3];
    if unsafe { wos_battery(o.as_mut_ptr()) } == 0 || o[0] > 100 {
        return None;
    }
    Some((o[0] as u8, (1..=5).contains(&o[1])))
}

/// (year, month, day, hour, minute, second) from the kernel's clock.
pub fn clock() -> Option<[u32; 6]> {
    let mut o = [0u32; 6];
    unsafe { wos_clock_get(o.as_mut_ptr()) };
    let ok = (2000..2100).contains(&o[0]) && (1..=12).contains(&o[1]) && (1..=31).contains(&o[2])
        && o[3] < 24 && o[4] < 60 && o[5] < 60;
    if ok { Some(o) } else { None }
}

pub fn set_clock(c: [u32; 6]) -> bool {
    unsafe { wos_clock_set(c[0], c[1], c[2], c[3], c[4], c[5]) == 0 }
}

pub fn network_name(sim: u32) -> Option<String> {
    let mut buf = [0u16; 128];
    let n = unsafe { wos_phone_network_name(sim, buf.as_mut_ptr(), buf.len() as u32) } as usize;
    let s: String = core::char::decode_utf16(buf[..n.min(buf.len())].iter().copied())
        .map(|r| r.unwrap_or('?'))
        .filter(|c| *c != '\0')
        .collect();
    let s = String::from(s.trim());
    if s.is_empty() { None } else { Some(s) }
}

// ----------------------------------------------------------------------------
// 6. Safe High-Level Rust API
// ----------------------------------------------------------------------------

/// SIM choice for a call when no SIM is ready: stock picks (this is what
/// every stock dialer passes, and what an emergency call needs).
pub const SIM_AUTO: u32 = 2;

pub use crate::call_state::{pick_sim, reconcile_call, StockCall};

/// Read stock's call state. A leaf getter: no side effects.
pub fn stock_call() -> StockCall {
    crate::call_state::stock_call_of(unsafe { wos_cc_state() })
}

/// Which SIM slots stock would dial on (present, read, not flight mode).
pub fn sim_ok() -> [bool; 2] {
    unsafe { [wos_phone_sim_ok(0) != 0, wos_phone_sim_ok(1) != 0] }
}

/// Initiates an outgoing voice call via `MMIAPICC_MakeCall`. `sim` is 0 or
/// 1, or `SIM_AUTO`. False when stock refused the number.
pub fn make_call(sim: u32, number: &str) -> bool {
    if number.is_empty() {
        return false;
    }
    unsafe { wos_mmi_make_call(sim, number.as_ptr(), number.len() as u32) != 0 }
}

/// One DTMF key into the active call.
pub fn send_dtmf(key: char) -> bool {
    matches!(key, '0'..='9' | '*' | '#' | 'A'..='D') && unsafe { wos_cc_send_dtmf(key as u32) == 0 }
}

/// Loudspeaker on or off for the current call.
pub fn set_speaker(on: bool) -> bool {
    unsafe { wos_cc_set_speaker(on as i32) != 0 }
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
    unsafe { wos_mmi_answer_call() != 0 }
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
    pub extern "C" fn wos_phone_status(_sim: u32, out: *mut u32) {
        unsafe { for i in 0..4 { *out.add(i) = [4, 1, 0, 1][i]; } }
    }
    #[no_mangle]
    pub extern "C" fn wos_power_down(_r: i32) {}
    #[no_mangle]
    pub extern "C" fn wos_sim_pin(_s: u32, _o: u32, _p: u32, _a: *const u8, _n: u32, _b: *const u8, _m: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_battery(_o: *mut u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_clock_get(_o: *mut u32) {}
    #[no_mangle]
    pub extern "C" fn wos_clock_set(_y: u32, _m: u32, _d: u32, _h: u32, _mi: u32, _s: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_sms_send_pdu(_sim: u32, _tpdu: *const u8, _len: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_sms_decode(
        _sig: *const u8, _from: *mut u8, _fc: u32, _text: *mut u8, _tc: u32, _a: *mut u32, _s: *mut u8,
    ) -> i32 { -1 }
    #[no_mangle]
    pub extern "C" fn wos_phone_network_name(_sim: u32, buf: *mut u16, _cap: u32) -> u32 {
        let s = [b'v' as u16, b'o' as u16];
        unsafe { buf.copy_from_nonoverlapping(s.as_ptr(), 2) };
        2
    }
    #[no_mangle]
    pub extern "C" fn wos_vibrate_set(_l: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_keylight_set(_l: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_torch_set(_on: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_torch_get() -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_tone(_hz: u32, _ms: u32, _v: u32) -> i32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_tone_stop() {}
    #[no_mangle]
    pub extern "C" fn wos_rec_start(_n: *const u16, _c: u32) -> u32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_rec_stop(_h: u32) {}
    #[no_mangle]
    pub extern "C" fn wos_fs_list(
        _p: *const u16, _cb: extern "C" fn(*mut core::ffi::c_void, *const u16, u32, u32), _d: *mut core::ffi::c_void,
    ) -> i32 { -1 }
    #[no_mangle]
    pub extern "C" fn wos_fs_size(_p: *const u16) -> i32 { -1 }
    #[no_mangle]
    pub extern "C" fn wos_fs_read(_p: *const u16, _b: *mut u8, _c: u32) -> i32 { -1 }
    #[no_mangle]
    pub extern "C" fn wos_fs_write(_p: *const u16, _d: *const u8, _l: u32, _o: u32) -> i32 { 1 }
    #[no_mangle]
    pub extern "C" fn wos_fs_mkdir(_p: *const u16) -> i32 { 1 }
    #[no_mangle]
    pub extern "C" fn wos_fs_remove(_p: *const u16) -> i32 { 1 }
    #[no_mangle]
    pub extern "C" fn wos_net_available() -> u32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_net_connect() -> i32 { 2 }
    #[no_mangle]
    pub extern "C" fn wos_net_disconnect() {}
    #[no_mangle]
    pub extern "C" fn wos_net_status(_o: *mut u32) {}
    #[no_mangle]
    pub extern "C" fn wos_net_apn(_d: *mut u8, _c: u32) -> u32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_http_start(
        _u: *const u8, _ul: u32, _c: *const u8, _cl: u32, _b: *const u8, _bl: u32, _o: u32, _m: u32,
    ) -> i32 { 6 }
    #[no_mangle]
    pub extern "C" fn wos_http_status(_o: *mut u32) {}
    #[no_mangle]
    pub extern "C" fn wos_http_take(_d: *mut u8, _c: u32) -> u32 { 0 }
    #[no_mangle]
    pub extern "C" fn wos_http_cancel() {}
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
