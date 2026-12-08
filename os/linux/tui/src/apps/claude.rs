//! The Claude app: a chat with Claude over the Messages API (design
//! docs/design-rune-drawer-claude.md, section 4). This file is its first
//! screen, a Rune view: the conversations, newest first, with "New chat" on
//! top (or the setup card while claude.conf has no key), and Options (new
//! chat, model, delete, delete all). `chat` is a conversation; the rest has
//! no screen: `conf` (claude.conf), `api` (request, SSE, errors), `store`
//! (the conversations on the card) and `worker` (the request thread).

pub mod api;
pub mod chat;
pub mod conf;
pub mod store;
pub mod worker;

use crate::app::{Cx, Nav};
use crate::gfx::assets::*;
use crate::input::{Ev, Key};
use crate::notif::NKind;
use crate::rune::kit::{self, type_, Kit};
use crate::rune::{act, act_arg, act_tag, col, el, icon, row, text, Act, El, Id, Tok, View, ViewScreen, Vx, C};
use crate::ui::BODY_H;
use conf::{Conf, MODELS};
use store::{Entry, Store};
use worker::Phase;

const OPEN: u16 = 1;
const OPT: u16 = 2;
const MODEL: u16 = 3;
const CONFIRM: u16 = 4;
/// `OPEN`'s argument for the "New chat" row
const NEW: u16 = u16::MAX;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Opt {
    New,
    Model,
    Delete,
    DeleteAll,
}
const OPTS: [Opt; 4] = [Opt::New, Opt::Model, Opt::Delete, Opt::DeleteAll];

enum Sheet {
    /// about the conversation that was focused (its index), if any
    Options(Option<usize>),
    Model,
    Delete(usize),
    DeleteAll,
}

pub struct Claude {
    conf: Result<Conf, String>,
    list: Vec<Entry>,
    sheet: Option<Sheet>,
    /// the worker's generation last seen
    gen: u64,
}

pub fn screen() -> ViewScreen {
    ViewScreen::new(Claude { conf: Err(String::new()), list: Vec::new(), sheet: None, gen: 0 })
}

impl Claude {
    fn reload(&mut self, cx: &Cx) {
        self.conf = Conf::load(&cx.data);
        self.list = Store::open(&cx.data).list();
    }
    fn model(&self) -> &str {
        self.conf.as_ref().map_or(MODELS[0].0, |c| c.model.as_str())
    }
    /// The conversation a reply is being written for.
    fn answering(&self) -> Option<String> {
        let l = worker::snapshot();
        l.phase.busy().then_some(l.conv)
    }

    fn row(&self, vx: &Vx, i: usize, e: &Entry, live: bool) -> El {
        let k = vx.kit();
        let sel = vx.focused(Id::of(&e.id));
        let sub = if live {
            text("Claude is answering\u{2026}").font(type_::CAPTION).color(k.c.accent)
        } else {
            let n = if e.n == 1 { "1 message".to_string() } else { format!("{} messages", e.n) };
            let m = if e.model.is_empty() { n } else { format!("{} \u{b7} {n}", conf::name_of(&e.model)) };
            text(m).font(type_::CAPTION).color(k.c.text_muted)
        };
        let title = if e.title.is_empty() { "Untitled".to_string() } else { e.title.clone() };
        kit::list_row(k)
            .key(Id::of(&e.id))
            .on_press(act(OPEN, i as u16))
            .transition(k.motion.presence())
            .animate_layout(k.motion.reflow)
            .child(square(k, &ICON_MESSAGE, if sel { k.c.accent } else { k.c.layer_raised }, if sel { k.c.text_on_accent } else { k.c.text_muted }))
            .child(
                col().grow().shrink().ml(10).mr(5)
                    .child(row().child(text(title).font(if sel { type_::BODY_STRONG } else { type_::BODY }).truncate().grow()).child(text(super::calllog::when_str(e.updated)).font(type_::CAPTION).color(k.c.text_muted).ml(10).mt(1)))
                    .child(sub.truncate()),
            )
    }

    fn list_view(&self, vx: &Vx) -> El {
        let k = vx.kit();
        let live = self.answering();
        let new_sel = vx.focused("new");
        let new = kit::list_row(k)
            .key("new")
            .on_press(act(OPEN, NEW))
            .child(square(k, &ICON_PLUS, k.c.accent, k.c.text_on_accent))
            .child(
                col().grow().shrink().ml(10)
                    .child(text("New chat").font(if new_sel { type_::BODY_STRONG } else { type_::BODY }))
                    .child(text(format!("Ask {}", conf::name_of(self.model()))).font(type_::CAPTION).color(k.c.text_muted).truncate()),
            );
        let rows = self.list.iter().enumerate().map(|(i, e)| self.row(vx, i, e, live.as_deref() == Some(e.id.as_str())));
        let list = kit::list(k).key("chats").max_h(BODY_H - 4).animate_layout(k.motion.reflow).child(new).children(rows);
        col().w_full().h_full().px(k.gutter).pt(2).child(if self.sheet.is_some() { list.inert() } else { list })
    }

    /// The card shown while there is no key: what to put where. The key is
    /// never shown, only the line's shape.
    fn setup(&self, vx: &Vx, cx: &Cx) -> El {
        let k = vx.kit();
        let why = self.conf.as_ref().err().map_or("", |e| e.as_str());
        // a file that is there but wrong says what is wrong (never the key)
        let wrong = !why.is_empty() && why != "no claude.conf" && !why.contains("api_key is needed");
        let path = cx.data.join("claude.conf").to_string_lossy().into_owned();
        let top = 26 - type_::TITLE.ascent;
        col().w_full().h_full().px(k.gutter).pt(top)
            .child(
                row().items_center().ml(k.pad)
                    .child(el().size(32, 32).radius(10).fill(C::Mix(Tok::Accent, Tok::Panel, 48)).center().child(icon(&ICON20_SPARKLES).color(k.c.accent)))
                    .child(col().ml(10).child(text("Set up Claude").font(type_::HEADING)).child(text("One line in a file on the card").font(type_::CAPTION).color(k.c.text_muted))),
            )
            .child(
                kit::card(k).mt(10).padding(10)
                    .child(text("Put your Anthropic API key in claude.conf:").font(type_::CAPTION).color(k.c.text_muted).wrap())
                    .child(row().mt(6).px(8).h(24).items_center().radius(k.radius.sm).fill(k.c.layer_raised).child(icon(&ICON_KEY).color(k.c.accent).mr(6)).child(text("api_key=sk-ant-\u{2026}").font(type_::BODY).truncate()))
                    .child(text("in the folder of agent.conf:").font(type_::CAPTION).color(k.c.text_muted).mt(8))
                    .child(text(path).font(type_::LABEL).truncate().mt(1))
                    .child(text("Copy the file over USB or devlink; a key is too long to type here.").font(type_::CAPTION).color(k.c.text_muted).wrap().mt(8)),
            )
            .maybe(wrong.then(|| {
                row().mt(6).mx(k.pad).items_start().gap(6).child(icon(&ICON_ALERT).color(k.c.danger)).child(text(why.to_string()).font(type_::CAPTION).color(k.c.danger).wrap())
            }))
            .child(row().mt(8).mx(k.pad).items_center().gap(6).child(icon(&ICON_LOCK).color(k.c.text_muted)).child(text("The key is never shown here.").font(type_::CAPTION).color(k.c.text_muted).truncate()))
    }

    fn overlay(&self, vx: &Vx) -> Option<El> {
        let k = vx.kit();
        Some(match self.sheet.as_ref()? {
            Sheet::Options(about) => kit::menu(
                k,
                "Options",
                OPTS.into_iter().filter(|o| match o {
                    Opt::Delete => about.is_some(),
                    Opt::DeleteAll => !self.list.is_empty(),
                    _ => true,
                })
                .map(|o| {
                    let (label, ic): (&str, &'static [u8]) = match o {
                        Opt::New => ("New chat", &ICON_PLUS),
                        Opt::Model => ("Model", &ICON_SPARKLES),
                        Opt::Delete => ("Delete chat", &ICON_TRASH),
                        Opt::DeleteAll => ("Delete all chats", &ICON_TRASH),
                    };
                    let it = kit::menu_item(k, label, Some(ic), matches!(o, Opt::Delete | Opt::DeleteAll)).key(o as usize).on_press(act(OPT, o as u16));
                    if o == Opt::Model {
                        it.child(text(conf::name_of(self.model()).to_string()).font(type_::CAPTION).color(k.c.text_muted).ml(6))
                    } else {
                        it
                    }
                }),
            ),
            Sheet::Model => kit::menu(
                k,
                "Model",
                MODELS.iter().enumerate().map(|(i, (id, name))| kit::menu_item(k, *name, None, false).key(Id::of("model").mix(i as u64)).on_press(act(MODEL, i as u16)).child(kit::radio(*id == self.model()))),
            ),
            Sheet::Delete(i) => {
                let title = self.list.get(*i).map_or(String::new(), |e| e.title.clone());
                kit::dialog(k, "Delete this chat?", format!("\u{201c}{}\u{201d} is removed from the memory card.", crate::gfx::fit(&R11, &title, 150)), confirm(vx, "Delete"))
            }
            Sheet::DeleteAll => {
                let n = self.list.len();
                kit::dialog(k, if n == 1 { "Delete the chat?".to_string() } else { format!("Delete all {n} chats?") }, "They are removed from the memory card.", confirm(vx, "Delete all"))
            }
        })
    }

    fn on_opt(&mut self, o: Opt, about: Option<usize>, vx: &mut Vx, cx: &mut Cx) -> Nav {
        self.sheet = None;
        match o {
            Opt::New => return Nav::Push(Box::new(chat::screen(""))),
            Opt::Model => {
                self.sheet = Some(Sheet::Model);
                vx.set_focus(Id::of("model").mix(MODELS.iter().position(|m| m.0 == self.model()).unwrap_or(0) as u64));
            }
            Opt::Delete | Opt::DeleteAll => {
                let busy = self.answering();
                let hit = match (o, about) {
                    (Opt::Delete, Some(i)) => busy.is_some_and(|c| self.list.get(i).is_some_and(|e| e.id == c)),
                    _ => busy.is_some(),
                };
                if hit {
                    cx.say("Claude is still answering: wait or stop it");
                } else {
                    self.sheet = Some(if o == Opt::Delete { Sheet::Delete(about.unwrap_or(0)) } else { Sheet::DeleteAll });
                    vx.set_focus("no");
                }
            }
        }
        Nav::Stay
    }
}

/// An icon on a small rounded square (rows).
fn square(k: &Kit, ic: &'static [u8], bg: C, fg: C) -> El {
    el().size(26, 26).ml(3).radius(k.radius.md).fill(bg).motion(k.motion.control).padding(6).child(icon(ic).color(fg))
}

/// Cancel and a red confirm, the focused one filled.
fn confirm(vx: &Vx, yes: &'static str) -> [El; 2] {
    let k = vx.kit();
    [kit::dialog_button(k, "Cancel", vx.focused("no"), false).key("no").on_press(act(CONFIRM, 0)), kit::dialog_button(k, yes, vx.focused("yes"), true).key("yes").on_press(act(CONFIRM, 1))]
}

impl View for Claude {
    fn title(&self) -> String {
        "Claude".into()
    }
    fn enter(&mut self, cx: &mut Cx) {
        worker::init(&cx.data);
        self.reload(cx);
    }
    fn stamp(&self, _cx: &Cx) -> u64 {
        // the "answering" line and the times ("14:05" turns into "19/11")
        let now = unsafe { libc::time(std::ptr::null_mut()) } as u64;
        Id(0).mix(worker::generation()).mix(now / 3600).0
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        // a reply that ended moves its chat to the top
        let g = worker::generation();
        if std::mem::replace(&mut self.gen, g) != g && !worker::snapshot().phase.busy() {
            self.list = Store::open(&cx.data).list();
        }
        Nav::Stay
    }
    fn keys(&self, vx: &Vx, _cx: &Cx) -> (String, String, String) {
        match &self.sheet {
            Some(Sheet::Delete(_) | Sheet::DeleteAll) => (String::new(), "OK".into(), "Cancel".into()),
            Some(_) => (String::new(), "Select".into(), "Back".into()),
            None if self.conf.is_err() => (String::new(), "Check".into(), "Back".into()),
            None if self.list.is_empty() => ("Options".into(), "New".into(), "Back".into()),
            None => ("Options".into(), if vx.focus_act() == Some(act(OPEN, NEW)) { "New" } else { "Open" }.into(), "Back".into()),
        }
    }
    fn key(&mut self, e: Ev, vx: &mut Vx, cx: &mut Cx) -> Option<Nav> {
        if self.sheet.is_some() {
            return match e {
                Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) => {
                    self.sheet = None;
                    Some(Nav::Stay)
                }
                _ if crate::apps::arrow(e).is_some() || e == Ev::Press(Key::Ok) => None,
                _ => Some(Nav::Stay),
            };
        }
        match e {
            Ev::Press(Key::SoftR) => Some(Nav::Pop),
            Ev::Press(Key::Ok) if self.conf.is_err() => {
                self.reload(cx);
                if let Err(e) = &self.conf {
                    cx.say(if e == "no claude.conf" { "No claude.conf on the card yet".to_string() } else { e.clone() });
                }
                Some(Nav::Stay)
            }
            Ev::Press(Key::Ok) if self.list.is_empty() => Some(Nav::Push(Box::new(chat::screen("")))),
            Ev::Press(Key::SoftL) if self.conf.is_ok() => {
                let about = vx.focus_act().filter(|&a| act_arg(a) != NEW).map(|a| act_arg(a) as usize);
                self.sheet = Some(Sheet::Options(about));
                Some(Nav::Stay)
            }
            _ => None,
        }
    }
    fn on(&mut self, a: Act, vx: &mut Vx, cx: &mut Cx) -> Nav {
        let arg = act_arg(a);
        match act_tag(a) {
            OPEN if arg == NEW => Nav::Push(Box::new(chat::screen(""))),
            OPEN => self.list.get(arg as usize).map_or(Nav::Stay, |e| Nav::Push(Box::new(chat::screen(&e.id)))),
            OPT => {
                let about = match self.sheet {
                    Some(Sheet::Options(a)) => a,
                    _ => None,
                };
                OPTS.get(arg as usize).map_or(Nav::Stay, |&o| self.on_opt(o, about, vx, cx))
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
                Nav::Stay
            }
            CONFIRM => {
                let store = Store::open(&cx.data);
                let done = match (self.sheet.take(), arg) {
                    (Some(Sheet::Delete(i)), 1) => self.list.get(i).map(|e| store.delete(&e.id).map(|_| "Chat deleted")),
                    (Some(Sheet::DeleteAll), 1) => Some(store.delete_all().map(|_| "All chats deleted")),
                    _ => None,
                };
                match done {
                    Some(Ok(m)) => cx.say(m),
                    Some(Err(e)) => cx.say(e),
                    None => {}
                }
                self.list = store.list();
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn view(&self, vx: &Vx, cx: &Cx) -> El {
        let k = vx.kit();
        let body = if self.conf.is_err() {
            self.setup(vx, cx)
        } else if self.list.is_empty() && self.sheet.is_none() {
            kit::empty(k, "No chats yet", "Press OK to ask Claude something")
        } else {
            self.list_view(vx)
        };
        col().w_full().h_full().child(body).maybe(self.overlay(vx))
    }
}

/// The Claude app's background work (apps::card): while a reply is in
/// flight the process stays when its screen closes ("Claude is answering").
/// A reply that ends while its chat is not on screen (or the app is not)
/// is said in Alerts, whose OK opens the chat (`wtui-apps claude <id>`).
pub fn background(cx: &mut Cx, shown: bool) -> Option<super::card::Bg> {
    let busy = worker::snapshot().phase.busy();
    notify_end(cx, shown);
    busy.then(|| super::card::Bg { label: "Claude is answering\u{2026}".into(), playing: None })
}

fn notify_end(cx: &mut Cx, shown: bool) {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    static GEN: AtomicU64 = AtomicU64::new(0);
    static BUSY: AtomicBool = AtomicBool::new(false);
    let g = worker::generation();
    if g == 0 || GEN.swap(g, Ordering::Relaxed) == g {
        return;
    }
    let l = worker::snapshot();
    let was = BUSY.swap(l.phase.busy(), Ordering::Relaxed);
    if !was || l.phase.busy() || (shown && chat::is_open(&l.conv)) {
        return;
    }
    let first = |s: &str| crate::gfx::fit(&R11, s.lines().find(|l| !l.trim().is_empty()).unwrap_or(""), 400);
    let (title, body) = match &l.phase {
        Phase::Done if l.stop == "refusal" => ("Claude declined", "Claude declined to answer that.".to_string()),
        Phase::Done => ("Claude replied", first(&l.text)),
        Phase::Interrupted => ("Claude: connection lost", "Part of the reply came. Open to keep it or ask again.".to_string()),
        Phase::Failed(f) => ("Claude did not answer", f.why.clone()),
        _ => return,
    };
    cx.notifs.post(NKind::Info, title, body, format!("{}{}", NOTIF_PREFIX, l.conv));
}

pub use super::notifs::CLAUDE_PREFIX as NOTIF_PREFIX;
