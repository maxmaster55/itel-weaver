//! Agent: ask a Claude cloud agent for a new phone app, typed in multi-tap
//! or spoken. The request goes over the phone's own data connection, either
//! to a Claude Code routine's API trigger or as a GitHub issue in the
//! owner's repo (which starts the agent there). The agent builds the app
//! from the template (os/linux/wapps/src/template) and pushes it with a
//! short status to the branch `claude/phone-agent-<id>`; the phone follows
//! that branch, fetches the .wasm into the apps folder and lists it to open.
//!
//! This screen is the compose card and the list of chats. The chats and
//! the network work live in [`store`] for the whole run of wtui (sending,
//! retrying with backoff, following replies, closing a deleted chat's
//! issue); one chat opens in [`chat`]. Setup lives in <data>/agent.conf
//! (never in the image); see docs/phone-agent.md.

use super::{arrow, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{mix, Canvas, Rgb, W};
use crate::input::{Ev, Key};
use crate::t9::Mode;
use crate::theme::Theme;
use crate::ui::{self, List, BODY_H};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use crate::motion::{tok, Anim};

mod chat;
pub(crate) mod fail;
mod ideas;
pub mod link;
mod remote;
pub mod store;
pub mod voice;

pub use remote::Conf;
use store::{Event, Req, St};

const MAX: usize = 400;
/// A chat row's height.
const RH: i32 = 40;

/// Where delivered apps go: the card's apps folder (the Apps screen and
/// devlink use it too).
pub fn apps_dir(cx: &Cx) -> PathBuf {
    apps_dir_for(&cx.data, cx.host)
}
pub fn apps_dir_for(data: &Path, host: bool) -> PathBuf {
    if host {
        data.join("apps")
    } else {
        PathBuf::from(super::wapps::DIRS[1])
    }
}

/// The Agent app's background work (apps::card): start the store once, try
/// waiting sends as soon as data is back, and while requests wait on the
/// cloud agent keep the process ("Agent is working"); with the Agent not on
/// screen its replies come as notifications.
pub fn background(cx: &mut Cx, shown: bool) -> Option<super::card::Bg> {
    start(cx);
    if !shown {
        for e in store::events() {
            let (title, body) = match e {
                Event::Sent => continue,
                Event::Ready(app) => ("Agent: app ready".to_string(), format!("{app} is in Apps")),
                Event::Command(cmd) => ("Agent: command ready".to_string(), format!("{cmd} (Terminal > Quick)")),
                Event::Failed(why) => ("Agent: not done".to_string(), why),
                Event::Declined(msg) => ("Agent can't build it".to_string(), msg),
            };
            cx.notifs.post(crate::notif::NKind::Info, title, body, "");
        }
    }
    store::active().then(|| super::card::Bg { label: "Agent is working".into(), playing: None })
}

/// The store, for the Terminal's "ask the agent" (no background work).
pub fn terminal(cx: &mut Cx, _shown: bool) -> Option<super::card::Bg> {
    start(cx);
    None
}

fn start(cx: &Cx) {
    static STARTED: AtomicBool = AtomicBool::new(false);
    if !STARTED.swap(true, Ordering::Relaxed) {
        store::init(&cx.data, &apps_dir(cx));
    }
    link_watch();
}

/// Once a second: when the link comes up or is set up again (a default
/// route appears, or its interface or address changes), waiting sends and
/// failed reply checks go now instead of at the end of their backoff.
/// GPRS attach (+CGATT) is not enough: phoned configures mdm0 seconds after
/// it, its reconnect keeps attach as it was, and a modem restart can go from
/// "no answer" straight to attached.
fn link_watch() {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static LAST: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if last.as_ref().is_some_and(|(t, _)| t.elapsed() < Duration::from_secs(1)) {
        return;
    }
    let now = crate::net::link();
    let back = now.is_some() && last.as_ref().is_some_and(|(_, was)| *was != now);
    *last = Some((Instant::now(), now));
    drop(last);
    if back {
        store::nudge();
    }
}

/// React to what the store did while this screen is open.
fn react(cx: &mut Cx) {
    use crate::mascot::Ev as M;
    for e in store::events() {
        match e {
            Event::Sent => {
                cx.mascot.react(M::AgentSent);
                cx.say("Sent to the agent");
            }
            Event::Ready(app) => {
                cx.mascot.react(M::AgentReady);
                cx.say(format!("App ready: {app}"));
            }
            Event::Command(_) => {
                cx.mascot.react(M::AgentReady);
                cx.say("Command ready for the Terminal");
            }
            Event::Failed(why) => {
                cx.mascot.react(M::AgentFailed);
                cx.say(why);
            }
            Event::Declined(_) => {
                cx.mascot.react(M::AgentFailed);
                cx.say("The agent answered");
            }
        }
    }
}

// ---------------------------------------------------------------- look

/// The status chip's colour: in flight in the accent, waiting on the
/// network in amber, done green, failed red.
pub fn chip_color(t: &Theme, r: &Req) -> Rgb {
    match r.st {
        St::Sending if r.waiting() => t.warn,
        St::Sending => t.accent,
        St::Sent => t.dim,
        St::Working => t.accent,
        St::Done => t.ok,
        St::Failed => t.danger,
        St::Declined => t.warn,
    }
}

/// A status chip right-aligned at `x1`; returns its width.
fn chip(g: &mut Canvas, t: &Theme, x1: i32, y: i32, r: &Req) -> i32 {
    use crate::gfx::assets::M11;
    let c = chip_color(t, r);
    let word = r.st.chip();
    let w = crate::gfx::tw(&M11, word) + 14;
    g.rr(x1 - w, y, w, 15, 7, mix(c, t.panel, 60), 255);
    g.tx_center(&M11, x1 - w / 2, y + 11, word, c);
    w
}

/// When a chat was made: the time today, else the day.
fn when(r: &Req, clock24: bool) -> String {
    const MON: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let Some((y, mo, d, h, mi)) = r.made() else { return String::new() };
    let today = crate::clock_str("%Y%m%d");
    if today == format!("{y:04}{mo:02}{d:02}") {
        if clock24 {
            format!("{h:02}:{mi:02}")
        } else {
            format!("{}:{mi:02} {}", (h + 11) % 12 + 1, if h < 12 { "am" } else { "pm" })
        }
    } else if today.starts_with(&format!("{y:04}")) {
        format!("{d} {}", MON[(mo as usize).clamp(1, 12) - 1])
    } else {
        format!("{d} {} {y}", MON[(mo as usize).clamp(1, 12) - 1])
    }
}

/// An options sheet over a screen: a raised card at the bottom, one row per
/// (icon, label, colour). The Agent screen and a chat use it.
fn sheet(g: &mut Canvas, t: &Theme, list: &mut List, rows: &[(&[u8], &str, Rgb)]) {
    use crate::gfx::assets::{M11, M13};
    ui::scrim(g, t);
    let rh = 28;
    let h = rows.len() as i32 * rh + 30;
    let y = BODY_H - h - ui::GUTTER;
    ui::raised(g, t, ui::GUTTER, y, W - 2 * ui::GUTTER, h);
    g.tx(&M11, ui::CX0, y + 16, "Options", t.dim);
    list.draw_plain(g, t, ui::GUTTER + 3, y + 23, W - 2 * ui::GUTTER - 6, rows.len() as i32 * rh, rh, |g, i, ry, _| {
        let (icon, label, c) = rows[i];
        g.icon(ui::CX0, ry + 6, icon, c);
        g.tx(&M13, ui::CX0 + 24, ry + 18, label, if c == t.danger { c } else { t.ink });
    });
}

// ---------------------------------------------------------------- screen

/// The Agent screen's options.
#[derive(Clone, Copy)]
enum Opt {
    Speak,
    Retry,
    Ideas,
}

pub struct Agent {
    field: Field,
    reqs: Vec<Req>,
    gen: u64,
    list: List,
    conf: Result<Conf, String>,
    /// the compose card's height, on a spring (short when empty)
    fh: Anim,
    /// a voice take being recorded
    rec: Option<voice::Rec>,
    /// a finished take waiting to be sent, played or dropped: (PCM WAV, seconds)
    take: Option<(PathBuf, f64)>,
    /// the take is playing
    playing: bool,
    /// the meter of the last take, kept for the review card
    levels: Vec<u8>,
    /// the capture stopped by itself (seen while drawing)
    rec_err: Option<String>,
    /// the options sheet, when open
    menu: Option<(List, Vec<Opt>)>,
}

const FH_EMPTY: f64 = 36.0;
const FH_FULL: f64 = 62.0;

impl Agent {
    pub fn new() -> Self {
        Agent {
            field: Field::new(Mode::Lower, MAX),
            reqs: Vec::new(),
            gen: 0,
            list: List::new(),
            conf: Err(String::new()),
            fh: Anim::px(FH_EMPTY, tok::SNAP),
            rec: None,
            take: None,
            playing: false,
            levels: Vec::new(),
            rec_err: None,
            menu: None,
        }
    }
    /// Pick up the store's changes, keeping the selected chat selected.
    fn sync(&mut self) {
        if store::generation() == self.gen {
            return;
        }
        let sel = self.reqs.get(self.list.sel).map(|r| r.id.clone());
        let (gen, reqs) = store::snapshot();
        self.gen = gen;
        self.reqs = reqs;
        self.list.n = self.reqs.len();
        let i = sel.and_then(|id| self.reqs.iter().position(|r| r.id == id)).unwrap_or(self.list.sel);
        self.list.set(i);
    }
    fn selected(&self) -> Option<&Req> {
        self.reqs.get(self.list.sel)
    }
    fn take_path(cx: &Cx) -> PathBuf {
        cx.data.join("agent/voice-take.wav")
    }
    fn not_set_up(&self, cx: &mut Cx) -> bool {
        if let Err(e) = &self.conf {
            cx.say(if e.is_empty() { "Agent not set up (agent.conf)".to_string() } else { e.clone() });
            return true;
        }
        false
    }
    /// Green on an empty request: start listening.
    fn listen(&mut self, cx: &mut Cx) {
        if self.not_set_up(cx) {
            return;
        }
        self.drop_take();
        crate::media::stop();
        match voice::Rec::start(Self::take_path(cx)) {
            Ok(r) => {
                self.rec = Some(r);
                cx.mascot.react(crate::mascot::Ev::Listening);
            }
            Err(e) => cx.say(e),
        }
    }
    /// Stop listening; keep the take for review unless it is too short.
    fn stop_listening(&mut self, cx: &mut Cx) {
        if self.end_rec() == Some(false) {
            cx.say("Too short; press green and speak");
        }
    }
    /// Stop the capture and keep the take: Some(false) when it was too
    /// short (dropped), None when nothing recorded.
    fn end_rec(&mut self) -> Option<bool> {
        let r = self.rec.take()?;
        self.levels = r.levels.clone();
        let path = r.path.clone();
        let secs = r.stop();
        if secs < 0.8 {
            let _ = std::fs::remove_file(&path);
            return Some(false);
        }
        self.take = Some((path, secs));
        Some(true)
    }
    fn stop_playing(&mut self) {
        if self.playing {
            crate::media::stop();
            self.playing = false;
        }
    }
    fn drop_take(&mut self) {
        self.stop_playing();
        if let Some((p, _)) = self.take.take() {
            let _ = std::fs::remove_file(p);
        }
    }
    /// Send the typed request, or the voice take (with any typed text as a
    /// note). The store keeps it until GitHub has it.
    fn submit(&mut self, cx: &mut Cx, take: Option<(PathBuf, f64)>) {
        if self.not_set_up(cx) {
            return;
        }
        let text = self.field.s.trim().to_string();
        if take.is_none() && text.is_empty() {
            return;
        }
        match store::submit(&text, take.as_ref().map(|(p, s)| (p.as_path(), *s))) {
            Ok(_) => {
                self.field.s.clear();
                self.sync();
                self.list.set(0);
                cx.say(if take.is_some() { "Sending your voice" } else { "Sending to the agent" });
            }
            Err(e) => cx.say(e),
        }
    }
    fn open_menu(&mut self) {
        let mut opts = vec![Opt::Speak];
        if self.selected().is_some_and(|r| r.can_retry()) {
            opts.push(Opt::Retry);
        }
        opts.push(Opt::Ideas);
        let mut l = List::new();
        l.n = opts.len();
        self.menu = Some((l, opts));
    }
    fn opt(&mut self, o: Opt, cx: &mut Cx) -> Nav {
        match o {
            Opt::Speak => self.listen(cx),
            Opt::Retry => self.retry(cx),
            Opt::Ideas => return Nav::Push(Box::new(ideas::Ideas::new())),
        }
        Nav::Stay
    }
    fn retry(&mut self, cx: &mut Cx) {
        let Some(id) = self.selected().map(|r| r.id.clone()) else { return };
        match store::retry(&id) {
            Ok(()) => cx.say("Trying again"),
            Err(e) => cx.say(e),
        }
    }
}

impl Screen for Agent {
    fn title(&self) -> String {
        "Agent".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.menu.is_some() {
            return ("".into(), "Select".into(), "Close".into());
        }
        if self.rec.is_some() {
            return ("".into(), "Stop".into(), "Cancel".into());
        }
        if self.take.is_some() {
            return ("Send".into(), if self.playing { "Stop" } else { "Play" }.into(), "Drop".into());
        }
        if !self.field.s.is_empty() {
            return ("Send".into(), self.field.tap.label().into(), "Del".into());
        }
        // voice is one key away on green; Speak, Retry and the ideas are
        // also in Options
        let mid = if self.reqs.is_empty() { "Ideas" } else { "Open" };
        ("Options".into(), mid.into(), "Back".into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        // back from "What I can do": the example goes in the box, not out
        if let Some(s) = ideas::take_pick() {
            self.drop_take();
            self.field.s = s;
        }
        store::reload_conf(&cx.data, &apps_dir(cx));
        self.conf = store::conf();
        self.gen = 0;
        self.sync();
        store::foreground();
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        store::foreground();
        self.sync();
        react(cx);
        if let Some(e) = self.rec_err.take() {
            self.stop_listening(cx);
            cx.say(e);
        }
        if self.rec.is_some() {
            cx.mascot.react(crate::mascot::Ev::Listening);
        }
        if self.playing && !crate::media::status().active {
            self.playing = false;
        }
        cx.mascot.agent_busy = store::busy();
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some((mut list, opts)) = self.menu.take() {
            match e {
                Ev::Press(Key::Ok) => return self.opt(opts[list.sel], cx),
                Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) => {}
                _ => {
                    if let Some(k) = arrow(e) {
                        list.key(k);
                    }
                    self.menu = Some((list, opts));
                }
            }
            return Nav::Stay;
        }
        let typing = !self.field.s.is_empty();
        // listening: OK, green or the left key stops, the right key cancels
        if self.rec.is_some() {
            match e {
                Ev::Press(Key::Ok) | Ev::Press(Key::Call) | Ev::Press(Key::SoftL) => self.stop_listening(cx),
                Ev::Press(Key::SoftR) => {
                    if let Some(r) = self.rec.take() {
                        let p = r.path.clone();
                        r.stop();
                        let _ = std::fs::remove_file(p);
                    }
                    cx.say("Dropped");
                }
                _ => {}
            }
            return Nav::Stay;
        }
        // a take to review: Send (or green), Play/Stop, Drop
        if self.take.is_some() {
            match e {
                Ev::Press(Key::SoftL) | Ev::Press(Key::Call) => {
                    self.stop_playing();
                    let take = self.take.take();
                    self.submit(cx, take);
                }
                Ev::Press(Key::Ok) => {
                    if self.playing {
                        self.stop_playing();
                    } else if let Some((p, _)) = &self.take {
                        cx.snd.stop();
                        crate::media::play_list(vec![p.clone()], 0, cx.host);
                        self.playing = true;
                    }
                }
                Ev::Press(Key::SoftR) => {
                    self.drop_take();
                    cx.say("Dropped");
                }
                _ => {}
            }
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftL) | Ev::Press(Key::Call) if typing => {
                self.submit(cx, None);
                return Nav::Stay;
            }
            Ev::Press(Key::SoftL) => {
                self.open_menu();
                return Nav::Stay;
            }
            Ev::Press(Key::Call) => {
                self.listen(cx);
                return Nav::Stay;
            }
            Ev::Press(Key::SoftR) if !typing => return Nav::Pop,
            Ev::Press(Key::Ok) if typing => {
                let _ = self.field.key(Ev::Press(Key::Hash));
                return Nav::Stay;
            }
            Ev::Press(Key::Ok) => {
                let Some(r) = self.selected() else { return Nav::Push(Box::new(ideas::Ideas::new())) };
                return Nav::Push(Box::new(chat::Chat::new(r.id.clone())));
            }
            _ => {}
        }
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        self.field.key(e);
        Nav::Stay
    }
    fn leave(&mut self, _cx: &mut Cx) {
        // Stop any active voice recording when sent to background (`Shown(false)`).
        if self.rec.is_some() {
            self.end_rec();
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        // the cap and a capture that ended by itself (a call came) hold also
        // while another screen (call, lock) is on top: advance runs for all
        if let Some(r) = &mut self.rec {
            let why = r.failed().or_else(|| (r.secs() >= voice::MAX_S).then(|| format!("{} s is the most; Send, Play or Drop", voice::MAX_S)));
            if let Some(why) = why {
                self.end_rec();
                self.rec_err = Some(why); // said by tick
            }
        }
        let full = self.rec.is_some() || self.take.is_some() || !self.field.s.is_empty();
        self.fh.set_target(if full { FH_FULL } else { FH_EMPTY });
        if ui::calm() {
            self.fh.snap(self.fh.target());
        }
        // a request in flight is no animation: the idle redraw (4 a second)
        // shows its progress, so a pending reply does not keep 30 fps all night
        let menu = self.menu.as_mut().is_some_and(|(l, _)| l.advance(dt));
        self.list.advance(dt) | self.fh.advance(dt) | self.rec.is_some() | self.playing | menu
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        use crate::gfx::assets::{M11, M13, R11};
        // the mascot asks; its bubble says where things are
        cx.mascot.draw(g, t, 4, 2, 48, true, ui::calm());
        let sending = self.reqs.iter().find(|r| r.st == St::Sending);
        let (say, sub): (String, String) = match &self.conf {
            Err(e) => ("Not set up yet".into(), if e.is_empty() { "agent.conf missing".into() } else { e.clone() }),
            Ok(_) if self.rec.is_some() => ("I'm listening\u{2026}".into(), "OK when you are done".into()),
            Ok(_) if self.take.is_some() => ("Got it. Send it?".into(), "OK plays it first".into()),
            Ok(_) if !self.field.s.is_empty() => ("Tell me more\u{2026}".into(), "green or Send when ready".into()),
            Ok(_) if sending.is_some() => ("Sending\u{2026}".into(), sending.map(|r| r.line()).unwrap_or_default()),
            Ok(_) if self.reqs.iter().any(|r| r.st == St::Working) => ("On it\u{2026}".into(), "the agent is building".into()),
            Ok(_) => ("What should I build?".into(), "type it, or green to speak".into()),
        };
        let bw = W - 64;
        ui::bubble(g, t, 58, 6, bw, 38, 24);
        g.tx_fit(&M13, 68, 22, &say, bw - 18, t.ink);
        g.tx_fit(&R11, 68, 36, &sub, bw - 18, t.dim);

        // the compose card: one line when empty, three when typing
        let fy = 52;
        let fh = self.fh.value().round() as i32;
        g.rr(ui::GUTTER, fy, W - 2 * ui::GUTTER, fh, ui::R_CARD, t.panel, 255);
        let old = g.clip_local(ui::GUTTER, fy, W - 2 * ui::GUTTER, fh);
        if self.rec.is_some() || self.take.is_some() {
            self.draw_voice(g, cx, fy);
        } else {
            self.draw_field(g, cx, fy, fh);
        }
        g.restore_clip(old);

        // the chats
        let top = fy + fh + 18;
        g.tx(&M11, ui::CX0, top - 4, "Chats", t.dim);
        if !self.reqs.is_empty() {
            let n = self.reqs.len().to_string();
            let x = ui::CX0 + crate::gfx::tw(&M11, "Chats") + 6;
            g.rr(x, top - 14, crate::gfx::tw(&M11, &n) + 10, 13, 6, t.card, 255);
            g.tx(&M11, x + 5, top - 4, &n, t.dim);
        }
        if self.reqs.is_empty() {
            let (a, b) = if self.conf.is_err() { ("Put agent.conf in /sdcard/.weaveros", "see docs/phone-agent.md for the keys") } else { ("No chats yet", "apps the agent builds land here") };
            g.tx_center(&M13, W / 2, top + 30, a, t.ink);
            g.tx_center(&R11, W / 2, top + 46, b, t.dim);
            // the way to the examples: "OK  Ideas for what to ask" (OK
            // changes the letters while typing)
            let hint = "Ideas for what to ask";
            let kw = crate::gfx::tw(&crate::gfx::assets::SB13, "OK") + 12;
            let x = (W - kw - 6 - crate::gfx::tw(&R11, hint)) / 2;
            if self.field.s.is_empty() && self.rec.is_none() && self.take.is_none() {
                ui::keycap(g, t, x, top + 66, "OK");
                g.tx(&R11, x + kw + 6, top + 75, hint, t.dim);
            }
        } else {
            let y0 = top + 2;
            let reqs = &self.reqs;
            let clock24 = cx.prefs.clock24;
            self.list.draw(g, t, ui::GUTTER, y0, W - 2 * ui::GUTTER, BODY_H - y0 - 2, RH, |g, i, y, sel| row(g, t, &reqs[i], y, sel, clock24));
        }
        if let Some((list, opts)) = &mut self.menu {
            use crate::gfx::assets::{ICON_AGENT, ICON_MIC, ICON_SEND};
            let retry = self.reqs.get(self.list.sel).map_or("Retry", |r| r.retry_word());
            let rows: Vec<(&[u8], &str, Rgb)> = opts
                .iter()
                .map(|o| match o {
                    Opt::Speak => (&ICON_MIC[..], "Speak a request", t.ink),
                    Opt::Retry => (&ICON_SEND[..], retry, t.accent),
                    Opt::Ideas => (&ICON_AGENT[..], "What I can do", t.ink),
                })
                .collect();
            sheet(g, t, list, &rows);
        }
    }
}

/// One chat in the list: an icon, what was asked, its chip; then when and
/// the latest word from the phone or the agent.
fn row(g: &mut Canvas, t: &Theme, r: &Req, y: i32, sel: bool, clock24: bool) {
    use crate::gfx::assets::{ICON_APPS, ICON_MESSAGE, ICON_MIC, ICON_TERMINAL, M13, R11};
    let icon: &[u8] = if r.text.starts_with(store::COMMAND) {
        &ICON_TERMINAL
    } else if r.st == St::Done {
        &ICON_APPS
    } else if r.voice > 0.0 {
        &ICON_MIC
    } else {
        &ICON_MESSAGE
    };
    let ic = chip_color(t, r);
    g.disc(ui::CX0 + 7, y + 20, 11, mix(ic, if sel { t.card } else { t.ground }, 40));
    g.icon(ui::CX0 - 1, y + 12, icon, ic);
    let x = ui::CX0 + 24;
    let cw = chip(g, t, ui::CX1, y + 5, r);
    let head = if r.st == St::Done && !r.app.is_empty() { format!("{} \u{b7} {}", r.app, r.title()) } else { r.title() };
    let hc = if sel || !matches!(r.st, St::Failed | St::Declined) { t.ink } else { mix(t.ink, t.dim, 128) };
    g.tx_fit_dir(&M13, x, y + 17, &head, ui::CX1 - cw - 6 - x, hc);
    let ts = when(r, clock24);
    // "09:15 · the latest word", the dot centred in its gap
    let tw = if ts.is_empty() { 0 } else { g.tx(&R11, x, y + 32, &ts, t.dim) + 9 };
    if tw > 0 {
        g.disc(x + tw - 5, y + 28, 1, t.dim);
    }
    let line = r.line();
    let lc = match r.st {
        St::Failed => t.danger,
        St::Sending if r.waiting() => t.warn,
        _ => t.dim,
    };
    g.tx_fit_dir(&R11, x + tw + 2, y + 32, &line, ui::CX1 - x - tw - 2, lc);
}

/// A voice meter `mw` wide from `mx`: one bar per level sample (newest at the right,
/// scrolling in), centred on `my`, at most `hmax` tall; a flat line before
/// the first sample.
pub fn meter(g: &mut Canvas, t: &Theme, mx: i32, mw: i32, my: i32, hmax: i32, lv: &[u8], c: Rgb) {
    let n = (mw / 4) as usize;
    let skip = lv.len().saturating_sub(n);
    for (i, &l) in lv.iter().skip(skip).enumerate() {
        let x = mx + mw - (lv.len() - skip - i) as i32 * 4;
        // a gentle curve so quiet speech still shows
        let h = ((l as f64 / 100.0).sqrt() * hmax as f64) as i32 + 2;
        g.rr(x, my - h / 2, 3, h, 1, c, 255);
    }
    if lv.is_empty() {
        g.fill(mx, my, mw, 1, t.dim);
    }
}

impl Agent {
    /// The voice card: a live meter while listening (bars scroll in from the
    /// right), the take's meter and length while reviewing.
    fn draw_voice(&mut self, g: &mut Canvas, cx: &Cx, fy: i32) {
        use crate::gfx::assets::{M13, R11};
        let t = &cx.t;
        let (secs, live) = match &mut self.rec {
            Some(r) => {
                if let Err(e) = r.sample() {
                    // the capture died (busy mic, call): tick keeps what we have
                    self.rec_err = Some(e);
                }
                (r.secs() as f64, true)
            }
            None => (self.take.as_ref().map_or(0.0, |x| x.1), false),
        };
        let lv: &[u8] = match &self.rec {
            Some(r) => &r.levels,
            None => &self.levels,
        };
        // a dot that pulses while listening, then the time
        let c = if live { t.danger } else { t.accent };
        if !live || super::blink() {
            g.disc(ui::CX0 + 5, fy + 16, 5, c);
        }
        let head = if live { format!("{:.0} s of {}", secs, voice::MAX_S) } else { format!("{secs:.0} s recorded") };
        g.tx(&M13, ui::CX0 + 16, fy + 21, &head, t.ink);
        if live {
            ui::gauge(g, t, ui::CX1 - 60, fy + 12, 60, 6, secs / voice::MAX_S as f64, t.dim);
        } else {
            g.tx_right(&R11, ui::CX1, fy + 20, if self.playing { "playing" } else { "OK plays" }, t.dim);
        }
        meter(g, t, ui::CX0, ui::CX1 - ui::CX0, fy + 42, 28, lv, if live { c } else { mix(c, t.panel, 60) });
    }

    fn draw_field(&mut self, g: &mut Canvas, cx: &Cx, fy: i32, fh: i32) {
        use crate::gfx::assets::{ICON_MIC, M11, R11, R13};
        use crate::gfx::tw;
        let t = &cx.t;
        if self.field.s.is_empty() {
            g.tx(&R13, ui::CX0 + 6, fy + 23, "Type the app you want", t.dim);
            if super::blink() {
                g.fill(ui::CX0, fy + 11, 2, 15, t.accent);
            }
            // voice is the other way in
            g.icon(ui::CX1 - 14, fy + 10, &ICON_MIC, t.dim);
            return;
        }
        let cnt = format!("{}/{MAX}", self.field.s.chars().count());
        g.tx_right(&R11, ui::CX1, fy + fh - 8, &cnt, t.dim);
        let lines = ui::wrap_px(&R13, &self.field.s, ui::CX1 - ui::CX0);
        let skip = lines.len().saturating_sub(3);
        let mut end = (ui::CX0, fy + 9);
        for (i, l) in lines.iter().skip(skip).enumerate() {
            let y = fy + 20 + 15 * i as i32;
            let w = g.tx(&R13, ui::CX0, y, l, t.ink);
            end = (ui::CX0 + w + 1, y - 11);
        }
        if super::blink() {
            g.fill(end.0, end.1, 2, 14, t.accent);
        }
        if let Some((set, idx)) = self.field.tap.pending() {
            // the multi-tap letters as a row of chips under the text
            let mut x = ui::CX0;
            let y = fy + fh - 20;
            for (i, c) in set.iter().enumerate() {
                let s = c.to_string();
                let w = tw(&M11, &s).max(6) + 8;
                g.rr(x, y, w, 15, 7, if i == idx { t.accent } else { t.card }, 255);
                g.tx_center(&M11, x + w / 2, y + 11, &s, if i == idx { t.on_accent } else { t.dim });
                x += w + 2;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_days() {
        let mut r = store::Req::for_test("20251115-211110-00c1");
        assert_eq!(when(&r, true), "15 Nov 2025");
        r = store::Req::for_test(&format!("{}-091502-aa01", crate::clock_str("%Y%m%d")));
        assert_eq!(when(&r, true), "09:15");
        assert_eq!(when(&r, false), "9:15 am");
        assert_eq!(when(&store::Req::for_test("bad"), true), "");
    }
}
