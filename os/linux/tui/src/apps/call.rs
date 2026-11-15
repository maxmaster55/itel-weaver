//! A call: dialling, ringing (incoming) and connected. Green answers, red
//! hangs up. The call is logged when it ends.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::modem::Req;
use crate::ui::{self, BODY_H};
use std::time::Instant;

pub struct CallScreen {
    dial: Option<String>,
    sent: bool,
    num: String,
    name: Option<String>,
    incoming: bool,
    connected_at: Option<Instant>,
    started: Instant,
    epoch: i64,
    seen: bool,
    ended: Option<(Instant, String)>,
    pulse: f64,
    redials: u8,
    /// next time the ringtone starts again (it plays once per call to play)
    ring_at: Option<Instant>,
    hushed: bool,
    /// a message call (devlink /notify): the text shown, hang up by itself
    note: Option<String>,
    /// ... and spoken to the far end (docs/59): the rendering, and when the
    /// playback (twice) ends
    speech: Option<crate::speech::Speech>,
    spoken_by: Option<Instant>,
}

/// pause between the two readings of a message
const SAY_GAP_MS: u64 = 1200;

impl CallScreen {
    /// Some(number) dials it; None shows the call the modem has (incoming).
    pub fn new(dial: Option<String>) -> Self {
        CallScreen {
            num: dial.clone().unwrap_or_default(),
            dial,
            sent: false,
            name: None,
            incoming: false,
            connected_at: None,
            started: Instant::now(),
            epoch: unsafe { libc::time(std::ptr::null_mut()) } as i64,
            seen: false,
            ended: None,
            pulse: 0.0,
            redials: 0,
            ring_at: None,
            hushed: false,
            note: None,
            speech: None,
            spoken_by: None,
        }
    }
    /// Call the owner to tell them something: shows `text` and says it
    /// twice from 1 s after they answer, then hangs up (15 s after the answer
    /// when there is no speech), or after 45 s of ringing.
    pub fn notify(number: String, text: String) -> Self {
        let mut c = CallScreen::new(Some(number));
        c.speech = Some(crate::speech::Speech::render(text.clone()));
        c.note = Some(text);
        c
    }
    fn hush(&mut self, cx: &mut Cx) {
        if self.ring_at.take().is_some() {
            cx.snd.stop();
        }
    }
    fn finish(&mut self, cx: &mut Cx, why: &str) {
        self.hush(cx);
        if self.spoken_by.take().is_some() {
            crate::speech::stop();
        }
        if self.ended.is_some() {
            return;
        }
        let secs = self.connected_at.map_or(0, |t| t.elapsed().as_secs());
        let dir = if !self.incoming {
            'o'
        } else if self.connected_at.is_some() {
            'i'
        } else {
            'm'
        };
        super::calllog::log(cx, dir, &self.num, self.epoch, secs);
        if dir == 'm' {
            let who = if self.num.is_empty() { "Private number".to_string() } else { cx.name_of(&self.num).unwrap_or_else(|| self.num.clone()) };
            cx.notifs.post(crate::notif::NKind::Missed, "Missed call", who, self.num.clone());
        }
        cx.modem.send(Req::Fast(false));
        self.ended = Some((Instant::now(), why.to_string()));
    }
}

impl Screen for CallScreen {
    fn title(&self) -> String {
        "Call".into()
    }
    fn kind(&self) -> Kind {
        Kind::Call
    }
    fn keys(&self, cx: &Cx) -> (String, String, String) {
        if self.ended.is_some() {
            return (String::new(), String::new(), "Close".into());
        }
        let ringing = cx.calls.iter().any(|c| c.stat == 4 || c.stat == 5);
        if ringing {
            ("Reject".into(), "Answer".into(), "Silence".into())
        } else {
            (String::new(), "End".into(), String::new())
        }
    }
    fn enter(&mut self, cx: &mut Cx) {
        if let (Some(n), false) = (&self.dial, self.sent) {
            self.sent = true;
            cx.modem.send(Req::Fast(true));
            cx.modem.send(Req::Dial(n.clone()));
        }
        if self.dial.is_none() {
            self.incoming = true;
        }
        if self.name.is_none() && !self.num.is_empty() {
            self.name = cx.name_of(&self.num);
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.ended.is_some() {
            return match e {
                Ev::Press(_) => Nav::Pop,
                _ => Nav::Stay,
            };
        }
        let ringing = cx.calls.iter().any(|c| c.stat == 4 || c.stat == 5);
        match e {
            Ev::Press(Key::Call) | Ev::Press(Key::Ok) if ringing => {
                self.hush(cx);
                cx.modem.send(Req::Answer)
            }
            // "any key answers": digits, * and # too
            Ev::Press(Key::Digit(_) | Key::Star | Key::Hash | Key::Up | Key::Down) if ringing && cx.prefs.any_key => {
                self.hush(cx);
                cx.modem.send(Req::Answer)
            }
            Ev::Press(Key::End) | Ev::Press(Key::SoftL) => {
                cx.modem.send(Req::Hangup);
                self.finish(cx, "ended");
            }
            Ev::Press(Key::Ok) if !ringing => {
                cx.modem.send(Req::Hangup);
                self.finish(cx, "ended");
            }
            Ev::Press(Key::SoftR) if ringing => {
                self.hushed = true;
                self.hush(cx);
                cx.vibrate(false)
            }
            Ev::Press(k @ (Key::Digit(_) | Key::Star | Key::Hash)) if !ringing => {
                // DTMF during a call (menus want * and # too)
                let c = match k {
                    Key::Digit(d) => (b'0' + d) as char,
                    Key::Star => '*',
                    _ => '#',
                };
                let id = cx.next_id();
                cx.modem.send(Req::Raw(id, format!("AT+VTS={c}"), 3000));
            }
            _ => {}
        }
        Nav::Stay
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if let Some((at, _)) = &self.ended {
            return if at.elapsed().as_millis() > 1800 { Nav::Pop } else { Nav::Stay };
        }
        // a message call ends by itself
        if self.note.is_some() {
            // say it: 1 s after the answer, twice
            let ready = self.speech.as_ref().map(|s| s.ready());
            if self.spoken_by.is_none() && self.connected_at.is_some_and(|t| t.elapsed().as_millis() >= 1000) {
                match ready {
                    Some(Some(Some(ms))) => match crate::speech::play(2, SAY_GAP_MS as u32) {
                        Ok(_) => self.spoken_by = Some(Instant::now() + std::time::Duration::from_millis(2 * ms + SAY_GAP_MS + 1500)),
                        Err(_) => self.speech = None,
                    },
                    Some(Some(None)) => self.speech = None,
                    _ => {}
                }
            }
            let talked = match self.spoken_by {
                Some(end) => Instant::now() >= end,
                None => self.connected_at.is_some_and(|t| t.elapsed().as_secs() >= if self.speech.is_some() { 25 } else { 15 }),
            };
            let unanswered = self.connected_at.is_none() && self.started.elapsed().as_secs() >= 45;
            if talked || unanswered {
                cx.modem.send(Req::Hangup);
                self.finish(cx, if talked { "message delivered" } else { "no answer" });
                return Nav::Stay;
            }
        }
        let c = cx.calls.first().cloned();
        match c {
            Some(c) => {
                self.seen = true;
                if self.num.is_empty() && !c.num.is_empty() {
                    self.num = c.num.clone();
                    self.name = cx.name_of(&self.num);
                }
                if c.incoming {
                    self.incoming = true;
                }
                if c.stat == 0 && self.connected_at.is_none() {
                    self.connected_at = Some(Instant::now());
                }
                // ring while it rings (the tone plays once; start it again after a pause)
                if c.stat == 4 && !self.hushed && !cx.prefs.silent {
                    let now = Instant::now();
                    if self.ring_at.map_or(true, |t| now >= t) {
                        let s = crate::sound::Sound { kind: crate::sound::SoundKind::Ringtone, tone: cx.prefs.ring_tone, volume: 0 };
                        cx.tone(crate::sound::SoundKind::Ringtone, cx.prefs.ring_tone);
                        self.ring_at = Some(now + std::time::Duration::from_millis(s.duration_ms() as u64 + 700));
                    }
                } else {
                    self.hush(cx);
                }
                // buzz while it rings
                if c.stat == 4 && cx.prefs.vib_ring && !cx.prefs.silent && !self.hushed {
                    cx.vibrate(self.started.elapsed().as_millis() % 1500 < 700);
                } else {
                    cx.vibrate(false);
                }
            }
            None => {
                let waited = self.started.elapsed().as_secs();
                // the modem drops the call from the list when it ends; the
                // dialling side gets a few seconds for the call to appear
                // auto redial: an outgoing call that never connected, up to 3 times
                if self.seen && cx.prefs.redial && self.note.is_none() && !self.incoming && self.connected_at.is_none() && self.redials < 3 {
                    if let Some(n) = self.dial.clone() {
                        self.redials += 1;
                        self.seen = false;
                        self.started = Instant::now();
                        cx.say(format!("Busy: redial {}/3", self.redials));
                        cx.modem.send(Req::Fast(true));
                        cx.modem.send(Req::Dial(n));
                        return Nav::Stay;
                    }
                }
                if self.seen || (self.dial.is_some() && waited > 25) || (self.dial.is_none() && waited > 4) {
                    cx.vibrate(false);
                    self.finish(cx, if self.seen { "call ended" } else { "no answer" });
                }
            }
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.pulse = (self.pulse + dt) % 1.6;
        self.ended.is_none()
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let c = cx.calls.first();
        let (state, col) = match (&self.ended, c.map(|c| c.stat)) {
            (Some((_, why)), _) => (why.clone(), t.dim),
            (_, Some(0)) => (super::dur(self.connected_at.map_or(0, |t| t.elapsed().as_secs())), t.ok),
            (_, Some(1)) => ("on hold".into(), t.warn),
            (_, Some(2)) => ("calling...".into(), t.accent),
            (_, Some(3)) => ("ringing...".into(), t.accent),
            (_, Some(4)) | (_, Some(5)) => ("incoming call".into(), t.accent),
            _ => ("connecting...".into(), t.dim),
        };
        ui::panel(g, t, 2, 6, W - 4, 150, if self.incoming { "incoming" } else { "outgoing" });
        // pulsing rings around the phone icon while it is not connected
        let cxp = W / 2;
        let cy = 48;
        let live = self.ended.is_none() && c.is_some_and(|c| c.stat != 0);
        if live {
            for k in 0..3 {
                let p = ((self.pulse / 1.6) + k as f64 / 3.0) % 1.0;
                let r = 10 + (p * 26.0) as i32;
                let a = ((1.0 - p) * 200.0) as u32;
                let cc = mix(t.accent, t.ground, a);
                g.rbox(cxp - r, cy - r, 2 * r, 2 * r, cc);
            }
        }
        g.rfill(cxp - 12, cy - 12, 24, 24, if self.ended.is_some() { t.faint } else { col });
        g.icon(cxp - 7, cy - 7, if self.incoming { &ICON_PHONE_IN } else { &ICON_PHONE }, t.on_accent);
        let who = self.name.clone().unwrap_or_else(|| if self.num.is_empty() { "unknown".into() } else { self.num.clone() });
        let w = 8 * who.chars().count().min(27) as i32;
        g.text_big((W - w) / 2, 86, &who.chars().take(27).collect::<String>(), t.ink);
        if self.name.is_some() {
            g.text_center(W / 2, 106, &self.num, t.dim);
        }
        g.text_center(W / 2, 128, &state, col);

        if let Some(n) = &self.note {
            ui::panel(g, t, 2, 168, W - 4, BODY_H - 176, "message");
            let words: Vec<&str> = n.split_whitespace().collect();
            let mut line = String::new();
            let mut y = 180;
            for w in words {
                if line.chars().count() + w.chars().count() + 1 > 36 && !line.is_empty() {
                    g.text(10, y, &line, t.ink);
                    y += 12;
                    line.clear();
                    if y > BODY_H - 20 {
                        break;
                    }
                }
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(w);
            }
            if y <= BODY_H - 20 {
                g.text(10, y, &line, t.ink);
            }
            return;
        }
        // details
        ui::panel(g, t, 2, 168, W - 4, 58, "line");
        ui::kv(g, t, 10, 178, "network", &format!("{} {}", cx.st.oper, cx.st.radio()), t.ink);
        ui::kv(g, t, 10, 192, "signal", &cx.st.dbm().map_or("?".into(), |d| format!("{d} dBm")), t.ink);
        ui::kv(g, t, 10, 206, "keys", "0-9 send tones", t.dim);
        if self.ended.is_none() && c.is_some_and(|c| c.stat == 4 || c.stat == 5) {
            g.text_center(W / 2, BODY_H - 20, "green answers  red rejects", t.dim);
        }
    }
}
