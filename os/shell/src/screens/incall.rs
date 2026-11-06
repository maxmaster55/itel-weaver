//! Telephony: active in-call screen and incoming call alert screen.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;

use wp_living::{glyph, palette as P, text, Framebuffer, W};

use crate::motion::Anim;
use crate::platform::{Key, Platform};
use crate::sound::{Sound, SoundKind};
use crate::ui::{self, Ctx};
use crate::{Nav, Screen, Sys};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CallStatus {
    Calling,
    Active,
}

pub struct InCall {
    pub number: String,
    pub name: Option<String>,
    pub status: CallStatus,
    pub start_ms: u32,
    pub active_ms: u32,
    pub muted: bool,
    pub speaker: bool,
    pub dtmf_history: String,
    pulse: Anim,
}

impl InCall {
    pub fn outgoing(number: String, name: Option<String>) -> Self {
        let mut pulse = Anim::new(0.0, 0.4, 0.3);
        pulse.to(1.0);
        InCall {
            number,
            name,
            status: CallStatus::Calling,
            start_ms: 0,
            active_ms: 0,
            muted: false,
            speaker: false,
            dtmf_history: String::new(),
            pulse,
        }
    }

    pub fn incoming_active(number: String, name: Option<String>) -> Self {
        let mut pulse = Anim::new(0.0, 0.4, 0.3);
        pulse.to(1.0);
        InCall {
            number,
            name,
            status: CallStatus::Active,
            start_ms: 0,
            active_ms: 0,
            muted: false,
            speaker: false,
            dtmf_history: String::new(),
            pulse,
        }
    }
}

impl Screen for InCall {
    fn uses_call(&self) -> bool {
        true
    }

    fn keeps_awake(&self) -> bool {
        true
    }

    fn tick(&mut self, _sys: &mut Sys, _p: &mut dyn Platform, now: u32) {
        if self.start_ms == 0 {
            self.start_ms = now;
            if self.status == CallStatus::Active {
                self.active_ms = now;
            }
        }
        // Simulated or outgoing call connects to Active after 2.5 seconds
        if self.status == CallStatus::Calling && now.wrapping_sub(self.start_ms) >= 2500 {
            self.status = CallStatus::Active;
            self.active_ms = now;
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::End | Key::SoftR => {
                p.hangup_call();
                Nav::Pop
            }
            Key::SoftL => {
                self.muted = !self.muted;
                if self.muted {
                    sys.say("Muted");
                } else {
                    sys.say("Unmuted");
                }
                Nav::Stay
            }
            Key::Ok => {
                self.speaker = !self.speaker;
                if self.speaker {
                    sys.say("Speaker ON");
                } else {
                    sys.say("Speaker OFF");
                }
                Nav::Stay
            }
            Key::Digit(d) => {
                let c = (b'0' + d) as char;
                p.send_dtmf(c);
                if self.dtmf_history.len() < 16 {
                    self.dtmf_history.push(c);
                } else {
                    self.dtmf_history.remove(0);
                    self.dtmf_history.push(c);
                }
                if let Some(snd) = Sound::for_prefs(SoundKind::Keypad, d, &sys.prefs) {
                    p.play_sound(snd);
                }
                Nav::Stay
            }
            Key::Star => {
                p.send_dtmf('*');
                if self.dtmf_history.len() < 16 {
                    self.dtmf_history.push('*');
                }
                Nav::Stay
            }
            Key::Hash => {
                p.send_dtmf('#');
                if self.dtmf_history.len() < 16 {
                    self.dtmf_history.push('#');
                }
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        (
            if self.muted { "Unmute" } else { "Mute" },
            if self.speaker { "Handset" } else { "Speaker" },
            "End",
        )
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let p = self.pulse.at(cx.now, cx.policy);
        if !self.pulse.active() {
            if p > 0.5 { self.pulse.to(0.0); } else { self.pulse.to(1.0); }
        }

        let accent = match self.status {
            CallStatus::Calling => P::AMBER,
            CallStatus::Active => crate::screens::GREEN,
        };
        let title_text = match self.status {
            CallStatus::Calling => "Calling...",
            CallStatus::Active => "Active Call",
        };
        ui::title(fb, ui::BODY_Y + 6, title_text, accent);

        // Contact name or number
        if let Some(ref name) = self.name {
            text::centred(fb, W as i32 / 2, 54, name, P::INK);
            text::centred(fb, W as i32 / 2, 70, &self.number, P::DIM);
        } else {
            text::centred(fb, W as i32 / 2, 60, &self.number, P::INK);
        }

        // Phone icon in center
        let icon_c = if self.status == CallStatus::Active {
            crate::screens::GREEN
        } else {
            P::mix(P::AMBER, P::INK, p * 0.5)
        };
        ui::draw_icon(fb, (W as i32 - 7 * 5) / 2, 88, 5, &ui::icon::PHONE, icon_c);

        // Status or call timer
        if self.status == CallStatus::Active {
            let elapsed = if self.active_ms > 0 {
                cx.now.saturating_sub(self.active_ms) / 1000
            } else {
                0
            };
            let mm = elapsed / 60;
            let ss = elapsed % 60;
            let timer_str = format!("{:02}:{:02}", mm, ss);
            let s = 1;
            let x0 = (40 - glyph::advance(s, &timer_str)).max(0) / 2;
            glyph::text(fb, x0, 23, s, &timer_str, P::INK);
        } else {
            text::centred(fb, W as i32 / 2, 150, "Connecting...", P::AMBER);
        }

        // Badges for mute and speaker
        if self.muted {
            text::centred(fb, W as i32 / 2, 192, "[MUTED]", P::AMBER);
        }
        if self.speaker {
            text::centred(fb, W as i32 / 2, 210, "[SPEAKER ON]", P::COLD);
        }

        // DTMF digits entered during call
        if !self.dtmf_history.is_empty() {
            text::centred(fb, W as i32 / 2, 228, &format!("DTMF: {}", self.dtmf_history), P::INK);
        }

        true
    }
}

pub struct IncomingCall {
    pub number: String,
    pub name: Option<String>,
    ring_sound_started: bool,
    ring_start_ms: u32,
    pulse: Anim,
}

impl IncomingCall {
    pub fn new(number: String, name: Option<String>) -> Self {
        let mut pulse = Anim::new(0.0, 0.4, 0.3);
        pulse.to(1.0);
        IncomingCall {
            number,
            name,
            ring_sound_started: false,
            ring_start_ms: 0,
            pulse,
        }
    }
}

impl Screen for IncomingCall {
    fn uses_call(&self) -> bool {
        true
    }

    fn keeps_awake(&self) -> bool {
        true
    }

    fn tick(&mut self, sys: &mut Sys, p: &mut dyn Platform, now: u32) {
        if self.ring_start_ms == 0 {
            self.ring_start_ms = now;
        }
        if !self.ring_sound_started {
            self.ring_sound_started = true;
            if let Some(snd) = Sound::for_prefs(SoundKind::Ringtone, sys.prefs.ringtone, &sys.prefs) {
                p.play_sound(snd);
            }
        }
    }

    fn key(&mut self, k: Key, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Call | Key::SoftL | Key::Ok => {
                p.stop_sound();
                p.answer_call();
                Nav::Replace(Box::new(InCall::incoming_active(self.number.clone(), self.name.clone())))
            }
            Key::End | Key::SoftR => {
                p.stop_sound();
                p.hangup_call();
                Nav::Pop
            }
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Answer", "", "Reject")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        let p = self.pulse.at(cx.now, cx.policy);
        if !self.pulse.active() {
            if p > 0.5 { self.pulse.to(0.0); } else { self.pulse.to(1.0); }
        }
        ui::title(fb, ui::BODY_Y + 6, "Incoming Call", crate::screens::GREEN);

        let display_name = self.name.as_deref().unwrap_or(&self.number);
        text::centred(fb, W as i32 / 2, 75, display_name, P::INK);
        if self.name.is_some() {
            text::centred(fb, W as i32 / 2, 95, &self.number, P::DIM);
        }

        // Animated ringing phone icon
        let glow = P::mix(crate::screens::GREEN, P::INK, p * 0.5);
        ui::draw_icon(fb, (W as i32 - 7 * 6) / 2, 130, 6, &ui::icon::PHONE, glow);

        text::centred(fb, W as i32 / 2, 205, "Call / Soft L: Answer", crate::screens::GREEN);
        text::centred(fb, W as i32 / 2, 225, "End / Soft R: Reject", crate::screens::RED);

        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::MockPlatform;
    use crate::prefs::Prefs;

    #[test]
    fn incall_outgoing_lifecycle_timer_and_actions() {
        let mut p = MockPlatform::new();
        let mut sys = Sys {
            prefs: Prefs::default(),
            prefs_dirty: false,
            toast: None,
            files: Default::default(),
            auto_saver: false,
        };
        let mut call = InCall::outgoing("+201029914996".into(), Some("Youssef".into()));
        assert_eq!(call.status, CallStatus::Calling);

        // Tick at 1000ms - still calling
        call.tick(&mut sys, &mut p, 1000);
        assert_eq!(call.status, CallStatus::Calling);

        // Tick at 3600ms (more than 2500ms since start) - transitions to Active
        call.tick(&mut sys, &mut p, 3600);
        assert_eq!(call.status, CallStatus::Active);

        // Toggle mute
        assert!(!call.muted);
        assert!(matches!(call.key(Key::SoftL, &mut sys, &mut p, 3700), Nav::Stay));
        assert!(call.muted);
        assert!(matches!(call.key(Key::SoftL, &mut sys, &mut p, 3750), Nav::Stay));
        assert!(!call.muted);

        // Toggle speaker
        assert!(!call.speaker);
        assert!(matches!(call.key(Key::Ok, &mut sys, &mut p, 3800), Nav::Stay));
        assert!(call.speaker);
        assert!(matches!(call.key(Key::Ok, &mut sys, &mut p, 3850), Nav::Stay));
        assert!(!call.speaker);

        // DTMF keys
        assert!(matches!(call.key(Key::Digit(1), &mut sys, &mut p, 3900), Nav::Stay));
        assert!(matches!(call.key(Key::Digit(2), &mut sys, &mut p, 3950), Nav::Stay));
        assert!(matches!(call.key(Key::Star, &mut sys, &mut p, 4000), Nav::Stay));
        assert!(matches!(call.key(Key::Hash, &mut sys, &mut p, 4050), Nav::Stay));
        assert_eq!(p.dtmf, alloc::vec!['1', '2', '*', '#']);
        assert_eq!(call.dtmf_history, "12*#");

        // Hang up with End key
        assert!(matches!(call.key(Key::End, &mut sys, &mut p, 4100), Nav::Pop));
        assert!(p.hungup);
    }

    #[test]
    fn incoming_call_answers_and_rejects() {
        let mut p = MockPlatform::new();
        let mut sys = Sys {
            prefs: Prefs::default(),
            prefs_dirty: false,
            toast: None,
            files: Default::default(),
            auto_saver: false,
        };
        let mut inc = IncomingCall::new("+201029914996".into(), Some("Youssef".into()));
        inc.tick(&mut sys, &mut p, 1000);
        assert_eq!(p.sounds_played.len(), 1);

        // Answer with Call key
        let nav = inc.key(Key::Call, &mut sys, &mut p, 1100);
        assert!(p.answered);
        assert_eq!(p.sounds_stopped, 1);
        assert!(matches!(nav, Nav::Replace(_)));

        // Reject with End key on another incoming call
        let mut inc2 = IncomingCall::new("+201000000001".into(), None);
        let nav2 = inc2.key(Key::End, &mut sys, &mut p, 1200);
        assert!(p.hungup);
        assert!(matches!(nav2, Nav::Pop));
    }
}
