//! What the shell needs from whatever it runs on.
//!
//! Three implementations are planned: the desktop simulator, the bare-metal
//! RAM build (fpdoom system layer, no modem) and the MOCOR build (stock
//! kernel: calls, SMS, data). Anything a build cannot do returns `None` /
//! `false` and the UI says so honestly instead of faking a value.

use alloc::string::String;
use alloc::vec::Vec;

/// Physical keys. `SoftR` doubles as Back and `End` is the power/end key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Ok,
    SoftL,
    SoftR,
    Call,
    End,
    Star,
    Hash,
    Digit(u8),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct WallTime {
    pub year: u16,
    pub month: u8,   // 1..=12
    pub day: u8,     // 1..=31
    pub weekday: u8, // 0 = Monday
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Battery {
    /// `None` when this build cannot read the fuel gauge.
    pub pct: Option<u8>,
    pub charging: bool,
}

/// What the USB port is doing. The user picks this; HID is never automatic.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum UsbMode {
    Charge,
    Files,
    Keyboard,
    Mouse,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallKind {
    Incoming,
    Outgoing,
    Missed,
}

#[derive(Clone, Debug)]
pub struct CallEntry {
    pub number: String,
    pub kind: CallKind,
    /// Minutes since 2000-01-01 00:00 local time (see [`epoch_min`]).
    pub when_min: u32,
    pub secs: u32,
}

/// One received text message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmsMessage {
    pub from: String,
    pub text: String,
    /// Minutes since 2000-01-01 00:00 local time (see [`epoch_min`]).
    pub when_min: u32,
}

#[derive(Clone, Debug)]
pub struct Contact {
    pub name: String,
    pub number: String,
    pub is_sim: bool,
}

#[derive(Clone, Debug)]
pub struct DirEntry {
    pub name: String,
    pub dir: bool,
    pub size: u32,
}

#[derive(Clone, Debug)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u16>,
}

#[derive(Clone, Copy, Debug)]
pub struct MediaInfo {
    pub duration_ms: u32,
    pub video: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MediaState {
    pub active: bool,
    pub position_ms: u32,
    pub paused: bool,
    pub ended: bool,
}

#[derive(Clone, Debug, Default)]
pub struct SimInfo {
    pub slot: u8,
    pub present: bool,
    pub operator: Option<String>,
    pub number: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DeviceInfo {
    pub model: String,
    pub imei: Vec<String>,
    pub sims: Vec<SimInfo>,
    pub storage_total_kb: Option<u32>,
    pub storage_free_kb: Option<u32>,
    pub ram_kb: Option<u32>,
    /// Build of the platform underneath (e.g. the MOCOR kernel), if any.
    pub base: String,
    /// The internet link in a few words ("online (USB cable)"); empty
    /// where the build has nothing to say.
    pub network: String,
}

/// What the SIM Toolkit wants shown (3GPP TS 31.111 proactive commands,
/// reduced to what a phone UI needs).
#[derive(Clone, Debug)]
pub enum StkPage {
    /// SELECT ITEM / SET UP MENU.
    Menu { title: String, items: Vec<String> },
    /// DISPLAY TEXT.
    Text { text: String },
    /// GET INPUT.
    Input { prompt: String, digits_only: bool, min: u8, max: u8 },
    /// The session is over.
    End,
}

#[derive(Clone, Debug)]
pub enum StkResponse {
    Select(usize),
    Ok,
    Input(String),
    Back,
    Cancel,
}

/// The modem's state for the current call.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallPhase {
    /// No call (the other side hung up, or the call failed).
    Idle,
    /// Dialing, not yet ringing at the other end.
    Dialing,
    /// Ringing at the other end.
    Alerting,
    /// Connected.
    Active,
    /// An incoming call is ringing here.
    Incoming,
}

/// The mobile data link.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetLink {
    /// This build has no data path at all.
    Unavailable,
    Off,
    Connecting,
    Online,
    /// The last attempt failed; the words say why.
    Failed(&'static str),
}

/// One finished HTTP(S) answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpAnswer {
    /// HTTP status code; 0 when the build could not read it.
    pub status: u16,
    pub body: Vec<u8>,
    /// The body was longer than `HttpRequest::max_body` and was cut.
    pub truncated: bool,
    /// https, and the phone could not verify the server's certificate
    /// (only possible when the request allowed that).
    pub untrusted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HttpState {
    /// No request in flight and nothing to collect.
    Idle,
    /// Still working; bytes of the answer received so far.
    Busy(u32),
    Done(HttpAnswer),
    /// Plain words for the user.
    Failed(String),
}

/// A GET, or with `body` a POST. Custom request headers are not supported
/// yet: put tokens in the URL or the body.
#[derive(Clone, Debug)]
pub struct HttpRequest<'a> {
    pub url: &'a str,
    /// (content type, bytes) makes it a POST.
    pub body: Option<(&'a str, &'a [u8])>,
    /// Go on when the phone cannot verify an https certificate. Off by
    /// default: ask the user first.
    pub trust_any_cert: bool,
    /// Most answer bytes to keep.
    pub max_body: u32,
}

impl<'a> HttpRequest<'a> {
    pub fn get(url: &'a str) -> Self {
        HttpRequest { url, body: None, trust_any_cert: false, max_body: 32 * 1024 }
    }
    pub fn post(url: &'a str, content_type: &'a str, body: &'a [u8]) -> Self {
        HttpRequest { url, body: Some((content_type, body)), trust_any_cert: false, max_body: 32 * 1024 }
    }
}

pub trait Platform {
    fn wall(&self) -> WallTime;
    fn battery(&self) -> Battery;
    /// Signal bars 0..=4, `None` when there is no modem in this build.
    fn signal(&self) -> Option<u8>;
    fn operator(&self) -> Option<String>;

    fn usb_mode(&self) -> UsbMode;
    /// Returns false if the mode is not available in this build.
    fn set_usb_mode(&mut self, m: UsbMode) -> bool;
    fn set_brightness(&mut self, pct: u8);
    /// Physical flashlight state. None means unavailable; never infer
    /// successful hardware control from UI state alone.
    fn flashlight(&self) -> Option<bool> { None }
    fn set_flashlight(&mut self, _on: bool) -> bool { false }

    /// Run the vibration motor for `ms` milliseconds (0 stops it now). The
    /// platform switches it off itself. False when there is no motor
    /// control in this build.
    fn vibrate(&mut self, _ms: u32) -> bool { false }
    /// Keypad backlight, 0 = off .. 15 = brightest. False when this build
    /// cannot control it.
    fn set_key_light(&mut self, _level: u8) -> bool { false }

    /// Start a synthesized sound asynchronously; false without audio.
    /// Keypad sounds may mix with the current preview/alert. Other sounds
    /// replace it. Only alarms repeat (until stopped).
    fn play_sound(&mut self, sound: crate::sound::Sound) -> bool;
    /// Stop the current preview/alert. Short keypad clicks may finish.
    fn stop_sound(&mut self);
    /// Hardware test: play a sound even where the platform keeps sound off
    /// until it has been tried once by hand.
    fn sound_test(&mut self, sound: crate::sound::Sound) -> bool {
        self.play_sound(sound)
    }
    /// Start recording the microphone into a new file (the platform picks
    /// the format; AMR on the phone). False when this build has no
    /// microphone path or the recorder would not start.
    fn record_start(&mut self, _path: &str) -> bool { false }
    /// Stop recording. The file is complete after this.
    fn record_stop(&mut self) {}

    /// Start a call; false when calling is not available in this build.
    fn dial(&mut self, number: &str) -> bool;
    /// Answer an incoming call; false when telephony is not available.
    fn answer_call(&mut self) -> bool { false }
    /// Hang up or reject an active or incoming call.
    fn hangup_call(&mut self) -> bool { false }
    /// Send a DTMF tone ('0'..='9', '*', '#') during an active call.
    fn send_dtmf(&mut self, _digit: char) -> bool { false }
    /// What the modem says about the current call. None means this build
    /// cannot tell, and screens must not pretend a call connected.
    fn call_phase(&self) -> Option<CallPhase> { None }
    /// Microphone mute during a call; false when not supported.
    fn set_call_mute(&mut self, _on: bool) -> bool { false }
    /// Loudspeaker instead of the earpiece; false when not supported.
    fn set_speaker(&mut self, _on: bool) -> bool { false }
    fn send_sms(&mut self, number: &str, text: &str) -> bool;
    /// Received messages, oldest first (empty when the build has no modem).
    fn messages(&self) -> Vec<SmsMessage> { Vec::new() }
    /// Send the SIM PIN (or, with `new_pin`, the PUK and a new PIN). True
    /// when it was handed to the SIM; the answer comes back later.
    fn submit_sim_pin(&mut self, _pin: &str, _new_pin: Option<&str>) -> bool { false }
    /// Switch the phone off. Returns false when this build cannot (the
    /// shell then says so); on success it normally never returns.
    fn power_off(&mut self) -> bool { false }
    /// Restart the phone. Same contract as `power_off`.
    fn restart(&mut self) -> bool { false }
    /// Leave the interface for the text terminal (see `set_has_terminal`).
    /// False when there is none.
    fn open_terminal(&mut self) -> bool { false }

    /// Current tuned FM frequency in kHz (e.g. 94900 for 94.9 MHz), or None if FM is off/unsupported.
    fn fm_freq(&self) -> Option<u32> { None }
    /// Tune FM radio to the given frequency in kHz (87500..=108000). Returns false if unsupported.
    fn set_fm_freq(&mut self, _khz: u32) -> bool { false }
    /// Switch the FM receiver on or off; false if unsupported.
    fn set_fm_power(&mut self, _on: bool) -> bool { false }
    /// Mute the FM audio; false if unsupported.
    fn set_fm_mute(&mut self, _on: bool) -> bool { false }
    /// Measured reception: (bars 0..=5, stereo). None if not measured.
    fn fm_signal(&self) -> Option<(u8, bool)> { None }

    fn call_log(&self) -> Vec<CallEntry>;
    fn contacts(&self) -> Vec<Contact>;
    fn save_contact(&mut self, c: &Contact) -> bool;

    /// Persisted settings blob (`Prefs::to_text`), if any was saved.
    fn load_prefs(&self) -> Option<Vec<u8>>;
    fn save_prefs(&mut self, data: &[u8]) -> bool;
    /// Push settings to the hardware/radio (brightness, airplane mode,
    /// data, network mode, volumes, Wi-Fi, Bluetooth, automatic time...).
    /// Each build applies what it can.
    fn apply_prefs(&mut self, p: &crate::prefs::Prefs);
    /// Set the clock by hand (when automatic time is off).
    fn set_wall(&mut self, w: WallTime) -> bool;
    fn device_info(&self) -> DeviceInfo;

    /// SIM Toolkit: the SIM card's own menu (carrier services). `None`
    /// when the SIM has no toolkit or this build has no modem.
    fn stk_menu(&mut self, slot: u8) -> Option<StkPage>;
    /// Answer the page the SIM last showed; returns what it shows next.
    fn stk_respond(&mut self, slot: u8, r: StkResponse) -> StkPage;

    /// Folder that holds installed Weave apps (`.wapp` files) and, under
    /// `.data/`, their saved data.
    fn apps_dir(&self) -> &'static str { "/sdcard/apps" }
    fn list_dir(&self, path: &str) -> Vec<DirEntry>;
    fn storage_error(&self, _path: &str) -> Option<String> { None }
    fn read_file(&self, path: &str) -> Option<Vec<u8>>;
    /// Read at most `limit` bytes, without first loading the whole file.
    fn read_file_prefix(&self, path: &str, limit: usize) -> Option<Vec<u8>>;
    fn create_dir(&mut self, path: &str) -> Result<(), &'static str>;
    fn write_file(&mut self, path: &str, data: &[u8], overwrite: bool) -> Result<(), &'static str>;
    fn copy_file(&mut self, from: &str, to: &str, move_file: bool) -> Result<(), &'static str>;
    fn remove_file(&mut self, path: &str) -> Result<(), &'static str>;
    /// Decode a bounded image. GIF uses its first frame in this viewer.
    fn load_image(&self, path: &str) -> Result<Picture, &'static str>;
    fn pdf_text(&self, path: &str) -> Result<String, &'static str>;
    fn document_text(&self, path: &str) -> Result<String, &'static str>;
    /// Open media paused. The player explicitly starts it, so navigating
    /// into a file never starts loud audio without a key press.
    fn open_media(&mut self, path: &str, video: bool) -> Result<MediaInfo, &'static str>;
    fn media_state(&self) -> MediaState;
    fn pause_media(&mut self, paused: bool);
    fn seek_media(&mut self, position_ms: u32) -> bool;
    fn media_volume(&mut self, volume: u8);
    /// Returns only newly decoded frames, in RGB565.
    fn media_frame(&mut self) -> Option<Picture>;
    fn close_media(&mut self);

    fn log(&mut self, msg: &str);

    /// Mobile data link. `Unavailable` where the build has no modem.
    fn net_link(&self) -> NetLink { NetLink::Unavailable }
    /// What the link is, for the Internet screen: (name, how it gets out).
    fn net_via(&self) -> (&'static str, &'static str) { ("Mobile data", "through the SIM") }
    /// Bring the data link up; the result shows in `net_link`. False when
    /// it could not even start.
    fn net_connect(&mut self) -> bool { false }
    fn net_disconnect(&mut self) {}
    /// Start one request (one at a time; the link must be `Online`).
    /// False when it could not start; `http_poll` then says why.
    fn http_start(&mut self, _req: &HttpRequest) -> bool { false }
    /// Progress of the request. `Done` and `Failed` are handed out once,
    /// then it is `Idle` again.
    fn http_poll(&mut self) -> HttpState { HttpState::Idle }
    fn http_cancel(&mut self) {}

    /// Diagnostic text: counts of the stock signals this build has seen
    /// (docs/boot-flash-recovery.md). None where the build has no stock OS underneath.
    fn signal_census(&self) -> Option<String> { None }
}

/// Minutes since 2000-01-01 00:00 for a wall time (civil-from-days, so it
/// is right across months and leap years).
pub fn epoch_min(w: &WallTime) -> u32 {
    let (y, m) =
        if w.month <= 2 { (w.year as i32 - 1, w.month as i32 + 9) } else { (w.year as i32, w.month as i32 - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + w.day as i32 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 730425; // 2000-03-01 based shift to 2000-01-01
    (days.max(0) as u32) * 1440 + w.hour as u32 * 60 + w.minute as u32
}

#[cfg(test)]
#[derive(Default)]
pub struct MockPlatform {
    pub dialed: Vec<String>,
    pub answered: bool,
    pub hungup: bool,
    pub dtmf: Vec<char>,
    pub fm_freq: Option<u32>,
    pub sounds_played: Vec<crate::sound::Sound>,
    pub sounds_stopped: usize,
    pub fm_supported: bool,
    pub dial_supported: bool,
    pub phase: Option<CallPhase>,
    pub fm_power: bool,
    pub fm_muted: bool,
    /// None = no data path in this build.
    pub net: Option<NetLink>,
    /// What `net_connect` turns the link into.
    pub net_after_connect: Option<NetLink>,
    pub net_connects: usize,
    /// (url, trust_any_cert) of every started request.
    pub http_started: Vec<(String, bool)>,
    /// Handed out by `http_poll`, first to last.
    pub http_script: Vec<HttpState>,
    /// The POST body of every started request (empty for a GET).
    pub http_bodies: Vec<Vec<u8>>,
    /// Files written; `write_file` fails while this is `None`.
    pub written: Option<Vec<(String, Vec<u8>)>>,
    /// What the microphone "hears": `record_start` works while this is Some.
    pub mic: Option<Vec<u8>>,
    /// The file being recorded into.
    pub recording: Option<String>,
    /// Every `vibrate(ms)` call.
    pub vibrations: Vec<u32>,
    /// Every `set_key_light(level)` call.
    pub key_lights: Vec<u8>,
}

#[cfg(test)]
impl MockPlatform {
    pub fn new() -> Self {
        MockPlatform {
            dialed: Vec::new(),
            answered: false,
            hungup: false,
            dtmf: Vec::new(),
            fm_freq: None,
            sounds_played: Vec::new(),
            sounds_stopped: 0,
            fm_supported: true,
            dial_supported: true,
            phase: None,
            fm_power: false,
            fm_muted: false,
            net: None,
            net_after_connect: None,
            net_connects: 0,
            http_started: Vec::new(),
            http_script: Vec::new(),
            http_bodies: Vec::new(),
            written: None,
            mic: None,
            recording: None,
            vibrations: Vec::new(),
            key_lights: Vec::new(),
        }
    }
}

#[cfg(test)]
impl Platform for MockPlatform {
    fn wall(&self) -> WallTime { WallTime::default() }
    fn battery(&self) -> Battery { Battery::default() }
    fn signal(&self) -> Option<u8> { Some(4) }
    fn operator(&self) -> Option<String> { None }
    fn usb_mode(&self) -> UsbMode { UsbMode::Charge }
    fn set_usb_mode(&mut self, _m: UsbMode) -> bool { false }
    fn set_brightness(&mut self, _pct: u8) {}
    fn play_sound(&mut self, sound: crate::sound::Sound) -> bool {
        self.sounds_played.push(sound);
        true
    }
    fn stop_sound(&mut self) {
        self.sounds_stopped += 1;
    }
    fn record_start(&mut self, path: &str) -> bool {
        if self.mic.is_none() || self.recording.is_some() {
            return false;
        }
        self.recording = Some(String::from(path));
        true
    }
    fn record_stop(&mut self) {
        if let (Some(path), Some(data)) = (self.recording.take(), self.mic.clone()) {
            self.written.get_or_insert_with(Vec::new).push((path, data));
        }
    }
    fn dial(&mut self, number: &str) -> bool {
        self.dialed.push(String::from(number));
        self.dial_supported
    }
    fn answer_call(&mut self) -> bool {
        self.answered = true;
        true
    }
    fn hangup_call(&mut self) -> bool {
        self.hungup = true;
        true
    }
    fn send_dtmf(&mut self, digit: char) -> bool {
        self.dtmf.push(digit);
        true
    }
    fn call_phase(&self) -> Option<CallPhase> {
        self.phase
    }
    fn set_call_mute(&mut self, _on: bool) -> bool {
        self.dial_supported
    }
    fn set_speaker(&mut self, _on: bool) -> bool {
        self.dial_supported
    }
    fn set_fm_power(&mut self, on: bool) -> bool {
        self.fm_power = on && self.fm_supported;
        self.fm_supported
    }
    fn set_fm_mute(&mut self, on: bool) -> bool {
        self.fm_muted = on && self.fm_supported;
        self.fm_supported
    }
    fn fm_freq(&self) -> Option<u32> {
        self.fm_freq
    }
    fn set_fm_freq(&mut self, khz: u32) -> bool {
        if self.fm_supported {
            self.fm_freq = Some(khz);
            true
        } else {
            false
        }
    }
    fn vibrate(&mut self, ms: u32) -> bool {
        self.vibrations.push(ms);
        true
    }
    fn set_key_light(&mut self, level: u8) -> bool {
        self.key_lights.push(level);
        true
    }
    fn net_link(&self) -> NetLink {
        self.net.unwrap_or(NetLink::Unavailable)
    }
    fn net_connect(&mut self) -> bool {
        self.net_connects += 1;
        if self.net.is_some() {
            self.net = self.net_after_connect.or(self.net);
        }
        self.net.is_some()
    }
    fn net_disconnect(&mut self) {
        if self.net.is_some() {
            self.net = Some(NetLink::Off);
        }
    }
    fn http_start(&mut self, req: &HttpRequest) -> bool {
        self.http_started.push((String::from(req.url), req.trust_any_cert));
        self.http_bodies.push(req.body.map(|b| b.1.to_vec()).unwrap_or_default());
        true
    }
    fn http_poll(&mut self) -> HttpState {
        if self.http_script.is_empty() { HttpState::Idle } else { self.http_script.remove(0) }
    }
    fn send_sms(&mut self, _number: &str, _text: &str) -> bool { false }
    fn call_log(&self) -> Vec<CallEntry> { Vec::new() }
    fn contacts(&self) -> Vec<Contact> { Vec::new() }
    fn save_contact(&mut self, _c: &Contact) -> bool { false }
    fn load_prefs(&self) -> Option<Vec<u8>> { None }
    fn save_prefs(&mut self, _data: &[u8]) -> bool { false }
    fn apply_prefs(&mut self, _p: &crate::prefs::Prefs) {}
    fn set_wall(&mut self, _w: WallTime) -> bool { false }
    fn device_info(&self) -> DeviceInfo { DeviceInfo::default() }
    fn stk_menu(&mut self, _slot: u8) -> Option<StkPage> { None }
    fn stk_respond(&mut self, _slot: u8, _r: StkResponse) -> StkPage { StkPage::End }
    fn list_dir(&self, _path: &str) -> Vec<DirEntry> { Vec::new() }
    fn read_file(&self, _path: &str) -> Option<Vec<u8>> { None }
    fn read_file_prefix(&self, path: &str, _limit: usize) -> Option<Vec<u8>> {
        self.written.as_ref()?.iter().rev().find(|(p, _)| p == path).map(|(_, d)| d.clone())
    }
    fn create_dir(&mut self, _path: &str) -> Result<(), &'static str> { Err("") }
    fn write_file(&mut self, path: &str, data: &[u8], overwrite: bool) -> Result<(), &'static str> {
        let exists = self.read_file_prefix(path, 1).is_some();
        match &mut self.written {
            None => Err("no card"),
            Some(_) if exists && !overwrite => Err("exists"),
            Some(w) => {
                w.push((String::from(path), data.to_vec()));
                Ok(())
            }
        }
    }
    fn copy_file(&mut self, _from: &str, _to: &str, _move_file: bool) -> Result<(), &'static str> { Err("") }
    fn remove_file(&mut self, _path: &str) -> Result<(), &'static str> { Err("") }
    fn load_image(&self, _path: &str) -> Result<Picture, &'static str> { Err("") }
    fn pdf_text(&self, _path: &str) -> Result<String, &'static str> { Err("") }
    fn document_text(&self, _path: &str) -> Result<String, &'static str> { Err("") }
    fn open_media(&mut self, _path: &str, _video: bool) -> Result<MediaInfo, &'static str> { Err("") }
    fn media_state(&self) -> MediaState { MediaState::default() }
    fn pause_media(&mut self, _paused: bool) {}
    fn seek_media(&mut self, _position_ms: u32) -> bool { false }
    fn media_volume(&mut self, _volume: u8) {}
    fn media_frame(&mut self) -> Option<Picture> { None }
    fn close_media(&mut self) {}
    fn log(&mut self, _msg: &str) {}
}
