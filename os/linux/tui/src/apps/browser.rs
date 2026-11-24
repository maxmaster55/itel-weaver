//! Browser: plain-text web pages with a numbered links list. The page is
//! fetched with busybox `wget` (which brings https through ssl_client; the
//! certificate is NOT checked there), cut at 300 KB, and the HTML is turned
//! into text. No images, scripts or forms. Needs mobile data on.
//!
//! Address typing uses multi-tap with the shell symbol set (1 = . - / _ : =),
//! so URLs are quick to type; http:// is added when the scheme is missing.

use super::textview::TextView;
use super::{arrow, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::t9::{Mode, MultiTap};
use crate::ui::{self, List, BODY_H, ROW};
use std::io::Read;
use std::sync::mpsc::{channel, Receiver};

const MAX_BYTES: usize = 300 * 1024;
const DEFAULT_MARKS: &[&str] = &["http://example.com/", "https://text.npr.org/", "https://lite.cnn.com/", "https://en.m.wikipedia.org/wiki/Special:Random"];

// ---------------------------------------------------------------- HTML to text

fn decode_entity(e: &str) -> Option<char> {
    Some(match e {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        "ndash" | "mdash" => '-',
        "hellip" => '.',
        "lsquo" | "rsquo" => '\'',
        "ldquo" | "rdquo" => '"',
        _ => {
            let n = e.strip_prefix('#')?;
            let c = match n.strip_prefix(['x', 'X']) {
                Some(h) => u32::from_str_radix(h, 16).ok()?,
                None => n.parse().ok()?,
            };
            match c {
                0x2018 | 0x2019 => '\'',
                0x201c | 0x201d => '"',
                0x2013 | 0x2014 => '-',
                0xa0 => ' ',
                _ => char::from_u32(c).filter(|c| (' '..='~').contains(c)).unwrap_or('?'),
            }
        }
    })
}

/// Text of an HTML page; links become "text[n]" and are pushed to `links`.
pub fn html_to_text(html: &str, links: &mut Vec<String>) -> String {
    let mut out = String::with_capacity(html.len() / 3);
    let b: Vec<char> = html.chars().collect();
    let mut i = 0;
    let mut skip: Option<&str> = None; // inside script / style
    let mut pending_link: Option<usize> = None;
    while i < b.len() {
        if b[i] == '<' {
            // comment
            if b[i..].starts_with(&['<', '!', '-', '-']) {
                let end = (i + 4..b.len().saturating_sub(2)).find(|&j| b[j] == '-' && b[j + 1] == '-' && b[j + 2] == '>').map_or(b.len(), |j| j + 3);
                i = end;
                continue;
            }
            let end = (i..b.len()).find(|&j| b[j] == '>').unwrap_or(b.len());
            let tag: String = b[(i + 1).min(end)..end].iter().collect();
            i = (end + 1).min(b.len());
            let lower = tag.to_ascii_lowercase();
            let name: String = lower.trim_start_matches('/').chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            let closing = lower.starts_with('/');
            if let Some(s) = skip {
                if closing && name == s {
                    skip = None;
                }
                continue;
            }
            match name.as_str() {
                "script" | "style" | "head" | "svg" if !closing => skip = Some(match name.as_str() { "script" => "script", "style" => "style", "head" => "head", _ => "svg" }),
                "a" if !closing => {
                    if let Some(p) = lower.find("href=") {
                        let rest = &tag[p + 5..];
                        let (q, rest) = match rest.chars().next() {
                            Some(c @ ('"' | '\'')) => (c, &rest[1..]),
                            _ => (' ', rest),
                        };
                        let href: String = rest.chars().take_while(|&c| c != q && c != '>').collect();
                        if !href.is_empty() && !href.starts_with('#') && !href.starts_with("javascript:") && !href.starts_with("mailto:") && links.len() < 200 {
                            links.push(href);
                            pending_link = Some(links.len());
                        }
                    }
                }
                "a" => {
                    if let Some(n) = pending_link.take() {
                        out.push_str(&format!("[{n}]"));
                    }
                }
                "br" | "p" | "div" | "tr" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol" | "table" | "blockquote" | "pre" | "section" | "article" | "header" | "footer" | "nav" => {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                    if matches!(name.as_str(), "p" | "h1" | "h2" | "h3" | "table" | "ul" | "ol") && closing && !out.ends_with("\n\n") {
                        out.push('\n');
                    }
                    if name == "li" && !closing {
                        out.push_str("- ");
                    }
                }
                _ => {}
            }
            continue;
        }
        if skip.is_some() {
            i += 1;
            continue;
        }
        if b[i] == '&' {
            if let Some(e) = (i + 1..(i + 9).min(b.len())).find(|&j| b[j] == ';') {
                let ent: String = b[i + 1..e].iter().collect();
                if let Some(c) = decode_entity(&ent) {
                    out.push(c);
                    i = e + 1;
                    continue;
                }
            }
        }
        let c = b[i];
        i += 1;
        if c.is_whitespace() {
            if !out.ends_with([' ', '\n']) && !out.is_empty() {
                out.push(' ');
            }
        } else if (' '..='~').contains(&c) {
            out.push(c);
        } else {
            out.push('?');
        }
        if out.len() > 1_500_000 {
            break;
        }
    }
    // tidy: no runs of blank lines, trim line ends
    let mut tidy = String::with_capacity(out.len());
    let mut blank = 0;
    for l in out.lines() {
        let l = l.trim();
        if l.is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        tidy.push_str(l);
        tidy.push('\n');
    }
    tidy
}

/// A link relative to the page it is on.
pub fn resolve(base: &str, href: &str) -> String {
    if href.starts_with("http://") || href.starts_with("https://") {
        return href.to_string();
    }
    let (scheme, rest) = base.split_once("://").unwrap_or(("http", base));
    if let Some(r) = href.strip_prefix("//") {
        return format!("{scheme}://{r}");
    }
    let host_end = rest.find('/').unwrap_or(rest.len());
    let host = &rest[..host_end];
    if href.starts_with('/') {
        return format!("{scheme}://{host}{href}");
    }
    let path = &rest[host_end..];
    let dir = &path[..path.rfind('/').map_or(0, |p| p + 1)];
    let dir = if dir.is_empty() { "/" } else { dir };
    format!("{scheme}://{host}{dir}{href}")
}

pub fn fix_url(s: &str) -> String {
    let s = s.trim();
    if s.starts_with("http://") || s.starts_with("https://") {
        s.to_string()
    } else {
        format!("http://{s}")
    }
}

// ---------------------------------------------------------------- fetching

type Fetched = Result<String, String>;

struct FetchJob {
    rx: Receiver<Fetched>,
    pid: std::sync::Arc<std::sync::atomic::AtomicI32>,
}

impl Drop for FetchJob {
    fn drop(&mut self) {
        let p = self.pid.swap(-1, std::sync::atomic::Ordering::AcqRel);
        if p > 0 {
            unsafe { libc::kill(p, libc::SIGKILL) };
        }
    }
}

fn fetch(url: String, host: bool) -> FetchJob {
    use std::os::unix::process::CommandExt;
    use std::sync::atomic::{AtomicI32, Ordering};
    let (tx, rx) = channel();
    let pid = std::sync::Arc::new(AtomicI32::new(0));
    let pid2 = pid.clone();
    let _ = std::thread::Builder::new().name("fetch".into()).stack_size(256 * 1024).spawn(move || {
        let r = (|| -> Fetched {
            let prog = if host && std::process::Command::new("wget").arg("--version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_err() { "curl" } else { "wget" };
            let mut cmd = std::process::Command::new(prog);
            if prog == "curl" {
                cmd.args(["-sL", "-m", "25", "-A", "WeaverOS", &url]);
            } else {
                cmd.args(["-q", "-O", "-", "-T", "25", "-U", "WeaverOS", &url]);
            }
            unsafe {
                cmd.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    Ok(())
                });
            }
            let mut ch = cmd.stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null()).stdin(std::process::Stdio::null()).spawn().map_err(|e| format!("no {prog}: {e}"))?;
            let cpid = ch.id() as i32;
            if pid2.compare_exchange(0, cpid, Ordering::AcqRel, Ordering::Acquire).is_err() {
                // Already cancelled before spawn finished.
                let _ = ch.kill();
                let _ = ch.wait();
                return Err("Cancelled".into());
            }
            let mut buf = Vec::new();
            let mut out = ch.stdout.take().ok_or("no output")?;
            let _ = (&mut out).take(MAX_BYTES as u64).read_to_end(&mut buf);
            if buf.len() >= MAX_BYTES {
                let _ = ch.kill();
            }
            let st = ch.wait().map_err(|e| e.to_string())?;
            let _ = pid2.compare_exchange(cpid, 0, Ordering::AcqRel, Ordering::Relaxed);
            if buf.is_empty() {
                return Err(if st.success() { "Empty page".into() } else { "Could not load the page (no data link, address wrong, or the site refused)".into() });
            }
            Ok(String::from_utf8_lossy(&buf).into_owned())
        })();
        let _ = tx.send(r);
    });
    FetchJob { rx, pid }
}

// ---------------------------------------------------------------- screens

fn marks_load(cx: &Cx) -> Vec<String> {
    let v: Vec<String> = std::fs::read_to_string(cx.path("bookmarks.txt")).unwrap_or_default().lines().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    if v.is_empty() { DEFAULT_MARKS.iter().map(|s| s.to_string()).collect() } else { v }
}

/// The start page: the address field and the bookmarks.
pub struct Browser {
    list: List,
    marks: Vec<String>,
    typing: Option<Field>,
}

impl Browser {
    pub fn new() -> Self {
        Browser { list: List::new(), marks: Vec::new(), typing: None }
    }
}

impl Screen for Browser {
    fn title(&self) -> String {
        "Browser".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match &self.typing {
            Some(f) => ("Go".into(), f.tap.label().into(), if f.s.is_empty() { "Cancel".into() } else { "Del".into() }),
            None => ("Address".into(), "Open".into(), "Back".into()),
        }
    }
    fn enter(&mut self, cx: &mut Cx) {
        self.marks = marks_load(cx);
        self.list.n = self.marks.len();
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(f) = &mut self.typing {
            match e {
                Ev::Press(Key::SoftL | Key::Ok) => {
                    if !f.s.is_empty() {
                        let url = fix_url(&f.s);
                        self.typing = None;
                        return Nav::Push(Box::new(Page::new(url)));
                    }
                }
                Ev::Press(Key::SoftR) if f.s.is_empty() => self.typing = None,
                _ => {
                    f.key(e);
                }
            }
            return Nav::Stay;
        }
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::SoftL) => {
                let mut f = Field { s: String::new(), tap: MultiTap::new(Mode::Lower, true), max: 200 };
                f.s.push_str("http://");
                self.typing = Some(f);
            }
            Ev::Press(Key::Ok) => {
                if let Some(u) = self.marks.get(self.list.sel) {
                    return Nav::Push(Box::new(Page::new(u.clone())));
                }
            }
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        let _ = cx;
        Nav::Stay
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, "web");
        if let Some(f) = &self.typing {
            g.text(ui::CX0, 22, "Address:", t.dim);
            let lines = super::kit::wrap(&f.s, 36);
            for (i, l) in lines.iter().enumerate().take(4) {
                g.text(ui::CX0, 50 + i as i32 * 12, l, t.ink);
            }
            let last = lines.last().map_or(0, |l| l.chars().count()) as i32;
            let ly = 50 + (lines.len().min(4) as i32 - 1) * 12;
            if super::blink() {
                g.fill(10 + 6 * last, ly, 5, 10, t.accent);
            }
            if let Some((set, idx)) = f.tap.pending() {
                let mut x = 10;
                for (i, c) in set.iter().enumerate() {
                    g.text(x, 120, &c.to_string(), if i == idx { t.accent } else { t.dim });
                    x += 8;
                }
            }
            g.text(ui::CX0, 140, "1 = . - / _ :   # = mode", t.dim);
            return;
        }
        let net = cx.host || cx.st.cgatt == Some(true);
        if !net {
            g.text(ui::CX0, 20, "mobile data is off or not attached", t.warn);
        }
        let marks = &self.marks;
        self.list.draw(g, t, ui::GUTTER, 32, W - 2 * ui::GUTTER, BODY_H - 70, ROW + 4, |g, i, y, sel| {
            g.icon(12, y + 2, &ICON_GLOBE, if sel { t.accent } else { t.dim });
            g.text_fit(32, y + 4, marks[i].trim_start_matches("http://").trim_start_matches("https://"), 29, t.ink);
        });
        g.text_center(W / 2, BODY_H - 34, "text only: no images or scripts", t.dim);
        g.text_center(W / 2, BODY_H - 22, "https is not certificate-checked", t.dim);
    }
}

/// One page of text with its links.
pub struct Page {
    url: String,
    rx: Option<FetchJob>,
    view: Option<TextView>,
    links: Vec<String>,
    err: Option<String>,
    started: std::time::Instant,
    picking: Option<List>,
    history: Vec<String>,
}

impl Page {
    pub fn new(url: String) -> Self {
        Page { url, rx: None, view: None, links: Vec::new(), err: None, started: std::time::Instant::now(), picking: None, history: Vec::new() }
    }
    fn load(&mut self, url: String, cx: &Cx) {
        self.url = url.clone();
        self.view = None;
        self.links.clear();
        self.err = None;
        self.picking = None;
        self.started = std::time::Instant::now();
        self.rx = Some(fetch(url, cx.host));
    }
    fn follow(&mut self, n: usize, cx: &Cx) {
        if let Some(h) = self.links.get(n) {
            let u = resolve(&self.url, h);
            self.history.push(self.url.clone());
            self.load(u, cx);
        }
    }
}

impl Screen for Page {
    fn title(&self) -> String {
        "Page".into()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.picking.is_some() {
            return (String::new(), "Open".into(), "Back".into());
        }
        (if self.links.is_empty() { String::new() } else { "Links".into() }, self.view.as_ref().map_or(String::new(), |v| format!("{}%", v.pct())), if self.history.is_empty() { "Back".into() } else { "Prev".into() })
    }
    fn enter(&mut self, cx: &mut Cx) {
        if self.rx.is_none() && self.view.is_none() && self.err.is_none() {
            let u = self.url.clone();
            self.load(u, cx);
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if let Some(l) = &mut self.picking {
            if let Some(k) = arrow(e) {
                l.key(k);
                return Nav::Stay;
            }
            match e {
                Ev::Press(Key::Ok) => {
                    let n = l.sel;
                    self.follow(n, cx);
                }
                Ev::Press(Key::SoftR) => self.picking = None,
                _ => {}
            }
            return Nav::Stay;
        }
        // a link number typed with digits then OK is too slow: jump with the
        // list instead
        if let Some(v) = &mut self.view {
            if v.key(e) {
                return Nav::Stay;
            }
        }
        match e {
            Ev::Press(Key::SoftL) if !self.links.is_empty() => {
                let mut l = List::new();
                l.n = self.links.len();
                self.picking = Some(l);
            }
            Ev::Press(Key::SoftR) => {
                if let Some(u) = self.history.pop() {
                    self.load(u, cx);
                } else {
                    return Nav::Pop;
                }
            }
            Ev::Long(Key::SoftR) => return Nav::Pop,
            Ev::Press(Key::Star) => {
                let u = self.url.clone();
                self.load(u, cx);
            }
            _ => {}
        }
        Nav::Stay
    }
    fn tick(&mut self, _cx: &mut Cx) -> Nav {
        if let Some(job) = &self.rx {
            match job.rx.try_recv() {
                Ok(Ok(body)) => {
                    let text = if body.contains('<') && (body.contains("</") || body.contains("<html") || body.contains("<p")) {
                        let mut l = Vec::new();
                        let t = html_to_text(&body, &mut l);
                        self.links = l;
                        t
                    } else {
                        body
                    };
                    self.view = Some(TextView::new(&text));
                    self.rx = None;
                }
                Ok(Err(e)) => {
                    self.err = Some(e);
                    self.rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.err = Some("fetch stopped".into());
                    self.rx = None;
                }
                _ => {}
            }
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if let Some(l) = &mut self.picking {
            ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("{} links", self.links.len()));
            let links = &self.links;
            let base = &self.url;
            l.draw(g, t, ui::GUTTER + 2, 16, W - 2 * ui::GUTTER - 4, BODY_H - 20 - 4, ROW + 4, |g, i, y, _| {
                g.text(ui::CX0, y + 4, &format!("{}", i + 1), t.accent);
                let u = resolve(base, &links[i]);
                g.text_fit(30, y + 4, u.trim_start_matches("http://").trim_start_matches("https://"), 33, t.ink);
            });
            return;
        }
        if let Some(v) = &self.view {
            v.draw(g, t);
            return;
        }
        let u = self.url.trim_start_matches("http://").trim_start_matches("https://");
        g.text_fit(ui::CX0, 14, u, 36, t.dim);
        match &self.err {
            Some(e) => {
                for (i, l) in super::kit::wrap(e, 36).iter().enumerate() {
                    g.text(ui::CX0, 40 + i as i32 * 12, l, t.danger);
                }
                g.text(ui::CX0, 100, "star: try again", t.dim);
            }
            None => {
                let dots = (self.started.elapsed().as_millis() / 300 % 4) as usize;
                g.text_center(W / 2, 100, &format!("loading{}", ".".repeat(dots)), t.accent);
            }
        }
    }
}
