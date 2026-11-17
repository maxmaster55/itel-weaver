//! One Agent chat, as a conversation: what was asked on the right (the
//! accent bubble, as in Messages), the agent's answer on the left next to
//! the mascot, the phone's own note when sending is stuck or failed (in
//! words, with what the network said under it), and the app when it is
//! there. Options: retry, play the recording, delete this chat, delete
//! all chats. Deleting also closes the chat's GitHub issue, which this
//! phone opened with the owner's token; the confirm says so.

use super::store::{self, Req, St};
use super::{chip, chip_color, when};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::theme::Theme;
use crate::ui::{self, List, BODY_H};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Act {
    Retry,
    Play,
    Delete,
    Clear,
}

enum Ov {
    None,
    Menu(List, Vec<Act>),
    Confirm(Act),
}

pub struct Chat {
    id: String,
    r: Option<Req>,
    gen: u64,
    scroll: i32,
    /// the content's height at the last draw, to stop the scroll
    content_h: i32,
    ov: Ov,
}

const LH: i32 = 16;

impl Chat {
    pub fn new(id: String) -> Self {
        Chat { id, r: None, gen: 0, scroll: 0, content_h: 0, ov: Ov::None }
    }
    fn sync(&mut self) {
        if store::generation() == self.gen {
            return;
        }
        let (gen, reqs) = store::snapshot();
        self.gen = gen;
        self.r = reqs.into_iter().find(|r| r.id == self.id);
    }
    fn acts(&self, cx: &Cx) -> Vec<Act> {
        let Some(r) = &self.r else { return vec![Act::Clear] };
        let mut v = Vec::new();
        if r.can_retry() {
            v.push(Act::Retry);
        }
        if r.voice > 0.0 && store::voice_of(&cx.data, &r.id).exists() {
            v.push(Act::Play);
        }
        v.extend([Act::Delete, Act::Clear]);
        v
    }
    fn retry(&mut self, cx: &mut Cx) {
        match store::retry(&self.id) {
            Ok(()) => cx.say("Trying again"),
            Err(e) => cx.say(e),
        }
    }
    fn open_app(&self, cx: &mut Cx) -> Nav {
        let Some(r) = self.r.as_ref().filter(|r| r.st == St::Done && !r.app.is_empty()) else { return Nav::Stay };
        let p = super::apps_dir(cx).join(format!("{}.wasm", r.app));
        match super::super::wapps::open_file(&p, cx) {
            Ok(s) => Nav::Push(s),
            Err(e) => {
                cx.say(e);
                Nav::Stay
            }
        }
    }
    fn act(&mut self, a: Act, cx: &mut Cx) -> Nav {
        match a {
            Act::Retry => self.retry(cx),
            Act::Play => {
                // the music engine plays PCM: unpack the take to a scratch file
                let out = cx.data.join("agent/play.wav");
                match super::voice::playable(&store::voice_of(&cx.data, &self.id), &out) {
                    Ok(()) => {
                        cx.snd.stop();
                        crate::media::play_list(vec![out], 0, cx.host);
                    }
                    Err(e) => cx.say(e),
                }
            }
            Act::Delete | Act::Clear => self.ov = Ov::Confirm(a),
        }
        Nav::Stay
    }
    fn confirmed(&mut self, a: Act, cx: &mut Cx) -> Nav {
        if a == Act::Delete {
            match store::delete(&self.id) {
                Ok(Some(n)) => cx.say(format!("Deleted \u{b7} closing issue #{n}")),
                Ok(None) => cx.say("Chat deleted"),
                Err(e) => cx.say(e),
            }
        } else {
            let n = store::clear();
            cx.say(match n {
                0 => "All chats deleted".to_string(),
                1 => "Deleted \u{b7} closing 1 issue".into(),
                n => format!("Deleted \u{b7} closing {n} issues"),
            });
        }
        Nav::Pop
    }
}

impl Screen for Chat {
    fn title(&self) -> String {
        // main.rs keys the Agent's foreground on this title
        "Chat".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match &self.ov {
            Ov::Menu(..) => (String::new(), "Select".into(), "Close".into()),
            Ov::Confirm(_) => (String::new(), "Delete".into(), "Cancel".into()),
            Ov::None => {
                let mid = match &self.r {
                    Some(r) if r.st == St::Done && !r.app.is_empty() => "Open",
                    Some(r) if r.can_retry() => r.retry_word(),
                    _ => "",
                };
                ("Options".into(), mid.into(), "Back".into())
            }
        }
    }
    fn enter(&mut self, _cx: &mut Cx) {
        self.gen = 0;
        self.sync();
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        store::foreground();
        self.sync();
        super::react(cx);
        cx.mascot.agent_busy = store::busy();
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match std::mem::replace(&mut self.ov, Ov::None) {
            Ov::Menu(mut list, acts) => {
                match e {
                    Ev::Press(Key::Ok) => return self.act(acts[list.sel], cx),
                    Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) => {}
                    _ => {
                        if let Some(k) = super::super::arrow(e) {
                            list.key(k);
                        }
                        self.ov = Ov::Menu(list, acts);
                    }
                }
                return Nav::Stay;
            }
            Ov::Confirm(a) => {
                return match e {
                    Ev::Press(Key::Ok) => self.confirmed(a, cx),
                    Ev::Press(Key::SoftR) | Ev::Press(Key::SoftL) => Nav::Stay,
                    _ => {
                        self.ov = Ov::Confirm(a);
                        Nav::Stay
                    }
                };
            }
            Ov::None => {}
        }
        match e {
            Ev::Press(Key::SoftR) => Nav::Pop,
            Ev::Press(Key::SoftL) => {
                let acts = self.acts(cx);
                let mut l = List::new();
                l.n = acts.len();
                self.ov = Ov::Menu(l, acts);
                Nav::Stay
            }
            Ev::Press(Key::Ok) => {
                if self.r.as_ref().is_some_and(|r| r.can_retry()) {
                    self.retry(cx);
                    return Nav::Stay;
                }
                self.open_app(cx)
            }
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => {
                self.scroll = (self.scroll - 24).max(0);
                Nav::Stay
            }
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => {
                self.scroll = (self.scroll + 24).min((self.content_h - BODY_H + 8).max(0));
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        let open = self.r.as_ref().is_some_and(|r| r.st.open() || r.st == St::Sending);
        match &mut self.ov {
            Ov::Menu(l, _) => l.advance(dt) | open,
            _ => open,
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let Some(r) = self.r.clone() else {
            ui::empty(g, t, cx, "Chat deleted", "Back to the list");
            return;
        };
        let old = g.clip_local(0, 0, W, BODY_H);
        let end = conversation(g, cx, &r, 8 - self.scroll);
        g.restore_clip(old);
        self.content_h = end + self.scroll;
        if self.content_h > BODY_H {
            // where the view is in a long chat
            let bh = (BODY_H * BODY_H / self.content_h).max(12);
            let by = self.scroll * (BODY_H - bh) / (self.content_h - BODY_H).max(1);
            g.rr(W - 3, by, 2, bh, 1, t.line, 255);
        }
        match &mut self.ov {
            Ov::None => {}
            Ov::Menu(list, acts) => sheet(g, t, list, acts, &r),
            Ov::Confirm(a) => confirm(g, t, *a, &r),
        }
    }
}

/// The chat from the top at `y`; returns where it ends.
fn conversation(g: &mut Canvas, cx: &Cx, r: &Req, mut y: i32) -> i32 {
    use crate::gfx::assets::{ICON_MIC, M11, R11, R13};
    let t = &cx.t;
    let maxw = W * 3 / 4 - 12;

    // what was asked: the accent bubble on the right
    let lines = if r.text.is_empty() { Vec::new() } else { ui::wrap_px(&R13, &r.text, maxw - 20) };
    let rtl = crate::gfx::rtl(&r.text);
    let voice = r.voice > 0.0;
    let vline = format!("Voice \u{b7} {:.0} s", r.voice);
    let bw = lines.iter().map(|l| crate::gfx::tw(&R13, l)).max().unwrap_or(0).max(if voice { crate::gfx::tw(&M11, &vline) + 20 } else { 0 }) + 20;
    let bh = lines.len() as i32 * LH + if voice { 20 } else { 0 } + 10;
    let x = W - ui::GUTTER - bw;
    g.rr(x, y, bw, bh, 12, t.accent, 255);
    for i in 0..5 {
        g.fill(x + bw - 6 + i, y + bh - 5 + i, 5 - i, 1, t.accent);
    }
    let mut ty = y + 17;
    if voice {
        g.icon(x + 9, y + 6, &ICON_MIC, t.on_accent);
        g.tx(&M11, x + 29, y + 18, &vline, t.on_accent);
        ty += 20;
    }
    for (i, l) in lines.iter().enumerate() {
        g.tx_para(&R13, x + 10, bw - 20, ty + LH * i as i32, l, rtl, t.on_accent);
    }
    y += bh + 6;
    // its chip and time under it, on the right
    let ts = when(r, cx.prefs.clock24);
    let cw = chip(g, t, W - ui::GUTTER - 2, y, r);
    g.tx_right(&R11, W - ui::GUTTER - 2 - cw - 6, y + 11, &ts, t.dim);
    y += 24;

    // the agent's answer: the mascot and a card bubble on the left
    let mut said: Vec<(String, bool, bool)> = Vec::new(); // (line, dim label, rtl)
    if !r.heard.is_empty() || !r.heard_ar.is_empty() {
        said.push(("I understood".into(), true, false));
        for p in [&r.heard, &r.heard_ar] {
            for l in ui::wrap_px(&R13, p, W - 92).into_iter().filter(|_| !p.is_empty()) {
                said.push((l, false, crate::gfx::rtl(p)));
            }
        }
        if !r.msg.is_empty() {
            said.push((String::new(), false, false));
        }
    }
    for l in ui::wrap_px(&R13, &r.msg, W - 92).into_iter().filter(|_| !r.msg.is_empty()) {
        said.push((l, false, crate::gfx::rtl(&r.msg)));
    }
    let typing = r.st.open();
    if !said.is_empty() || typing {
        let ax = ui::GUTTER + 34;
        let aw = if said.is_empty() { 52 } else { W - ax - ui::GUTTER };
        let ah = said.iter().map(|(l, _, _)| if l.is_empty() { 6 } else { LH }).sum::<i32>() + if typing && !said.is_empty() { 18 } else { 0 } + if said.is_empty() { 26 } else { 10 };
        cx.mascot.draw(g, t, ui::GUTTER, y + ah - 30, 28, false, ui::calm());
        ui::bubble(g, t, ax, y, aw, ah, y + ah - 14);
        let mut ly = y + 17;
        for (l, label, rtl) in &said {
            if l.is_empty() {
                ly += 6;
                continue;
            }
            if *label {
                g.tx(&M11, ax + 10, ly - 1, l, t.dim);
            } else {
                g.tx_para(&R13, ax + 10, aw - 20, ly, l, *rtl, t.ink);
            }
            ly += LH;
        }
        if typing {
            // still working: three dots that breathe
            let ph = (cx.mascot.now() / 300) as i32;
            for i in 0..3 {
                let on = (ph % 3) == i;
                g.disc(ax + 16 + i * 10, ly - 4 + if said.is_empty() { 0 } else { -2 }, 3, if on { t.accent } else { mix(t.dim, t.card, 120) });
            }
        }
        y += ah + 10;
    }

    // the phone's note: sending, stuck or failed, in words
    if matches!(r.st, St::Sending | St::Failed) || !r.check_err.is_empty() {
        y = note(g, t, r, y);
    }

    // the app, when it is here
    if r.st == St::Done && !r.app.is_empty() {
        use crate::gfx::assets::{ICON_APPS, SB13};
        let h = 46;
        ui::card(g, t, ui::GUTTER + 2, y + 2, W - 2 * ui::GUTTER - 4, h, true);
        ui::tile(g, t, ui::CX0, y + 9, 32, r.app.len(), &ICON_APPS, false);
        g.tx_fit(&SB13, ui::CX0 + 42, y + 22, &r.app, W - ui::CX0 - 70, t.ink);
        g.tx(&R11, ui::CX0 + 42, y + 37, "installed \u{b7} OK opens it", t.dim);
        y += h + 12;
    }

    // where it lives on GitHub
    if !r.link.is_empty() {
        let s = match r.link.rsplit_once("/issues/") {
            Some((_, n)) => format!("GitHub issue #{n}"),
            None => "Claude Code session".into(),
        };
        g.tx_center(&R11, W / 2, y + 10, &s, t.dim);
        y += 18;
    }
    y
}

/// The phone's own note: why it is not sent (yet), what the network said,
/// and what to do.
fn note(g: &mut Canvas, t: &Theme, r: &Req, y: i32) -> i32 {
    use crate::gfx::assets::{M13, R11};
    let c = if r.st == St::Sending || r.st.open() { chip_color(t, r) } else { t.danger };
    let head = if r.st.open() { format!("Can't check for a reply: {}", r.check_err) } else { r.line() };
    let x = ui::GUTTER;
    let w = W - 2 * ui::GUTTER;
    let mut body: Vec<String> = Vec::new();
    if !r.raw.is_empty() && !r.st.open() {
        body.extend(ui::wrap_px(&R11, &r.raw, w - 28).into_iter().take(3));
    }
    let hint = match r.st {
        St::Sending if r.waiting() => "Kept on the phone until GitHub has it. OK tries now.",
        St::Sending => "Kept on the phone until GitHub has it.",
        St::Failed if r.link.is_empty() => "Not sent. OK sends it again (same request).",
        St::Failed => "OK fetches the app again.",
        _ => "Checking again shortly.",
    };
    body.extend(ui::wrap_px(&R11, hint, w - 28));
    let heads = ui::wrap_px(&M13, &head, w - 28);
    let heads: Vec<String> = heads.into_iter().take(2).collect();
    let h = heads.len() as i32 * LH + body.len() as i32 * 13 + 14;
    g.rr(x, y, w, h, ui::R_CARD, mix(c, t.panel, 28), 255);
    g.rr(x + 6, y + 8, 3, h - 16, 1, c, 255);
    let mut ly = y + 18;
    for l in &heads {
        g.tx(&M13, x + 16, ly, l, t.ink);
        ly += LH;
    }
    for (i, l) in body.iter().enumerate() {
        let last = i + 1 == body.len();
        g.tx(&R11, x + 16, ly - 2, l, if last { t.ink } else { t.dim });
        ly += 13;
    }
    y + h + 10
}

fn label(a: Act, r: &Req) -> &'static str {
    match a {
        Act::Retry => r.retry_word(),
        Act::Play => "Play the recording",
        Act::Delete => "Delete this chat",
        Act::Clear => "Delete all chats",
    }
}

/// A scrim over the chat, then a sheet from the bottom.
fn scrim(g: &mut Canvas, t: &Theme) {
    g.fill_a(0, 0, W, BODY_H, t.ground, 170);
}

fn sheet(g: &mut Canvas, t: &Theme, list: &mut List, acts: &[Act], r: &Req) {
    use crate::gfx::assets::{ICON_PLAY, ICON_SEND, ICON_TRASH, M11, M13};
    scrim(g, t);
    let rh = 28;
    let h = acts.len() as i32 * rh + 32;
    let y = BODY_H - h - ui::GUTTER;
    g.shadow(ui::GUTTER, y, W - 2 * ui::GUTTER, h, ui::R_CARD, 0x000000, 90);
    g.rr(ui::GUTTER, y, W - 2 * ui::GUTTER, h, ui::R_CARD, t.panel, 255);
    g.tx(&M11, ui::CX0, y + 16, "Options", t.dim);
    list.draw(g, t, ui::GUTTER + 4, y + 24, W - 2 * ui::GUTTER - 8, acts.len() as i32 * rh, rh, |g, i, ry, _| {
        let a = acts[i];
        let (icon, c): (&[u8], _) = match a {
            Act::Retry => (&ICON_SEND, t.accent),
            Act::Play => (&ICON_PLAY, t.ink),
            Act::Delete | Act::Clear => (&ICON_TRASH, t.danger),
        };
        g.icon(ui::CX0, ry + 6, icon, c);
        g.tx(&M13, ui::CX0 + 24, ry + 18, label(a, r), if matches!(a, Act::Delete | Act::Clear) { t.danger } else { t.ink });
    });
}

fn confirm(g: &mut Canvas, t: &Theme, a: Act, r: &Req) {
    use crate::gfx::assets::{ICON_TRASH, R11, SB13};
    scrim(g, t);
    let (q, what) = if a == Act::Delete {
        let s = match store::issue_to_close(r) {
            Some(n) => format!("It goes from this phone, and GitHub issue #{n}, which this phone opened, is closed."),
            None => "It goes from this phone; nothing changes on GitHub.".into(),
        };
        ("Delete this chat?".to_string(), s)
    } else {
        let (_, all) = store::snapshot();
        let n = all.iter().filter(|r| store::issue_to_close(r).is_some()).count();
        let s = match n {
            0 => "They go from this phone; nothing changes on GitHub.".to_string(),
            1 => "They go from this phone, and the one GitHub issue they opened is closed.".into(),
            n => format!("They go from this phone, and the {n} GitHub issues they opened are closed."),
        };
        (if all.len() == 1 { "Delete the only chat?".to_string() } else { format!("Delete all {} chats?", all.len()) }, s)
    };
    let w = W - 2 * ui::GUTTER - 12;
    let lines = ui::wrap_px(&R11, &what, w - 24);
    let h = 70 + lines.len() as i32 * 14;
    let (x, y) = (ui::GUTTER + 6, (BODY_H - h) / 2);
    g.shadow(x, y, w, h, ui::R_CARD, 0x000000, 110);
    g.rr(x, y, w, h, ui::R_CARD, t.panel, 255);
    g.disc(W / 2, y + 22, 14, mix(t.danger, t.panel, 60));
    g.icon(W / 2 - 8, y + 14, &ICON_TRASH, t.danger);
    g.tx_center(&SB13, W / 2, y + 56, &q, t.ink);
    for (i, l) in lines.iter().enumerate() {
        g.tx_center(&R11, W / 2, y + 74 + 14 * i as i32, l, t.dim);
    }
}
