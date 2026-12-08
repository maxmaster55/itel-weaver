//! A call: dialling, ringing (incoming) and connected. Green answers, red
//! hangs up. The call is logged when it ends.
//!
//! In a call: the left soft key mutes the microphone, the right one switches
//! the loudspeaker, OK or red ends, Up/Down change the call volume (kept for
//! the next calls), digits send tones, green opens the call menu (hold,
//! swap, merge, end the held call). A second call coming in shows as a card:
//! OK answers it and holds this one, the right key ends this one and answers,
//! the left key turns it away. Ringing: the right key silences and offers
//! the quick replies (reject with an SMS). The controls live in crate::incall.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::incall::{self, Op};
use crate::input::{Ev, Key};
use crate::modem::{Call, Event, Req};
use crate::ui::{self, BODY_H};
use std::time::Instant;

/// One call the screen has seen, logged when it goes away.
struct Track {
    idx: u8,
    num: String,
    incoming: bool,
    connected: Option<Instant>,
    epoch: i64,
}

#[derive(Clone, Copy, PartialEq)]
enum Menu {
    /// quick replies (reject with a message)
    Reply,
    /// hold / swap / merge / end held
    More,
}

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
    /// ... and spoken to the far end (docs/calls-and-sms.md): the rendering, and when the
    /// playback (twice) ends
    speech: Option<crate::speech::Speech>,
    spoken_by: Option<Instant>,
    /// the other calls (waiting, held), logged when they end
    others: Vec<Track>,
    menu: Option<(Menu, usize)>,
    /// the volume gauge shows for a moment after a change
    vol_at: Option<Instant>,
    ssam_id: u32,
    /// answer pressed, the modem not connected yet (shown as "answering…")
    answering: Option<Instant>,
    /// the SIM an outgoing call goes out on; None until known (docs/modem.md)
    sim: Option<u8>,
    /// "ask each time": the SIM choice is open
    picking: bool,
}

/// how long "answering…" shows before the screen offers answering again
const ANSWER_WAIT_MS: u128 = 15_000;

/// pause between the two readings of a message
const SAY_GAP_MS: u64 = 1200;

fn now_epoch() -> i64 {
    unsafe { libc::time(std::ptr::null_mut()) as i64 }
}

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
            epoch: now_epoch(),
            seen: false,
            ended: None,
            pulse: 0.0,
            redials: 0,
            ring_at: None,
            hushed: false,
            note: None,
            speech: None,
            spoken_by: None,
            others: Vec::new(),
            menu: None,
            vol_at: None,
            ssam_id: 0,
            answering: None,
            sim: None,
            picking: false,
        }
    }
    /// Dial on the default SIM, or ask first ("ask each time" with two SIMs:
    /// the choice page opens from `tick`).
    fn dial(&mut self, cx: &mut Cx, n: String) {
        let pref = cx.prefs.sim_call;
        if self.sim.is_none() && super::sims::must_ask(cx, pref) {
            self.picking = true;
            return;
        }
        let sim = *self.sim.get_or_insert_with(|| super::sims::default_sim(cx, pref));
        self.started = Instant::now();
        // Stop any running mic capture and pre-empt card apps holding PCM
        // before ATD opens the modem's voice path.
        #[cfg(feature = "apps")]
        super::recorder::stop_for_call();
        cx.dialling = true;
        cx.apps.call_start();
        cx.modem.send(Req::Fast(true));
        cx.modem.send(Req::DialOn(sim, n));
    }
    /// Answer the ringing call; a second press while it connects does not
    /// queue another ATA.
    fn answer(&mut self, cx: &mut Cx) {
        self.hush(cx);
        cx.vibrate(false);
        if self.answering.is_none() {
            self.answering = Some(Instant::now());
            cx.modem.send(Req::Answer);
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
        cx.dialling = false;
        self.hush(cx);
        if self.spoken_by.take().is_some() {
            crate::speech::stop();
        }
        if self.ended.is_some() {
            return;
        }
        let secs = self.connected_at.map_or(0, |t| t.elapsed().as_secs());
        log_one(cx, self.incoming, self.connected_at.is_some(), &self.num, self.epoch, secs);
        for t in std::mem::take(&mut self.others) {
            log_one(cx, t.incoming, t.connected.is_some(), &t.num, t.epoch, t.connected.map_or(0, |c| c.elapsed().as_secs()));
        }
        incall::on_end();
        cx.modem.send(Req::Fast(false));
        self.menu = None;
        self.ended = Some((Instant::now(), why.to_string()));
    }
    /// The call this screen is about: the active one, else dialling,
    /// ringing, held; a waiting call only when it is the only one.
    fn main_call<'a>(&self, calls: &'a [Call]) -> Option<&'a Call> {
        for want in [0u8, 2, 3, 4, 1, 5] {
            if let Some(c) = calls.iter().find(|c| c.stat == want) {
                return Some(c);
            }
        }
        None
    }
    /// A second call: waiting or held while another one is up.
    fn second<'a>(&self, calls: &'a [Call]) -> Option<&'a Call> {
        let m = self.main_call(calls)?;
        calls.iter().find(|c| c.idx != m.idx)
    }
    fn ringing(cx: &Cx) -> bool {
        cx.calls.len() == 1 && cx.calls.iter().any(|c| c.stat == 4 || c.stat == 5)
    }
    fn waiting(cx: &Cx) -> bool {
        cx.calls.len() > 1 && cx.calls.iter().any(|c| c.stat == 5 || c.stat == 4)
    }
    fn menu_items(&self, m: Menu, cx: &Cx) -> Vec<(String, Option<Op>)> {
        match m {
            Menu::Reply => incall::replies().into_iter().map(|r| (r, None)).collect(),
            Menu::More => {
                let held = cx.calls.iter().any(|c| c.stat == 1);
                let active = cx.calls.iter().any(|c| c.stat == 0);
                let mut v: Vec<(String, Option<Op>)> = Vec::new();
                if active && held {
                    v.push(("Swap calls".into(), Some(Op::Swap)));
                    v.push(("Merge calls".into(), Some(Op::Merge)));
                    v.push(("End the held call".into(), Some(Op::EndHeld)));
                } else if held {
                    v.push(("Resume".into(), Some(Op::Swap)));
                } else if active {
                    v.push(("Hold".into(), Some(Op::Swap)));
                }
                if cx.calls.iter().filter(|c| c.stat == 0).count() > 1 {
                    for c in cx.calls.iter().filter(|c| c.stat == 0) {
                        let who = cx.name_of(&c.num).unwrap_or_else(|| c.num.clone());
                        v.push((format!("End {who}"), Some(Op::EndOne(c.idx))));
                    }
                }
                v
            }
        }
    }
    fn menu_key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        let Some((m, sel)) = self.menu else { return Nav::Stay };
        let items = self.menu_items(m, cx);
        match e {
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => self.menu = Some((m, sel.saturating_sub(1))),
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => self.menu = Some((m, (sel + 1).min(items.len().saturating_sub(1)))),
            Ev::Press(Key::Digit(d)) if d >= 1 && (d as usize) <= items.len() => {
                self.menu = Some((m, d as usize - 1));
                return self.menu_key(Ev::Press(Key::Ok), cx);
            }
            Ev::Press(Key::Ok) | Ev::Press(Key::Call) => {
                self.menu = None;
                let Some((label, op)) = items.get(sel).cloned() else { return Nav::Stay };
                match m {
                    Menu::Reply => {
                        if self.num.is_empty() {
                            cx.say("No number to reply to");
                        } else {
                            cx.modem.send(Req::SmsSend(self.num.clone(), label));
                            cx.say("Message sent, call rejected");
                        }
                        cx.modem.send(Req::Hangup);
                        self.finish(cx, "rejected with a message");
                    }
                    Menu::More => {
                        if let Some(op) = op {
                            incall::chld(op);
                        }
                    }
                }
            }
            Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) => self.menu = None,
            Ev::Press(Key::End) => {
                self.menu = None;
                return self.key(e, cx);
            }
            _ => {}
        }
        Nav::Stay
    }
}

fn log_one(cx: &mut Cx, incoming: bool, connected: bool, num: &str, epoch: i64, secs: u64) {
    let dir = if !incoming {
        'o'
    } else if connected {
        'i'
    } else {
        'm'
    };
    super::calllog::log(cx, dir, num, epoch, secs);
    if dir == 'm' {
        let who = if num.is_empty() { "Private number".to_string() } else { cx.name_of(num).unwrap_or_else(|| num.to_string()) };
        cx.notifs.post(crate::notif::NKind::Missed, "Missed call", who, num.to_string());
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
        if self.menu.is_some() {
            return (String::new(), "Select".into(), "Back".into());
        }
        if Self::ringing(cx) {
            return ("Reject".into(), "Answer".into(), "Message".into());
        }
        if Self::waiting(cx) {
            return ("Reject".into(), "Answer".into(), "End+answer".into());
        }
        let s = incall::state();
        let up = cx.calls.iter().any(|c| c.stat == 0 || c.stat == 1);
        if !up {
            return (String::new(), "End".into(), String::new());
        }
        (if s.muted { "Unmute" } else { "Mute" }.into(), "End".into(), if s.speaker { "Handset" } else { "Speaker" }.into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if let (Some(n), false) = (&self.dial, self.sent) {
            self.sent = true;
            let n = n.clone();
            self.dial(cx, n);
        }
        if self.dial.is_none() {
            self.incoming = true;
        }
        if self.name.is_none() && !self.num.is_empty() {
            self.name = cx.name_of(&self.num);
        }
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        match e {
            Event::Done(id, true, txt) if *id == self.ssam_id => incall::answer(txt),
            // the answer failed (modem::Worker::answer): Answer works again at once
            Event::Done(0, false, _) => self.answering = None,
            _ => {}
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.ended.is_some() {
            return match e {
                Ev::Press(_) => Nav::Pop,
                _ => Nav::Stay,
            };
        }
        if self.menu.is_some() {
            return self.menu_key(e, cx);
        }
        let ringing = Self::ringing(cx);
        let waiting = Self::waiting(cx);
        let up = cx.calls.iter().any(|c| c.stat == 0 || c.stat == 1);
        match e {
            // ---- the only call is ringing
            Ev::Press(Key::Call) | Ev::Press(Key::Ok) if ringing => self.answer(cx),
            // "any key answers": digits, * and # too
            Ev::Press(Key::Digit(_) | Key::Star | Key::Hash | Key::Up | Key::Down) if ringing && cx.prefs.any_key => self.answer(cx),
            Ev::Press(Key::SoftL) if ringing => {
                cx.modem.send(Req::Hangup);
                self.finish(cx, "rejected");
            }
            Ev::Press(Key::SoftR) if ringing => {
                // silence, and offer the quick replies
                self.hushed = true;
                self.hush(cx);
                cx.vibrate(false);
                self.menu = Some((Menu::Reply, 0));
            }
            // ---- a second call is waiting
            Ev::Press(Key::Call) | Ev::Press(Key::Ok) if waiting => incall::chld(Op::Swap),
            Ev::Press(Key::SoftR) if waiting => incall::chld(Op::EndActive),
            Ev::Press(Key::SoftL) if waiting => incall::chld(Op::EndHeld),
            // ---- in the call
            Ev::Press(Key::End) | Ev::Press(Key::Ok) => {
                if cx.calls.len() > 1 {
                    // end this one; the held call comes back
                    incall::chld(Op::EndActive);
                } else {
                    cx.modem.send(Req::Hangup);
                    self.finish(cx, "ended");
                }
            }
            Ev::Press(Key::SoftL) if up => {
                let m = !incall::state().muted;
                incall::set_mute(m);
                cx.say(if m { "Microphone off" } else { "Microphone on" });
            }
            Ev::Press(Key::SoftL) => {
                cx.modem.send(Req::Hangup);
                self.finish(cx, "ended");
            }
            Ev::Press(Key::SoftR) if up => {
                let s = !incall::state().speaker;
                incall::set_speaker(s);
                cx.say(if s { "Loudspeaker" } else { "Earpiece" });
            }
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => {
                incall::volume_step(1);
                self.vol_at = Some(Instant::now());
            }
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => {
                incall::volume_step(-1);
                self.vol_at = Some(Instant::now());
            }
            Ev::Press(Key::Call) if up => {
                if !self.menu_items(Menu::More, cx).is_empty() {
                    self.menu = Some((Menu::More, 0));
                }
            }
            Ev::Press(k @ (Key::Digit(_) | Key::Star | Key::Hash)) => {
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
        // "ask each time": open the SIM choice, then dial on the SIM picked
        // (Back there cancels the call)
        if self.picking {
            if self.sim.is_none() {
                self.sim = Some(u8::MAX);
                return Nav::Push(super::sims::pick_page("Call with"));
            }
            self.picking = false;
            match super::sims::take_pick() {
                Some(s) => {
                    self.sim = Some(s);
                    if let Some(n) = self.dial.clone() {
                        self.dial(cx, n);
                    }
                }
                None => return Nav::Pop,
            }
        }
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
        let calls = cx.calls.clone();
        // the other calls: new ones tracked, gone ones logged
        let main_idx = self.main_call(&calls).map(|c| c.idx);
        for c in calls.iter().filter(|c| Some(c.idx) != main_idx) {
            match self.others.iter_mut().find(|t| t.idx == c.idx) {
                Some(t) => {
                    if c.stat == 0 && t.connected.is_none() {
                        t.connected = Some(Instant::now());
                    }
                }
                None if self.seen => {
                    self.others.push(Track { idx: c.idx, num: c.num.clone(), incoming: c.incoming, connected: (c.stat <= 1).then(Instant::now), epoch: now_epoch() });
                    if c.stat == 5 && !cx.prefs.silent {
                        // a short knock while talking
                        cx.snd.buzz(crate::app::VIB_HZ, 200);
                    }
                }
                None => {}
            }
        }
        // the main call changed (ours ended and a tracked one took over)
        if let Some(m) = self.main_call(&calls) {
            if self.seen && !self.num.is_empty() && !crate::apps::contacts::same(&m.num, &self.num) {
                if let Some(p) = self.others.iter().position(|t| t.idx == m.idx) {
                    let t = self.others.remove(p);
                    // the old main call: still there (held) or gone (logged)
                    match calls.iter().find(|c| c.idx != m.idx && crate::apps::contacts::same(&c.num, &self.num)) {
                        Some(old) => {
                            let oi = old.idx;
                            self.others.retain(|x| x.idx != oi);
                            self.others.push(Track { idx: old.idx, num: self.num.clone(), incoming: self.incoming, connected: self.connected_at, epoch: self.epoch });
                        }
                        None => {
                            let secs = self.connected_at.map_or(0, |t| t.elapsed().as_secs());
                            log_one(cx, self.incoming, self.connected_at.is_some(), &self.num.clone(), self.epoch, secs);
                        }
                    }
                    self.num = t.num;
                    self.name = cx.name_of(&self.num);
                    self.incoming = t.incoming;
                    self.connected_at = t.connected;
                    self.epoch = t.epoch;
                }
            }
        }
        let gone: Vec<usize> = self.others.iter().enumerate().filter(|(_, t)| !calls.iter().any(|c| c.idx == t.idx)).map(|(i, _)| i).collect();
        for i in gone.into_iter().rev() {
            let t = self.others.remove(i);
            log_one(cx, t.incoming, t.connected.is_some(), &t.num, t.epoch, t.connected.map_or(0, |c| c.elapsed().as_secs()));
        }
        let c = self.main_call(&calls).cloned();
        match c {
            Some(c) => {
                if !self.seen && !c.num.is_empty() && !crate::apps::contacts::same(&c.num, &self.num) && self.others.is_empty() {
                    self.num.clear();
                }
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
                    self.ssam_id = incall::on_connect();
                }
                if (c.stat != 4 && c.stat != 5) || self.answering.is_some_and(|t| t.elapsed().as_millis() > ANSWER_WAIT_MS) {
                    // connected, or the modem did not take it: Answer works again
                    // (the modem side says why, see modem::Worker::answer)
                    self.answering = None;
                }
                // ring while it rings (the tone plays once; start it again after a pause)
                if c.stat == 4 && !self.hushed && self.answering.is_none() && !cx.prefs.silent {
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
                if c.stat == 4 && cx.prefs.vib_ring && !cx.prefs.silent && !self.hushed && self.answering.is_none() {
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
                        self.dial(cx, n);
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
        let c = self.main_call(&cx.calls);
        let ringing = self.ended.is_none() && Self::ringing(cx);
        let (state, col) = match (&self.ended, c.map(|c| c.stat)) {
            (Some((_, why)), _) => (why.clone(), t.dim),
            (_, Some(0)) => (super::dur(self.connected_at.map_or(0, |t| t.elapsed().as_secs())), t.ok),
            (_, Some(1)) => ("on hold".into(), t.warn),
            (_, Some(2)) => ("calling\u{2026}".into(), t.accent),
            (_, Some(3)) => ("ringing\u{2026}".into(), t.accent),
            (_, Some(4)) | (_, Some(5)) => (if self.answering.is_some() { "answering\u{2026}" } else { "incoming call" }.into(), t.accent),
            _ => ("connecting\u{2026}".into(), t.dim),
        };
        // two SIMs in use: which one, in the state pill
        let tag = super::sims::tag(cx, c.map(|c| c.sim).or(self.sim.filter(|&s| s < 2)).unwrap_or(0));
        let state = if tag.is_empty() || self.ended.is_some() { state } else { format!("{state} \u{b7} {tag}") };
        // a known caller as a big avatar, else the mascot; soft rings go out
        // while it is not connected
        let (mx, my, ms) = (W / 2, 50, 72);
        let live = self.ended.is_none() && c.is_some_and(|c| c.stat != 0);
        if live && !ui::calm() {
            for k in 0..3 {
                let p = ((self.pulse / 1.6) + k as f64 / 3.0) % 1.0;
                let r = 34 + (p * 30.0) as i32;
                let a = ((1.0 - p) * 170.0) as u32;
                g.rr_ring(mx - r, my - r, 2 * r, 2 * r, r, 1.5, mix(if c.is_some_and(|c| c.stat >= 4) { t.ok } else { t.accent }, t.ground, a));
            }
        }
        match &self.name {
            Some(n) => {
                // the contact's initial, big, in the accent on a card disc
                g.disc(mx, my, 31, t.edge);
                g.disc(mx, my, 30, t.panel);
                match n.chars().find(|c| c.is_alphabetic()) {
                    Some(c) => {
                        g.tx_center(&SB28, mx, my + 10, &c.to_uppercase().collect::<String>(), t.accent);
                    }
                    None => ui::avatar(g, t, mx - 30, my - 30, 60, n),
                }
            }
            None => cx.mascot.draw(g, t, mx - ms / 2, my - ms / 2, ms as u32, true, ui::calm()),
        }

        let who = self.name.clone().unwrap_or_else(|| if self.num.is_empty() { "Private number".into() } else { self.num.clone() });
        g.tx_fit(&SB20, (W - crate::gfx::tw(&SB20, &who).min(W - 20)) / 2, 118, &who, W - 20, t.ink);
        let mut y = 136;
        if self.name.is_some() {
            g.tx_center(&R13, W / 2, y, &self.num, t.dim);
            y += 8;
        }
        // the state as a pill
        let sw = crate::gfx::tw(&M11, &state) + 28;
        ui::surface(g, t, (W - sw) / 2, y + 2, sw, 19, 9);
        g.disc((W - sw) / 2 + 11, y + 11, 3, col);
        g.tx(&M11, (W - sw) / 2 + 19, y + 15, &state, t.dim);

        if let Some(n) = &self.note {
            // what the call says, in the mascot's bubble
            let lines = ui::wrap_px(&R13, n, W - 40);
            let h = (lines.len().min(6) as i32) * 16 + 14;
            let by = y + 30;
            g.rr(12, by, W - 24, h, ui::R_CARD, t.card, 255);
            for i in 0..6 {
                g.fill(W / 2 - 6 + i, by - 6 + i, 12 - 2 * i, 1, t.card);
            }
            for (i, l) in lines.iter().take(6).enumerate() {
                g.tx(&R13, 22, by + 18 + i as i32 * 16, l, t.ink);
            }
            return;
        }
        if self.ended.is_some() {
            return;
        }
        let up = cx.calls.iter().any(|c| c.stat == 0 || c.stat == 1);
        if up {
            // speaker, mute and volume as chips
            let s = incall::state();
            let chips: [(&str, bool); 3] = [(if s.speaker { "Speaker" } else { "Earpiece" }, s.speaker), (if s.muted { "Muted" } else { "Mic on" }, s.muted), ("", false)];
            let vol = format!("Vol {}", s.vol);
            let ws: Vec<i32> = chips.iter().map(|(l, _)| if l.is_empty() { crate::gfx::tw(&M11, &vol) + 18 } else { crate::gfx::tw(&M11, l) + 18 }).collect();
            let total: i32 = ws.iter().sum::<i32>() + 12;
            let mut x = (W - total) / 2;
            for (i, (l, on)) in chips.iter().enumerate() {
                let label = if l.is_empty() { vol.as_str() } else { l };
                let bg = if *on { mix(if i == 1 { t.danger } else { t.accent }, t.ground, 70) } else { t.panel };
                g.rr(x, y + 28, ws[i], 18, 9, bg, 255);
                g.tx_center(&M11, x + ws[i] / 2, y + 41, label, if *on { t.ink } else { t.dim });
                x += ws[i] + 6;
            }
            if self.vol_at.is_some_and(|t| t.elapsed().as_millis() < 1500) {
                ui::gauge(g, t, 40, y + 52, W - 80, 4, s.vol as f64 / incall::VOL_MAX as f64, t.accent);
            }
        } else {
            // the line, as one quiet chip
            let line = format!("{} {}  \u{b7}  {}", cx.st.oper, cx.st.radio(), cx.st.dbm().map_or("?".into(), |d| format!("{d} dBm")));
            let lw = (crate::gfx::tw(&M11, &line) + 20).min(W - 24);
            g.rr((W - lw) / 2, y + 28, lw, 18, 9, t.panel, 255);
            g.tx_fit(&M11, (W - lw) / 2 + 10, y + 41, &line, lw - 20, t.dim);
        }

        // a second call: waiting or held, as a card
        if let Some(o) = self.second(&cx.calls) {
            let name = cx.name_of(&o.num).unwrap_or_else(|| if o.num.is_empty() { "Private number".into() } else { o.num.clone() });
            let what = match o.stat {
                1 => "on hold",
                4 | 5 => "waiting",
                0 => "in the call",
                _ => "calling",
            };
            let cy = y + 60;
            ui::surface(g, t, ui::GUTTER, cy, W - 2 * ui::GUTTER, 34, ui::R_CARD);
            ui::avatar(g, t, ui::GUTTER + 6, cy + 5, 24, &name);
            g.tx_fit(&M13, ui::GUTTER + 38, cy + 16, &name, W - 2 * ui::GUTTER - 48, t.ink);
            let hint = if o.stat >= 4 { "OK: answer, hold this one" } else { "green: swap, merge" };
            g.tx_fit(&R11, ui::GUTTER + 38, cy + 29, &format!("{what} \u{b7} {hint}"), W - 2 * ui::GUTTER - 48, t.dim);
        }

        let by = BODY_H - 46;
        let (bx, bw) = (ui::GUTTER, (W - 2 * ui::GUTTER - 8) / 2);
        if ringing {
            let shake = if ui::calm() { 0 } else { ((self.pulse * 20.0).sin() * 2.0) as i32 };
            ui::key_button(g, bx, by - 20, bw, 44, mix(t.danger, t.ground, 40), "Decline", t.danger, "red key", t.dim);
            ui::key_button(g, bx + bw + 8 + shake, by - 20, bw, 44, t.ok, "Answer", ui::ink_on(t.ok), "green key or OK", ui::ink_on(t.ok));
        } else if self.second(&cx.calls).is_none() {
            let hint = if up { "\u{2191}\u{2193} volume \u{b7} green: hold \u{b7} 0-9 tones" } else { "0-9 send tones" };
            if !self.vol_at.is_some_and(|t| t.elapsed().as_millis() < 1500) {
                g.tx_center(&R11, W / 2, by - 34, hint, t.dim);
            }
            ui::key_button(g, bx, by - 20, W - 2 * ui::GUTTER, 44, mix(t.danger, t.ground, 40), "End call", t.danger, "red key", t.dim);
        }

        // the open menu over everything
        if let Some((m, sel)) = self.menu {
            let items = self.menu_items(m, cx);
            let title = if m == Menu::Reply { "reject with a message" } else { "call" };
            let h = 26 + items.len() as i32 * 24;
            let py = BODY_H - h - 6;
            ui::scrim(g, t);
            ui::raised(g, t, ui::GUTTER, py, W - 2 * ui::GUTTER, h);
            ui::section(g, t, ui::GUTTER, py + 14, title);
            for (i, (l, _)) in items.iter().enumerate() {
                let ry = py + 20 + i as i32 * 24;
                if i == sel {
                    ui::focus_row(g, t, ui::GUTTER + 3, ry, W - 2 * ui::GUTTER - 6, 22);
                }
                g.tx(&M11, ui::CX0, ry + 15, &format!("{}", i + 1), t.dim);
                g.tx_fit(&R13, ui::CX0 + 14, ry + 15, l, W - 2 * ui::CX0 - 14, if i == sel { t.ink } else { t.dim });
            }
        }
    }
}
