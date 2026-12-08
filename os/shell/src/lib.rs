//! The WeaverOS phone shell.
//!
//! `Shell` owns a stack of screens and turns keys and time into frames.
//! It knows nothing about the hardware: everything it needs comes through
//! [`Platform`], so the desktop simulator, the RAM build and the MOCOR
//! build all run this same code.
//!
//! Frames are cheap to draw (well under a millisecond on the phone) but
//! expensive to send to the panel, so `frame` reports whether anything
//! changed and the host only refreshes the LCD when it did.

#![no_std]

extern crate alloc;

pub mod file;
pub mod motion;
pub mod platform;
pub mod prefs;
pub mod script;
pub mod screens;
pub mod sound;
pub mod ui;

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use wp_living::{palette as P, text, Framebuffer, H, W};

use motion::{Anim, Policy};
use sound::{Sound, SoundKind};
use ui::Ctx;

pub use platform::*;

/// Keypad backlight while the screen is on (of 15).
pub const KEY_LIGHT: u8 = 8;

/// State that outlives any one screen.
pub struct Sys {
    pub prefs: prefs::Prefs,
    /// Set by screens after changing `prefs`; the shell saves and applies.
    pub prefs_dirty: bool,
    /// Set by screens to ask the shell for a short message.
    pub toast: Option<String>,
    pub files: screens::files::FileState,
    /// Battery saver was switched on automatically (off again on charge).
    auto_saver: bool,
    /// Set by the Power page; the shell saves settings, then asks the host.
    pub power_request: Option<PowerRequest>,
}

/// Hosts with a text terminal (the Linux build) call this once at start;
/// the Power page then offers it, and picking it calls
/// [`Platform::open_terminal`].
pub fn set_has_terminal(on: bool) {
    HAS_TERMINAL.store(on, core::sync::atomic::Ordering::Relaxed);
}

pub(crate) static HAS_TERMINAL: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PowerRequest {
    Off,
    Restart,
    /// Leave the interface for a text terminal (Linux build only).
    Terminal,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Alarm {
    pub hour: u8,
    pub minute: u8,
    pub on: bool,
}

impl Sys {
    pub fn policy(&self) -> Policy {
        if self.prefs.saver || self.prefs.reduce_motion {
            Policy::Saver
        } else {
            Policy::Full
        }
    }

    /// Mark settings changed: saved and applied after this key.
    pub fn changed(&mut self) {
        self.prefs_dirty = true;
    }

    pub fn brightness(&self) -> u8 {
        if self.prefs.saver {
            self.prefs.brightness.min(40)
        } else {
            self.prefs.brightness
        }
    }

    pub fn say(&mut self, s: &str) {
        self.toast = Some(String::from(s));
    }
}

/// What a screen wants after a key.
pub enum Nav {
    Stay,
    Push(Box<dyn Screen>),
    /// Replace the top screen (no back step).
    Replace(Box<dyn Screen>),
    Pop,
    Home,
}

pub trait Screen {
    /// Handle a key. `SoftR` is Back unless the screen uses it.
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav;
    /// Draw the body (between the status bar and the softkeys). Returns
    /// true while it is animating and wants another frame soon.
    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool;
    fn softkeys(&self) -> (&str, &str, &str) {
        ("", "", "Back")
    }
    /// Full-screen screens draw their own status bar and softkeys.
    fn fullscreen(&self) -> bool {
        false
    }
    /// The SIM PIN screen (so a repeated request does not stack a second).
    fn is_sim_pin(&self) -> bool {
        false
    }
    /// The lock screen (so waking does not stack a second one).
    fn is_lock(&self) -> bool {
        false
    }
    /// Only Home and the lock screen reserve hold-0 for the flashlight.
    fn torch_shortcut(&self) -> bool { false }
    /// Keep the screen on while this is showing (ringing, calls).
    fn keeps_awake(&self) -> bool {
        false
    }
    /// A key held down for a while (once per press; arrows repeat
    /// instead). Text fields type the digit; see `TextInput::long`.
    fn long(&mut self, _k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        Nav::Stay
    }
    /// The screen uses the green Call key itself (dialing). Otherwise
    /// Call opens the call history from anywhere.
    fn uses_call(&self) -> bool {
        false
    }
    /// Called every frame with the platform, e.g. to poll data.
    fn tick(&mut self, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) {}
    /// Checked after `tick`: the screen wants to close itself (an app
    /// that called exit() from its timer).
    fn wants_close(&self) -> bool {
        false
    }
    /// The screen handles the red key itself (calls, a ringing alarm).
    /// Everywhere else red goes home.
    fn owns_end(&self) -> bool {
        false
    }
    /// Called once when the screen is removed (back, home or replace),
    /// e.g. to switch hardware such as the FM radio off.
    fn leave(&mut self, _p: &mut dyn Platform) {}
}

/// The living-cell dissolve between two screens.
struct Transition {
    from: Box<[u16]>,
    p: Anim,
    /// Push grows from the focus point; pop collapses from the edges.
    forward: bool,
}

pub struct Shell {
    stack: Vec<Box<dyn Screen>>,
    pub sys: Sys,
    boot: Option<screens::boot::Boot>,
    trans: Option<Transition>,
    toast: Option<(String, u32)>,
    toast_y: Anim,
    last: Box<[u16]>,
    last_alarm_min: u16,
    started: bool,
    last_input_ms: u32,
    asleep: bool,
    /// The key being held: (key, down at, next repeat/long at, long done).
    held: Option<(Key, u32, u32, bool)>,
    pending_zero: bool,
    zero_released: bool,
    /// App mode: one screen on its own (see `open_only`), no lock screen.
    app_only: bool,
}

/// Hold this long for a long press; arrows then repeat at `REPEAT_MS`.
const LONG_MS: u32 = 550;
const REPEAT_MS: u32 = 90;

/// What the host should do after a frame.
pub struct Frame {
    /// The framebuffer differs from the last frame: refresh the LCD.
    pub changed: bool,
    /// First and last changed rows (for partial LCD updates).
    pub rows: (u16, u16),
    /// Something is moving: call `frame` again at the frame rate. When
    /// false the host can sleep until a key or the next second.
    pub animating: bool,
}

impl Default for Shell {
    fn default() -> Self {
        Self::new()
    }
}

impl Shell {
    pub fn new() -> Self {
        Self::new_with_last(vec![0u16; W * H].into_boxed_slice())
    }

    /// Like [`new`], but with no back-buffer: WeaverOS renders straight into
    /// the LCD buffer (see `Framebuffer::from_leaked`) on a device too tight
    /// on memory for a second 150 KB buffer. With an empty `last`, frame
    /// diffing and screen transitions are skipped and every frame is reported
    /// fully changed.
    pub fn new_minimal() -> Self {
        Self::new_with_last(Vec::new().into_boxed_slice())
    }

    fn new_with_last(last: Box<[u16]>) -> Self {
        Shell {
            stack: vec![Box::new(screens::home::Home::new()) as Box<dyn Screen>],
            sys: Sys { prefs: prefs::Prefs::default(), prefs_dirty: false, toast: None, auto_saver: false, power_request: None, files: screens::files::FileState::default() },
            boot: Some(screens::boot::Boot::new()),
            trans: None,
            toast: None,
            toast_y: Anim::snappy(0.0),
            last,
            last_alarm_min: u16::MAX,
            started: false,
            last_input_ms: 0,
            asleep: false,
            held: None,
            pending_zero: false,
            zero_released: false,
            app_only: false,
        }
    }

    /// App mode, for a host that runs one screen by itself (the Linux
    /// terminal interface starts one wapp this way): no boot animation and no
    /// lock screen. The screen is over when `depth()` is back to 1.
    pub fn open_only(&mut self, s: Box<dyn Screen>) {
        self.boot = None;
        self.app_only = true;
        self.stack.push(s);
    }

    /// Screens on the stack (1 = only Home).
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    fn sleep(&mut self, p: &mut dyn Platform) {
        p.stop_sound();
        p.vibrate(0);
        self.asleep = true;
        p.set_brightness(0);
        p.set_key_light(0);
    }

    fn wake(&mut self, p: &mut dyn Platform, now: u32) {
        self.asleep = false;
        self.last_input_ms = now;
        p.set_brightness(self.sys.brightness());
        p.set_key_light(KEY_LIGHT);
        let locked_already = self.stack.last().is_some_and(|s| s.is_lock());
        if (self.sys.prefs.auto_keylock || self.sys.prefs.phone_lock) && !locked_already {
            self.stack.push(Box::new(screens::lock::Lock::new()));
        }
    }

    fn persist(&mut self, p: &mut dyn Platform) {
        if self.sys.prefs_dirty {
            self.sys.prefs_dirty = false;
            p.save_prefs(self.sys.prefs.to_text().as_bytes());
            p.apply_prefs(&self.sys.prefs);
            p.set_brightness(self.sys.brightness());
        }
        if let Some(r) = self.sys.power_request.take() {
            p.save_prefs(self.sys.prefs.to_text().as_bytes());
            let ok = match r {
                PowerRequest::Off => p.power_off(),
                PowerRequest::Restart => p.restart(),
                PowerRequest::Terminal => p.open_terminal(),
            };
            if !ok {
                self.sys.say(if r == PowerRequest::Terminal {
                    "Not in this build: there is no terminal here."
                } else {
                    "Not in this build: power off and restart need the stock kernel."
                });
            }
        }
    }

    /// Frames per second the host should aim for while animating.
    pub fn fps(&self) -> u32 {
        if self.sys.prefs.saver {
            15
        } else {
            30
        }
    }

    /// The SIM wants its PIN (or PUK). A second request while the screen is
    /// up means the last code was wrong.
    pub fn sim_pin_needed(&mut self, puk: bool, p: &mut dyn Platform, now: u32) {
        if self.asleep {
            self.wake(p, now);
        }
        let wrong = self.stack.last().is_some_and(|s| s.is_sim_pin());
        if wrong {
            self.stack.pop();
        }
        self.apply(Nav::Push(Box::new(screens::simpin::SimPin::new(puk, wrong))), p);
    }

    /// The SIM is ready: close the PIN screen if it is still up.
    pub fn sim_ready(&mut self, p: &mut dyn Platform) {
        if self.stack.last().is_some_and(|s| s.is_sim_pin()) {
            self.apply(Nav::Pop, p);
            self.sys.say("SIM ready.");
        }
    }

    /// A text message arrived: wake the screen and say who it is from.
    pub fn sms_arrived(&mut self, from: &str, p: &mut dyn Platform, now: u32) {
        if self.asleep {
            self.wake(p, now);
        }
        if self.sys.prefs.vibrate_on_ring {
            p.vibrate(400);
        }
        let mut s = String::from("New message from ");
        s.push_str(from);
        self.sys.say(&s);
    }

    /// Present an incoming call screen on top of the current UI.
    pub fn show_incoming_call(&mut self, number: String, name: Option<String>, p: &mut dyn Platform) {
        self.asleep = false;
        self.apply(Nav::Push(Box::new(screens::incall::IncomingCall::new(number, name))), p);
    }

    pub fn key(&mut self, k: Key, p: &mut dyn Platform, now: u32) {
        if let Some(b) = &mut self.boot {
            if b.skip(now) {
                return;
            }
        }
        if self.asleep {
            // The first key only wakes the screen.
            self.wake(p, now);
            return;
        }
        // Reserve hold-0 on Home/Lock. Deliver a short zero on release, so
        // using the flashlight never also opens the dialer or types zero.
        self.flush_zero(p, now);
        self.held = Some((k, now, now + LONG_MS, false));
        // One click per physical press, never on autorepeat or wake.
        // Lock/PIN and alarm screens stay quiet.
        if !self.stack.last().is_some_and(|s| s.is_lock() || s.keeps_awake()) {
            let tone = match k {
                Key::Digit(d) => d,
                _ => 0,
            };
            if let Some(s) = Sound::for_prefs(SoundKind::Keypad, tone, &self.sys.prefs) {
                p.play_sound(s);
            }
        }
        if k == Key::Digit(0) && self.stack.last().is_some_and(|s| s.torch_shortcut()) {
            self.pending_zero = true;
            self.last_input_ms = now;
        } else { self.dispatch(k, p, now); }
    }

    /// The key went up (hosts that can tell; others never get long press).
    pub fn key_up(&mut self, k: Key) {
        if self.held.is_some_and(|h| h.0 == k) {
            if k == Key::Digit(0) && self.pending_zero { self.zero_released = true; }
            self.held = None;
        }
    }

    fn flush_zero(&mut self, p: &mut dyn Platform, now: u32) {
        if self.pending_zero {
            self.pending_zero = false;
            self.zero_released = false;
            self.dispatch(Key::Digit(0), p, now);
        }
    }

    fn check_hold(&mut self, p: &mut dyn Platform, now: u32) {
        let Some((k, _down, at, done)) = self.held else { return };
        if (now.wrapping_sub(at) as i32) < 0 {
            return;
        }
        if matches!(k, Key::Up | Key::Down | Key::Left | Key::Right) {
            self.held = Some((k, _down, now + REPEAT_MS, false));
            self.dispatch(k, p, now);
        } else if !done {
            self.held = Some((k, _down, at, true));
            self.last_input_ms = now;
            if k == Key::Digit(0) && self.pending_zero {
                self.pending_zero = false;
                self.zero_released = false;
                let message = match p.flashlight() {
                    Some(on) if p.set_flashlight(!on) => if on { "Flashlight off" } else { "Flashlight on" },
                    Some(_) => "Flashlight control failed.",
                    None => "Flashlight is not available in this build.",
                };
                self.sys.say(message);
                return;
            }
            // Holding the red key opens the power options, like on any
            // keypad phone (not on the lock screen, calls or a ringing alarm).
            if k == Key::End && !self.stack.last().is_some_and(|s| s.is_lock() || s.owns_end()) {
                self.apply(Nav::Push(Box::new(screens::settings::power())), p);
                return;
            }
            if let Some(top) = self.stack.last_mut() {
                let nav = top.long(k, &mut self.sys, p, now);
                self.apply(nav, p);
                self.persist(p);
            }
        }
    }

    fn dispatch(&mut self, k: Key, p: &mut dyn Platform, now: u32) {
        self.last_input_ms = now;
        // The red and green keys mean the same thing everywhere, like on
        // every keypad phone: red goes home (and off, from home), green
        // opens the calls. The lock screen, calls and a ringing alarm
        // keep both for themselves.
        let (special, uses_call) =
            self.stack.last().map_or((false, false), |s| (s.is_lock() || s.owns_end(), s.uses_call()));
        if !special {
            if k == Key::End {
                if self.stack.len() > 1 {
                    self.apply(Nav::Home, p);
                } else {
                    self.sleep(p);
                }
                self.persist(p);
                return;
            }
            if k == Key::Call && !uses_call {
                self.apply(Nav::Push(Box::new(screens::calls::Calls::new())), p);
                return;
            }
        }
        let nav = match self.stack.last_mut() {
            Some(top) => top.key(k, &mut self.sys, p, now),
            None => Nav::Home,
        };
        self.apply(nav, p);
        self.persist(p);
    }

    fn begin_transition(&mut self, forward: bool) {
        // No back-buffer (new_minimal): skip the cross-fade, navigate instantly.
        if self.last.is_empty() {
            return;
        }
        let mut p = Anim::new(0.0, 0.42, 0.0);
        p.to(1.0);
        self.trans = Some(Transition { from: self.last.clone(), p, forward });
    }

    fn apply(&mut self, nav: Nav, p: &mut dyn Platform) {
        if !matches!(&nav, Nav::Stay) {
            p.stop_sound();
            p.close_media();
        }
        match nav {
            Nav::Stay => {}
            Nav::Push(s) => {
                self.stack.push(s);
                self.begin_transition(true);
            }
            Nav::Replace(s) => {
                if let Some(mut old) = self.stack.pop() {
                    old.leave(p);
                }
                self.stack.push(s);
                self.begin_transition(true);
            }
            Nav::Pop => {
                if self.stack.len() > 1 {
                    if let Some(mut old) = self.stack.pop() {
                        old.leave(p);
                    }
                    self.begin_transition(false);
                }
            }
            Nav::Home => {
                if self.stack.len() > 1 {
                    while self.stack.len() > 1 {
                        if let Some(mut old) = self.stack.pop() {
                            old.leave(p);
                        }
                    }
                    self.begin_transition(false);
                }
            }
        }
    }

    fn check_alarms(&mut self, p: &mut dyn Platform, now: u32) {
        let w = p.wall();
        let m = w.hour as u16 * 60 + w.minute as u16;
        if m == self.last_alarm_min {
            return;
        }
        self.last_alarm_min = m;
        let ring = self.sys.prefs.alarms.iter().any(|a| a.on && a.hour == w.hour && a.minute == w.minute);
        if ring {
            if self.asleep {
                // Wake the normal way so the keylock / PIN screen sits
                // under the alarm: stopping the alarm must not unlock.
                self.wake(p, now);
            }
            self.last_input_ms = now;
            self.apply(Nav::Push(Box::new(screens::clock::Ringing::new(w.hour, w.minute))), p);
            if let Some(s) = Sound::for_prefs(SoundKind::Alarm, self.sys.prefs.ringtone, &self.sys.prefs) {
                if !p.play_sound(s) {
                    self.sys.say("Alarm audio is not available in this build.");
                }
            }
        }
    }

    pub fn frame(&mut self, now: u32, fb: &mut Framebuffer, p: &mut dyn Platform) -> Frame {
        if self.zero_released { self.flush_zero(p, now); }
        if !self.started {
            self.started = true;
            if let Some(b) = p.load_prefs() {
                if let Ok(t) = core::str::from_utf8(&b) {
                    self.sys.prefs = prefs::Prefs::from_text(t);
                }
            }
            p.apply_prefs(&self.sys.prefs);
            p.set_brightness(self.sys.brightness());
            self.last_input_ms = now;
            if self.sys.prefs.phone_lock && !self.app_only {
                self.stack.push(Box::new(screens::lock::Lock::new()));
            }
        }
        let battery = p.battery();
        // Automatic battery saver.
        let pr = &mut self.sys.prefs;
        if let Some(pct) = battery.pct {
            if !battery.charging && !pr.saver && pr.auto_saver_pct > 0 && pct <= pr.auto_saver_pct {
                pr.saver = true;
                self.sys.auto_saver = true;
                self.sys.prefs_dirty = true;
                self.sys.toast = Some(String::from("Battery low: saver turned on."));
            }
        }
        if battery.charging && self.sys.auto_saver {
            self.sys.auto_saver = false;
            self.sys.prefs.saver = false;
            self.sys.prefs_dirty = true;
        }
        self.persist(p);

        // Screen timeout. Never while booting, ringing or charging on Home.
        let ringing = self.stack.last().is_some_and(|s| s.keeps_awake());
        let t = self.sys.prefs.screen_timeout_s as u32 * 1000;
        if !self.asleep && self.boot.is_none() && t > 0 && !ringing && now.wrapping_sub(self.last_input_ms) > t {
            self.sleep(p);
        }
        if self.asleep {
            self.check_alarms(p, now);
            if !self.asleep {
                // An alarm woke us; draw normally below.
            } else {
                return Frame { changed: false, rows: (0, 0), animating: false };
            }
        }

        text::set_size(self.sys.prefs.text_size as usize);
        P::set_theme(self.sys.prefs.theme as usize);
        let cx = Ctx {
            now,
            policy: self.sys.policy(),
            wall: p.wall(),
            battery,
            signal: if self.sys.prefs.airplane { None } else { p.signal() },
            usb: p.usb_mode(),
            clock_24h: self.sys.prefs.clock_24h,
            date_format: self.sys.prefs.date_format,
            show_pct: self.sys.prefs.show_battery_pct,
            airplane: self.sys.prefs.airplane,
        };
        let mut animating = false;

        if let Some(b) = &mut self.boot {
            animating = b.draw(fb, &cx);
            if b.done(now) {
                self.boot = None;
                self.begin_transition(true);
            }
        }

        if self.boot.is_none() {
            self.check_hold(p, now);
            self.check_alarms(p, now);
            if self.stack.last().is_some_and(|t| t.wants_close()) && self.stack.len() > 1 {
                self.apply(Nav::Pop, p);
            }
            if let Some(top) = self.stack.last_mut() {
                top.tick(&mut self.sys, p, now);
                let full = top.fullscreen();
                if !full {
                    fb.rect(0, ui::BODY_Y, W as i32, ui::BODY_H, P::BG);
                }
                animating |= top.draw(fb, &cx, &self.sys);
                if !full {
                    ui::status_bar(fb, &cx, self.sys.prefs.saver);
                    let (l, c, r) = top.softkeys();
                    ui::softkeys(fb, l, c, r);
                }
            }
            animating |= self.draw_transition(fb, &cx);
            animating |= self.draw_toast(fb, &cx);
        }

        // No back-buffer (new_minimal): no diff state, so report the whole
        // screen changed every frame and let the caller flush all of it.
        if self.last.is_empty() {
            return Frame { changed: true, rows: (0, (H - 1) as u16), animating };
        }

        // Diff against the previous frame so the host can skip the LCD.
        let mut first = usize::MAX;
        let mut lastr = 0usize;
        for y in 0..H {
            let a = &fb.px[y * W..(y + 1) * W];
            let b = &self.last[y * W..(y + 1) * W];
            if a != b {
                if first == usize::MAX {
                    first = y;
                }
                lastr = y;
            }
        }
        let changed = first != usize::MAX;
        if changed {
            self.last[first * W..(lastr + 1) * W].copy_from_slice(&fb.px[first * W..(lastr + 1) * W]);
        }
        Frame { changed, rows: if changed { (first as u16, lastr as u16) } else { (0, 0) }, animating }
    }

    fn draw_transition(&mut self, fb: &mut Framebuffer, cx: &Ctx) -> bool {
        let Some(t) = &mut self.trans else { return false };
        let p = t.p.at(cx.now, cx.policy);
        if p >= 0.999 || cx.policy == Policy::Saver && p > 0.6 {
            self.trans = None;
            return true;
        }
        // Glowgrid page transition: an ordered-dither dissolve in 8 hard
        // steps, on 3 px blocks so it reads as pixels, not a fade. Back
        // navigation runs the dither in the opposite order.
        let k = ((p * 8.0) as u32).min(8) * 2;
        const B: usize = 3;
        for y in 0..H {
            let by = (y / B) & 3;
            let row = y * W;
            for bx in 0..W.div_ceil(B) {
                let th = P::BAYER[by][bx & 3] as u32;
                let th = if t.forward { th } else { 15 - th };
                if th >= k {
                    let o = row + bx * B;
                    let e = (o + B).min(row + W);
                    fb.px[o..e].copy_from_slice(&t.from[o..e]);
                }
            }
        }
        true
    }

    fn draw_toast(&mut self, fb: &mut Framebuffer, cx: &Ctx) -> bool {
        if let Some(s) = self.sys.toast.take() {
            self.toast = Some((s, cx.now));
            self.toast_y.to(1.0);
        }
        let Some((msg, t0)) = &self.toast else { return false };
        if cx.now.wrapping_sub(*t0) > 2200 {
            self.toast_y.to(0.0);
        }
        let v = self.toast_y.at(cx.now, cx.policy);
        if v < 0.01 && self.toast_y.target() == 0.0 {
            self.toast = None;
            return false;
        }
        let lines = text::wrap(None, 26, 0, ((W as i32 - 44) / text::adv()) as usize, msg, 0, 4, P::INK).min(4) as i32;
        let h = lines * text::line() + 12;
        let y = H as i32 - ui::SOFT_H - (v * (h + 8) as f32) as i32;
        // A raised Glowgrid card: hard black shadow, pixel corners, accent
        // marker.
        ui::panel(fb, 10, y, W as i32 - 24, h, ui::RAISED, 3);
        ui::marker(fb, 16, y + 6 + text::line() / 2 - 3, P::accent());
        text::wrap(Some(fb), 26, y + 6, ((W as i32 - 44) / text::adv()) as usize, msg, 0, 4, P::INK);
        true
    }

    /// For hosts: the USB mode the user picked, so they can apply it.
    pub fn usb_mode(p: &dyn Platform) -> UsbMode {
        p.usb_mode()
    }
}
