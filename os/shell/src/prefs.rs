//! Every user setting, with defaults and a tiny text format for storage.
//!
//! Stored as `key=value` lines through `Platform::save_prefs`, so a file
//! from an older build still loads: unknown keys are ignored and missing
//! keys keep their defaults.

use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use crate::sound::MESSAGE_TONES;
pub use crate::sound::RINGTONES;
use crate::Alarm;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Prefs {
    // Display
    pub brightness: u8,
    /// Seconds of no input before the screen sleeps; 0 = never.
    pub screen_timeout_s: u16,
    pub auto_keylock: bool,
    pub reduce_motion: bool,
    pub show_battery_pct: bool,
    /// 0 small (12 px), 1 medium (13 px), 2 large (15 px) body text.
    pub text_size: u8,
    /// Colour theme: 0 Ember, 1 Forge, 2 Frost (`palette::THEMES`).
    pub theme: u8,

    // Date and time
    pub clock_24h: bool,
    /// Take time and date from the network (NITZ).
    pub auto_time: bool,
    pub auto_zone: bool,
    /// Minutes east of UTC, used when `auto_zone` is off.
    pub tz_offset_min: i16,
    pub date_format: DateFormat,

    // Sound and vibration
    pub silent: bool,
    pub ring_volume: u8,
    pub media_volume: u8,
    pub alarm_volume: u8,
    pub ringtone: u8,
    pub message_tone: u8,
    pub vibrate_on_ring: bool,
    pub keypad_tones: bool,

    // Network
    pub airplane: bool,
    pub mobile_data: bool,
    pub data_roaming: bool,
    pub network_mode: NetworkMode,
    /// SIM slot used for calls, SMS and data (dual-SIM phones).
    pub call_sim: u8,
    pub data_sim: u8,
    pub wifi: bool,
    pub bluetooth: bool,
    pub hotspot: bool,

    // Calls
    pub call_waiting: bool,
    pub caller_id: CallerId,
    pub any_key_answer: bool,
    pub auto_redial: bool,

    // Security
    pub phone_lock: bool,
    /// 4-8 digits; empty means not set.
    pub lock_pin: String,

    // Agent
    /// The itel hub's key for this phone (from its password, once); empty
    /// until the Agent screen has logged in.
    pub hub_key: String,

    // Battery
    pub saver: bool,
    /// Turn saver on automatically at this percentage; 0 = never.
    pub auto_saver_pct: u8,

    // Clock app
    pub alarms: Vec<Alarm>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DateFormat {
    Dmy,
    Mdy,
    Ymd,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum NetworkMode {
    Auto,
    LteOnly,
    Gsm,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallerId {
    Network,
    Show,
    Hide,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            brightness: 70,
            screen_timeout_s: 30,
            auto_keylock: true,
            reduce_motion: false,
            show_battery_pct: true,
            text_size: 0,
            theme: 0,
            clock_24h: true,
            auto_time: true,
            auto_zone: true,
            tz_offset_min: 120, // Egypt, UTC+2
            date_format: DateFormat::Dmy,
            silent: false,
            ring_volume: 5,
            media_volume: 5,
            alarm_volume: 6,
            ringtone: 0,
            message_tone: 0,
            vibrate_on_ring: true,
            keypad_tones: true,
            airplane: false,
            mobile_data: true,
            data_roaming: false,
            network_mode: NetworkMode::Auto,
            call_sim: 0,
            data_sim: 0,
            wifi: false,
            bluetooth: false,
            hotspot: false,
            call_waiting: true,
            caller_id: CallerId::Network,
            any_key_answer: false,
            auto_redial: false,
            phone_lock: false,
            lock_pin: String::new(),
            hub_key: String::new(),
            saver: false,
            auto_saver_pct: 15,
            alarms: Vec::new(),
        }
    }
}

pub const TIMEOUTS: [u16; 6] = [15, 30, 60, 120, 300, 0];

fn b(v: bool) -> u8 {
    v as u8
}

impl Prefs {
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        let mut kv = |k: &str, v: i32| {
            let _ = writeln!(s, "{}={}", k, v);
        };
        kv("brightness", self.brightness as i32);
        kv("screen_timeout_s", self.screen_timeout_s as i32);
        kv("auto_keylock", b(self.auto_keylock) as i32);
        kv("reduce_motion", b(self.reduce_motion) as i32);
        kv("show_battery_pct", b(self.show_battery_pct) as i32);
        kv("text_size", self.text_size as i32);
        kv("theme", self.theme as i32);
        kv("clock_24h", b(self.clock_24h) as i32);
        kv("auto_time", b(self.auto_time) as i32);
        kv("auto_zone", b(self.auto_zone) as i32);
        kv("tz_offset_min", self.tz_offset_min as i32);
        kv("date_format", self.date_format as i32);
        kv("silent", b(self.silent) as i32);
        kv("ring_volume", self.ring_volume as i32);
        kv("media_volume", self.media_volume as i32);
        kv("alarm_volume", self.alarm_volume as i32);
        kv("ringtone", self.ringtone as i32);
        kv("message_tone", self.message_tone as i32);
        kv("vibrate_on_ring", b(self.vibrate_on_ring) as i32);
        kv("keypad_tones", b(self.keypad_tones) as i32);
        kv("airplane", b(self.airplane) as i32);
        kv("mobile_data", b(self.mobile_data) as i32);
        kv("data_roaming", b(self.data_roaming) as i32);
        kv("network_mode", self.network_mode as i32);
        kv("call_sim", self.call_sim as i32);
        kv("data_sim", self.data_sim as i32);
        kv("wifi", b(self.wifi) as i32);
        kv("bluetooth", b(self.bluetooth) as i32);
        kv("hotspot", b(self.hotspot) as i32);
        kv("call_waiting", b(self.call_waiting) as i32);
        kv("caller_id", self.caller_id as i32);
        kv("any_key_answer", b(self.any_key_answer) as i32);
        kv("auto_redial", b(self.auto_redial) as i32);
        kv("phone_lock", b(self.phone_lock) as i32);
        kv("saver", b(self.saver) as i32);
        kv("auto_saver_pct", self.auto_saver_pct as i32);
        let _ = writeln!(s, "lock_pin={}", self.lock_pin);
        if !self.hub_key.is_empty() {
            let _ = writeln!(s, "hub_key={}", self.hub_key);
        }
        for a in &self.alarms {
            let _ = writeln!(s, "alarm={:02}:{:02}:{}", a.hour, a.minute, b(a.on));
        }
        s
    }

    pub fn from_text(t: &str) -> Prefs {
        let mut p = Prefs::default();
        for line in t.lines() {
            let Some((k, v)) = line.split_once('=') else { continue };
            if k == "lock_pin" {
                if v.len() <= 8 && v.bytes().all(|c| c.is_ascii_digit()) {
                    p.lock_pin = String::from(v);
                }
                continue;
            }
            if k == "hub_key" {
                if valid_hub_key(v) {
                    p.hub_key = String::from(v);
                }
                continue;
            }
            if k == "alarm" {
                let mut it = v.split(':');
                let h = it.next().and_then(|x| x.parse::<u8>().ok());
                let m = it.next().and_then(|x| x.parse::<u8>().ok());
                let on = it.next() == Some("1");
                if let (Some(h), Some(m)) = (h, m) {
                    if h < 24 && m < 60 {
                        p.alarms.push(Alarm { hour: h, minute: m, on });
                    }
                }
                continue;
            }
            let Ok(n) = v.trim().parse::<i32>() else { continue };
            let u8v = n.clamp(0, 255) as u8;
            let bv = n != 0;
            match k {
                "brightness" => p.brightness = u8v.clamp(5, 100),
                "screen_timeout_s" => p.screen_timeout_s = n.clamp(0, 3600) as u16,
                "auto_keylock" => p.auto_keylock = bv,
                "reduce_motion" => p.reduce_motion = bv,
                "show_battery_pct" => p.show_battery_pct = bv,
                "text_size" => p.text_size = u8v.min(2),
                "theme" => p.theme = u8v.min(2),
                "clock_24h" => p.clock_24h = bv,
                "auto_time" => p.auto_time = bv,
                "auto_zone" => p.auto_zone = bv,
                "tz_offset_min" => p.tz_offset_min = n.clamp(-720, 840) as i16,
                "date_format" => {
                    p.date_format = match n {
                        1 => DateFormat::Mdy,
                        2 => DateFormat::Ymd,
                        _ => DateFormat::Dmy,
                    }
                }
                "silent" => p.silent = bv,
                "ring_volume" => p.ring_volume = u8v.min(7),
                "media_volume" => p.media_volume = u8v.min(7),
                "alarm_volume" => p.alarm_volume = u8v.min(7),
                "ringtone" => p.ringtone = u8v % RINGTONES.len() as u8,
                "message_tone" => p.message_tone = u8v % MESSAGE_TONES.len() as u8,
                "vibrate_on_ring" => p.vibrate_on_ring = bv,
                "keypad_tones" => p.keypad_tones = bv,
                "airplane" => p.airplane = bv,
                "mobile_data" => p.mobile_data = bv,
                "data_roaming" => p.data_roaming = bv,
                "network_mode" => {
                    p.network_mode = match n {
                        1 => NetworkMode::LteOnly,
                        2 => NetworkMode::Gsm,
                        _ => NetworkMode::Auto,
                    }
                }
                "call_sim" => p.call_sim = u8v.min(1),
                "data_sim" => p.data_sim = u8v.min(1),
                "wifi" => p.wifi = bv,
                "bluetooth" => p.bluetooth = bv,
                "hotspot" => p.hotspot = bv,
                "call_waiting" => p.call_waiting = bv,
                "caller_id" => {
                    p.caller_id = match n {
                        1 => CallerId::Show,
                        2 => CallerId::Hide,
                        _ => CallerId::Network,
                    }
                }
                "any_key_answer" => p.any_key_answer = bv,
                "auto_redial" => p.auto_redial = bv,
                "phone_lock" => p.phone_lock = bv,
                "saver" => p.saver = bv,
                "auto_saver_pct" => p.auto_saver_pct = u8v.min(50),
                _ => {}
            }
        }
        if p.lock_pin.len() < 4 {
            p.phone_lock = false;
        }
        p
    }
}

/// A hub key is short hex; anything else is ignored (it goes into URLs).
pub fn valid_hub_key(k: &str) -> bool {
    !k.is_empty() && k.len() <= 64 && k.bytes().all(|c| c.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_ignores_junk() {
        let mut p = Prefs::default();
        p.clock_24h = false;
        p.tz_offset_min = -300;
        p.network_mode = NetworkMode::Gsm;
        p.lock_pin = String::from("1234");
        p.phone_lock = true;
        p.hub_key = String::from("0123abcd");
        p.alarms.push(Alarm { hour: 6, minute: 45, on: true });
        let t = p.to_text() + "future_key=9\ngarbage\n";
        assert_eq!(Prefs::from_text(&t), p);
    }

    #[test]
    fn lock_without_pin_is_off() {
        let p = Prefs::from_text("phone_lock=1\n");
        assert!(!p.phone_lock);
    }
}
