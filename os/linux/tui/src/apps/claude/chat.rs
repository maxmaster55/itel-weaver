//! A conversation with Claude, as a Rune view (design 4.7): the transcript
//! in `msg_bubble`s (mine on the accent at the right, Claude's on a card at
//! the left), the reply in flight growing under them with a status chip
//! that says honestly what is going on, and the compose strip
//! (`kit::composer`, shared with Messages) at the bottom.
//!
//! Keys: digits type (multi-tap, `#` mode, `*` symbols); OK sends, or stops
//! a reply in flight; Up/Down scroll the transcript, which follows the reply
//! while it is at its end; the left soft key opens Options; the right one
//! deletes a character, or goes back when nothing is typed.
//!
//! The worker (`worker.rs`) does the request on its own thread; this view
//! reads its snapshot when its generation changes (on the 4 Hz tick).

use super::conf::{name_of as model_name, Conf, MODELS};
use super::store::{Line, Store};
use super::worker::{self, Live, Phase};
use crate::app::{Cx, Nav};
use crate::gfx::{assets, assets::*, tw, W};
use crate::input::{Ev, Key};
use crate::rune::kit::{self, composer::Typed, type_, Composer, Kit};
use crate::rune::{act, act_arg, act_tag, col, el, icon, row, text, Act, El, Hl, Id, Tok, View, ViewScreen, Vx, C};
use crate::t9::Mode;
use crate::ui::{BODY_H, GUTTER};
use std::time::Instant;

/// Claude's bubbles and mine are at most this wide.
const BUBBLE_W: i32 = 200;
/// The transcript shows this many messages at most (the rest stay on the card).
const SHOWN: usize = 40;
/// One Up/Down press scrolls this far.
const STEP: i32 = 48;
/// The most a message may hold (typed on a keypad).
const MAX_TEXT: usize = 1000;

const KEEP: u16 = 1;
const RETRY: u16 = 2;
const OPT: u16 = 3;
const MODEL: u16 = 4;
const CONFIRM: u16 = 5;

/// The chat's options.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Opt {
    Retry,
    Continue,
    Copy,
    Model,
    New,
    Delete,
}
const OPTS: [Opt; 6] = [Opt::Retry, Opt::Continue, Opt::Copy, Opt::Model, Opt::New, Opt::Delete];

enum Sheet {
    Options,
    Model,
    Delete,
    /// a new chat would remove the oldest (its title): ask first
    Evict(String),
}

/// How a status reads: something under way, or something in the way.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tone {
    Busy,
    Warn,
    Quiet,
}

/// What the chat shows after the stored messages for the reply in flight
/// (or the one that just failed), from the worker's state.
#[derive(Clone, Debug, PartialEq)]
pub enum Tail {
    None,
    /// in flight: the text so far (maybe none yet) and the status chip
    Live { text: String, chip: String, tone: Tone },
    /// the connection dropped after the reply began: the part, Keep or Retry
    Interrupted { text: String },
    /// no answer: why, and whether trying again can help
    Failed { why: String, retry: bool },
}

/// The tail for conversation `conv` given the worker's `live` state.
pub fn tail(live: &Live, conv: &str, now: Instant) -> Tail {
    if conv.is_empty() || live.conv != conv {
        return Tail::None;
    }
    let busy = |chip: String, tone| Tail::Live { text: live.text.clone(), chip, tone };
    match &live.phase {
        Phase::Idle | Phase::Done => Tail::None,
        Phase::Waiting => busy("No data connection \u{b7} waiting for it".into(), Tone::Warn),
        Phase::Sending { kb, .. } => match &live.again {
            Some((why, at)) if *at > now => {
                let s = (*at - now).as_secs() + 1;
                busy(format!("{why} \u{b7} again in {s} s"), Tone::Warn)
            }
            _ if *kb > 0 => busy(format!("Sending {kb} KB\u{2026}"), Tone::Busy),
            _ => busy("Sending\u{2026}".into(), Tone::Busy),
        },
        Phase::Thinking => busy("Thinking\u{2026}".into(), Tone::Busy),
        Phase::Writing => busy("Writing\u{2026}".into(), Tone::Busy),
        Phase::Interrupted => Tail::Interrupted { text: live.text.clone() },
        Phase::Failed(f) => Tail::Failed { why: f.why.clone(), retry: f.again },
    }
}

/// The small line under a stored reply: how it ended when that is not the
/// usual way, or who answered when a fallback model did.
pub fn meta(l: &Line, model: &str) -> Option<(String, Tone)> {
    match l.stop.as_deref().unwrap_or("end_turn") {
        "max_tokens" => Some(("Cut short \u{b7} Options \u{203a} Continue".into(), Tone::Warn)),
        "cut" => Some(("Stopped".into(), Tone::Quiet)),
        "interrupted" => Some(("Connection lost \u{b7} part kept".into(), Tone::Quiet)),
        "end_turn" => match l.model.as_deref() {
            Some(m) if !m.is_empty() && m != model => Some((format!("Answered by {}", model_name(m)), Tone::Quiet)),
            _ => None,
        },
        other => Some((format!("Ended: {}", other.replace('_', " ")), Tone::Quiet)),
    }
}

/// A stretch of a reply: plain text (with `- ` bullets as dots) or a fenced
/// code block.
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Prose(String),
    Code(String),
}

/// A reply in blocks: fenced code apart from the prose around it.
pub fn blocks(s: &str) -> Vec<Block> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut code = false;
    let mut flush = |cur: &mut String, code: bool| {
        let t = cur.trim_matches('\n');
        if !t.trim().is_empty() {
            out.push(if code { Block::Code(t.to_string()) } else { Block::Prose(t.to_string()) });
        }
        cur.clear();
    };
    for line in s.split('\n') {
        if line.trim_start().starts_with("```") {
            flush(&mut cur, code);
            code = !code;
            continue;
        }
        if !cur.is_empty() {
            cur.push('\n');
        }
        match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")).filter(|_| !code) {
            Some(rest) => {
                cur.push_str("\u{2022} ");
                cur.push_str(rest);
            }
            None => cur.push_str(line),
        }
    }
    flush(&mut cur, code);
    out
}

/// The conversation on screen, for `super::background` (no notification
/// for a reply the owner is watching).
static OPEN: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn is_open(conv: &str) -> bool {
    *OPEN.lock().unwrap_or_else(|e| e.into_inner()) == conv
}
fn set_open(conv: &str) {
    *OPEN.lock().unwrap_or_else(|e| e.into_inner()) = conv.to_string();
}

pub struct Chat {
    /// the conversation id; empty until the first message makes one
    conv: String,
    title: String,
    lines: Vec<Line>,
    compose: Composer,
    /// how far the transcript is scrolled up from its end (0 follows it)
    back: i32,
    live: Live,
    gen: u64,
    conf: Result<Conf, String>,
    sheet: Option<Sheet>,
    /// the text waiting for the "oldest chat goes" confirm
    held: Option<String>,
}

/// A chat screen: `conv` empty for a new one.
pub fn screen(conv: &str) -> ViewScreen {
    ViewScreen::new(Chat::new(conv))
}

impl Chat {
    pub fn new(conv: &str) -> Chat {
        Chat {
            conv: conv.to_string(),
            title: String::new(),
            lines: Vec::new(),
            compose: Composer::new(Mode::Lower, MAX_TEXT, 3, "Ask Claude"),
            back: 0,
            live: worker::snapshot(),
            gen: 0,
            conf: Err(String::new()),
            sheet: None,
            held: None,
        }
    }

    fn reload(&mut self, cx: &Cx) {
        let store = Store::open(&cx.data);
        if !self.conv.is_empty() {
            self.lines = store.load(&self.conv);
            if let Some(e) = store.list().into_iter().find(|e| e.id == self.conv) {
                self.title = e.title;
            }
        }
        self.conf = Conf::load(&cx.data);
    }

    fn model(&self) -> &str {
        self.conf.as_ref().map_or(MODELS[0].0, |c| c.model.as_str())
    }

    /// A reply for this conversation is in flight.
    fn busy(&self) -> bool {
        !self.conv.is_empty() && self.live.conv == self.conv && self.live.phase.busy()
    }

    fn poll(&mut self, cx: &Cx) {
        let g = worker::generation();
        if g == self.gen {
            return;
        }
        self.gen = g;
        self.live = worker::snapshot();
        if self.live.conv == self.conv && !self.live.phase.busy() {
            // a reply ended: it is on the card now
            self.reload(cx);
        }
    }

    /// Send `text`; a new chat first asks before the oldest goes (`force`
    /// once asked).
    fn send(&mut self, text: String, cx: &mut Cx, force: bool) {
        if self.conv.is_empty() && !force {
            if let Some(old) = Store::open(&cx.data).would_evict() {
                self.held = Some(text);
                self.sheet = Some(Sheet::Evict(old.title));
                return;
            }
        }
        match worker::send(&self.conv, &text) {
            Ok(id) => {
                self.conv = id;
                set_open(&self.conv);
                self.back = 0;
                self.reload(cx);
                self.gen = 0;
                self.poll(cx);
            }
            Err(e) => {
                if self.compose.is_empty() {
                    self.compose.set(text);
                }
                cx.say(e);
            }
        }
    }

    fn opts(&self) -> Vec<Opt> {
        let last = self.lines.last();
        let idle = !self.busy();
        OPTS.into_iter()
            .filter(|o| match o {
                Opt::Retry => idle && last.is_some_and(|l| l.r == "u"),
                Opt::Continue => idle && last.is_some_and(|l| l.r == "a" && l.stop.as_deref() == Some("max_tokens")),
                Opt::Copy => self.lines.iter().any(|l| l.r == "a"),
                Opt::Delete => !self.conv.is_empty(),
                Opt::Model | Opt::New => true,
            })
            .collect()
    }

    fn opt_label(&self, o: Opt) -> &'static str {
        match o {
            Opt::Retry => "Retry",
            Opt::Continue => "Continue",
            Opt::Copy => "Copy reply to Notes",
            Opt::Model => "Model",
            Opt::New => "New chat",
            Opt::Delete => "Delete chat",
        }
    }

    fn on_opt(&mut self, o: Opt, vx: &mut Vx, cx: &mut Cx) -> Nav {
        self.sheet = None;
        match o {
            Opt::Retry => {
                if let Err(e) = worker::retry_conv(&self.conv) {
                    cx.say(e);
                }
                self.back = 0;
            }
            Opt::Continue => self.send("Please continue.".into(), cx, true),
            Opt::Copy => {
                let last = self.lines.iter().rev().find(|l| l.r == "a").map(|l| l.t.clone()).unwrap_or_default();
                cx.say(if super::super::notes::add(cx, &last) { "Copied to Notes" } else { "Could not write the note" });
            }
            Opt::Model => {
                self.sheet = Some(Sheet::Model);
                let at = MODELS.iter().position(|m| m.0 == self.model()).unwrap_or(0);
                vx.set_focus(Id::of("model").mix(at as u64));
            }
            Opt::New => return Nav::Replace(Box::new(screen(""))),
            Opt::Delete => {
                if self.busy() {
                    cx.say("Claude is still answering: stop it first");
                } else {
                    self.sheet = Some(Sheet::Delete);
                    vx.set_focus("no");
                }
            }
        }
        Nav::Stay
    }

    // ---- elements

    fn bubble(&self, k: &Kit, mine: bool, s: &str) -> El {
        let fg = if mine { k.c.text_on_accent } else { k.c.text_base };
        let code_bg = if mine { C::Mix(Tok::Ground, Tok::Accent, 70) } else { C::Mix(Tok::Ground, Tok::Panel, 110) };
        let b = kit::msg_bubble(k, mine).px(10).py(6).gap(6).max_w(BUBBLE_W);
        let b = if mine { b.self_end() } else { b.self_start() };
        b.children(blocks(s).into_iter().map(|bl| match bl {
            Block::Prose(t) => text(t).font(&assets::R13).color(fg).wrap(),
            Block::Code(t) => col().fill(code_bg).radius(k.radius.sm).px(6).py(4).child(text(t).font(&assets::R11).color(fg).wrap()),
        }))
    }

    fn message(&self, k: &Kit, i: usize, l: &Line) -> El {
        let key = Id::of("m").mix(i as u64);
        match l.r.as_str() {
            "u" => self.bubble(k, true, &l.t).key(key).transition(k.motion.presence()),
            "a" => {
                let b = self.bubble(k, false, &l.t);
                match meta(l, self.model()) {
                    Some((m, tone)) => col().key(key).self_start().gap(3).child(b).child(caption(k, m, tone).ml(4)),
                    None => b.key(key),
                }
            }
            _ => note(k, l.t.clone(), &ICON_INFO, false).key(key).transition(k.motion.presence()),
        }
    }

    fn intro(&self, k: &Kit) -> El {
        col().self_center().items_center().mt(34)
            .child(el().size(44, 44).radius(14).fill(C::Mix(Tok::Accent, Tok::Panel, 48)).center().child(icon(&ICON20_SPARKLES).color(k.c.accent)))
            .child(text("Ask Claude anything").font(type_::HEADING).mt(12))
            .child(text("Answers come over mobile data.").font(type_::CAPTION).color(k.c.text_muted).mt(4))
            .child(text(format!("Model: {}", model_name(self.model()))).font(type_::CAPTION).color(k.c.text_muted).mt(2))
    }

    /// Keep / Retry under a failed or cut reply.
    fn actions(&self, vx: &Vx, acts: &[(&'static str, &'static str, Act)]) -> El {
        let k = vx.kit();
        let open = self.sheet.is_some();
        let acts = row().key("acts").self_center().role("toolbar").focus_group().focus_highlight(Hl::None).gap(6).children(acts.iter().map(|&(key, label, a)| {
            kit::dialog_button(k, label, !open && vx.focused(key), false).key(key).on_press(a)
        }));
        if open {
            acts.inert()
        } else {
            acts
        }
    }

    fn overlay(&self, vx: &Vx) -> Option<El> {
        let k = vx.kit();
        let sheet = self.sheet.as_ref()?;
        Some(match sheet {
            Sheet::Options => kit::menu(
                k,
                "Options",
                self.opts().into_iter().map(|o| {
                    let ic: &'static [u8] = match o {
                        Opt::Retry | Opt::Continue => &ICON_SEND,
                        Opt::Copy => &ICON_NOTES,
                        Opt::Model => &ICON_SPARKLES,
                        Opt::New => &ICON_PLUS,
                        Opt::Delete => &ICON_TRASH,
                    };
                    let it = kit::menu_item(k, self.opt_label(o), Some(ic), o == Opt::Delete).key(o as usize).on_press(act(OPT, o as u16));
                    if o == Opt::Model {
                        it.child(text(model_name(self.model()).to_string()).font(type_::CAPTION).color(k.c.text_muted).ml(6))
                    } else {
                        it
                    }
                }),
            ),
            Sheet::Model => kit::menu(
                k,
                "Model",
                MODELS.iter().enumerate().map(|(i, (id, name))| {
                    kit::menu_item(k, *name, None, false).key(Id::of("model").mix(i as u64)).on_press(act(MODEL, i as u16)).child(kit::radio(*id == self.model()))
                }),
            ),
            Sheet::Delete => kit::dialog(
                k,
                "Delete this chat?",
                "It is removed from the memory card.",
                [kit::dialog_button(k, "Cancel", vx.focused("no"), false).key("no").on_press(act(CONFIRM, 0)), kit::dialog_button(k, "Delete", vx.focused("yes"), true).key("yes").on_press(act(CONFIRM, 1))],
            ),
            Sheet::Evict(old) => kit::dialog(
                k,
                "Start a new chat?",
                format!("You have {} chats, the most kept. The oldest, \u{201c}{}\u{201d}, will be deleted.", super::store::MAX_CONVS, crate::gfx::fit(&assets::R11, old, 150)),
                [kit::dialog_button(k, "Cancel", vx.focused("no"), false).key("no").on_press(act(CONFIRM, 0)), kit::dialog_button(k, "Start", vx.focused("yes"), false).key("yes").on_press(act(CONFIRM, 1))],
            ),
        })
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        if is_open(&self.conv) {
            set_open("");
        }
    }
}

/// A small note in the transcript (a refusal, a failure).
fn note(k: &Kit, s: String, ic: &'static [u8], danger: bool) -> El {
    row().self_center().items_start().gap(6).max_w(BUBBLE_W + 16).px(10).py(5).radius(k.radius.md).fill(k.c.layer).edge(k.c.border_base)
        .child(icon(ic).color(if danger { k.c.danger } else { k.c.text_muted }))
        .child(text(s).font(type_::CAPTION).color(if danger { k.c.text_base } else { k.c.text_muted }).wrap())
}

fn caption(k: &Kit, s: String, tone: Tone) -> El {
    text(s).font(type_::CAPTION).color(if tone == Tone::Warn { k.c.warning } else { k.c.text_muted }).truncate()
}

/// The status chip under the reply in flight.
fn chip(k: &Kit, s: String, tone: Tone) -> El {
    row().key("chip").self_start().max_w(W - 2 * GUTTER).items_center().gap(6).h(22).px(10).radius(11).fill(k.c.layer).edge(k.c.border_base).animate_layout(k.motion.reflow)
        .child(kit::dot(if tone == Tone::Warn { k.c.warning } else { k.c.accent }))
        .child(text(s).font(type_::CAPTION).color(k.c.text_muted).truncate())
}

impl View for Chat {
    fn title(&self) -> String {
        // the status bar cuts it to its room
        if self.title.is_empty() { "New chat".into() } else { self.title.clone() }
    }
    fn enter(&mut self, cx: &mut Cx) {
        worker::init(&cx.data);
        set_open(&self.conv);
        self.reload(cx);
        self.gen = 0;
        self.poll(cx);
    }
    fn stamp(&self, _cx: &Cx) -> u64 {
        // the worker's state, and the seconds of a retry countdown
        let left = self.live.again.as_ref().map_or(0, |(_, at)| at.saturating_duration_since(Instant::now()).as_secs() + 1);
        Id(0).mix(worker::generation()).mix(left).0
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        self.poll(cx);
        Nav::Stay
    }
    fn keys(&self, vx: &Vx, _cx: &Cx) -> (String, String, String) {
        if let Some(s) = &self.sheet {
            return match s {
                Sheet::Delete | Sheet::Evict(_) => (String::new(), "OK".into(), "Cancel".into()),
                _ => (String::new(), "Select".into(), "Back".into()),
            };
        }
        let centre = if self.busy() {
            "Stop"
        } else if !self.compose.text().trim().is_empty() {
            "Send"
        } else {
            match vx.focus_act().map(act_tag) {
                Some(KEEP) => "Keep",
                Some(RETRY) => "Retry",
                _ => "",
            }
        };
        ("Options".into(), centre.into(), if self.compose.is_empty() { "Back".into() } else { "Del".into() })
    }
    fn key(&mut self, e: Ev, vx: &mut Vx, cx: &mut Cx) -> Option<Nav> {
        if let Some(s) = &self.sheet {
            // arrows and OK work the sheet; the soft keys close it
            return match e {
                Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) => {
                    if let (Sheet::Evict(_), Some(t)) = (s, self.held.take()) {
                        self.compose.set(t);
                    }
                    self.sheet = None;
                    Some(Nav::Stay)
                }
                _ if crate::apps::arrow(e).is_some() || e == Ev::Press(Key::Ok) => None,
                _ => Some(Nav::Stay),
            };
        }
        if let Some(a) = crate::apps::arrow(e) {
            return match a {
                Key::Up => {
                    self.back = (self.back + STEP).min(vx.scroll_room("log"));
                    Some(Nav::Stay)
                }
                Key::Down => {
                    self.back = (self.back - STEP).max(0);
                    Some(Nav::Stay)
                }
                // Left/Right move between Keep and Retry
                _ => None,
            };
        }
        match e {
            Ev::Press(Key::SoftL) => {
                self.sheet = Some(Sheet::Options);
                Some(Nav::Stay)
            }
            Ev::Press(Key::Ok) if self.busy() => {
                worker::stop();
                Some(Nav::Stay)
            }
            Ev::Press(Key::Ok) | Ev::Press(Key::Call) if !self.compose.text().trim().is_empty() => {
                if self.busy() {
                    cx.say("Claude is still answering");
                } else {
                    let t = self.compose.take();
                    self.send(t, cx, false);
                }
                Some(Nav::Stay)
            }
            // OK presses Keep or Retry when they are there
            Ev::Press(Key::Ok) => vx.focus_act().is_none().then_some(Nav::Stay),
            _ => match self.compose.key(e) {
                Typed::Back => Some(Nav::Pop),
                Typed::Changed | Typed::Used => Some(Nav::Stay),
                Typed::Unused => Some(Nav::Stay),
            },
        }
    }
    fn on(&mut self, a: Act, vx: &mut Vx, cx: &mut Cx) -> Nav {
        let arg = act_arg(a);
        match act_tag(a) {
            KEEP => {
                worker::keep();
                self.poll(cx);
            }
            RETRY => {
                if let Err(e) = worker::retry_conv(&self.conv) {
                    cx.say(e);
                }
                self.back = 0;
                self.poll(cx);
            }
            OPT => {
                if let Some(&o) = OPTS.get(arg as usize) {
                    return self.on_opt(o, vx, cx);
                }
            }
            MODEL => {
                self.sheet = None;
                if let Some((id, name)) = MODELS.get(arg as usize) {
                    if Conf::set_model(&cx.data, id) {
                        self.conf = Conf::load(&cx.data);
                        cx.say(format!("Model: {name}"));
                    } else {
                        cx.say("Could not write claude.conf");
                    }
                }
            }
            CONFIRM => match self.sheet.take() {
                Some(Sheet::Delete) if arg == 1 => {
                    if let Err(e) = Store::open(&cx.data).delete(&self.conv) {
                        cx.say(e);
                        return Nav::Stay;
                    }
                    cx.say("Chat deleted");
                    return Nav::Pop;
                }
                Some(Sheet::Evict(_)) => {
                    if let Some(t) = self.held.take() {
                        if arg == 1 {
                            self.send(t, cx, true);
                        } else {
                            self.compose.set(t);
                        }
                    }
                }
                _ => {}
            },
            _ => {}
        }
        Nav::Stay
    }
    fn view(&self, vx: &Vx, _cx: &Cx) -> El {
        let k = vx.kit();
        let w = W - 2 * GUTTER;
        let skip = self.lines.len().saturating_sub(SHOWN);
        let tail = tail(&self.live, &self.conv, Instant::now());
        let mut log = col().key("log").grow().min_h(0).scroll_from_end(self.back).px(GUTTER).pt(8).pb(8).gap(8);
        if self.lines.is_empty() && tail == Tail::None {
            log = log.child(self.intro(k));
        }
        if skip > 0 {
            log = log.child(text("Earlier messages are on the card").font(type_::CAPTION).color(k.c.text_muted).self_center());
        }
        for (i, l) in self.lines.iter().enumerate().skip(skip) {
            log = log.child(self.message(k, i, l));
        }
        // the reply in flight takes the key the stored reply will have, so
        // it stays put when it lands
        let next = Id::of("m").mix(self.lines.len() as u64);
        let mut writing = false;
        match tail {
            Tail::None => {}
            Tail::Live { text: t, chip: c, tone } => {
                writing = !t.is_empty();
                if writing {
                    log = log.child(self.bubble(k, false, &t).key(next));
                }
                log = log.child(chip(k, c, tone));
            }
            Tail::Interrupted { text: t } => {
                log = log
                    .maybe((!t.is_empty()).then(|| self.bubble(k, false, &t).key(next)))
                    .child(note(k, "The connection dropped mid-reply. Keep the part that came, or ask again.".into(), &ICON_ALERT, true))
                    .child(self.actions(vx, &[("keep", "Keep", act(KEEP, 0)), ("retry", "Retry", act(RETRY, 0))]));
            }
            Tail::Failed { why, retry } => {
                log = log.child(note(k, why, &ICON_ALERT, true));
                if retry {
                    log = log.child(self.actions(vx, &[("retry", "Retry", act(RETRY, 0))]));
                }
            }
        }
        let meta = self.compose.mode();
        let composer = self.compose.el(w, meta).key("compose").mx(GUTTER).mb(GUTTER).animate_layout(k.motion.reflow);
        // scrolled up while new text arrives: say so over the bottom
        let pill = (self.back > 0 && writing).then(|| {
            let label = "New text \u{2193}";
            let pw = tw(&assets::M11, label) + 16;
            let y = BODY_H - GUTTER - self.compose.look(w, meta).height() - 8 - 18;
            kit::pill(k, label, k.c.accent, k.c.text_on_accent).key("newtext").absolute((W - pw) / 2, y).transition(k.motion.presence())
        });
        col().w_full().h_full().child(log).child(composer).maybe(pill).maybe(self.overlay(vx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::apps::agent::fail::Fail;
    use std::time::Duration;

    fn live(phase: Phase) -> Live {
        let mut l = worker::snapshot();
        l.conv = "c1".into();
        l.phase = phase;
        l
    }

    #[test]
    fn each_phase_shows_what_is_going_on() {
        let now = Instant::now();
        let chip = |p: Phase| match tail(&live(p), "c1", now) {
            Tail::Live { chip, tone, .. } => (chip, tone),
            t => panic!("{t:?}"),
        };
        assert_eq!(chip(Phase::Waiting), ("No data connection \u{b7} waiting for it".into(), Tone::Warn));
        assert_eq!(chip(Phase::Sending { kb: 9, try_n: 0 }).0, "Sending 9 KB\u{2026}");
        assert_eq!(chip(Phase::Sending { kb: 0, try_n: 0 }).0, "Sending\u{2026}");
        assert_eq!(chip(Phase::Thinking), ("Thinking\u{2026}".into(), Tone::Busy));
        assert_eq!(chip(Phase::Writing).0, "Writing\u{2026}");
        assert_eq!(tail(&live(Phase::Idle), "c1", now), Tail::None);
        assert_eq!(tail(&live(Phase::Done), "c1", now), Tail::None);
    }

    #[test]
    fn a_retry_wait_counts_down_honestly() {
        let now = Instant::now();
        let mut l = live(Phase::Sending { kb: 3, try_n: 1 });
        l.again = Some(("No data connection".into(), now + Duration::from_millis(7500)));
        assert_eq!(tail(&l, "c1", now), Tail::Live { text: String::new(), chip: "No data connection \u{b7} again in 8 s".into(), tone: Tone::Warn });
        // once the wait is over it is sending again
        assert!(matches!(tail(&l, "c1", now + Duration::from_secs(8)), Tail::Live { chip, .. } if chip == "Sending 3 KB\u{2026}"));
    }

    #[test]
    fn the_text_so_far_grows_under_writing() {
        let mut l = live(Phase::Writing);
        l.text = "Hello from".into();
        assert!(matches!(tail(&l, "c1", Instant::now()), Tail::Live { text, .. } if text == "Hello from"));
    }

    #[test]
    fn interrupted_and_failed_offer_what_can_help() {
        let now = Instant::now();
        let mut l = live(Phase::Interrupted);
        l.text = "Part one, ".into();
        assert_eq!(tail(&l, "c1", now), Tail::Interrupted { text: "Part one, ".into() });
        let key = Fail { why: "The API key was not accepted: check claude.conf".into(), raw: String::new(), again: false, wait: 0, before: false };
        assert_eq!(tail(&live(Phase::Failed(key.clone())), "c1", now), Tail::Failed { why: key.why.clone(), retry: false });
        let busy = Fail { again: true, ..key };
        assert!(matches!(tail(&live(Phase::Failed(busy)), "c1", now), Tail::Failed { retry: true, .. }));
    }

    #[test]
    fn another_conversations_reply_is_not_shown_here() {
        assert_eq!(tail(&live(Phase::Writing), "c2", Instant::now()), Tail::None);
        assert_eq!(tail(&live(Phase::Writing), "", Instant::now()), Tail::None);
    }

    #[test]
    fn how_a_stored_reply_ended() {
        let a = |stop: &str, model: &str| Line::assistant("x", 1, stop, model);
        assert_eq!(meta(&a("end_turn", "claude-opus-5-5"), "claude-opus-5-5"), None);
        assert_eq!(meta(&a("end_turn", "claude-sonnet-5-5"), "claude-opus-5-5"), Some(("Answered by Sonnet 5.5".into(), Tone::Quiet)));
        assert_eq!(meta(&a("max_tokens", ""), "claude-opus-5-5").unwrap().1, Tone::Warn);
        assert!(meta(&a("max_tokens", ""), "m").unwrap().0.starts_with("Cut short"));
        assert_eq!(meta(&a("cut", ""), "m").unwrap().0, "Stopped");
        assert_eq!(meta(&a("interrupted", ""), "m").unwrap().0, "Connection lost \u{b7} part kept");
        assert_eq!(meta(&a("pause_turn", ""), "m").unwrap().0, "Ended: pause turn");
    }

    #[test]
    fn replies_split_into_prose_and_code() {
        let b = blocks("Try this:\n- one\n- two\n```\nls -l\n```\nDone.");
        assert_eq!(b, vec![Block::Prose("Try this:\n\u{2022} one\n\u{2022} two".into()), Block::Code("ls -l".into()), Block::Prose("Done.".into())]);
        // a fence still open while the reply streams
        assert_eq!(blocks("x\n```\nfn a"), vec![Block::Prose("x".into()), Block::Code("fn a".into())]);
        assert_eq!(blocks(""), vec![]);
    }
}
