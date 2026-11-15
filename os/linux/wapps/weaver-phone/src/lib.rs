//! The phone's services and hardware for WeaverOS apps (wasm, weaver-sdk).
//!
//! Declare what you use in the manifest: `"perms": ["torch", "audio", ...]`.
//! An undeclared permission is refused (`DENIED`). The sensitive ones —
//! `calls`, `sms`, `mic`, `net`, `contacts`, `wifi`, `bluetooth` — also need the owner's yes: the
//! first call returns `ASKING` while the phone shows an Allow/Deny question
//! over the app; call again on a later frame. The answer is remembered and
//! the owner can change it in Settings > Apps.
//!
//! | perm       | gives                                                    |
//! |------------|----------------------------------------------------------|
//! | `torch`    | [`torch`]                                                |
//! | `lights`   | [`lights`] (screen and keypad light, put back on exit)   |
//! | `vibrate`  | [`vibrate`]                                              |
//! | `audio`    | [`audio`]: files, tones, PCM, analysis of what plays     |
//! | `mic`      | [`mic`], and [`audio::analyze`] with [`audio::MIC`]       |
//! | `calls`    | [`call`], [`calllog`], [`incall`] (speaker, mute, hold…) |
//! | `sms`      | [`sms`]                                                  |
//! | `contacts` | [`contacts`]                                             |
//! | `net`      | [`http`], [`net::set_data`]                              |
//! | `fm`       | [`fm`]                                                   |
//! | `alarm`    | [`alarm`]                                                |
//! | `notify`   | [`notify`]                                               |
//! | `awake`    | [`keep_awake`]                                           |
//! | `wifi`     | [`wifi`]: state, scan, join a network (owner asked)      |
//! | `bluetooth`| [`bt`]: reserved, every call is `NONE` for now           |
//!
//! Reading the signal/operator ([`net`]), the battery and the clock
//! ([`battery`], [`time`]) needs no permission.
//!
//! Every call returns quickly; nothing blocks. The app gets `render` about
//! 30 times a second while it is open (the screen also sleeps unless the app
//! holds [`keep_awake`]). When the app closes or crashes, the phone turns
//! off the torch, vibration, the app's sound and music, the microphone and
//! the FM radio, and puts the lights back. Nothing of the app runs while it
//! is closed — except an alarm or timer it set ([`alarm`]), which belong to
//! the phone.
#![no_std]

pub mod bt;
pub mod wifi;

/// Success values are >= 0. These are the failures every call can return.
pub const ERR: i32 = -1;
/// Not declared in the manifest, or the owner said no.
pub const DENIED: i32 = -2;
/// The owner is being asked right now: try again on a later frame.
pub const ASKING: i32 = -3;
/// Too many in a short time (calls, SMS, notifications).
pub const LIMIT: i32 = -4;
/// Something is already in progress (a call, an SMS, the mic in a call).
pub const BUSY: i32 = -5;
/// This phone has no such hardware or driver.
pub const NONE: i32 = -6;

#[link(wasm_import_module = "loom")]
extern "C" {
    fn dev_perm(p: *const u8, n: i32) -> i32;
    fn dev_perm_request(p: *const u8, n: i32) -> i32;
    fn dev_has(cap: i32) -> i32;
    fn dev_keep_awake(on: i32) -> i32;
    fn dev_torch(level: i32) -> i32;
    fn dev_keylight(level: i32) -> i32;
    fn dev_backlight(level: i32) -> i32;
    fn dev_vibrate(ms: i32) -> i32;
    fn dev_vibrate_pattern(p: *const i32, n: i32) -> i32;
    fn dev_audio_play(p: *const u8, n: i32) -> i32;
    fn dev_audio_ctl(op: i32, arg: i32) -> i32;
    fn dev_audio_i32(which: i32) -> i32;
    fn dev_audio_str(which: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_audio_song(i: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_audio_tone(hz: i32, ms: i32, vol: i32) -> i32;
    fn dev_audio_pcm(p: *const i16, n: i32, rate: i32) -> i32;
    fn dev_audio_analyze(src: i32, out: *mut i32, cap: i32) -> i32;
    fn dev_mic_start() -> i32;
    fn dev_mic_stop() -> i32;
    fn dev_mic_record(p: *const u8, n: i32) -> i32;
    fn dev_mic_i32(which: i32) -> i32;
    fn dev_call_dial(p: *const u8, n: i32) -> i32;
    fn dev_call_answer() -> i32;
    fn dev_call_hangup() -> i32;
    fn dev_call_i32(which: i32) -> i32;
    fn dev_call_str(which: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_calllog_count() -> i32;
    fn dev_calllog_i32(i: i32, which: i32) -> i32;
    fn dev_calllog_str(i: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_sms_send(np: *const u8, nl: i32, tp: *const u8, tl: i32) -> i32;
    fn dev_sms_refresh() -> i32;
    fn dev_sms_i32(which: i32, i: i32) -> i32;
    fn dev_sms_str(i: i32, field: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_net_i32(which: i32) -> i32;
    fn dev_net_str(which: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_data_set(on: i32) -> i32;
    fn dev_contacts_count() -> i32;
    fn dev_contact_str(i: i32, field: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_contact_add(np: *const u8, nl: i32, tp: *const u8, tl: i32) -> i32;
    fn dev_fm_play(f100k: i32) -> i32;
    fn dev_fm_stop() -> i32;
    fn dev_fm_i32(which: i32) -> i32;
    fn dev_alarm_set(h: i32, m: i32) -> i32;
    fn dev_timer_start(secs: i32) -> i32;
    fn dev_notify(tp: *const u8, tl: i32, bp: *const u8, bl: i32) -> i32;
    fn http_start(url: *const u8, url_len: i32, method: i32, body: *const u8, body_len: i32) -> i32;
    fn http_poll() -> i32;
    fn http_status() -> i32;
    fn http_read(out: *mut u8, cap: i32) -> i32;
    fn http_error(out: *mut u8, cap: i32) -> i32;
    fn dev_http_read_at(off: i32, out: *mut u8, cap: i32) -> i32;
    fn dev_http_len() -> i32;
    fn svc_i32(which: i32) -> i32;
    fn clock_i32(which: i32) -> i32;
    fn dev_text_lang(mode: i32) -> i32;
    fn dev_text_rtl(p: *const u8, n: i32) -> i32;
    fn dev_text_fit(p: *const u8, n: i32, size: i32, max_w: i32, out: *mut u8, cap: i32) -> i32;
}

/// Arabic (no permission). Every text call draws Arabic already: `text`,
/// `px_text` and `px_text_w` shape it (joined letters, lam-alef) and put a
/// line mixing Arabic, English and digits in reading order. This adds the
/// keypad language of the shared text field (weaver-sdk `text::*`; `#` /
/// `text::cycle_mode` goes abc, ABC, Arabic) and two layout helpers.
pub mod arabic {
    pub const ABC: i32 = 0;
    pub const UPPER: i32 = 1;
    pub const ARABIC: i32 = 2;
    /// Switch the text field's keypad to Arabic (true) or abc; returns the
    /// mode now: `ABC`, `UPPER` or `ARABIC`. The Arabic keypad: 2 ب ت ث ة,
    /// 3 ا أ إ آ ء ؤ ئ ى, 4 س ش ص ض, 5 د ذ ر ز, 6 ج ح خ, 7 ن ه و ي,
    /// 8 ف ق ك ل م, 9 ط ظ ع غ, 1 . ، ؟ ! : - ' @, 0 space.
    pub fn keypad(arabic: bool) -> i32 {
        unsafe { super::dev_text_lang(arabic as i32) }
    }
    /// The text field's mode (for the input pill: "abc", "ABC", "عربي").
    pub fn keypad_mode() -> i32 {
        unsafe { super::dev_text_lang(-1) }
    }
    /// The text reads right to left (its first letter is Arabic): draw it
    /// right-aligned (x = right edge - `px_text_w`).
    pub fn is_rtl(s: &str) -> bool {
        unsafe { super::dev_text_rtl(s.as_ptr(), s.len() as i32) == 1 }
    }
    /// `s` cut with "…" to fit `max_w` (480 space) at `px_text` size `size`.
    pub fn fit<'a>(s: &str, size: i32, max_w: i32, buf: &'a mut [u8]) -> &'a str {
        let n = unsafe { super::dev_text_fit(s.as_ptr(), s.len() as i32, size, max_w, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
}

/// The bytes the host wrote, as text (cut at the last whole character).
fn text(buf: &[u8], n: i32) -> &str {
    if n <= 0 {
        return "";
    }
    let b = &buf[..(n as usize).min(buf.len())];
    match core::str::from_utf8(b) {
        Ok(s) => s,
        Err(e) => core::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or(""),
    }
}

/// 1 granted, 0 not asked yet (sensitive ones), `DENIED`.
pub fn permission(name: &str) -> i32 {
    unsafe { dev_perm(name.as_ptr(), name.len() as i32) }
}
/// Ask now (shows the question if not asked before): 1 granted, `ASKING`,
/// `DENIED`. Handy in `init` so the question comes up at start.
pub fn request(name: &str) -> i32 {
    unsafe { dev_perm_request(name.as_ptr(), name.len() as i32) }
}

/// What this phone has (`has(cap::TORCH)`).
pub mod cap {
    pub const AUDIO: i32 = 5;
    pub const TORCH: i32 = 20;
    pub const KEYLIGHT: i32 = 21;
    pub const BACKLIGHT: i32 = 22;
    pub const VIBRATOR: i32 = 23;
    /// No notification LED on the itel IT9220.
    pub const NOTIFY_LED: i32 = 24;
    pub const MIC: i32 = 25;
    pub const CALLS: i32 = 26;
    pub const SMS: i32 = 27;
    pub const MOBILE_DATA: i32 = 28;
    pub const FM: i32 = 29;
    pub const CONTACTS: i32 = 30;
    pub const HTTP: i32 = 31;
    /// Motion, light, proximity sensors: the IT9220 has none.
    pub const SENSORS: i32 = 32;
    pub const AUDIO_ANALYSIS: i32 = 33;
    pub const ALARM: i32 = 34;
    pub const NOTIFY: i32 = 35;
    /// The headset jack (see `headset`).
    pub const HEADSET: i32 = 36;
    /// The camera: not in this build (no driver yet).
    pub const CAMERA: i32 = 37;
    /// Wi-Fi (the wcnd service is installed; it may be switched off).
    pub const WIFI: i32 = 38;
    /// Bluetooth: not yet (no stack).
    pub const BLUETOOTH: i32 = 39;
}

pub mod headset;
pub fn has(capability: i32) -> bool {
    unsafe { dev_has(capability) == 1 }
}

/// Keep the screen on while the app is open (perm `awake`).
pub fn keep_awake(on: bool) -> i32 {
    unsafe { dev_keep_awake(on as i32) }
}

/// The camera flash LED (perm `torch`). The IT9220's LED is on/off only:
/// any level above 0 is full on. Turned off when the app closes. Setting
/// the same state every frame is cheap (only changes reach the driver).
pub mod torch {
    pub fn set(on: bool) -> i32 {
        unsafe { super::dev_torch(if on { 1000 } else { 0 }) }
    }
    /// 0..=1000; returns the level really set (0 or 1000 here).
    pub fn level(l: i32) -> i32 {
        unsafe { super::dev_torch(l) }
    }
}

/// Screen backlight and keypad light, 0..=1000 (perm `lights`). Both go back
/// to the owner's setting when the app closes, or with `restore_*`. The
/// screen never goes fully dark (minimum 4 %).
pub mod lights {
    pub fn screen(level: i32) -> i32 {
        unsafe { super::dev_backlight(level.max(0)) }
    }
    pub fn restore_screen() {
        unsafe { super::dev_backlight(-1) };
    }
    /// The keypad light has 16 steps.
    pub fn keypad(level: i32) -> i32 {
        unsafe { super::dev_keylight(level.max(0)) }
    }
    pub fn restore_keypad() {
        unsafe { super::dev_keylight(-1) };
    }
}

/// Vibration (perm `vibrate`). The phone shakes its speaker with a low tone
/// (that is how this model vibrates), so vibration is heard a little too.
pub mod vibrate {
    /// Vibrate for `ms` (max 5000); 0 stops.
    pub fn ms(ms: i32) -> i32 {
        unsafe { super::dev_vibrate(ms) }
    }
    pub fn stop() -> i32 {
        unsafe { super::dev_vibrate(0) }
    }
    /// Alternating on/off times in ms, starting with on (max 32 steps,
    /// 30 s in all): `pattern(&[200, 100, 200])`.
    pub fn pattern(steps: &[i32]) -> i32 {
        unsafe { super::dev_vibrate_pattern(steps.as_ptr(), steps.len().min(32) as i32) }
    }
}

/// Sound (perm `audio`): play a music file, make tones, push your own
/// samples, and analyse what is playing (or the mic) every frame.
///
/// Music files play on the phone's music engine (mp3, wav, ogg; one file at
/// a time). Tones and PCM are the app's own voice, mixed with system sounds.
/// Both use the one speaker: do not play a file and tones together.
pub mod audio {
    /// `analyze` source: what the speaker plays.
    pub const OUTPUT: i32 = 0;
    /// `analyze` source: the microphone (start it with `mic::start`).
    pub const MIC: i32 = 1;
    pub const BANDS: usize = 16;

    /// Play a file: a path in the app's folder ("songs/a.mp3") or anywhere
    /// on the card ("/sdcard/Music/a.mp3"). Replaces what was playing.
    pub fn play(path: &str) -> i32 {
        unsafe { super::dev_audio_play(path.as_ptr(), path.len() as i32) }
    }
    pub fn toggle_pause() -> i32 {
        unsafe { super::dev_audio_ctl(1, 0) }
    }
    pub fn stop() -> i32 {
        unsafe { super::dev_audio_ctl(2, 0) }
    }
    /// Music volume 0..=100 (10 steps).
    pub fn set_volume(pct: i32) -> i32 {
        unsafe { super::dev_audio_ctl(3, pct) }
    }
    /// Jump forward (or back, negative) by seconds.
    pub fn seek_by(secs: i32) -> i32 {
        unsafe { super::dev_audio_ctl(4, secs) }
    }
    /// Stop the app's tones/PCM (the queue is dropped).
    pub fn stop_voice() -> i32 {
        unsafe { super::dev_audio_ctl(5, 0) }
    }
    pub fn playing() -> bool {
        unsafe { super::dev_audio_i32(1) == 1 }
    }
    /// A file is loaded (playing or paused).
    pub fn active() -> bool {
        unsafe { super::dev_audio_i32(6) == 1 }
    }
    pub fn position_ms() -> i32 {
        unsafe { super::dev_audio_i32(2) }
    }
    /// 0 when unknown (ogg).
    pub fn duration_ms() -> i32 {
        unsafe { super::dev_audio_i32(3) }
    }
    pub fn volume() -> i32 {
        unsafe { super::dev_audio_i32(4) }
    }
    /// How much of the app's tones/PCM is still queued, ms.
    pub fn queued_ms() -> i32 {
        unsafe { super::dev_audio_i32(5) }
    }
    /// What one analysis costs on the phone, microseconds (smoothed).
    pub fn analysis_cost_us() -> i32 {
        unsafe { super::dev_audio_i32(7) }
    }
    pub fn title(buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_audio_str(1, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    pub fn artist(buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_audio_str(2, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    /// Why the last file did not play ("" when fine).
    pub fn error(buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_audio_str(3, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    /// Audio files found on the card (scanned once, up to 300).
    pub fn song_count() -> i32 {
        unsafe { super::dev_audio_i32(8) }
    }
    /// Full path of song `i` ("" past the end); pass it to `play`.
    pub fn song(i: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_audio_song(i, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    /// A sine tone, queued after what is already queued. `vol` 0..=100.
    /// Returns samples queued (the queue holds 5 s).
    pub fn tone(hz: i32, ms: i32, vol: i32) -> i32 {
        unsafe { super::dev_audio_tone(hz, ms, vol) }
    }
    /// Your own mono 16-bit samples at `rate` Hz (4000..=48000). Returns how
    /// many were taken (fewer when the 5 s queue is full: push the rest on a
    /// later frame). Keep ~100-300 ms queued for gap-free sound.
    pub fn pcm(samples: &[i16], rate: i32) -> i32 {
        unsafe { super::dev_audio_pcm(samples.as_ptr(), samples.len() as i32, rate) }
    }

    /// One look at the sound, from `analyze`. Levels are 0..=1000 on a dB
    /// scale (-60 dBFS = 0, full scale = 1000).
    #[derive(Clone, Copy, Default)]
    pub struct Spectrum {
        /// loudness (RMS) now
        pub level: i32,
        pub peak: i32,
        /// a beat (a kick in the bass) since your last `analyze`
        pub beat: bool,
        /// beats counted since analysis started
        pub beats: i32,
        /// 40-250 Hz, 250-2000 Hz, 2000 Hz+
        pub bass: i32,
        pub mid: i32,
        pub treble: i32,
        /// tempo guess (0 until a few beats were heard)
        pub bpm: i32,
        /// 16 log-spaced bands, 50 Hz .. 11 kHz (8 kHz for the mic), low first
        pub bands: [i32; BANDS],
    }

    /// Analyse `OUTPUT` (what the speaker plays: a file, your tones, system
    /// sounds) or `MIC`, as heard now. Call once per frame; the phone does
    /// the FFT natively (about 1 ms). All zero during silence.
    /// Err: `DENIED`, `ASKING` (mic), `ERR` (MIC without `mic::start`).
    pub fn analyze(src: i32) -> Result<Spectrum, i32> {
        let mut w = [0i32; 9 + BANDS];
        let n = unsafe { super::dev_audio_analyze(src, w.as_mut_ptr(), w.len() as i32) };
        if n < 0 {
            return Err(n);
        }
        let mut s = Spectrum { level: w[0], peak: w[1], beat: w[2] == 1, beats: w[3], bass: w[4], mid: w[5], treble: w[6], bpm: w[7], bands: [0; BANDS] };
        s.bands.copy_from_slice(&w[9..9 + BANDS]);
        Ok(s)
    }
}

/// The microphone (perm `mic`, asks the owner). 16 kHz mono. Busy during a
/// call. Stopped when the app closes.
pub mod mic {
    pub fn start() -> i32 {
        unsafe { super::dev_mic_start() }
    }
    pub fn stop() -> i32 {
        unsafe { super::dev_mic_stop() }
    }
    pub fn running() -> bool {
        unsafe { super::dev_mic_i32(1) == 1 }
    }
    /// Peak level 0..=100 of the last 20 ms.
    pub fn level() -> i32 {
        unsafe { super::dev_mic_i32(2) }
    }
    /// Record to a WAV in the app's folder ("rec/1.wav"); `""` stops.
    /// Needs `start` first. Stops by itself at about 30 minutes.
    pub fn record(path: &str) -> i32 {
        unsafe { super::dev_mic_record(path.as_ptr(), path.len() as i32) }
    }
    pub fn recording() -> bool {
        unsafe { super::dev_mic_i32(3) == 1 }
    }
    pub fn recorded_ms() -> i32 {
        unsafe { super::dev_mic_i32(4) }
    }
}

/// Phone calls (perm `calls`, asks the owner). `dial` opens the phone's own
/// call screen (the owner sees and can end the call); back in the app when
/// it ends. At most 3 dials in 10 minutes.
pub mod call {
    pub const IDLE: i32 = 0;
    pub const DIALLING: i32 = 1;
    pub const RINGING_OUT: i32 = 2;
    pub const ACTIVE: i32 = 3;
    pub const INCOMING: i32 = 4;
    pub const HELD: i32 = 5;

    pub fn dial(number: &str) -> i32 {
        unsafe { super::dev_call_dial(number.as_ptr(), number.len() as i32) }
    }
    pub fn answer() -> i32 {
        unsafe { super::dev_call_answer() }
    }
    pub fn hang_up() -> i32 {
        unsafe { super::dev_call_hangup() }
    }
    pub fn state() -> i32 {
        unsafe { super::dev_call_i32(1) }
    }
    pub fn count() -> i32 {
        unsafe { super::dev_call_i32(2) }
    }
    pub fn number(buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_call_str(1, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
}

pub mod incall;

/// The call log, newest first (perm `calls`).
pub mod calllog {
    /// Reads the log again; returns how many (max 200).
    pub fn count() -> i32 {
        unsafe { super::dev_calllog_count() }
    }
    /// 'o' out, 'i' in, 'm' missed.
    pub fn kind(i: i32) -> char {
        char::from_u32(unsafe { super::dev_calllog_i32(i, 1) }.max(0) as u32).unwrap_or('?')
    }
    /// Unix time of the call.
    pub fn when(i: i32) -> i32 {
        unsafe { super::dev_calllog_i32(i, 2) }
    }
    pub fn seconds(i: i32) -> i32 {
        unsafe { super::dev_calllog_i32(i, 3) }
    }
    pub fn number(i: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_calllog_str(i, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
}

/// Text messages (perm `sms`, asks the owner). Sending: max 640 characters,
/// 5 per hour, 10 s apart. The inbox is read with `refresh` and arrives a
/// moment later (newest first, up to 100, sent ones included).
pub mod sms {
    pub const NONE: i32 = 0;
    pub const SENDING: i32 = 1;
    pub const SENT: i32 = 2;
    pub const FAILED: i32 = -1;

    pub fn send(number: &str, text: &str) -> i32 {
        unsafe { super::dev_sms_send(number.as_ptr(), number.len() as i32, text.as_ptr(), text.len() as i32) }
    }
    /// The last `send`: NONE, SENDING, SENT, FAILED.
    pub fn send_state() -> i32 {
        unsafe { super::dev_sms_i32(1, 0) }
    }
    pub fn refresh() -> i32 {
        unsafe { super::dev_sms_refresh() }
    }
    pub fn count() -> i32 {
        unsafe { super::dev_sms_i32(2, 0) }
    }
    /// Sent by this phone (not received).
    pub fn mine(i: i32) -> bool {
        unsafe { super::dev_sms_i32(3, i) == 1 }
    }
    pub fn number(i: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_sms_str(i, 1, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    pub fn body(i: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_sms_str(i, 2, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    pub fn date(i: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_sms_str(i, 3, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
}

/// The mobile network (reading needs no permission).
pub mod net {
    /// 0..=100, or -1 with no network.
    pub fn signal() -> i32 {
        unsafe { super::dev_net_i32(1) }
    }
    pub fn dbm() -> i32 {
        unsafe { super::dev_net_i32(2) }
    }
    pub fn registered() -> bool {
        unsafe { super::dev_net_i32(3) == 1 }
    }
    /// Mobile data attached (GPRS/EDGE up).
    pub fn data_on() -> bool {
        unsafe { super::dev_net_i32(4) == 1 }
    }
    pub fn sim_ready() -> bool {
        unsafe { super::dev_net_i32(5) == 1 }
    }
    pub fn roaming() -> bool {
        unsafe { super::dev_net_i32(7) == 1 }
    }
    pub fn operator(buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_net_str(1, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    /// "GSM", "EDGE", "3G", "LTE" or "".
    pub fn radio(buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_net_str(2, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    /// "registered", "searching", "roaming", ...
    pub fn registration(buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_net_str(4, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    /// Turn mobile data on/off (perm `net`; takes some seconds; 4 per 10 min).
    pub fn set_data(on: bool) -> i32 {
        unsafe { super::dev_data_set(on as i32) }
    }
}

/// Contacts (perm `contacts`, asks the owner): the phone's and the SIM's.
pub mod contacts {
    /// Reads them again; returns how many.
    pub fn count() -> i32 {
        unsafe { super::dev_contacts_count() }
    }
    pub fn name(i: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_contact_str(i, 1, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    pub fn number(i: i32, buf: &mut [u8]) -> &str {
        let n = unsafe { super::dev_contact_str(i, 2, buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    /// Add one to the phone's contacts (20 per hour).
    pub fn add(name: &str, number: &str) -> i32 {
        unsafe { super::dev_contact_add(name.as_ptr(), name.len() as i32, number.as_ptr(), number.len() as i32) }
    }
}

/// FM radio (perm `fm`). Needs the headset as antenna. Starting the chip
/// takes about 12 s (`state` is STARTING meanwhile). The radio's sound does
/// not pass through the app, so it cannot be analysed.
pub mod fm {
    pub const OFF: i32 = 0;
    pub const STARTING: i32 = 1;
    pub const PLAYING: i32 = 2;

    /// Tune and play; `mhz_x10` is the frequency in 100 kHz (1006 = 100.6 MHz),
    /// 875..=1080.
    pub fn play(mhz_x10: i32) -> i32 {
        unsafe { super::dev_fm_play(mhz_x10) }
    }
    pub fn stop() -> i32 {
        unsafe { super::dev_fm_stop() }
    }
    /// OFF, STARTING, PLAYING, or ERR.
    pub fn state() -> i32 {
        unsafe { super::dev_fm_i32(1) }
    }
    /// 0..=4, -1 unknown.
    pub fn signal() -> i32 {
        unsafe { super::dev_fm_i32(2) }
    }
    pub fn frequency() -> i32 {
        unsafe { super::dev_fm_i32(3) }
    }
}

/// The phone's alarm and timer (perm `alarm`). They ring even after the app
/// closed: they belong to the phone's Clock (setting one replaces it there).
pub mod alarm {
    /// Daily alarm at hh:mm.
    pub fn set(hour: i32, minute: i32) -> i32 {
        unsafe { super::dev_alarm_set(hour, minute) }
    }
    pub fn off() -> i32 {
        unsafe { super::dev_alarm_set(-1, 0) }
    }
    /// Countdown timer (up to 24 h); 0 cancels.
    pub fn timer(secs: i32) -> i32 {
        unsafe { super::dev_timer_start(secs) }
    }
}

/// A notification in the phone's notification list (perm `notify`; 10 per
/// 10 minutes). For a quick message on screen use weaver-sdk `notify::post`.
pub fn notify(title: &str, body: &str) -> i32 {
    unsafe { dev_notify(title.as_ptr(), title.len() as i32, body.as_ptr(), body.len() as i32) }
}

/// HTTP(S) over the phone's mobile data (perm `net`, asks the owner).
/// One request at a time; request body up to 64 KB, response kept up to
/// 256 KB. TLS certificates are checked. Start, then `poll` on later frames;
/// a GPRS round trip takes seconds.
pub mod http {
    pub const GET: i32 = 0;
    pub const POST: i32 = 1;
    pub const PENDING: i32 = 0;
    pub const READY: i32 = 1;
    pub const FAILED: i32 = -1;

    /// 0 started; -2 another request is running; `DENIED`, `ASKING`, `ERR`.
    pub fn get(url: &str) -> i32 {
        unsafe { super::http_start(url.as_ptr(), url.len() as i32, GET, [0u8; 0].as_ptr(), 0) }
    }
    /// POST with a JSON body (Content-Type: application/json).
    pub fn post(url: &str, body: &[u8]) -> i32 {
        unsafe { super::http_start(url.as_ptr(), url.len() as i32, POST, body.as_ptr(), body.len() as i32) }
    }
    /// PENDING, READY (any HTTP status) or FAILED (no answer).
    pub fn poll() -> i32 {
        unsafe { super::http_poll() }
    }
    /// HTTP status once READY.
    pub fn status() -> i32 {
        unsafe { super::http_status() }
    }
    /// Response length once READY.
    pub fn len() -> i32 {
        unsafe { super::dev_http_len() }
    }
    /// The response from the start (as much as fits).
    pub fn body(buf: &mut [u8]) -> &[u8] {
        let n = unsafe { super::http_read(buf.as_mut_ptr(), buf.len() as i32) };
        &buf[..n.max(0) as usize]
    }
    /// The response from byte `offset`, for bodies bigger than your buffer.
    pub fn body_at(offset: i32, buf: &mut [u8]) -> &[u8] {
        let n = unsafe { super::dev_http_read_at(offset, buf.as_mut_ptr(), buf.len() as i32) };
        &buf[..n.max(0) as usize]
    }
    pub fn text(buf: &mut [u8]) -> &str {
        let n = unsafe { super::http_read(buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
    pub fn error(buf: &mut [u8]) -> &str {
        let n = unsafe { super::http_error(buf.as_mut_ptr(), buf.len() as i32) };
        super::text(buf, n)
    }
}

/// Battery (no permission).
pub mod battery {
    /// 0..=100, -1 unknown.
    pub fn percent() -> i32 {
        unsafe { super::svc_i32(1) }
    }
    pub fn charging() -> bool {
        unsafe { super::svc_i32(26) == 1 }
    }
    /// Current drawn, mA.
    pub fn drain_ma() -> i32 {
        unsafe { super::svc_i32(2) }
    }
}

/// Local time (no permission).
pub mod time {
    pub fn hour() -> i32 {
        unsafe { super::clock_i32(1) }
    }
    pub fn minute() -> i32 {
        unsafe { super::clock_i32(2) }
    }
    pub fn second() -> i32 {
        unsafe { super::clock_i32(3) }
    }
    pub fn day() -> i32 {
        unsafe { super::clock_i32(4) }
    }
    pub fn month() -> i32 {
        unsafe { super::clock_i32(5) }
    }
    pub fn year() -> i32 {
        unsafe { super::clock_i32(6) }
    }
    /// 0 = Sunday .. 6 = Saturday.
    pub fn weekday() -> i32 {
        unsafe { super::clock_i32(7) }
    }
    pub fn unix() -> i32 {
        unsafe { super::clock_i32(8) }
    }
}
