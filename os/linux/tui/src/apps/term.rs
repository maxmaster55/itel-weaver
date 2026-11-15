//! Terminal: a shell on a pty, with a line typed on the keypad.
//!
//! Three input modes (# cycles):
//!   T9   one press per letter; the words that fit the keys come up (commands
//!        on PATH, files where the shell is, the history, phone words). </>
//!        pick one, 0 takes it and types a space, OK takes it and runs.
//!   abc  multi-tap (2 = a b c 2), for words the dictionary does not know.
//!   123  digits.
//! * types symbols (tap again for the next: | > & ; $ " ' ...). The right
//! soft key deletes (hold: clear). Up/Down walk the history. Red sends
//! Ctrl-C (or clears the line); hold red to leave.
//!
//! Quick (left soft key on an empty word): a list of saved commands
//! (<data>/term_snippets.txt, one per line, editable) and the recent history.
//! OK puts the command on the line to edit, green runs it, 1-9 jump.

use super::{arrow, blink};
use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::t9::{self, Dict, MultiTap};
use crate::ui::{self, BODY_H};
use std::time::{Duration, Instant};

const COLS: usize = 39;
const MAXLINES: usize = 400;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    T9,
    Abc,
    Num,
}

pub struct Term {
    pty: i32,
    pid: i32,
    lines: Vec<String>,
    esc: u8,
    dead: bool,
    last_out: Instant,
    line: String,
    mode: Mode,
    seq: Vec<u8>,
    cands: Vec<String>,
    ci: usize,
    dict: Dict,
    tap: MultiTap,
    sym: Option<(usize, Instant)>,
    hist: Vec<String>,
    hpos: usize,
    data: std::path::PathBuf,
    scroll: usize,
    /// the Quick list when open: (commands, selected, first shown)
    quick: Option<(Vec<String>, usize, usize)>,
}

const SNIPPETS: &str = "phoned status
atc AT+CSQ
atc AT+COPS?
tail -n 30 /tmp/mocord.log
tail -n 30 /tmp/phoned.log
dmesg | tail -n 30
free
df -h
ip addr
ping -c 3 8.8.8.8
cat /sys/class/power_supply/battery/capacity
ls -l /sdcard/
wota info
wcnctl info
uptime
";

impl Term {
    pub fn new() -> Self {
        Term {
            pty: -1,
            pid: 0,
            lines: vec![String::new()],
            esc: 0,
            dead: false,
            last_out: Instant::now(),
            line: String::new(),
            mode: Mode::T9,
            seq: Vec::new(),
            cands: Vec::new(),
            ci: 0,
            dict: Dict::new(),
            tap: MultiTap::new(t9::Mode::Lower, true),
            sym: None,
            hist: Vec::new(),
            hpos: 0,
            data: Default::default(),
            scroll: 0,
            quick: None,
        }
    }

    fn start(&mut self) {
        unsafe {
            let m = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
            if m < 0 || libc::grantpt(m) < 0 || libc::unlockpt(m) < 0 {
                self.feed(b"pty failed\n");
                return;
            }
            let mut name = [0 as libc::c_char; 64];
            if libc::ptsname_r(m, name.as_mut_ptr(), name.len()) != 0 {
                self.feed(b"ptsname failed\n");
                return;
            }
            let ws = libc::winsize { ws_row: 25, ws_col: COLS as u16, ws_xpixel: 0, ws_ypixel: 0 };
            libc::ioctl(m, libc::TIOCSWINSZ, &ws);
            let sh = std::env::var("WTUI_SHELL").unwrap_or_else(|_| "/bin/sh".into());
            let sh = std::ffi::CString::new(sh).unwrap();
            let arg0 = std::ffi::CString::new("sh").unwrap();
            let pid = libc::fork();
            if pid == 0 {
                libc::setsid();
                let s = libc::open(name.as_ptr(), libc::O_RDWR);
                libc::ioctl(s, libc::TIOCSCTTY, 0);
                libc::dup2(s, 0);
                libc::dup2(s, 1);
                libc::dup2(s, 2);
                if s > 2 {
                    libc::close(s);
                }
                libc::close(m);
                std::env::set_var("TERM", "dumb");
                std::env::set_var("PS1", "# ");
                std::env::set_var("COLUMNS", COLS.to_string());
                let argv = [arg0.as_ptr(), std::ptr::null()];
                libc::execv(sh.as_ptr(), argv.as_ptr());
                libc::_exit(127);
            }
            libc::fcntl(m, libc::F_SETFL, libc::O_NONBLOCK);
            self.pty = m;
            self.pid = pid;
            self.dead = false;
        }
    }

    fn newline(&mut self) {
        self.lines.push(String::new());
        if self.lines.len() > MAXLINES {
            self.lines.drain(..self.lines.len() - MAXLINES);
        }
    }
    fn feed(&mut self, b: &[u8]) {
        for &c in b {
            match self.esc {
                1 => {
                    self.esc = if c == b'[' { 2 } else { 0 };
                    continue;
                }
                2 => {
                    if (0x40..=0x7e).contains(&c) {
                        self.esc = 0;
                    }
                    continue;
                }
                _ => {}
            }
            match c {
                27 => self.esc = 1,
                b'\n' => self.newline(),
                b'\r' => {}
                8 => {
                    self.lines.last_mut().unwrap().pop();
                }
                b'\t' => {
                    let l = self.lines.last_mut().unwrap();
                    while l.len() % 8 != 0 || l.is_empty() {
                        l.push(' ');
                        if l.len() >= COLS {
                            break;
                        }
                    }
                }
                32..=126 | 128..=255 => {
                    if self.lines.last().unwrap().chars().count() >= COLS {
                        self.newline();
                    }
                    let ch = if c < 127 { c as char } else { '?' };
                    self.lines.last_mut().unwrap().push(ch);
                }
                _ => {}
            }
        }
    }
    fn send(&self, s: &[u8]) {
        if self.pty >= 0 {
            unsafe { libc::write(self.pty, s.as_ptr() as _, s.len()) };
        }
    }

    /// Words from PATH, the shell's folder and the history.
    fn fill_dict(&mut self, cx: &Cx) {
        let mut d = Dict::new();
        let path = std::env::var("PATH").unwrap_or_else(|_| "/bin:/sbin:/usr/bin:/usr/sbin".into());
        for dir in path.split(':') {
            if let Ok(rd) = std::fs::read_dir(dir) {
                for e in rd.flatten().take(800) {
                    d.add(&e.file_name().to_string_lossy(), 4);
                }
            }
        }
        // busybox applets work in the shell even without links on PATH
        if let Ok(o) = std::process::Command::new("busybox").arg("--list").output() {
            for w in String::from_utf8_lossy(&o.stdout).lines() {
                d.add(w.trim(), 3);
            }
        }
        for h in &self.hist {
            for w in h.split_whitespace() {
                d.add(w, 25);
            }
        }
        self.dict = d;
        self.cwd_words();
        let _ = cx;
    }
    fn cwd_words(&mut self) {
        let cwd = std::fs::read_link(format!("/proc/{}/cwd", self.pid)).unwrap_or_else(|_| "/".into());
        if let Ok(rd) = std::fs::read_dir(&cwd) {
            for e in rd.flatten().take(300) {
                self.dict.add(&e.file_name().to_string_lossy(), 12);
            }
        }
    }

    fn recompute(&mut self) {
        self.cands = self.dict.candidates(&self.seq, 8);
        if self.cands.is_empty() && !self.seq.is_empty() {
            self.cands.push(Dict::fallback(&self.seq));
        }
        self.ci = 0;
    }
    /// The word being typed: the chosen candidate cut to the keys typed
    /// (the rest shows as a grey suggestion).
    fn word(&self) -> (String, String) {
        let Some(c) = self.cands.get(self.ci) else { return (String::new(), String::new()) };
        let n = self.seq.len();
        (c.chars().take(n).collect(), c.chars().skip(n).collect())
    }
    /// Take the candidate (whole) into the line.
    fn commit(&mut self, space: bool) {
        if let Some(c) = self.cands.get(self.ci).cloned() {
            self.line.push_str(&c);
            self.dict.add(&c, 3);
        }
        self.seq.clear();
        self.cands.clear();
        if space {
            self.line.push(' ');
        }
    }
    fn run(&mut self, cx: &mut Cx) {
        if !self.seq.is_empty() {
            self.commit(false);
        }
        if self.dead {
            self.lines.push(String::new());
            self.start();
            return;
        }
        let l = self.line.trim_end().to_string();
        self.line.clear();
        self.scroll = 0;
        self.send(format!("{l}\n").as_bytes());
        if !l.is_empty() {
            if self.hist.last() != Some(&l) {
                self.hist.push(l.clone());
                use std::io::Write;
                if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(self.data.join("term_history.txt")) {
                    let _ = writeln!(f, "{l}");
                }
            }
            for w in l.split_whitespace() {
                self.dict.add(w, 25);
            }
        }
        self.hpos = self.hist.len();
        if !l.is_empty() {
            cx.mascot.react(crate::mascot::Ev::CmdRun);
        }
    }
    fn open_quick(&mut self) {
        let f = self.data.join("term_snippets.txt");
        let txt = match std::fs::read_to_string(&f) {
            Ok(t) => t,
            Err(_) => {
                let _ = std::fs::write(&f, SNIPPETS);
                SNIPPETS.to_string()
            }
        };
        let mut v: Vec<String> = Vec::new();
        let saved = txt.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
        // the newest few history lines, the saved commands, then older history
        let recent = self.hist.iter().rev().map(String::as_str);
        for l in recent.clone().take(6).chain(saved).chain(recent.skip(6).take(30)) {
            if !v.iter().any(|x| x == l) {
                v.push(l.to_string());
            }
        }
        if !v.is_empty() {
            self.quick = Some((v, 0, 0));
        }
    }
    fn quick_key(&mut self, e: Ev, cx: &mut Cx) {
        let Some((v, sel, _)) = self.quick.as_mut() else { return };
        let n = v.len();
        match e {
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => *sel = (*sel + n - 1) % n,
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => *sel = (*sel + 1) % n,
            Ev::Press(Key::Digit(d)) if d >= 1 && (d as usize) <= n => *sel = d as usize - 1,
            Ev::Press(Key::Ok) | Ev::Press(Key::Call) => {
                let c = v[*sel].clone();
                self.quick = None;
                self.seq.clear();
                self.cands.clear();
                self.line = c;
                if e == Ev::Press(Key::Call) {
                    self.run(cx);
                }
            }
            Ev::Press(Key::SoftR) | Ev::Press(Key::End) | Ev::Press(Key::SoftL) => self.quick = None,
            _ => {}
        }
    }
    fn mode_name(&self) -> &'static str {
        match self.mode {
            Mode::T9 => "T9",
            Mode::Abc => "abc",
            Mode::Num => "123",
        }
    }
}

impl Drop for Term {
    fn drop(&mut self) {
        if self.pid > 0 {
            unsafe {
                libc::kill(-self.pid, libc::SIGHUP);
                libc::kill(self.pid, libc::SIGKILL);
                libc::waitpid(self.pid, std::ptr::null_mut(), libc::WNOHANG);
            }
        }
        if self.pty >= 0 {
            unsafe { libc::close(self.pty) };
        }
    }
}

impl Screen for Term {
    fn title(&self) -> String {
        "Terminal".into()
    }
    fn kind(&self) -> Kind {
        Kind::Term
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.quick.is_some() {
            return ("".into(), "Edit".into(), "Close".into());
        }
        let l = if self.mode == Mode::T9 && !self.seq.is_empty() { "Take" } else { "Quick" };
        let r = if self.line.is_empty() && self.seq.is_empty() { "" } else { "Del" };
        (l.into(), "Run".into(), r.into())
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.pty < 0 {
            self.data = cx.data.clone();
            self.hist = std::fs::read_to_string(cx.path("term_history.txt")).unwrap_or_default().lines().map(String::from).collect();
            if self.hist.len() > 200 {
                self.hist.drain(..self.hist.len() - 200);
            }
            self.hpos = self.hist.len();
            self.start();
            self.fill_dict(cx);
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.quick.is_some() {
            self.quick_key(e, cx);
            return Nav::Stay;
        }
        // symbols on *, in every mode
        if let Ev::Press(Key::Star) = e {
            if !self.seq.is_empty() {
                self.commit(false);
            }
            let syms: Vec<char> = t9::SYMBOLS.chars().collect();
            match self.sym {
                Some((i, at)) if at.elapsed() < Duration::from_millis(1000) => {
                    self.line.pop();
                    let n = (i + 1) % syms.len();
                    self.line.push(syms[n]);
                    self.sym = Some((n, Instant::now()));
                }
                _ => {
                    self.line.push(syms[0]);
                    self.sym = Some((0, Instant::now()));
                }
            }
            return Nav::Stay;
        }
        if matches!(e, Ev::Press(_)) {
            self.sym = None;
        }
        match e {
            Ev::Press(Key::Hash) => {
                if !self.seq.is_empty() {
                    self.commit(false);
                }
                self.mode = match self.mode {
                    Mode::T9 => Mode::Abc,
                    Mode::Abc => Mode::Num,
                    Mode::Num => Mode::T9,
                };
                self.tap = MultiTap::new(if self.mode == Mode::Num { t9::Mode::Digit } else { t9::Mode::Lower }, true);
                return Nav::Stay;
            }
            Ev::Press(Key::Ok) | Ev::Press(Key::Call) => {
                self.run(cx);
                return Nav::Stay;
            }
            Ev::Press(Key::End) => {
                if !self.line.is_empty() || !self.seq.is_empty() {
                    self.line.clear();
                    self.seq.clear();
                    self.cands.clear();
                } else {
                    self.send(b"\x03");
                }
                return Nav::Stay;
            }
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.seq.pop().is_some() {
                    self.recompute();
                } else if self.line.pop().is_none() && matches!(e, Ev::Press(_)) {
                    // nothing to delete: leave
                    return Nav::Pop;
                }
                self.tap.settle();
                return Nav::Stay;
            }
            Ev::Long(Key::SoftR) => {
                self.line.clear();
                self.seq.clear();
                self.cands.clear();
                return Nav::Stay;
            }
            Ev::Press(Key::SoftL) => {
                if !self.seq.is_empty() {
                    self.commit(false);
                } else {
                    self.open_quick();
                }
                return Nav::Stay;
            }
            _ => {}
        }
        if let Some(k) = arrow(e) {
            match k {
                Key::Left | Key::Right if !self.cands.is_empty() => {
                    let n = self.cands.len();
                    self.ci = if k == Key::Right { (self.ci + 1) % n } else { (self.ci + n - 1) % n };
                }
                Key::Up if self.seq.is_empty() && !self.hist.is_empty() => {
                    self.hpos = self.hpos.saturating_sub(1);
                    self.line = self.hist[self.hpos].clone();
                }
                Key::Down if self.seq.is_empty() => {
                    if self.hpos + 1 < self.hist.len() {
                        self.hpos += 1;
                        self.line = self.hist[self.hpos].clone();
                    } else {
                        self.hpos = self.hist.len();
                        self.line.clear();
                    }
                }
                Key::Left if self.seq.is_empty() => self.scroll = (self.scroll + 5).min(self.lines.len().saturating_sub(5)),
                Key::Right if self.seq.is_empty() => self.scroll = self.scroll.saturating_sub(5),
                _ => {}
            }
            return Nav::Stay;
        }
        match self.mode {
            Mode::T9 => match e {
                Ev::Press(Key::Digit(0)) => {
                    if self.seq.is_empty() {
                        self.line.push(' ');
                    } else {
                        self.commit(true);
                    }
                }
                Ev::Press(Key::Digit(d)) => {
                    if self.seq.is_empty() {
                        // words after the first: refresh the folder's names
                        if self.line.ends_with(' ') {
                            self.cwd_words();
                        }
                    }
                    self.seq.push(d);
                    self.recompute();
                }
                Ev::Long(Key::Digit(d)) => {
                    // hold: the digit itself
                    if self.seq.last() == Some(&d) {
                        self.seq.pop();
                        if !self.seq.is_empty() {
                            self.commit(false);
                        }
                        self.cands.clear();
                    }
                    self.line.push((b'0' + d) as char);
                }
                _ => {}
            },
            _ => {
                if let Some(Some(ed)) = self.tap.key(e) {
                    t9::apply(&mut self.line, ed, 400);
                }
            }
        }
        Nav::Stay
    }
    fn advance(&mut self, _dt: f64) -> bool {
        if self.pty >= 0 {
            let mut b = [0u8; 4096];
            loop {
                let n = unsafe { libc::read(self.pty, b.as_mut_ptr() as _, b.len()) };
                if n > 0 {
                    self.feed(&b[..n as usize].to_vec());
                    self.last_out = Instant::now();
                    continue;
                }
                if n == 0 || (n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EIO)) {
                    unsafe {
                        libc::close(self.pty);
                        libc::waitpid(self.pid, std::ptr::null_mut(), 0);
                    }
                    self.pty = -1;
                    self.pid = 0;
                    self.dead = true;
                    self.feed(b"\n[shell exited - OK starts a new one]\n");
                }
                break;
            }
        }
        // keep polling quickly while output flows
        self.last_out.elapsed() < Duration::from_millis(400)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let input_y = BODY_H - 14;
        let cand_y = input_y - 14;
        let rows = ((cand_y - 4) / 10) as usize;
        // output
        let n = self.lines.len();
        let end = n.saturating_sub(self.scroll);
        let start = end.saturating_sub(rows);
        for (i, l) in self.lines[start..end].iter().enumerate() {
            let c = if l.starts_with("# ") || l.starts_with("$ ") { t.accent } else { t.ink };
            g.text_mono(2, 2 + 10 * i as i32, l, c);
        }
        if self.scroll > 0 {
            g.text_right(W - 2, 2, &format!("-{}", self.scroll), t.warn);
        }
        // candidates row
        g.fill(0, cand_y - 2, W, 13, t.bar);
        let mut x = 2;
        let mode = self.mode_name();
        x += ui::keycap(g, t, x, cand_y, mode) + 4;
        if self.mode == Mode::T9 && !self.cands.is_empty() {
            for (i, c) in self.cands.iter().enumerate() {
                let w = 6 * c.chars().count() as i32 + 6;
                if x + w > W {
                    break;
                }
                if i == self.ci {
                    g.rfill(x - 1, cand_y - 1, w, 11, t.sel);
                    g.text(x + 2, cand_y, c, t.accent);
                } else {
                    g.text(x + 2, cand_y, c, t.dim);
                }
                x += w + 2;
            }
        } else if self.mode == Mode::T9 {
            g.text(x, cand_y, "0 space  * symbols  # mode", t.faint);
        } else if let Some((set, idx)) = self.tap.pending() {
            for (i, ch) in set.iter().enumerate() {
                let s = ch.to_string();
                if i == idx {
                    g.fill(x, cand_y - 1, 6, 11, t.accent);
                    g.text(x, cand_y, &s, t.on_accent);
                } else {
                    g.text(x, cand_y, &s, t.dim);
                }
                x += 7;
            }
        }
        // the input line: "> " + line + typed part + grey rest
        g.fill(0, input_y - 1, W, 14, t.ground);
        g.hline(0, input_y - 2, W, t.line);
        let (typed, rest) = self.word();
        let prompt = if self.dead { "x " } else { "> " };
        let full = format!("{}{}", self.line, typed);
        let room = COLS - 2;
        let n = full.chars().count();
        let vis: String = full.chars().skip(n.saturating_sub(room)).collect();
        let mut x = 2 + g.text_mono(2, input_y + 1, prompt, t.accent);
        let lw = 6 * vis.chars().count().saturating_sub(typed.chars().count()) as i32;
        g.text_mono(x, input_y + 1, &vis, t.ink);
        if !typed.is_empty() {
            // underline the word being typed
            g.hline(x + lw, input_y + 11, 6 * typed.chars().count() as i32, t.accent);
        }
        x += 6 * vis.chars().count() as i32;
        let restv: String = rest.chars().take(((W - x) / 6).max(0) as usize).collect();
        g.text_mono(x, input_y + 1, &restv, t.faint);
        if blink() && self.seq.is_empty() {
            g.fill(x, input_y + 1, 5, 10, t.accent);
        }
        // the Quick list, over the output
        if let Some((v, sel, top)) = self.quick.as_mut() {
            let rows = ((cand_y - 34) / 12) as usize;
            if *sel < *top {
                *top = *sel;
            } else if *sel >= *top + rows {
                *top = *sel + 1 - rows;
            }
            g.fill(0, 0, W, cand_y - 2, t.ground);
            ui::panel(g, t, 2, 6, W - 4, cand_y - 10, "quick commands");
            for i in *top..(*top + rows).min(v.len()) {
                let y = 14 + (i - *top) as i32 * 12;
                if i == *sel {
                    g.rfill(5, y - 1, W - 10, 12, t.sel);
                }
                let tag = if i < 9 { format!("{}", i + 1) } else { " ".into() };
                g.text(8, y, &tag, t.faint);
                g.text_fit(20, y, &v[i], COLS - 5, if i == *sel { t.accent } else { t.ink });
            }
            g.text(8, cand_y - 14, "OK edit  green run", t.faint);
        }
    }
}
