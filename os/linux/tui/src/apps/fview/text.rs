//! Text, markdown, CSV and JSON viewer. Files are read in chunks of at most
//! CHUNK bytes (cut at a line end), so a huge log never sits in RAM: only the
//! chunk on screen is wrapped and kept.

use super::sniff::human;
use crate::app::{Cx, Nav, Screen};
use crate::apps::arrow;
use crate::gfx::Canvas;
use crate::input::{Ev, Key};
use crate::ui::BODY_H;
use std::io::{Read, Seek, SeekFrom};
use std::path::PathBuf;

pub const CHUNK: usize = 48 * 1024;
/// JSON up to this size is pretty-printed whole.
const JSON_MAX: u64 = 512 * 1024;
const COLS: usize = 39;

/// Where the bytes come from: a file on disk or an entry already in memory.
pub enum Src {
    File(PathBuf),
    Mem(Vec<u8>),
}

impl Src {
    pub fn size(&self) -> u64 {
        match self {
            Src::File(p) => std::fs::metadata(p).map_or(0, |m| m.len()),
            Src::Mem(v) => v.len() as u64,
        }
    }
    pub fn read_at(&self, at: u64, len: usize) -> Vec<u8> {
        match self {
            Src::Mem(v) => {
                let a = (at as usize).min(v.len());
                v[a..(a + len).min(v.len())].to_vec()
            }
            Src::File(p) => {
                let mut out = Vec::new();
                if let Ok(mut f) = std::fs::File::open(p) {
                    if f.seek(SeekFrom::Start(at)).is_ok() {
                        let _ = f.take(len as u64).read_to_end(&mut out);
                    }
                }
                out
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Plain,
    Csv,
}

pub struct TextView {
    name: String,
    src: Src,
    size: u64,
    mode: Mode,
    md: bool,
    /// current chunk: byte range and the number of the first source line (if known)
    start: u64,
    end: u64,
    base: Option<u64>,
    lines: Vec<(Option<u64>, String)>,
    top: usize,
    nums: bool,
    hscroll: usize,
    note: String,
}

/// Indent JSON (2 spaces). Strings are left alone; anything odd passes through.
pub fn json_pretty(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    let (mut depth, mut in_str, mut esc) = (0usize, false, false);
    let ch: Vec<char> = s.chars().collect();
    let nl = |out: &mut String, d: usize| {
        out.push('\n');
        for _ in 0..d {
            out.push_str("  ");
        }
    };
    let mut i = 0;
    while i < ch.len() {
        let c = ch[i];
        if in_str {
            out.push(c);
            if esc {
                esc = false;
            } else if c == '\\' {
                esc = true;
            } else if c == '"' {
                in_str = false;
            }
        } else {
            match c {
                '"' => {
                    in_str = true;
                    out.push(c)
                }
                '{' | '[' => {
                    out.push(c);
                    let mut j = i + 1;
                    while j < ch.len() && ch[j].is_whitespace() {
                        j += 1;
                    }
                    if j < ch.len() && (ch[j] == '}' || ch[j] == ']') {
                        out.push(ch[j]);
                        i = j;
                    } else {
                        depth += 1;
                        nl(&mut out, depth);
                    }
                }
                '}' | ']' => {
                    depth = depth.saturating_sub(1);
                    nl(&mut out, depth);
                    out.push(c);
                }
                ',' => {
                    out.push(c);
                    nl(&mut out, depth);
                }
                ':' => out.push_str(": "),
                c if c.is_whitespace() => {}
                c => out.push(c),
            }
        }
        i += 1;
    }
    out
}

/// Split one CSV line (quotes, doubled quotes).
pub fn csv_split(line: &str, sep: char) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut q = false;
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        if q {
            if c == '"' {
                if it.peek() == Some(&'"') {
                    cur.push('"');
                    it.next();
                } else {
                    q = false;
                }
            } else {
                cur.push(c);
            }
        } else if c == '"' {
            q = true;
        } else if c == sep {
            out.push(std::mem::take(&mut cur));
        } else {
            cur.push(c);
        }
    }
    out.push(cur);
    out
}

/// Wrap one line at `cols`, breaking after a space when there is one and
/// keeping the leading indent (code, JSON) on every piece.
pub fn wrap_keep(line: &str, cols: usize) -> Vec<String> {
    let ch: Vec<char> = line.chars().collect();
    if ch.len() <= cols {
        return vec![line.to_string()];
    }
    let indent = ch.iter().take_while(|c| **c == ' ').count().min(cols / 2);
    let mut out = Vec::new();
    let mut i = 0;
    while i < ch.len() {
        let pad = if out.is_empty() { 0 } else { indent };
        let room = cols - pad;
        let mut end = (i + room).min(ch.len());
        if end < ch.len() {
            if let Some(sp) = ch[i..end].iter().rposition(|c| *c == ' ') {
                if sp > 0 {
                    end = i + sp + 1;
                }
            }
        }
        let mut piece: String = " ".repeat(pad);
        piece.extend(&ch[i..end]);
        out.push(piece.trim_end().to_string());
        i = end;
        while out.len() > 0 && i < ch.len() && ch[i] == ' ' && i > 0 && ch[i - 1] != ' ' {
            i += 1;
        }
    }
    out
}

fn clean(s: &str) -> String {
    s.replace('\t', "    ").replace('\r', "")
}

/// Cut a byte buffer to whole UTF-8 characters.
fn utf8_prefix(b: &[u8]) -> usize {
    match std::str::from_utf8(b) {
        Ok(_) => b.len(),
        Err(e) if e.error_len().is_none() => e.valid_up_to(),
        Err(_) => b.len(),
    }
}

impl TextView {
    pub fn new(name: &str, mut src: Src, csv: bool, json: bool) -> Self {
        let mut size = src.size();
        let mut note = String::new();
        if json && size <= JSON_MAX {
            let all = src.read_at(0, size as usize);
            let t = String::from_utf8_lossy(&all);
            src = Src::Mem(json_pretty(t.trim_start_matches('\u{feff}')).into_bytes());
            size = src.size();
        } else if json {
            note = "JSON too big to indent: raw".into();
        }
        let mut v = TextView {
            name: name.to_string(),
            src,
            size,
            mode: if csv { Mode::Csv } else { Mode::Plain },
            md: matches!(super::sniff::ext(name).as_str(), "md" | "markdown"),
            start: 0,
            end: 0,
            base: Some(1),
            lines: Vec::new(),
            top: 0,
            nums: false,
            hscroll: 0,
            note,
        };
        v.load(0, Some(1), None);
        v
    }

    /// Read the chunk starting at `start` (ending no later than `limit`).
    fn load(&mut self, start: u64, base: Option<u64>, limit: Option<u64>) {
        let want = match limit {
            Some(l) => (l - start).min(CHUNK as u64) as usize,
            None => CHUNK,
        };
        let mut b = self.src.read_at(start, want);
        let stop = limit.unwrap_or(self.size).min(self.size);
        if start + (b.len() as u64) < stop {
            if let Some(p) = b.iter().rposition(|&c| c == b'\n') {
                b.truncate(p + 1);
            } else {
                let n = utf8_prefix(&b);
                b.truncate(n);
            }
        }
        self.start = start;
        self.end = start + b.len() as u64;
        self.base = base;
        let text = clean(&String::from_utf8_lossy(&b));
        let text = text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
        self.lines = match self.mode {
            Mode::Csv => self.table(&text),
            Mode::Plain => {
                let mut v = Vec::new();
                let mut n = base;
                let mut src_lines: Vec<&str> = text.split('\n').collect();
                if text.ends_with('\n') {
                    src_lines.pop();
                }
                for l in src_lines {
                    for (i, seg) in wrap_keep(l, if self.nums { COLS - 5 } else { COLS }).into_iter().enumerate() {
                        v.push((if i == 0 { n } else { None }, seg));
                    }
                    n = n.map(|x| x + 1);
                }
                v
            }
        };
        self.top = 0;
    }

    fn table(&self, text: &str) -> Vec<(Option<u64>, String)> {
        let first = text.lines().next().unwrap_or("");
        let sep = [',', ';', '\t', '|'].into_iter().max_by_key(|&c| first.matches(c).count()).unwrap_or(',');
        let sep = if first.matches(sep).count() == 0 { ',' } else { sep };
        let rows: Vec<Vec<String>> = text.lines().map(|l| csv_split(&clean(l), sep)).collect();
        let ncol = rows.iter().map(|r| r.len()).max().unwrap_or(0);
        let mut w = vec![3usize; ncol];
        for r in &rows {
            for (i, c) in r.iter().enumerate() {
                w[i] = w[i].max(c.chars().count().min(16));
            }
        }
        let mut n = self.base;
        let mut out = Vec::new();
        for r in rows {
            let mut s = String::new();
            for (i, width) in w.iter().enumerate() {
                let c = r.get(i).map(|s| s.as_str()).unwrap_or("");
                let cut: String = c.chars().take(*width).collect();
                s.push_str(&format!("{:<w$}|", cut, w = *width));
            }
            out.push((n, s));
            n = n.map(|x| x + 1);
        }
        out
    }

    fn rows(&self) -> usize {
        (BODY_H / 10 - 2) as usize
    }
    fn next_chunk(&mut self) -> bool {
        if self.end >= self.size {
            return false;
        }
        let nl = self.lines.iter().filter(|(n, _)| n.is_some()).count() as u64;
        let b = self.base.map(|b| b + nl);
        self.load(self.end, b, None);
        true
    }
    fn prev_chunk(&mut self) -> bool {
        if self.start == 0 {
            return false;
        }
        let want = self.start.saturating_sub(CHUNK as u64);
        let mut s = want;
        if s > 0 {
            let probe = self.src.read_at(s, (self.start - s) as usize);
            if let Some(p) = probe.iter().position(|&c| c == b'\n') {
                s += p as u64 + 1;
            }
        }
        if s >= self.start {
            s = want;
        }
        let nl = self.src.read_at(s, (self.start - s) as usize).iter().filter(|&&c| c == b'\n').count() as u64;
        let base = if s == 0 { Some(1) } else { self.base.and_then(|b| b.checked_sub(nl)) };
        let end = self.start;
        self.load(s, base, Some(end));
        self.top = self.lines.len().saturating_sub(self.rows());
        true
    }
    fn to_end(&mut self) {
        if self.size > CHUNK as u64 {
            let mut s = self.size - CHUNK as u64;
            let probe = self.src.read_at(s, CHUNK);
            if let Some(p) = probe.iter().position(|&c| c == b'\n') {
                s += p as u64 + 1;
            }
            self.load(s, None, None);
        }
        self.top = self.lines.len().saturating_sub(self.rows());
    }
    fn down(&mut self, n: usize) {
        let max = self.lines.len().saturating_sub(self.rows());
        if self.top + n <= max {
            self.top += n;
        } else if self.next_chunk() {
        } else {
            self.top = max;
        }
    }
    fn up(&mut self, n: usize) {
        if self.top >= n {
            self.top -= n;
        } else if self.top > 0 {
            self.top = 0;
        } else {
            self.prev_chunk();
        }
    }
    fn percent(&self) -> u64 {
        if self.size == 0 {
            return 100;
        }
        let in_chunk = self.end - self.start;
        let at = self.start + in_chunk * (self.top + self.rows()).min(self.lines.len()) as u64 / self.lines.len().max(1) as u64;
        (at * 100 / self.size).min(100)
    }
}

impl Screen for TextView {
    fn title(&self) -> String {
        self.name.clone()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        ("Top".into(), format!("{}%", self.percent()), "Back".into())
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let page = self.rows();
        match arrow(e) {
            Some(Key::Up) => self.up(1),
            Some(Key::Down) => self.down(1),
            Some(Key::Left) if self.mode == Mode::Csv => self.hscroll = self.hscroll.saturating_sub(8),
            Some(Key::Right) if self.mode == Mode::Csv => self.hscroll += 8,
            Some(Key::Left) => self.up(page),
            Some(Key::Right) => self.down(page),
            _ => match e {
                Ev::Press(Key::SoftR) => return Nav::Pop,
                Ev::Press(Key::SoftL) | Ev::Press(Key::Digit(0)) => {
                    if self.start != 0 {
                        self.load(0, Some(1), None);
                    }
                    self.top = 0;
                    self.hscroll = 0;
                }
                Ev::Press(Key::Digit(9)) => self.to_end(),
                Ev::Press(Key::Digit(1)) | Ev::Repeat(Key::Digit(1)) => self.up(page),
                Ev::Press(Key::Digit(3)) | Ev::Repeat(Key::Digit(3)) => self.down(page),
                Ev::Press(Key::Hash) => {
                    self.nums = !self.nums;
                    let top = self.top;
                    let (s, b, e) = (self.start, self.base, self.end);
                    self.load(s, b, Some(e));
                    self.top = top.min(self.lines.len().saturating_sub(1));
                }
                _ => {}
            },
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        g.text_fit(3, 2, &format!("{}  {}{}", human(self.size), if self.nums { "lines " } else { "" }, self.note), 39, t.dim);
        g.hline(0, 12, 240, t.line);
        let gut = if self.nums && self.base.is_some() { 5 } else { 0 };
        let width = COLS - gut;
        for (i, (n, l)) in self.lines.iter().skip(self.top).take(self.rows() + 1).enumerate() {
            let y = 16 + 10 * i as i32;
            if gut > 0 {
                if let Some(n) = n {
                    g.text_right(3 + 6 * 4, y, &n.to_string(), t.faint);
                }
            }
            let x = 3 + 6 * gut as i32;
            if self.mode == Mode::Csv {
                let s: String = l.chars().skip(self.hscroll).take(width).collect();
                let c = if self.top + i == 0 && self.start == 0 { t.accent } else { t.ink };
                g.text(x, y, &s, c);
            } else {
                let c = if self.md && l.starts_with('#') {
                    t.accent
                } else if self.md && (l.starts_with("- ") || l.starts_with("* ")) {
                    t.warn
                } else {
                    t.ink
                };
                g.text(x, y, l, c);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn json_indents() {
        assert_eq!(json_pretty(r#"{"a":[1,2],"b":{}}"#), "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {}\n}");
    }
    #[test]
    fn csv_quotes() {
        assert_eq!(csv_split("a,\"b,c\",\"d\"\"e\"", ','), vec!["a", "b,c", "d\"e"]);
    }
    #[test]
    fn chunks_walk_a_big_file_forward_and_back() {
        let mut data = String::new();
        for i in 0..20000 {
            data.push_str(&format!("line number {i}\n"));
        }
        let mut v = TextView::new("t.txt", Src::Mem(data.into_bytes()), false, false);
        assert_eq!(v.lines[0].1, "line number 0");
        let mut n = 0;
        while v.next_chunk() {
            n += 1;
        }
        assert!(n >= 5);
        assert!(v.lines.last().unwrap().1.ends_with("19999"));
        assert_eq!(v.base.map(|b| b > 1), Some(true));
        while v.prev_chunk() {}
        assert_eq!(v.start, 0);
        assert_eq!(v.lines[0].1, "line number 0");
    }
}
