//! Exercises real Shell navigation and rendering. Only flashlight hardware
//! and outgoing calls are replaced; production SimPhone has no flashlight.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use wp_shell::{MediaInfo, MediaState, Picture};

static NEXT_FILE: AtomicUsize = AtomicUsize::new(0);

struct Phone {
    inner: SimPhone,
    light: Option<bool>,
    light_works: bool,
    light_requests: Vec<bool>,
    calls: Vec<String>,
}

macro_rules! delegate_read {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) -> $result:ty;)*) => {
        $(fn $name(&self, $($arg: $ty),*) -> $result {
            self.inner.$name($($arg),*)
        })*
    };
}
macro_rules! delegate_mut {
    ($(fn $name:ident($($arg:ident: $ty:ty),*) -> $result:ty;)*) => {
        $(fn $name(&mut self, $($arg: $ty),*) -> $result {
            self.inner.$name($($arg),*)
        })*
    };
}

impl Platform for Phone {
    fn flashlight(&self) -> Option<bool> { self.light }
    fn set_flashlight(&mut self, on: bool) -> bool {
        self.light_requests.push(on);
        if self.light_works && self.light.is_some() {
            self.light = Some(on);
            true
        } else { false }
    }
    fn dial(&mut self, number: &str) -> bool {
        self.calls.push(number.into());
        true
    }
    // Input tests need no audio stream; retain the real platform for other APIs.
    fn play_sound(&mut self, _sound: wp_shell::sound::Sound) -> bool { false }
    fn stop_sound(&mut self) {}
    delegate_read! {
        fn wall() -> WallTime;
        fn battery() -> Battery;
        fn signal() -> Option<u8>;
        fn operator() -> Option<String>;
        fn usb_mode() -> UsbMode;
        fn call_log() -> Vec<CallEntry>;
        fn contacts() -> Vec<Contact>;
        fn load_prefs() -> Option<Vec<u8>>;
        fn device_info() -> DeviceInfo;
        fn list_dir(path: &str) -> Vec<DirEntry>;
        fn read_file(path: &str) -> Option<Vec<u8>>;
        fn read_file_prefix(path: &str, limit: usize) -> Option<Vec<u8>>;
        fn load_image(path: &str) -> Result<Picture, &'static str>;
        fn pdf_text(path: &str) -> Result<String, &'static str>;
        fn document_text(path: &str) -> Result<String, &'static str>;
        fn media_state() -> MediaState;
    }
    delegate_mut! {
        fn set_usb_mode(mode: UsbMode) -> bool;
        fn set_brightness(percent: u8) -> ();
        fn send_sms(number: &str, text: &str) -> bool;
        fn save_contact(contact: &Contact) -> bool;
        fn save_prefs(data: &[u8]) -> bool;
        fn apply_prefs(prefs: &Prefs) -> ();
        fn set_wall(wall: WallTime) -> bool;
        fn stk_menu(slot: u8) -> Option<StkPage>;
        fn stk_respond(slot: u8, response: StkResponse) -> StkPage;
        fn create_dir(path: &str) -> Result<(), &'static str>;
        fn write_file(path: &str, data: &[u8], overwrite: bool) -> Result<(), &'static str>;
        fn copy_file(from: &str, to: &str, move_file: bool) -> Result<(), &'static str>;
        fn remove_file(path: &str) -> Result<(), &'static str>;
        fn open_media(path: &str, video: bool) -> Result<MediaInfo, &'static str>;
        fn pause_media(paused: bool) -> ();
        fn seek_media(position_ms: u32) -> bool;
        fn media_volume(volume: u8) -> ();
        fn media_frame() -> Option<Picture>;
        fn close_media() -> ();
        fn log(message: &str) -> ();
    }
}

struct Harness {
    phone: Phone,
    shell: Shell,
    fb: Framebuffer,
    audio_path: PathBuf,
}

impl Harness {
    fn new(light: Option<bool>, works: bool) -> Self {
        let scratch = Path::new("/mnt/data/agent-scratch/itel-hold-zero-tests");
        std::fs::create_dir_all(scratch).unwrap();
        let audio_path = scratch.join(format!("{}-{}.wav", std::process::id(), NEXT_FILE.fetch_add(1, Ordering::Relaxed)));
        let mut harness = Self {
            phone: Phone {
                inner: SimPhone {
                    t_ms: 0,
                    battery: Battery { pct: Some(82), charging: false },
                    usb: UsbMode::Charge,
                    contacts: vec![],
                    root: Path::new(env!("CARGO_MANIFEST_DIR")).join("sdcard"),
                    prefs: None,
                    set: None,
                    stk: 0,
                    audio: audio::Audio::new(&audio_path).unwrap(),
                    media: None,
                    media_volume: 5,
                    active_call: None,
                    call_at: 0,
                    fm_khz: None,
                    net: crate::net::Net::from_env(),
                    fm_on: false,
                },
                light,
                light_works: works,
                light_requests: vec![],
                calls: vec![],
            },
            shell: Shell::new(),
            fb: Framebuffer::new(),
            audio_path,
        };
        harness.frame(0);
        harness.frame(3600);
        harness
    }
    fn frame(&mut self, now: u32) {
        self.phone.inner.t_ms = now;
        self.shell.frame(now, &mut self.fb, &mut self.phone);
    }
    fn down(&mut self, key: Key, now: u32) {
        self.phone.inner.t_ms = now;
        self.shell.key(key, &mut self.phone, now);
    }
    fn tap(&mut self, key: Key, now: u32) {
        self.down(key, now);
        self.shell.key_up(key);
        self.frame(now + 1);
    }
    fn hold_zero(&mut self, now: u32) {
        self.down(Key::Digit(0), now);
        self.frame(now + 549);
        assert!(self.phone.light_requests.is_empty());
        self.frame(now + 550);
        self.frame(now + 1300);
        self.shell.key_up(Key::Digit(0));
        self.frame(now + 1350);
    }
}

impl Drop for Harness {
    fn drop(&mut self) { let _ = std::fs::remove_file(&self.audio_path); }
}

#[test]
fn home_zero_tap_dials_exactly_one_zero() {
    let mut h = Harness::new(Some(false), true);
    h.tap(Key::Digit(0), 3700);
    h.tap(Key::Call, 3800);
    assert_eq!(h.phone.calls, ["0"]);
    assert!(h.phone.light_requests.is_empty());
}

#[test]
fn consecutive_home_zero_taps_before_a_frame_are_not_lost() {
    let mut h = Harness::new(Some(false), true);
    h.down(Key::Digit(0), 3700);
    h.shell.key_up(Key::Digit(0));
    h.tap(Key::Digit(0), 3750);
    h.tap(Key::Call, 3800);
    assert_eq!(h.phone.calls, ["00"]);
    assert!(h.phone.light_requests.is_empty());
}

#[test]
fn home_hold_zero_toggles_once_and_stays_home() {
    let mut h = Harness::new(Some(false), true);
    h.hold_zero(3700);
    assert_eq!(h.phone.light_requests, [true]);
    assert_eq!(h.phone.light, Some(true));
    // End sleeps immediately only from Home; a stray dialer would pop first.
    h.tap(Key::End, 5100);
    assert!(h.shell.is_asleep());
    assert!(h.phone.calls.is_empty());
}

#[test]
fn dialer_zero_still_types_and_long_zero_still_becomes_plus() {
    let mut h = Harness::new(Some(false), true);
    h.tap(Key::Digit(7), 3700);
    h.down(Key::Digit(0), 3800);
    h.frame(4350);
    h.frame(4900);
    h.shell.key_up(Key::Digit(0));
    h.tap(Key::Call, 5000);
    assert_eq!(h.phone.calls, ["7+"]);
    assert!(h.phone.light_requests.is_empty());
}

#[test]
fn lock_hold_zero_toggles_without_unlocking() {
    let mut h = Harness::new(Some(false), true);
    h.shell.sys.prefs.auto_keylock = true;
    h.tap(Key::End, 3700);
    assert!(h.shell.is_asleep());
    h.tap(Key::Digit(5), 3800); // wake creates the real lock screen
    assert!(!h.shell.is_asleep());
    h.hold_zero(3900);
    assert_eq!(h.phone.light_requests, [true]);
    assert_eq!(h.phone.light, Some(true));
    h.tap(Key::Digit(7), 5400);
    h.tap(Key::Call, 5500);
    assert!(h.phone.calls.is_empty());
}

fn check_feedback(light: Option<bool>, works: bool, message: &str, requests: &[bool]) {
    let mut actual = Harness::new(light, works);
    let mut expected = Harness::new(light, works);
    actual.down(Key::Digit(0), 3700);
    actual.frame(4249);
    expected.frame(4249);
    expected.shell.sys.say(message);
    actual.frame(4250);
    expected.frame(4250);
    actual.frame(5000);
    expected.frame(5000);
    assert_eq!(actual.phone.light_requests, requests);
    // Compare rendered feedback against the exact requested message, using
    // the same real Shell renderer and timeline without private test hooks.
    assert!(actual.fb.px == expected.fb.px, "unexpected flashlight feedback: {message}");
    actual.shell.key_up(Key::Digit(0));
    actual.frame(5050);
    actual.tap(Key::End, 5100);
    assert!(actual.shell.is_asleep());
}

#[test]
fn missing_flashlight_has_honest_rendered_feedback() {
    check_feedback(None, false, "Flashlight is not available in this build.", &[]);
}

#[test]
fn failed_flashlight_has_honest_rendered_feedback() {
    check_feedback(Some(false), false, "Flashlight control failed.", &[true]);
}

#[test]
fn enabled_flashlight_can_be_turned_off() {
    check_feedback(Some(true), true, "Flashlight off", &[false]);
}
