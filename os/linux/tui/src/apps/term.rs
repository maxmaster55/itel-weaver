//! Terminal: a shell on a pty, with a line typed on the keypad.
//!
//! Three input modes (# cycles):
//!   T9   one press per letter; the words that fit the keys come up: after
//!        a known command its own flags and subcommands first ([`args`]),
//!        in a path the names in that folder, then commands on PATH, files
//!        where the shell is, the history, phone words. </> pick one, 0
//!        takes it and types a space, Take (left soft key) takes it alone,
//!        OK takes it and runs. 1 alone offers `/` first; after a `/` with
//!        nothing typed the folder's names come up by themselves (</> cycle,
//!        Take goes into a folder).
//!   abc  multi-tap (2 = a b c 2), for words the dictionary does not know.
//!   123  digits.
//! * types symbols (tap again for the next: | > & ; $ " ' ...). Hold * for
//! Pieces: a keypad of common parts (| grep, > file, 2>&1, "…", $(…) ...),
//! one key each; a pair leaves the cursor inside.
//! </> move the cursor in the line (with no line they scroll the output).
//! The right soft key deletes before the cursor (hold: clear). Up/Down walk
//! the history. Red sends Ctrl-C (or clears the line); hold red to leave.
//!
//! Quick (left soft key on an empty word): the agent's recent commands, a
//! list of saved commands (<data>/term_snippets.txt, one per line, editable)
//! and the recent history. OK puts the command on the line to edit, green
//! runs it, 1-9 jump.
//!
//! Ask (green on an empty line): say what the command should do, typed in
//! multi-tap or spoken (green or Speak). The Agent's backend (apps/agent,
//! docs/phone-agent.md) answers with one command, which lands on the line to check and
//! edit; nothing runs until OK. A strip above the keys says where the
//! request is; without data it waits on the phone and goes when data is back.

use super::agent::{self, store, voice};
use super::{arrow, blink, Field};
use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::assets::{M11, M13, R11, R13};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::mascot::Ev as M;
use crate::t9::{self, Dict, MultiTap};
use crate::ui::{self, BODY_H};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use store::{Req, St};

mod args;

const COLS: usize = 39;
const MAXLINES: usize = 400;
/// The longest Ask request typed.
const ASK_MAX: usize = 200;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    T9,
    Abc,
    Num,
}

/// Hold *: one key per common piece of a command, in keypad order (1-9, *,
/// 0, #): (shown, typed before the cursor, typed after it).
const PIECES: [(&str, &str, &str); 12] = [
    ("| grep", " | grep ", ""),
    ("| head", " | head -n 20", ""),
    ("| tail", " | tail -n 20", ""),
    ("> file", " > ", ""),
    (">> file", " >> ", ""),
    ("2>&1", " 2>&1", ""),
    ("\"\u{2026}\"", "\"", "\""),
    ("'\u{2026}'", "'", "'"),
    ("$(\u{2026})", "$(", ")"),
    ("&&", " && ", ""),
    ("/sdcard", "/sdcard/", ""),
    ("| wc -l", " | wc -l", ""),
];
const PIECE_KEYS: [&str; 12] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "*", "0", "#"];

fn piece_of(k: Key) -> Option<usize> {
    match k {
        Key::Digit(d @ 1..=9) => Some(d as usize - 1),
        Key::Star => Some(9),
        Key::Digit(0) => Some(10),
        Key::Hash => Some(11),
        _ => None,
    }
}

/// An agent's answer as one line (several lines joined with `;`).
fn one_line(cmd: &str) -> String {
    cmd.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("; ")
}

/// The Ask sheet: what the command should do, typed or spoken.
struct Ask {
    field: Field,
    rec: Option<voice::Rec>,
    /// why asking cannot work (no agent.conf)
    problem: Option<String>,
    /// a data route when the sheet opened
    online: bool,
}

/// The command request being followed: its id, the store's generation last
/// seen, and the request as then.
struct Waiting {
    id: String,
    gen: u64,
    req: Option<Req>,
}

pub struct Term {
    pty: i32,
    pid: i32,
    lines: Vec<String>,
    esc: u8,
    dead: bool,
    last_out: Instant,
    /// the line before the cursor; `after` is the rest
    line: String,
    after: String,
    mode: Mode,
    seq: Vec<u8>,
    cands: Vec<String>,
    ci: usize,
    dict: Dict,
    tap: MultiTap,
    sym: Option<(usize, Instant)>,
    hist: Vec<String>,
    hpos: usize,
    data: PathBuf,
    scroll: usize,
    /// the Quick list when open: (commands, selected, first shown)
    quick: Option<(Vec<String>, usize, usize)>,
    /// the Pieces keypad is open
    pieces: bool,
    ask: Option<Ask>,
    waiting: Option<Waiting>,
    /// the names of the folder last completed in: (folder, folders only, names)
    names: Option<(PathBuf, bool, Vec<String>)>,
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
            after: String::new(),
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
            pieces: false,
            ask: None,
            waiting: None,
            names: None,
        }
    }

    fn start(&mut self) {
        unsafe {
            let m = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
            if m < 0 {
                self.feed(b"pty failed\n");
                return;
            }
            if libc::grantpt(m) < 0 || libc::unlockpt(m) < 0 {
                libc::close(m);
                self.feed(b"pty failed\n");
                return;
            }
            let mut name = [0 as libc::c_char; 64];
            if libc::ptsname_r(m, name.as_mut_ptr(), name.len()) != 0 {
                libc::close(m);
                self.feed(b"ptsname failed\n");
                return;
            }
            let ws = libc::winsize { ws_row: 25, ws_col: COLS as u16, ws_xpixel: 0, ws_ypixel: 0 };
            libc::ioctl(m, libc::TIOCSWINSZ, &ws);
            let sh = std::env::var("WTUI_SHELL").unwrap_or_else(|_| "/bin/sh".into());
            let sh = std::ffi::CString::new(sh).unwrap();
            let arg0 = std::ffi::CString::new("sh").unwrap();
            // Prepare environment strings before fork() so the child performs
            // only async-signal-safe syscalls (no allocator/env locks).
            let mut env_buf: Vec<std::ffi::CString> = std::env::vars()
                .filter(|(k, _)| !matches!(k.as_str(), "TERM" | "PS1" | "COLUMNS"))
                .filter_map(|(k, v)| std::ffi::CString::new(format!("{k}={v}")).ok())
                .collect();
            env_buf.push(std::ffi::CString::new("TERM=dumb").unwrap());
            env_buf.push(std::ffi::CString::new("PS1=# ").unwrap());
            env_buf.push(std::ffi::CString::new(format!("COLUMNS={COLS}")).unwrap());
            let mut envp: Vec<*const libc::c_char> = env_buf.iter().map(|s| s.as_ptr()).collect();
            envp.push(std::ptr::null());
            let pid = libc::fork();
            if pid < 0 {
                libc::close(m);
                self.feed(b"fork failed\n");
                return;
            }
            if pid == 0 {
                libc::setsid();
                let s = libc::open(name.as_ptr(), libc::O_RDWR);
                if s < 0 {
                    libc::_exit(127);
                }
                libc::ioctl(s, libc::TIOCSCTTY, 0);
                libc::dup2(s, 0);
                libc::dup2(s, 1);
                libc::dup2(s, 2);
                if s > 2 {
                    libc::close(s);
                }
                libc::close(m);
                let argv = [arg0.as_ptr(), std::ptr::null()];
                libc::execve(sh.as_ptr(), argv.as_ptr(), envp.as_ptr());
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
    fn fill_dict(&mut self) {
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
    }
    /// The shell's folder.
    fn cwd(&self) -> PathBuf {
        std::fs::read_link(format!("/proc/{}/cwd", self.pid)).unwrap_or_else(|_| "/".into())
    }
    fn cwd_words(&mut self) {
        if let Ok(rd) = std::fs::read_dir(self.cwd()) {
            for e in rd.flatten().take(300) {
                self.dict.add(&e.file_name().to_string_lossy(), 12);
            }
        }
    }
    /// The names in the folder `dir` (as typed), read once per folder.
    fn names(&mut self, dir: &str, dirs_only: bool) -> &[String] {
        let p = args::resolve(dir, &self.cwd());
        if !matches!(&self.names, Some((q, d, _)) if *q == p && *d == dirs_only) {
            let v = args::list(&p, dirs_only);
            self.names = Some((p, dirs_only, v));
        }
        self.names.as_ref().map_or(&[], |n| &n.2)
    }

    /// The candidates for the keys typed; with none typed and the cursor at
    /// the end of a path, the folder's names. The pick stays when the list
    /// does not change (so </> cycling survives a redraw of the list).
    fn recompute(&mut self) {
        let line = self.line.clone();
        let ctx = args::Ctx::of(&line);
        let mut c = match ctx.dir() {
            Some(_) if self.seq.is_empty() && !self.after.is_empty() => Vec::new(),
            Some(dir) => {
                let seq = self.seq.clone();
                args::fitting(self.names(dir, ctx.dirs_only()).iter().map(String::as_str), ctx.stem(), &seq, 40)
            }
            None if self.seq.is_empty() => Vec::new(),
            None => {
                let mut c = args::fitting(ctx.args(), ctx.token, &self.seq, 8);
                for w in self.dict.candidates(&self.seq, 8) {
                    if !c.contains(&w) {
                        c.push(w);
                    }
                }
                c.truncate(8);
                c
            }
        };
        if c.is_empty() && !self.seq.is_empty() {
            c.push(Dict::fallback(&self.seq));
        }
        if c != self.cands {
            self.cands = c;
            self.ci = 0;
        }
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
            // a name in a folder is no word to learn
            if args::Ctx::of(&self.line).dir().is_none() {
                self.dict.add(&c, 3);
            }
            self.line.push_str(&c);
        }
        self.seq.clear();
        self.cands.clear();
        if space {
            self.line.push(' ');
        }
    }
    /// A piece at the cursor: `before` goes before it, `after` after it (a
    /// pair's closing half). A leading space is dropped where one is.
    fn insert(&mut self, before: &str, after: &str) {
        let b = if self.line.is_empty() || self.line.ends_with(' ') { before.trim_start() } else { before };
        self.line.push_str(b);
        self.after.insert_str(0, after);
    }
    fn clear_line(&mut self) {
        self.line.clear();
        self.after.clear();
        self.seq.clear();
        self.cands.clear();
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
        let l = format!("{}{}", self.line, self.after).trim_end().to_string();
        self.clear_line();
        self.scroll = 0;
        // files may have come or gone
        self.names = None;
        if self.waiting.as_ref().is_some_and(|w| w.req.as_ref().is_some_and(|r| !r.st.open() && r.st != St::Sending)) {
            self.waiting = None;
        }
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
        let (_, reqs) = store::snapshot();
        let asked: Vec<String> = reqs.iter().filter_map(|r| r.command()).map(one_line).take(3).collect();
        let saved = txt.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
        // the agent's newest answers, the newest few history lines, the
        // saved commands, then older history
        let recent = self.hist.iter().rev().map(String::as_str);
        for l in asked.iter().map(String::as_str).chain(recent.clone().take(6)).chain(saved).chain(recent.skip(6).take(30)) {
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
                self.clear_line();
                self.line = c;
                if e == Ev::Press(Key::Call) {
                    self.run(cx);
                }
            }
            Ev::Press(Key::SoftR) | Ev::Press(Key::End) | Ev::Press(Key::SoftL) => self.quick = None,
            _ => {}
        }
    }
    fn pieces_key(&mut self, e: Ev) {
        let Ev::Press(k) = e else { return };
        self.pieces = false;
        if let Some(i) = piece_of(k) {
            if !self.seq.is_empty() {
                self.commit(false);
            }
            let (_, before, after) = PIECES[i];
            self.insert(before, after);
        }
    }

    // ------------------------------------------------------------ ask

    fn open_ask(&mut self) {
        let problem = store::conf().err().map(|e| format!("Can't ask: {}", if e.is_empty() { "the Agent is not set up" } else { &e }));
        self.ask = Some(Ask { field: Field::new(t9::Mode::Lower, ASK_MAX), rec: None, problem, online: crate::net::data_route() });
    }
    fn ask_key(&mut self, e: Ev, cx: &mut Cx) {
        let Some(a) = self.ask.as_mut() else { return };
        if a.rec.is_some() {
            match e {
                Ev::Press(Key::Ok | Key::Call | Key::SoftL) => self.ask_voice(cx),
                Ev::Press(Key::SoftR | Key::End) => {
                    if let Some(r) = a.rec.take() {
                        let p = r.path.clone();
                        r.stop();
                        let _ = std::fs::remove_file(p);
                    }
                }
                _ => {}
            }
            return;
        }
        let typed = !a.field.s.trim().is_empty();
        match e {
            Ev::Press(Key::Ok) if typed => {
                let words = a.field.s.clone();
                self.submit(&words, None, cx);
            }
            Ev::Press(Key::Ok) => cx.say("Type a few words first"),
            Ev::Press(Key::Call) if typed => {
                let words = a.field.s.clone();
                self.submit(&words, None, cx);
            }
            Ev::Press(Key::Call | Key::SoftL) => self.listen(cx),
            Ev::Press(Key::End) => self.ask = None,
            Ev::Press(Key::SoftR) if a.field.s.is_empty() => self.ask = None,
            _ => {
                a.field.key(e);
            }
        }
    }
    fn listen(&mut self, cx: &mut Cx) {
        let Some(a) = self.ask.as_mut() else { return };
        if let Some(p) = &a.problem {
            cx.say(p.clone());
            return;
        }
        crate::media::stop();
        match voice::Rec::start(cx.data.join("agent/term-take.wav")) {
            Ok(r) => {
                a.rec = Some(r);
                cx.mascot.react(M::Listening);
            }
            Err(e) => cx.say(e),
        }
    }
    /// Stop listening and send the take, with any typed words as a note.
    fn ask_voice(&mut self, cx: &mut Cx) {
        let Some(a) = self.ask.as_mut() else { return };
        let Some(r) = a.rec.take() else { return };
        let path = r.path.clone();
        let secs = r.stop();
        if secs < 0.8 {
            let _ = std::fs::remove_file(&path);
            cx.say("Too short; speak again");
            return;
        }
        let note = a.field.s.clone();
        self.submit(&note, Some((path, secs)), cx);
    }
    fn submit(&mut self, words: &str, take: Option<(PathBuf, f64)>, cx: &mut Cx) {
        let text = format!("{} {}", store::COMMAND, words.trim());
        match store::submit(&text, take.as_ref().map(|(p, s)| (p.as_path(), *s))) {
            Ok(id) => {
                self.ask = None;
                self.waiting = Some(Waiting { id, gen: 0, req: None });
                cx.mascot.react(M::AgentSent);
                cx.say(if crate::net::data_route() { "Asked the agent" } else { "No data: sends when back" });
            }
            Err(e) => cx.say(e),
        }
    }
    /// Follow the request: the answer goes on the line.
    fn follow(&mut self, cx: &mut Cx) {
        let Some(w) = self.waiting.as_mut() else { return };
        if w.req.as_ref().is_none_or(|r| r.st.open() || r.st == St::Sending) {
            store::foreground();
        }
        let gen = store::generation();
        if gen == w.gen {
            return;
        }
        w.gen = gen;
        let (_, reqs) = store::snapshot();
        // deleted on the Agent screen: nothing to wait for
        let Some(r) = reqs.into_iter().find(|r| r.id == w.id) else {
            self.waiting = None;
            return;
        };
        if let Some(cmd) = r.command() {
            let cmd = one_line(cmd);
            self.waiting = None;
            self.put(&cmd, cx);
            return;
        }
        if matches!(r.st, St::Failed | St::Declined) && w.req.as_ref().is_none_or(|o| o.st != r.st) {
            cx.mascot.react(M::AgentFailed);
        }
        w.req = Some(r);
    }
    /// The agent's command onto the line, to check and edit; never run. A
    /// line being typed goes to the history (Up brings it back).
    fn put(&mut self, cmd: &str, cx: &mut Cx) {
        let old = format!("{}{}", self.line, self.after).trim_end().to_string();
        self.clear_line();
        self.line = cmd.to_string();
        self.scroll = 0;
        if !old.is_empty() {
            self.hist.push(old.clone());
        }
        self.hpos = self.hist.len();
        cx.mascot.react(M::AgentReady);
        cx.say(if old.is_empty() { "Check it; OK runs it" } else { "Up brings your line back" });
    }

    fn mode_name(&self) -> &'static str {
        match self.mode {
            Mode::T9 => "T9",
            Mode::Abc => "abc",
            Mode::Num => "123",
        }
    }

    /// The line's own keys (no sheet open).
    fn line_key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        // hold *: the Pieces keypad (the tap's first symbol goes again)
        if let Ev::Long(Key::Star) = e {
            if matches!(self.sym, Some((0, _))) {
                self.line.pop();
            }
            self.sym = None;
            self.pieces = true;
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
        let empty = self.line.is_empty() && self.after.is_empty() && self.seq.is_empty();
        match e {
            Ev::Press(Key::Hash) => {
                if !self.seq.is_empty() {
                    self.commit(false);
                }
                self.cands.clear();
                self.mode = match self.mode {
                    Mode::T9 => Mode::Abc,
                    Mode::Abc => Mode::Num,
                    Mode::Num => Mode::T9,
                };
                self.tap = MultiTap::new(if self.mode == Mode::Num { t9::Mode::Digit } else { t9::Mode::Lower }, true);
                return Nav::Stay;
            }
            Ev::Press(Key::Call) if empty && !self.dead => {
                self.open_ask();
                return Nav::Stay;
            }
            Ev::Press(Key::Ok) | Ev::Press(Key::Call) => {
                self.run(cx);
                return Nav::Stay;
            }
            Ev::Press(Key::End) => {
                if !empty {
                    self.clear_line();
                } else if self.waiting.as_ref().is_some_and(|w| w.req.as_ref().is_some_and(|r| matches!(r.st, St::Failed | St::Declined))) {
                    self.waiting = None;
                } else {
                    self.send(b"\x03");
                }
                return Nav::Stay;
            }
            Ev::Press(Key::SoftR) | Ev::Repeat(Key::SoftR) => {
                if self.seq.pop().is_some() {
                    self.recompute();
                } else if self.line.pop().is_some() {
                    // deleted before cursor
                } else if !self.after.is_empty() {
                    // cursor at col 0 with text after it: forward-delete so SoftR never stalls
                    self.after.remove(0);
                } else if matches!(e, Ev::Press(_)) {
                    // nothing to delete: leave
                    return Nav::Pop;
                }
                self.tap.settle();
                return Nav::Stay;
            }
            Ev::Long(Key::SoftR) => {
                self.clear_line();
                return Nav::Stay;
            }
            Ev::Press(Key::SoftL) => {
                if self.mode == Mode::T9 && !self.cands.is_empty() {
                    self.commit(false);
                } else {
                    self.open_quick();
                }
                return Nav::Stay;
            }
            _ => {}
        }
        if let Some(k) = arrow(e) {
            // Left on the first of the folder's names closes them and moves on
            let cycle = !self.cands.is_empty() && !(k == Key::Left && self.seq.is_empty() && self.ci == 0);
            match k {
                Key::Left | Key::Right if cycle => {
                    let n = self.cands.len();
                    self.ci = if k == Key::Right { (self.ci + 1) % n } else { (self.ci + n - 1) % n };
                }
                Key::Up if self.seq.is_empty() && !self.hist.is_empty() => {
                    self.hpos = self.hpos.saturating_sub(1);
                    self.line = self.hist[self.hpos].clone();
                    self.after.clear();
                }
                Key::Down if self.seq.is_empty() => {
                    self.after.clear();
                    if self.hpos + 1 < self.hist.len() {
                        self.hpos += 1;
                        self.line = self.hist[self.hpos].clone();
                    } else {
                        self.hpos = self.hist.len();
                        self.line.clear();
                    }
                }
                // the cursor; at the ends of the line the output scrolls
                Key::Left if self.seq.is_empty() => match self.line.pop() {
                    Some(c) => {
                        self.after.insert(0, c);
                        self.tap.settle();
                    }
                    None => self.scroll = (self.scroll + 5).min(self.lines.len().saturating_sub(5)),
                },
                Key::Right if self.seq.is_empty() => {
                    if self.after.is_empty() {
                        self.scroll = self.scroll.saturating_sub(5);
                    } else {
                        self.line.push(self.after.remove(0));
                        self.tap.settle();
                    }
                }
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
                    // words after the first: refresh the folder's names
                    if self.seq.is_empty() && self.line.ends_with(' ') {
                        self.cwd_words();
                    }
                    self.seq.push(d);
                    self.recompute();
                }
                Ev::Long(Key::Digit(d)) => {
                    // hold: the digit itself
                    if self.seq.last() == Some(&d) {
                        self.seq.pop();
                        if self.seq.is_empty() {
                            self.cands.clear();
                        } else {
                            self.recompute();
                            self.commit(false);
                        }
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
}

impl Drop for Term {
    fn drop(&mut self) {
        if self.pid > 0 {
            unsafe {
                libc::kill(-self.pid, libc::SIGHUP);
                libc::kill(-self.pid, libc::SIGKILL);
                libc::waitpid(self.pid, std::ptr::null_mut(), 0);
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
        if let Some(a) = &self.ask {
            return match (&a.rec, a.field.s.is_empty()) {
                (Some(_), _) => ("".into(), "Send".into(), "Cancel".into()),
                (None, empty) => ("Speak".into(), "Ask".into(), if empty { "Close" } else { "Del" }.into()),
            };
        }
        if self.pieces {
            return ("".into(), "".into(), "Close".into());
        }
        if self.quick.is_some() {
            return ("".into(), "Edit".into(), "Close".into());
        }
        let l = if self.mode == Mode::T9 && !self.cands.is_empty() { "Take" } else { "Quick" };
        let r = if self.line.is_empty() && self.after.is_empty() && self.seq.is_empty() { "Back" } else { "Del" };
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
            self.fill_dict();
        }
        // a command asked for on an earlier visit and not answered yet
        if self.waiting.is_none() {
            let (_, reqs) = store::snapshot();
            if let Some(r) = reqs.iter().find(|r| r.text.starts_with(store::COMMAND) && (r.st.open() || r.st == St::Sending)) {
                self.waiting = Some(Waiting { id: r.id.clone(), gen: 0, req: None });
            }
        }
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        // the take's cap, or a capture that stopped by itself (a call came)
        if let Some(r) = self.ask.as_mut().and_then(|a| a.rec.as_mut()) {
            let why = r.failed().or_else(|| (r.secs() >= voice::MAX_S).then(|| format!("{} s is the most", voice::MAX_S)));
            if let Some(why) = why {
                cx.say(why);
                self.ask_voice(cx);
            }
        }
        self.follow(cx);
        Nav::Stay
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if self.ask.is_some() {
            self.ask_key(e, cx);
            return Nav::Stay;
        }
        if self.quick.is_some() {
            self.quick_key(e, cx);
            return Nav::Stay;
        }
        let nav = if self.pieces {
            self.pieces_key(e);
            Nav::Stay
        } else {
            self.line_key(e, cx)
        };
        // with no word typed: the folder's names after a `/`
        if self.mode == Mode::T9 && self.seq.is_empty() && self.quick.is_none() {
            self.recompute();
        }
        nav
    }
    fn advance(&mut self, _dt: f64) -> bool {
        let mut capped = false;
        if self.pty >= 0 {
            // Cap bytes drained per frame so continuous output (`yes`, logs)
            // never blocks the UI thread past HANG_MS or starves Ctrl-C.
            const MAX_PER_FRAME: usize = 16 * 1024;
            let mut b = [0u8; 4096];
            let mut total = 0usize;
            loop {
                let n = unsafe { libc::read(self.pty, b.as_mut_ptr() as _, b.len()) };
                if n > 0 {
                    let n = n as usize;
                    self.feed(&b[..n]);
                    self.last_out = Instant::now();
                    total += n;
                    if total >= MAX_PER_FRAME {
                        capped = true;
                        break;
                    }
                    continue;
                }
                if n == 0 || (n < 0 && std::io::Error::last_os_error().raw_os_error() == Some(libc::EIO)) {
                    unsafe {
                        libc::close(self.pty);
                        if self.pid > 0 {
                            libc::waitpid(self.pid, std::ptr::null_mut(), libc::WNOHANG);
                        }
                    }
                    self.pty = -1;
                    self.pid = 0;
                    self.dead = true;
                    self.feed(b"\n[shell exited - OK starts a new one]\n");
                }
                break;
            }
        }
        // keep polling quickly while output flows, and keep the meter moving
        capped || self.last_out.elapsed() < Duration::from_millis(400) || self.ask.as_ref().is_some_and(|a| a.rec.is_some())
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let input_y = BODY_H - 14;
        let cand_y = input_y - 14;
        // the request strip sits above the candidates while there is one
        let strip_y = cand_y - 16;
        let out_end = if self.waiting.is_some() { strip_y } else { cand_y - 2 };
        let rows = ((out_end - 2) / 10) as usize;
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
        if let Some(w) = &self.waiting {
            strip(g, cx, strip_y, w.req.as_ref());
        }
        // candidates row
        g.fill(0, cand_y - 2, W, 13, t.bar);
        let mut x = 2;
        let mode = self.mode_name();
        x += ui::keycap(g, t, x, cand_y, mode) + 4;
        if self.mode == Mode::T9 && !self.cands.is_empty() {
            let w = |c: &String| 6 * c.chars().count() as i32 + 8;
            // scroll the row so the pick is in view
            let mut first = 0;
            while first < self.ci && self.cands[first..=self.ci].iter().map(w).sum::<i32>() > W - x {
                first += 1;
            }
            for (i, c) in self.cands.iter().enumerate().skip(first) {
                let cw = w(c) - 2;
                if x + cw > W {
                    break;
                }
                if i == self.ci {
                    g.rfill(x - 1, cand_y - 1, cw, 11, t.sel);
                    g.text(x + 2, cand_y, c, t.accent);
                } else {
                    g.text(x + 2, cand_y, c, t.dim);
                }
                x += cw + 2;
            }
        } else if self.mode == Mode::T9 {
            self.hint(g, cx, x, cand_y);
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
        self.draw_line(g, cx, input_y);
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
                g.text(8, y, &tag, t.dim);
                g.text_fit(20, y, &v[i], COLS - 5, if i == *sel { t.accent } else { t.ink });
            }
            g.text(8, cand_y - 14, "OK edit  green run", t.dim);
        }
        if self.pieces {
            draw_pieces(g, cx);
        }
        if let Some(a) = &mut self.ask {
            draw_ask(g, cx, a);
        }
    }
}

impl Term {
    /// The candidates row with no word typed: the command's flags as a
    /// reminder (1 brings them up), else the keys worth knowing.
    fn hint(&self, g: &mut Canvas, cx: &Cx, x: i32, y: i32) {
        let t = &cx.t;
        let ctx = args::Ctx::of(&self.line);
        let flags: Vec<&str> = if ctx.token.is_empty() { ctx.args().collect() } else { Vec::new() };
        if let (Some(cmd), false) = (ctx.cmd, flags.is_empty()) {
            let w = g.text(x, y, cmd, t.accent) + 6;
            g.text_fit(x + w, y, &flags.join(" "), ((W - x - w) / 6) as usize, t.dim);
        } else if self.line.is_empty() && self.after.is_empty() {
            g.text(x, y, "green ask the agent \u{b7} hold * pieces", t.dim);
        } else {
            g.text(x, y, "0 space \u{b7} * symbols \u{b7} # mode", t.dim);
        }
    }
    /// The input line: "> ", the line with the word being typed (underlined)
    /// and the grey rest of the pick, then the cursor and what is after it.
    /// A long line scrolls to keep the cursor in view.
    fn draw_line(&self, g: &mut Canvas, cx: &Cx, y: i32) {
        let t = &cx.t;
        g.fill(0, y - 1, W, 14, t.ground);
        g.hline(0, y - 2, W, t.line);
        let (typed, rest) = self.word();
        let len = |s: &str| s.chars().count();
        let cur = len(&self.line) + len(&typed);
        let total = cur + len(&rest) + len(&self.after);
        // a cell for the cursor block at the end
        let room = COLS - 3;
        let start = (cur + 6).min(total).saturating_sub(room);
        let prompt = if self.dead { "x " } else if start > 0 { "< " } else { "> " };
        let x0 = 2 + g.text_mono(2, y + 1, prompt, if start > 0 { t.dim } else { t.accent });
        let mut cell = 0;
        for (i, (s, c)) in [(self.line.as_str(), t.ink), (typed.as_str(), t.ink), (rest.as_str(), t.dim), (self.after.as_str(), t.ink)].into_iter().enumerate() {
            let n = len(s);
            let skip = start.saturating_sub(cell).min(n);
            let take = (start + room).saturating_sub(cell + skip).min(n - skip);
            let vis: String = s.chars().skip(skip).take(take).collect();
            let x = x0 + 6 * (cell + skip - start) as i32;
            g.text_mono(x, y + 1, &vis, c);
            if i == 1 && !vis.is_empty() {
                // underline the word being typed
                g.hline(x, y + 11, 6 * len(&vis) as i32, t.accent);
            }
            cell += n;
        }
        if blink() && self.seq.is_empty() {
            let x = x0 + 6 * (cur - start) as i32;
            if self.after.is_empty() && rest.is_empty() {
                g.fill(x, y + 1, 5, 10, t.accent);
            } else {
                g.fill(x - 1, y, 2, 12, t.accent);
            }
        }
    }
}

/// Where the asked-for command is: "Agent" in the colour of the request's
/// chip (a dot that pulses while it is out), then its latest line. `None`
/// until the store's first word on it.
fn strip(g: &mut Canvas, cx: &Cx, y: i32, r: Option<&Req>) {
    let t = &cx.t;
    g.fill(0, y, W, 14, t.panel);
    let (c, in_flight) = r.map_or((t.accent, true), |r| (agent::chip_color(t, r), r.st.open() || r.st == St::Sending));
    if !in_flight || blink() {
        g.disc(8, y + 7, 3, c);
    }
    let w = g.tx(&M11, 16, y + 11, "Agent", c) + 22;
    let (line, lc) = match r {
        None => ("Asking\u{2026}".to_string(), t.dim),
        Some(r) if matches!(r.st, St::Failed | St::Declined) => (format!("{} \u{b7} red hides", r.line()), if r.st == St::Failed { t.danger } else { t.warn }),
        Some(r) => (r.line(), t.dim),
    };
    g.tx_fit(&R11, w, y + 11, &line, W - w - 4, lc);
}

/// The Pieces keypad: a 3 x 4 grid laid out like the keys.
fn draw_pieces(g: &mut Canvas, cx: &Cx) {
    let t = &cx.t;
    ui::scrim(g, t);
    let (cw, ch) = ((W - 2 * ui::GUTTER - 4) / 3, 28);
    let h = 4 * ch + 28;
    let y0 = BODY_H - h - ui::GUTTER;
    ui::raised(g, t, ui::GUTTER, y0, W - 2 * ui::GUTTER, h);
    g.tx(&M11, ui::CX0, y0 + 16, "Pieces \u{b7} one key each", t.dim);
    for (i, (label, _, _)) in PIECES.iter().enumerate() {
        let x = ui::GUTTER + 2 + (i % 3) as i32 * cw;
        let y = y0 + 22 + (i / 3) as i32 * ch;
        g.rr(x + 2, y + 2, cw - 4, ch - 4, ui::R_ROW, t.card, 255);
        g.tx(&M11, x + 9, y + 18, PIECE_KEYS[i], t.dim);
        g.tx_fit(&M13, x + 19, y + 18, label, cw - 25, t.accent);
    }
}

/// The Ask sheet: the words (or the take being recorded), then whether it
/// can go now.
fn draw_ask(g: &mut Canvas, cx: &Cx, a: &mut Ask) {
    let t = &cx.t;
    ui::scrim(g, t);
    let h = 96;
    let y0 = BODY_H - h - ui::GUTTER;
    ui::raised(g, t, ui::GUTTER, y0, W - 2 * ui::GUTTER, h);
    g.tx(&M11, ui::CX0, y0 + 16, "Ask the agent for a command", t.dim);
    let (fx, fy, fw) = (ui::CX0 - 4, y0 + 26, ui::CX1 - ui::CX0 + 8);
    g.rr(fx, fy, fw, 32, ui::R_ROW, t.card, 255);
    let (msg, c) = if let Some(r) = &mut a.rec {
        // a failed capture is said by tick
        let _ = r.sample();
        if blink() {
            g.disc(ui::CX0 + 5, fy + 16, 4, t.danger);
        }
        let w = g.tx(&M13, ui::CX0 + 14, fy + 21, &format!("{} s", r.secs()), t.ink);
        let mx = ui::CX0 + 14 + w + 8;
        agent::meter(g, t, mx, ui::CX1 - mx, fy + 16, 18, &r.levels, t.danger);
        ("Listening \u{b7} OK sends, red cancels".to_string(), t.dim)
    } else {
        if a.field.s.is_empty() {
            g.tx(&R13, ui::CX0 + 4, fy + 21, "What should it do?", t.dim);
            if blink() {
                g.fill(ui::CX0, fy + 9, 2, 15, t.accent);
            }
        } else {
            a.field.draw(g, t, ui::CX0, fy + 11, ((fw - 12) / 6) as usize, blink());
        }
        match (&a.problem, a.online) {
            (Some(p), _) => (p.clone(), t.danger),
            (None, false) => ("No data now: it waits, then goes by itself".to_string(), t.warn),
            (None, true) => ("Green speaks \u{b7} it never runs by itself".to_string(), t.dim),
        }
    };
    g.tx_fit(&R11, ui::CX0, y0 + h - 12, &msg, ui::CX1 - ui::CX0, c);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pieces_go_in_at_the_cursor() {
        let mut t = Term::new();
        // the cursor after "ls", " -l" after it
        t.line = "ls".into();
        t.after = " -l".into();
        t.insert(PIECES[0].1, PIECES[0].2);
        assert_eq!((t.line.as_str(), t.after.as_str()), ("ls | grep ", " -l"));
        // no doubled space at the start of the line or after one
        t.clear_line();
        t.insert(PIECES[0].1, PIECES[0].2);
        assert_eq!(t.line, "| grep ");
        // a pair leaves the cursor inside
        t.clear_line();
        t.line = "echo ".into();
        t.insert(PIECES[8].1, PIECES[8].2);
        assert_eq!((t.line.as_str(), t.after.as_str()), ("echo $(", ")"));
    }

    #[test]
    fn answers_are_one_line() {
        assert_eq!(one_line("cd /sdcard\n  ls -l \n\n"), "cd /sdcard; ls -l");
    }
}
