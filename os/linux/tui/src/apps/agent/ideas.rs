//! "What I can do": the example requests of os/tools/agent-examples.json
//! (baked in at build time, so the page works offline), grouped in Rune
//! cards under section labels. OK copies an example into the Agent's
//! request box, to edit or send; nothing is sent from here. 1-9 jump to a
//! group.

use crate::app::{Cx, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::motion::{tok, Anim};
use crate::ui::{self, BODY_H};
use std::sync::{Mutex, OnceLock};

struct Group {
    title: String,
    examples: Vec<Example>,
}
struct Example {
    title: String,
    request: String,
}

/// The groups, read once. Through serde_json's `Value`, which devlink
/// already links in (a derived parser would add its own code).
fn groups() -> &'static [Group] {
    static G: OnceLock<Vec<Group>> = OnceLock::new();
    G.get_or_init(|| {
        let doc: serde_json::Value = serde_json::from_str(include_str!("../../../../../tools/agent-examples.json")).unwrap_or_default();
        let s = |v: &serde_json::Value, k: &str| v[k].as_str().unwrap_or("").to_string();
        let list = |v: &serde_json::Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
        list(&doc, "groups")
            .iter()
            .map(|g| Group { title: s(g, "title"), examples: list(g, "examples").iter().map(|e| Example { title: s(e, "title"), request: s(e, "request") }).collect() })
            .collect()
    })
}

/// The example picked, for the Agent screen to take when it is on top again.
static PICK: Mutex<Option<String>> = Mutex::new(None);
pub fn take_pick() -> Option<String> {
    PICK.lock().ok()?.take()
}

const INTRO: &str = "I build apps and do tasks with your apps, calls and SMS, files and the Linux tools on the card: only what Settings \u{203a} Developer turns on.";
/// A row: the example's title, then its request on one line.
const RH: i32 = 34;
/// A section label above each card, and the card's padding round its rows.
const LABEL: i32 = 17;
const PAD: i32 = 3;
const GAP: i32 = 8;

pub struct Ideas {
    /// every example in order, as (group, example)
    rows: Vec<(usize, usize)>,
    sel: usize,
    /// a digit jumped to a group: bring its label to the top
    jump: bool,
    intro: Vec<String>,
    hl: Anim,
    scroll: Anim,
    started: bool,
}

impl Ideas {
    pub fn new() -> Self {
        let rows = groups().iter().enumerate().flat_map(|(g, gr)| (0..gr.examples.len()).map(move |e| (g, e))).collect();
        let intro = ui::wrap_px(&crate::gfx::assets::R11, INTRO, ui::CX1 - ui::CX0);
        Ideas { rows, sel: 0, jump: false, intro, hl: Anim::px(0.0, tok::SNAP), scroll: Anim::px(0.0, tok::GLIDE), started: false }
    }
    fn intro_h(&self) -> i32 {
        self.intro.len() as i32 * 14 + 8
    }
    /// The top of group `g`'s label, in content coordinates.
    fn group_y(&self, g: usize) -> i32 {
        let gs = groups();
        self.intro_h() + gs[..g].iter().map(|gr| LABEL + gr.examples.len() as i32 * RH + 2 * PAD + GAP).sum::<i32>()
    }
    fn row_y(&self, (g, e): (usize, usize)) -> i32 {
        self.group_y(g) + LABEL + PAD + e as i32 * RH
    }
    fn content_h(&self) -> i32 {
        self.group_y(groups().len())
    }
    /// Scroll so the focus has context: its group's label above a group's
    /// first row (and the intro above the first group), half a row otherwise;
    /// after a digit, the group's label goes to the top.
    fn follow(&mut self) {
        let Some(&(g, e)) = self.rows.get(self.sel) else { return };
        let ry = self.row_y((g, e));
        let above = match (g, e) {
            (0, 0) => ry,
            (_, 0) => LABEL + PAD,
            _ => RH / 2,
        };
        let cur = self.scroll.target() as i32;
        let max = (self.content_h() - BODY_H).max(0);
        let s = if std::mem::take(&mut self.jump) {
            ry - above
        } else if ry - above < cur {
            ry - above
        } else if ry + RH + RH / 2 > cur + BODY_H {
            ry + RH + RH / 2 - BODY_H
        } else {
            cur
        };
        let s = s.clamp(0, max) as f64;
        if self.started {
            self.scroll.set_target(s);
            self.hl.set_target(ry as f64);
        } else {
            self.started = true;
            self.scroll.snap(s);
            self.hl.snap(ry as f64);
        }
    }
}

impl Screen for Ideas {
    fn title(&self) -> String {
        "What I can do".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        (String::new(), if self.rows.is_empty() { "" } else { "Use" }.into(), "Back".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let n = self.rows.len();
        match e {
            Ev::Press(Key::SoftR) => return Nav::Pop,
            Ev::Press(Key::Ok) => {
                let Some(&(g, x)) = self.rows.get(self.sel) else { return Nav::Stay };
                if let Ok(mut p) = PICK.lock() {
                    *p = Some(groups()[g].examples[x].request.clone());
                }
                return Nav::Pop;
            }
            Ev::Press(Key::Digit(d)) if d >= 1 => {
                if let Some(i) = self.rows.iter().position(|r| r.0 == d as usize - 1) {
                    self.sel = i;
                    self.jump = true;
                }
            }
            _ if n == 0 => {}
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => self.sel = (self.sel + n - 1) % n,
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => self.sel = (self.sel + 1) % n,
            _ => {}
        }
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.hl.advance(dt) | self.scroll.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        use crate::gfx::assets::{M13, R11};
        let t = &cx.t;
        self.follow();
        let sc = self.scroll.value().round() as i32;
        let (x, w) = (ui::GUTTER, W - 2 * ui::GUTTER);
        let old = g.clip_local(0, 0, W, BODY_H);
        for (i, l) in self.intro.iter().enumerate() {
            g.tx(&R11, ui::CX0, 14 + 14 * i as i32 - sc, l, t.dim);
        }
        let hy = self.hl.value().round() as i32 - sc;
        for (gi, gr) in groups().iter().enumerate() {
            let gy = self.group_y(gi) - sc;
            let n = gr.examples.len() as i32;
            let ch = n * RH + 2 * PAD;
            if gy + LABEL + ch < 0 || gy > BODY_H {
                continue;
            }
            ui::section(g, t, x, gy + 12, &gr.title);
            ui::surface(g, t, x, gy + LABEL, w, ch, ui::R_CARD);
            let y0 = gy + LABEL + PAD;
            // the focus glides between cards; it is drawn in the card it is over
            let focus_here = self.rows.get(self.sel).is_some_and(|r| r.0 == gi);
            for e in 1..n {
                let sy = y0 + e * RH;
                if !focus_here || sy < hy - 1 || sy > hy + RH + 1 {
                    g.hline(x + ui::PAD, sy, w - 2 * ui::PAD, t.sep);
                }
            }
            if focus_here {
                ui::focus_row(g, t, x + PAD, hy, w - 2 * PAD, RH);
            }
            for (e, ex) in gr.examples.iter().enumerate() {
                let ry = y0 + e as i32 * RH;
                g.tx_fit(&M13, ui::CX0, ry + 15, &ex.title, ui::CX1 - ui::CX0, t.ink);
                g.tx_fit(&R11, ui::CX0, ry + 28, &ex.request, ui::CX1 - ui::CX0, t.dim);
            }
        }
        g.restore_clip(old);
        // where the view is, at the screen's right edge
        let total = self.content_h();
        if total > BODY_H {
            let bh = (BODY_H * BODY_H / total).max(12);
            let by = sc * (BODY_H - bh) / (total - BODY_H).max(1);
            g.rr(W - 3, by, 2, bh, 1, t.line, 255);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn examples_load() {
        let gs = groups();
        assert_eq!(gs.len(), 9);
        assert_eq!(gs.iter().map(|g| g.examples.len()).sum::<usize>(), 27);
        assert!(gs.iter().flat_map(|g| &g.examples).all(|e| !e.title.is_empty() && e.request.len() <= 400));
    }
}
