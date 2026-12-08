//! Run the real shell on the desktop with a fake phone, play a key script,
//! and write what the panel would show.
//!
//!   cargo run -p wp-sim --release -- [script] [out-dir]
//!
//! A script is whitespace-separated steps: a key name (`ok up down left
//! right l r call end star hash 0-9`), `wait:MS`, `snap:NAME` (PNG), or
//! `charge:on|off`, `battery:N`, `hold:KEY:MS` (long press / repeat). The GIF records every frame at 30 fps.

mod audio;
mod gif;
mod media;
mod net;
mod png;
mod storage;

#[cfg(test)]
mod hold_zero_tests;

use std::path::{Path, PathBuf};

use wp_living::Framebuffer;
use wp_shell::prefs::Prefs;
use wp_shell::{
    epoch_min, Battery, CallEntry, CallKind, CallPhase, Contact, DeviceInfo, DirEntry, Key, Platform, Shell, SimInfo, StkPage,
    StkResponse, UsbMode, WallTime,
};

struct SimPhone {
    t_ms: u32,
    battery: Battery,
    usb: UsbMode,
    contacts: Vec<Contact>,
    root: PathBuf,
    prefs: Option<Vec<u8>>,
    /// Clock set by hand: (time, sim ms when set).
    set: Option<(WallTime, u32)>,
    /// Where the fake SIM Toolkit session is.
    stk: u8,
    audio: audio::Audio,
    media: Option<media::Media>,
    media_volume: u8,
    active_call: Option<String>,
    /// Sim time the call was placed; the fake network answers 2.5 s later.
    call_at: u32,
    fm_khz: Option<u32>,
    fm_on: bool,
    net: net::Net,
}

fn menu(title: &str, items: &[&str]) -> StkPage {
    StkPage::Menu { title: title.into(), items: items.iter().map(|s| s.to_string()).collect() }
}

impl SimPhone {
    /// Canonical paths cannot leave the simulated SD card, including via
    /// symlinks. Decoder subprocesses receive only this absolute path.
    fn file_path(&self, path: &str) -> Option<PathBuf> {
        let root = self.root.canonicalize().ok()?;
        let full = root.join(path.trim_start_matches('/')).canonicalize().ok()?;
        full.starts_with(root).then_some(full)
    }
    fn wall_at(&self) -> WallTime {
        if let Some((w, at)) = self.set {
            let s = w.hour as u32 * 3600 + w.minute as u32 * 60 + w.second as u32 + (self.t_ms - at) / 1000;
            return WallTime { hour: (s / 3600 % 24) as u8, minute: (s / 60 % 60) as u8, second: (s % 60) as u8, ..w };
        }
        // 2026-11-06 (Friday is 4 with Monday = 0) 21:47:30 + elapsed.
        let s = 21 * 3600 + 47 * 60 + 30 + self.t_ms / 1000;
        WallTime {
            year: 2026,
            month: 11,
            day: 6,
            weekday: 4,
            hour: (s / 3600 % 24) as u8,
            minute: (s / 60 % 60) as u8,
            second: (s % 60) as u8,
        }
    }
    pub fn dial(&mut self, number: &str) -> bool {
        if number.is_empty() {
            eprintln!("sim: dial rejected: empty number");
            return false;
        }
        eprintln!("sim: dial {number}");
        self.active_call = Some(number.into());
        self.call_at = self.t_ms;
        true
    }
    pub fn answer_call(&mut self) -> bool {
        eprintln!("sim: answer call");
        if self.active_call.is_none() {
            self.active_call = Some("Incoming".into());
        }
        true
    }
    pub fn hangup_call(&mut self) -> bool {
        let was = self.active_call.take();
        eprintln!("sim: hangup call (was: {was:?})");
        true
    }
    pub fn send_dtmf(&mut self, digit: char) -> bool {
        if self.active_call.is_none() {
            eprintln!("sim: dtmf '{digit}' rejected: no active call");
            return false;
        }
        if !matches!(digit, '0'..='9' | '*' | '#' | 'A'..='D' | 'a'..='d') {
            eprintln!("sim: dtmf '{digit}' rejected: invalid DTMF character");
            return false;
        }
        eprintln!("sim: dtmf {digit} (call: {:?})", self.active_call);
        true
    }
    pub fn fm_freq(&self) -> Option<u32> {
        self.fm_khz
    }
    pub fn set_fm_freq(&mut self, khz: u32) -> bool {
        eprintln!("sim: fm tune to {khz} kHz");
        self.fm_khz = Some(khz);
        true
    }
}

impl Platform for SimPhone {
    fn wall(&self) -> WallTime {
        self.wall_at()
    }
    fn battery(&self) -> Battery {
        self.battery
    }
    fn signal(&self) -> Option<u8> {
        Some(3)
    }
    fn operator(&self) -> Option<String> {
        Some("Sim".into())
    }
    fn usb_mode(&self) -> UsbMode {
        self.usb
    }
    fn set_usb_mode(&mut self, m: UsbMode) -> bool {
        self.usb = m;
        true
    }
    fn set_brightness(&mut self, _pct: u8) {}
    fn play_sound(&mut self, sound: wp_shell::sound::Sound) -> bool {
        self.audio.advance_to(self.t_ms).unwrap();
        self.audio.play(sound);
        true
    }
    fn stop_sound(&mut self) {
        self.audio.advance_to(self.t_ms).unwrap();
        self.audio.stop();
    }
    fn dial(&mut self, number: &str) -> bool {
        SimPhone::dial(self, number)
    }
    fn answer_call(&mut self) -> bool {
        SimPhone::answer_call(self)
    }
    fn hangup_call(&mut self) -> bool {
        SimPhone::hangup_call(self)
    }
    fn send_dtmf(&mut self, digit: char) -> bool {
        SimPhone::send_dtmf(self, digit)
    }
    fn call_phase(&self) -> Option<CallPhase> {
        // The simulated network rings for 2.5 s, then the other side answers.
        Some(match &self.active_call {
            None => CallPhase::Idle,
            Some(_) if self.t_ms.wrapping_sub(self.call_at) < 2500 => CallPhase::Alerting,
            Some(_) => CallPhase::Active,
        })
    }
    fn set_call_mute(&mut self, on: bool) -> bool {
        eprintln!("sim: call mute {on}");
        self.active_call.is_some()
    }
    fn set_speaker(&mut self, on: bool) -> bool {
        eprintln!("sim: speaker {on}");
        self.active_call.is_some()
    }
    fn set_fm_power(&mut self, on: bool) -> bool {
        eprintln!("sim: fm power {on}");
        self.fm_on = on;
        true
    }
    fn set_fm_mute(&mut self, on: bool) -> bool {
        eprintln!("sim: fm mute {on}");
        self.fm_on
    }
    fn fm_signal(&self) -> Option<(u8, bool)> {
        // A fixed fake band: strong stations on the default presets.
        let f = self.fm_khz?;
        let d = wp_shell::screens::fm::DEFAULT_PRESETS.iter().map(|&p| p.abs_diff(f)).min()?;
        let bars = match d { 0 => 5, 1..=100 => 3, 101..=300 => 1, _ => 0 };
        self.fm_on.then_some((bars, bars >= 3))
    }
    fn fm_freq(&self) -> Option<u32> {
        SimPhone::fm_freq(self)
    }
    fn set_fm_freq(&mut self, khz: u32) -> bool {
        SimPhone::set_fm_freq(self, khz)
    }
    fn send_sms(&mut self, number: &str, text: &str) -> bool {
        eprintln!("sim: sms {number}: {text}");
        true
    }
    fn call_log(&self) -> Vec<CallEntry> {
        let now = epoch_min(&self.wall_at());
        vec![
            CallEntry { number: "+201029914996".into(), kind: CallKind::Outgoing, when_min: now - 3, secs: 125 },
            CallEntry { number: "+201000000001".into(), kind: CallKind::Missed, when_min: now - 50, secs: 0 },
            CallEntry { number: "+201000000002".into(), kind: CallKind::Incoming, when_min: now - 300, secs: 3920 },
            CallEntry { number: "+201029914996".into(), kind: CallKind::Incoming, when_min: now - 2000, secs: 42 },
        ]
    }
    fn contacts(&self) -> Vec<Contact> {
        self.contacts.clone()
    }
    fn save_contact(&mut self, c: &Contact) -> bool {
        self.contacts.push(c.clone());
        true
    }
    fn apps_dir(&self) -> &'static str { "/apps" }
    fn list_dir(&self, path: &str) -> Vec<DirEntry> {
        let Some(p) = self.file_path(path) else { return Vec::new() };
        let Ok(rd) = std::fs::read_dir(p) else { return Vec::new() };
        rd.flatten()
            .map(|e| {
                let md = e.metadata().ok();
                DirEntry {
                    name: e.file_name().to_string_lossy().into_owned(),
                    dir: md.as_ref().is_some_and(|m| m.is_dir()),
                    size: md.map_or(0, |m| m.len() as u32),
                }
            })
            .collect()
    }
    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.file_path(path)?).ok()
    }
    fn read_file_prefix(&self, path: &str, limit: usize) -> Option<Vec<u8>> {
        use std::io::Read;
        let file = std::fs::File::open(self.file_path(path)?).ok()?;
        let mut b = Vec::new();
        file.take(limit as u64).read_to_end(&mut b).ok()?;
        Some(b)
    }
    fn create_dir(&mut self, path: &str) -> Result<(), &'static str> {
        std::fs::create_dir(storage::destination(&self.root, path)?).map_err(|_| "Could not create folder; the name may already exist.")
    }
    fn write_file(&mut self, path: &str, data: &[u8], overwrite: bool) -> Result<(), &'static str> {
        storage::write(&self.root, path, data, overwrite)
    }
    fn copy_file(&mut self, from: &str, to: &str, move_file: bool) -> Result<(), &'static str> {
        storage::copy(&self.file_path(from).ok_or("Could not read source.")?, &storage::destination(&self.root, to)?, move_file)
    }
    fn remove_file(&mut self, path: &str) -> Result<(), &'static str> { storage::remove(&self.root, path) }
    fn load_image(&self, path: &str) -> Result<wp_shell::Picture, &'static str> {
        media::image(&self.file_path(path).ok_or("Could not read image.")?)
    }
    fn pdf_text(&self, path: &str) -> Result<String, &'static str> {
        media::pdf(&self.file_path(path).ok_or("Could not read PDF.")?)
    }
    fn document_text(&self, path: &str) -> Result<String, &'static str> {
        media::document(&self.file_path(path).ok_or("Could not read document.")?)
    }
    fn open_media(&mut self, path: &str, video: bool) -> Result<wp_shell::MediaInfo, &'static str> {
        self.close_media();
        let m = media::Media::open(self.file_path(path).ok_or("Could not read media.")?, video, self.t_ms)?;
        if m.has_audio {
            self.audio.open_media(media::Decoder::audio(&m.path, 0)?, true, self.media_volume);
        }
        let info = m.info;
        self.media = Some(m);
        Ok(info)
    }
    fn media_state(&self) -> wp_shell::MediaState {
        self.media.as_ref().map_or_else(wp_shell::MediaState::default, |m| m.state(self.t_ms))
    }
    fn pause_media(&mut self, paused: bool) {
        self.audio.advance_to(self.t_ms).unwrap();
        if let Some(m) = &mut self.media {
            m.pause(paused, self.t_ms);
        }
        self.audio.pause_media(paused);
    }
    fn seek_media(&mut self, position_ms: u32) -> bool {
        self.audio.advance_to(self.t_ms).unwrap();
        let Some(m) = &mut self.media else { return false };
        let paused = m.state(self.t_ms).paused;
        let position = position_ms.min(m.info.duration_ms.saturating_sub(1));
        let audio = if m.has_audio {
            match media::Decoder::audio(&m.path, position) {
                Ok(d) => Some(d),
                Err(_) => return false,
            }
        } else {
            None
        };
        if m.seek(position, self.t_ms).is_err() {
            return false;
        }
        if let Some(d) = audio {
            self.audio.open_media(d, paused, self.media_volume);
        }
        true
    }
    fn media_volume(&mut self, volume: u8) {
        self.audio.advance_to(self.t_ms).unwrap();
        self.media_volume = volume.min(7);
        self.audio.media_volume(self.media_volume);
    }
    fn media_frame(&mut self) -> Option<wp_shell::Picture> {
        self.media.as_mut()?.frame(self.t_ms)
    }
    fn close_media(&mut self) {
        self.audio.advance_to(self.t_ms).unwrap();
        self.media = None;
        self.audio.close_media();
    }
    fn load_prefs(&self) -> Option<Vec<u8>> {
        self.prefs.clone()
    }
    fn save_prefs(&mut self, data: &[u8]) -> bool {
        self.prefs = Some(data.to_vec());
        true
    }
    fn apply_prefs(&mut self, p: &Prefs) {
        self.media_volume(if p.silent { 0 } else { p.media_volume });
        eprintln!(
            "sim: apply airplane={} data={} wifi={} bt={} net={:?} tz={}",
            p.airplane, p.mobile_data, p.wifi, p.bluetooth, p.network_mode, p.tz_offset_min
        );
    }
    fn set_wall(&mut self, w: WallTime) -> bool {
        eprintln!("sim: clock set to {:04}-{:02}-{:02} {:02}:{:02}", w.year, w.month, w.day, w.hour, w.minute);
        self.set = Some((w, self.t_ms));
        true
    }
    fn device_info(&self) -> DeviceInfo {
        DeviceInfo {
            model: "itel IT9220".into(),
            imei: vec!["350000000000001".into(), "350000000000019".into()],
            sims: vec![
                SimInfo {
                    slot: 0,
                    present: true,
                    operator: Some("Sim Mobile".into()),
                    number: Some("+201029914996".into()),
                },
                SimInfo { slot: 1, present: false, operator: None, number: None },
            ],
            storage_total_kb: Some(7_600_000),
            storage_free_kb: Some(5_120_000),
            ram_kb: Some(65_536),
            base: "desktop simulator".into(),
            network: String::new(),
        }
    }
    fn stk_menu(&mut self, slot: u8) -> Option<StkPage> {
        if slot != 0 {
            return None;
        }
        self.stk = 0;
        Some(menu("Carrier Services", &["My balance", "Internet bundles", "Mobile wallet", "Help"]))
    }
    fn stk_respond(&mut self, _slot: u8, r: StkResponse) -> StkPage {
        eprintln!("sim: stk {:?} in state {}", r, self.stk);
        match (self.stk, r) {
            (_, StkResponse::Cancel) => StkPage::End,
            (0, StkResponse::Select(0)) => {
                StkPage::Text { text: "Your balance is 42.50 EGP, valid until 31/12/2026.".into() }
            }
            (0, StkResponse::Select(1)) => {
                self.stk = 1;
                menu("Internet bundles", &["1 GB - 10 EGP", "5 GB - 40 EGP", "Unlimited week - 60 EGP"])
            }
            (0, StkResponse::Select(2)) => {
                self.stk = 2;
                StkPage::Input { prompt: "Enter your 4-digit wallet PIN".into(), digits_only: true, min: 4, max: 4 }
            }
            (0, StkResponse::Select(_)) => StkPage::Text { text: "Call 888 for help with your line.".into() },
            (1, StkResponse::Select(_)) => {
                self.stk = 3;
                StkPage::Input { prompt: "Confirm with your 4-digit PIN".into(), digits_only: true, min: 4, max: 4 }
            }
            (2 | 3, StkResponse::Input(_)) => {
                self.stk = 4;
                StkPage::Text { text: "Done. You will get an SMS shortly.".into() }
            }
            _ => StkPage::End,
        }
    }
    fn log(&mut self, msg: &str) {
        eprintln!("shell: {msg}");
    }
    fn net_link(&self) -> wp_shell::NetLink {
        self.net.link()
    }
    fn net_connect(&mut self) -> bool {
        self.net.connect()
    }
    fn net_disconnect(&mut self) {
        self.net.disconnect()
    }
    fn http_start(&mut self, req: &wp_shell::HttpRequest) -> bool {
        self.net.start(req)
    }
    fn http_poll(&mut self) -> wp_shell::HttpState {
        self.net.poll()
    }
    fn http_cancel(&mut self) {
        self.net.cancel()
    }
}

fn key_of(s: &str) -> Option<Key> {
    Some(match s {
        "ok" => Key::Ok,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "l" => Key::SoftL,
        "r" => Key::SoftR,
        "call" => Key::Call,
        "end" => Key::End,
        "star" => Key::Star,
        "hash" => Key::Hash,
        d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => Key::Digit(d.as_bytes()[0] - b'0'),
        _ => return None,
    })
}

const DEFAULT: &str = "wait:3600 snap:home ok wait:700 snap:apps right wait:200 right wait:600 snap:apps-focus \
    ok wait:800 snap:contacts down wait:300 ok wait:700 snap:contact r wait:500 r wait:600 \
    2 wait:900 snap:calls r wait:600 \
    7 wait:800 ok wait:900 snap:reader right wait:700 snap:reader-page r wait:400 r wait:600 \
    5 wait:800 4 wait:150 4 wait:1100 3 wait:1100 l wait:900 snap:agent end wait:600 \
    down right right wait:500 ok wait:900 snap:settings \
    ok wait:800 snap:display right wait:300 down wait:300 left wait:500 snap:display-adj r wait:600 \
    down down wait:400 ok wait:800 ok wait:300 down down wait:400 snap:datetime \
    ok wait:800 up up up wait:400 snap:set-time ok wait:900 snap:time-set \
    down down down ok wait:300 down ok wait:500 snap:datetime-12h r wait:600 \
    down ok wait:800 ok wait:600 snap:network ok wait:300 r wait:500 \
    down down ok wait:600 ok wait:600 1 2 3 4 ok wait:500 1 2 3 4 wait:200 snap:pin-repeat ok wait:900 snap:security r wait:500 \
    down down down down ok wait:900 snap:about r wait:500 \
    down ok wait:700 snap:reset r wait:500 \
    r wait:600 right right ok wait:900 snap:stk down ok wait:900 snap:stk-bundles ok wait:700 1 2 3 4 wait:200 snap:stk-input \
    ok wait:700 snap:stk-done ok wait:600 r wait:600 r wait:600 \
    wait:16000 5 wait:700 snap:lock l wait:200 star wait:800 1 2 wait:200 snap:pin 3 4 ok wait:900 snap:unlocked \
    down down wait:600 end wait:900 charge:on battery:64 wait:2500 snap:charging";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).is_some_and(|s| s == "--export-sounds") {
        audio::export_bank(Path::new(args.get(2).map_or("target/sounds", String::as_str))).unwrap();
        return;
    }
    let script = args.get(1).cloned().unwrap_or_else(|| DEFAULT.to_string());
    let out = PathBuf::from(args.get(2).cloned().unwrap_or_else(|| "target/sim".into()));
    std::fs::create_dir_all(&out).unwrap();
    let root = args.get(3).map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("sdcard"));

    let mut phone = SimPhone {
        t_ms: 0,
        battery: Battery { pct: Some(82), charging: false },
        usb: UsbMode::Charge,
        contacts: vec![
            Contact { name: "Youssef".into(), number: "+201029914996".into(), is_sim: true },
            Contact { name: "Agent relay".into(), number: "+201000000009".into(), is_sim: false },
            Contact { name: "Mona".into(), number: "+201000000001".into(), is_sim: false },
            Contact { name: "Karim".into(), number: "+201000000002".into(), is_sim: false },
        ],
        root,
        prefs: None,
        set: None,
        stk: 0,
        audio: audio::Audio::new(&out.join("session.wav")).unwrap(),
        media: None,
        media_volume: 5,
        active_call: None,
        call_at: 0,
        fm_khz: None,
        net: net::Net::from_env(),
        fm_on: false,
    };
    let mut shell = Shell::new();
    let mut fb = Framebuffer::new();
    let mut g = gif::Gif::new(wp_living::W as u16, wp_living::H as u16);
    let frame_ms = 33u32;
    let (mut frames, mut lcd_updates, mut busy) = (0u32, 0u32, 0u32);

    let mut run = |phone: &mut SimPhone, shell: &mut Shell, fb: &mut Framebuffer, g: &mut gif::Gif, ms: u32| {
        let end = phone.t_ms + ms;
        while phone.t_ms < end {
            let f = shell.frame(phone.t_ms, fb, phone);
            frames += 1;
            if f.changed {
                lcd_updates += 1;
            }
            if f.animating {
                busy += 1;
            }
            g.frame(&fb.px, 3);
            phone.t_ms += frame_ms;
            phone.audio.advance_to(phone.t_ms).unwrap();
        }
    };

    for step in script.split_whitespace() {
        if let Some(ms) = step.strip_prefix("wait:") {
            run(&mut phone, &mut shell, &mut fb, &mut g, ms.parse().unwrap());
        } else if let Some(name) = step.strip_prefix("snap:") {
            let p = out.join(format!("{name}.png"));
            png::write(&p, &fb.px, wp_living::W, wp_living::H);
        } else if let Some(v) = step.strip_prefix("charge:") {
            phone.battery.charging = v == "on";
        } else if let Some(v) = step.strip_prefix("battery:") {
            phone.battery.pct = Some(v.parse().unwrap());
        } else if let Some(h) = step.strip_prefix("hold:") {
            // hold:KEY:MS - press, keep it down, release.
            let (k, ms) = h.split_once(':').unwrap();
            let k = key_of(k).unwrap();
            let now = phone.t_ms;
            shell.key(k, &mut phone, now);
            run(&mut phone, &mut shell, &mut fb, &mut g, ms.parse().unwrap());
            shell.key_up(k);
        } else if let Some(k) = key_of(step) {
            let now = phone.t_ms;
            shell.key(k, &mut phone, now);
            run(&mut phone, &mut shell, &mut fb, &mut g, frame_ms);
            shell.key_up(k);
        } else {
            eprintln!("unknown step {step}");
        }
    }
    let gif_path = out.join("session.gif");
    std::fs::write(&gif_path, g.finish()).unwrap();
    phone.audio.finish().unwrap();
    println!(
        "{} frames, {} LCD updates ({}%), animating {}% -> {}",
        frames,
        lcd_updates,
        lcd_updates * 100 / frames.max(1),
        busy * 100 / frames.max(1),
        gif_path.display()
    );
}

#[cfg(test)]
mod sim_phone_tests {
    use super::*;

    static TEST_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    fn make_test_phone() -> SimPhone {
        let scratch = Path::new("/mnt/data/agent-scratch/itel-sim-tests");
        let _ = std::fs::create_dir_all(scratch);
        let id = TEST_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let audio_path = scratch.join(format!("test-{}-{}.wav", std::process::id(), id));
        SimPhone {
            t_ms: 0,
            battery: Battery { pct: Some(82), charging: false },
            usb: UsbMode::Charge,
            contacts: vec![
                Contact { name: "Youssef".into(), number: "+201029914996".into(), is_sim: true },
                Contact { name: "Agent relay".into(), number: "+201000000009".into(), is_sim: false },
                Contact { name: "Mona".into(), number: "+201000000001".into(), is_sim: false },
                Contact { name: "Karim".into(), number: "+201000000002".into(), is_sim: false },
            ],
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
            net: net::Net::from_env(),
            fm_on: false,
        }
    }

    #[test]
    fn test_contacts_is_sim_flag() {
        let phone = make_test_phone();
        let contacts = phone.contacts();
        assert_eq!(contacts.len(), 4);
        assert_eq!(contacts[0].name, "Youssef");
        assert!(contacts[0].is_sim);
        assert_eq!(contacts[1].name, "Agent relay");
        assert!(!contacts[1].is_sim);
        assert_eq!(contacts[2].name, "Mona");
        assert!(!contacts[2].is_sim);
        assert_eq!(contacts[3].name, "Karim");
        assert!(!contacts[3].is_sim);
    }

    #[test]
    fn test_telephony_dial_and_hangup() {
        let mut phone = make_test_phone();
        assert_eq!(phone.active_call, None);

        // Dialing sets active_call to dialled number
        assert!(phone.dial("+201029914996"));
        assert_eq!(phone.active_call, Some("+201029914996".into()));

        // DTMF can be sent during call
        assert!(phone.send_dtmf('1'));
        assert!(phone.send_dtmf('*'));
        assert!(phone.send_dtmf('#'));

        // Hangup clears active_call
        assert!(phone.hangup_call());
        assert_eq!(phone.active_call, None);
    }

    #[test]
    fn test_telephony_dial_empty_rejected() {
        let mut phone = make_test_phone();
        assert!(!phone.dial(""));
        assert_eq!(phone.active_call, None);
    }

    #[test]
    fn test_telephony_dtmf_requires_active_call_and_valid_char() {
        let mut phone = make_test_phone();
        // DTMF fails when there is no call
        assert!(!phone.send_dtmf('1'));
        assert!(!phone.send_dtmf('*'));

        // Establish call
        assert!(phone.dial("+201029914996"));
        assert!(phone.send_dtmf('0'));
        assert!(phone.send_dtmf('9'));
        assert!(phone.send_dtmf('*'));
        assert!(phone.send_dtmf('#'));
        assert!(phone.send_dtmf('A'));

        // Invalid characters fail even in call
        assert!(!phone.send_dtmf('x'));
        assert!(!phone.send_dtmf(' '));
        assert!(!phone.send_dtmf('?'));

        // After hangup, DTMF fails again
        assert!(phone.hangup_call());
        assert!(!phone.send_dtmf('1'));
    }

    #[test]
    fn test_telephony_answer_incoming_call() {
        let mut phone = make_test_phone();
        assert_eq!(phone.active_call, None);

        // Answering when no call exists sets simulated incoming call
        assert!(phone.answer_call());
        assert_eq!(phone.active_call, Some("Incoming".into()));

        // Hangup terminates it
        assert!(phone.hangup_call());
        assert_eq!(phone.active_call, None);
    }

    #[test]
    fn test_fm_radio_tune_and_query() {
        let mut phone = make_test_phone();
        // Initially FM is not tuned
        assert_eq!(phone.fm_freq(), None);

        // Tune to 94.9 MHz (94900 kHz)
        assert!(phone.set_fm_freq(94_900));
        assert_eq!(phone.fm_freq(), Some(94_900));
        assert_eq!(phone.fm_khz, Some(94_900));

        // Retune to 100.0 MHz (100000 kHz)
        assert!(phone.set_fm_freq(100_000));
        assert_eq!(phone.fm_freq(), Some(100_000));
        assert_eq!(phone.fm_khz, Some(100_000));
    }

    #[test]
    fn test_inherent_methods_callable_directly() {
        let mut phone = make_test_phone();
        assert_eq!(SimPhone::fm_freq(&phone), None);
        assert!(SimPhone::set_fm_freq(&mut phone, 94_900));
        assert_eq!(SimPhone::fm_freq(&phone), Some(94_900));

        assert!(SimPhone::answer_call(&mut phone));
        assert_eq!(phone.active_call, Some("Incoming".into()));
        assert!(SimPhone::send_dtmf(&mut phone, '5'));
        assert!(SimPhone::hangup_call(&mut phone));
        assert_eq!(phone.active_call, None);
    }
}

