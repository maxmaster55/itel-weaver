//! Full Web Browser for WeaverOS:
//! - Verified HTTPS (`rustls` + `webpki-roots`), gzip compression, redirects, session cookies
//! - Proportional Inter + Noto Sans Arabic RTL rendering, headings, quotes, code, lists
//! - Directly focusable links, full HTML `<form>` inputs/buttons/selects/checkboxes (GET & POST)
//! - Async inline images (JPEG/PNG/GIF/BMP, RGB565 downscaled, fullscreen zoom in ImageView)
//! - Multiple tabs (up to 4), Bookmarks, History, Reader Mode, Find in Page, Smart Search bar
//! - Direct handoff of `youtube.com`/`youtu.be` URLs to the YouTube app!

pub mod html;
pub mod http;
pub mod layout;

pub use crate::net::resolve_url as resolve;
pub use html::html_to_text;
pub use http::fix_url;

use super::fview::image::{decode, fit_copy, ImageView};
use super::fview::sniff::{sniff, Kind};
use super::{arrow, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::motion::{tok, Anim};
use crate::t9::{Mode, MultiTap};
use crate::ui::{self, List, BODY_H, CX0, GUTTER, ROW};
use html::{ControlKind, Document};
use http::{CookieJar, MAX_IMG_BYTES, MAX_PAGE_BYTES};
use layout::{FocusAction, InlineImg, LayoutDoc};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

const MAX_TABS: usize = 4;
const MAX_INLINE_IMAGES: usize = 8;
const MAX_HISTORY: usize = 40;
const TOP_BAR_H: i32 = 22;
const MAX_DL_BYTES: usize = 4 * 1024 * 1024;

const DEFAULT_MARKS: &[(&str, &str)] = &[
    ("DuckDuckGo Lite", "https://lite.duckduckgo.com/lite/"),
    ("Wikipedia", "https://en.m.wikipedia.org/wiki/Main_Page"),
    ("NPR Text", "https://text.npr.org/"),
    ("CNN Lite", "https://lite.cnn.com/"),
    ("Hacker News", "https://news.ycombinator.com/"),
    ("Example", "https://example.com/"),
];

// ---------------------------------------------------------------- persistence

#[derive(Clone)]
struct Bookmark {
    title: String,
    url: String,
}

fn load_bookmarks(cx: &Cx) -> Vec<Bookmark> {
    let raw = super::read_state_file(&cx.path("bookmarks.txt")).unwrap_or_default();
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some((title, url)) = line.split_once('\t') {
            out.push(Bookmark { title: title.trim().into(), url: url.trim().into() });
        } else {
            let title = http::host_of(line).to_string();
            out.push(Bookmark { title, url: line.into() });
        }
    }
    if out.is_empty() {
        DEFAULT_MARKS.iter().map(|(t, u)| Bookmark { title: (*t).into(), url: (*u).into() }).collect()
    } else {
        out
    }
}

fn save_bookmarks(cx: &Cx, marks: &[Bookmark]) {
    let mut s = String::new();
    for m in marks {
        let t = m.title.replace(['\t', '\n', '\r'], " ");
        let u = m.url.replace(['\t', '\n', '\r'], "");
        s.push_str(&format!("{t}\t{u}\n"));
    }
    let _ = crate::cardq::put(cx.path("bookmarks.txt"), s, crate::cardq::When::Now);
}

fn load_history(cx: &Cx) -> Vec<Bookmark> {
    let raw = super::read_state_file(&cx.path("browser_history.txt")).unwrap_or_default();
    let mut out = Vec::new();
    for line in raw.lines() {
        let line = line.trim();
        if let Some((title, url)) = line.split_once('\t') {
            out.push(Bookmark { title: title.trim().into(), url: url.trim().into() });
        }
    }
    out
}

fn push_history(cx: &Cx, hist: &mut Vec<Bookmark>, title: &str, url: &str) {
    if url.is_empty() {
        return;
    }
    hist.retain(|h| h.url != url);
    let t = if title.is_empty() { http::host_of(url).to_string() } else { title.replace(['\t', '\n', '\r'], " ") };
    hist.insert(0, Bookmark { title: t, url: url.replace(['\t', '\n', '\r'], "") });
    hist.truncate(MAX_HISTORY);
    let mut s = String::new();
    for h in hist.iter() {
        s.push_str(&format!("{}\t{}\n", h.title, h.url));
    }
    let _ = crate::cardq::put(cx.path("browser_history.txt"), s, crate::cardq::When::Now);
}

// ---------------------------------------------------------------- async jobs

enum PageResult {
    Html { final_url: String, code: u16, content_type: String, raw_html: String, bytes: usize, truncated: bool },
    PlainText { final_url: String, code: u16, content_type: String, text: String, bytes: usize },
    DirectImage { final_url: String, kind: Kind, bytes: Vec<u8> },
    Downloaded { name: String, kb: usize },
    Err(String),
}

struct PageJob {
    rx: Receiver<PageResult>,
    cancel: Arc<AtomicBool>,
}

impl Drop for PageJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn save_download_unique(dir: &std::path::Path, name: &str, bytes: &[u8]) -> Result<String, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut cand = dir.join(name);
    let mut final_name = name.to_string();
    if cand.exists() {
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s, format!(".{e}")),
            None => (name, String::new()),
        };
        for n in 1..=99 {
            let try_name = format!("{stem}_{n}{ext}");
            let p = dir.join(&try_name);
            if !p.exists() {
                cand = p;
                final_name = try_name;
                break;
            }
        }
    }
    std::fs::write(&cand, bytes).map_err(|e| e.to_string())?;
    Ok(final_name)
}

fn start_page_job(url: String, post_body: Option<Vec<u8>>, referer: Option<String>, jar: CookieJar, dl_dir: PathBuf) -> PageJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let _ = std::thread::Builder::new().name("web-fetch".into()).stack_size(512 * 1024).spawn(move || {
        let (method, body, ct) = match &post_body {
            Some(b) => ("POST", b.as_slice(), Some("application/x-www-form-urlencoded")),
            None => ("GET", &[][..], None),
        };
        let max_bytes = if http::is_downloadable(&url, "") { MAX_DL_BYTES } else { MAX_PAGE_BYTES };
        let mut res = http::fetch_page(method, &url, body, ct, referer.as_deref(), &jar, max_bytes, Some(&c2));
        // If HTTPS failed on connect for a plain GET, try HTTP fallback when user didn't hit cancel
        if res.is_err() && !c2.load(Ordering::Relaxed) && method == "GET" {
            if let Some(rest) = url.strip_prefix("https://") {
                if let Ok(r2) = http::fetch_page("GET", &format!("http://{rest}"), &[], None, referer.as_deref(), &jar, max_bytes, Some(&c2)) {
                    res = Ok(r2);
                }
            }
        }
        let msg = match res {
            Ok(resp) => {
                let ct_low = resp.content_type.to_ascii_lowercase();
                let kind = sniff(&resp.final_url, &resp.body);
                if ct_low.starts_with("image/") || matches!(kind, Kind::Png | Kind::Jpeg | Kind::Gif | Kind::Bmp) {
                    PageResult::DirectImage { final_url: resp.final_url, kind, bytes: resp.body }
                } else if resp.code < 400 && http::is_downloadable(&resp.final_url, &resp.content_type) {
                    let name = http::download_name(&resp.final_url, &resp.content_type);
                    let kb = (resp.body.len() + 1023) / 1024;
                    match save_download_unique(&dl_dir, &name, &resp.body) {
                        Ok(saved) => PageResult::Downloaded { name: saved, kb },
                        Err(e) => PageResult::Err(format!("Download failed: {e}")),
                    }
                } else {
                    let bytes = resp.body.len();
                    let text = html::decode_bytes(&resp.body);
                    let looks_html = ct_low.contains("html")
                        || ct_low.contains("xhtml")
                        || (ct_low.is_empty() && (text.contains("<html") || text.contains("<body") || text.contains("</p>") || text.contains("</a>")));
                    if looks_html {
                        PageResult::Html { final_url: resp.final_url, code: resp.code, content_type: resp.content_type, raw_html: text, bytes, truncated: resp.truncated }
                    } else {
                        PageResult::PlainText { final_url: resp.final_url, code: resp.code, content_type: resp.content_type, text, bytes }
                    }
                }
            }
            Err(e) => PageResult::Err(e),
        };
        let _ = tx.send(msg);
    });
    PageJob { rx, cancel }
}

struct ImgJob {
    rx: Receiver<(String, InlineImg)>,
    cancel: Arc<AtomicBool>,
}

impl Drop for ImgJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn start_img_job(urls: Vec<String>, referer: String, jar: CookieJar) -> ImgJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let _ = std::thread::Builder::new().name("web-imgs".into()).stack_size(512 * 1024).spawn(move || {
        for url in urls.into_iter().take(MAX_INLINE_IMAGES) {
            if c2.load(Ordering::Relaxed) {
                break;
            }
            let Ok(resp) = http::fetch_page("GET", &url, &[], None, Some(&referer), &jar, MAX_IMG_BYTES, Some(&c2)) else { continue };
            if resp.code >= 400 || resp.body.is_empty() {
                continue;
            }
            let kind = sniff(&resp.final_url, &resp.body);
            if !matches!(kind, Kind::Png | Kind::Jpeg | Kind::Gif | Kind::Bmp) {
                continue;
            }
            if let Ok(pic) = decode(kind, None, Some(&resp.body)) {
                let (w, h, px) = fit_copy(&pic, layout::CONTENT_W as u32, 160);
                if tx.send((url, InlineImg { w, h, px, raw: resp.body, kind })).is_err() {
                    break;
                }
            }
        }
    });
    ImgJob { rx, cancel }
}

// ---------------------------------------------------------------- Tab state

struct Tab {
    url: String,
    title: String,
    code: u16,
    content_type: String,
    bytes: usize,
    truncated: bool,
    raw_html: Option<String>,
    doc: Document,
    laid: LayoutDoc,
    scroll_y: i32,
    scroll_anim: Anim,
    focus: Option<usize>,
    back: Vec<String>,
    forward: Vec<String>,
    loading: Option<PageJob>,
    started: Instant,
    err: Option<String>,
    images: HashMap<String, InlineImg>,
    img_requested: HashSet<String>,
    img_job: Option<ImgJob>,
    reader_mode: bool,
}

impl Tab {
    fn new() -> Self {
        let doc = Document::default();
        let laid = layout::layout(&doc, &HashMap::new(), false);
        Tab {
            url: String::new(),
            title: "New Tab".into(),
            code: 0,
            content_type: String::new(),
            bytes: 0,
            truncated: false,
            raw_html: None,
            doc,
            laid,
            scroll_y: 0,
            scroll_anim: Anim::px(0.0, tok::SETTLE),
            focus: None,
            back: Vec::new(),
            forward: Vec::new(),
            loading: None,
            started: Instant::now(),
            err: None,
            images: HashMap::new(),
            img_requested: HashSet::new(),
            img_job: None,
            reader_mode: false,
        }
    }

    fn is_home(&self) -> bool {
        self.url.is_empty() && self.loading.is_none() && self.err.is_none()
    }

    fn set_scroll(&mut self, y: i32) {
        let max_s = (self.laid.total_h - view_h()).max(0);
        self.scroll_y = y.clamp(0, max_s);
        self.scroll_anim.set_target(self.scroll_y as f64);
    }

    fn snap_scroll(&mut self, y: i32) {
        let max_s = (self.laid.total_h - view_h()).max(0);
        self.scroll_y = y.clamp(0, max_s);
        self.scroll_anim.snap(self.scroll_y as f64);
    }

    fn load(&mut self, url: String, post_body: Option<Vec<u8>>, push_back: bool, jar: &CookieJar, dl_dir: PathBuf) {
        if push_back && !self.url.is_empty() && self.url != url {
            self.back.push(self.url.clone());
            if self.back.len() > 30 {
                self.back.remove(0);
            }
            self.forward.clear();
        }
        let referer = if self.url.is_empty() { None } else { Some(self.url.clone()) };
        self.url = url.clone();
        self.title = http::host_of(&url).to_string();
        self.err = None;
        self.raw_html = None;
        self.images.clear();
        self.img_requested.clear();
        self.img_job = None;
        self.snap_scroll(0);
        self.focus = None;
        self.started = Instant::now();
        self.loading = Some(start_page_job(url, post_body, referer, jar.clone(), dl_dir));
    }

    fn relayout(&mut self, show_images: bool) {
        self.laid = layout::layout(&self.doc, &self.images, show_images);
        let max_s = (self.laid.total_h - view_h()).max(0);
        self.scroll_y = self.scroll_y.clamp(0, max_s);
        self.scroll_anim.snap(self.scroll_y as f64);
        if let Some(f) = self.focus {
            if f >= self.laid.focusables.len() {
                self.focus = self.laid.focusables.len().checked_sub(1);
            }
        }
    }

    fn reparse_reader(&mut self, show_images: bool) {
        if let Some(raw) = &self.raw_html {
            self.doc = html::parse(raw, &self.url, self.reader_mode);
            self.title = if self.doc.title.is_empty() { http::host_of(&self.url).to_string() } else { self.doc.title.clone() };
            self.snap_scroll(0);
            self.focus = self.first_visible_focus();
            self.relayout(show_images);
        }
    }

    fn first_visible_focus(&self) -> Option<usize> {
        let y0 = self.scroll_y;
        let y1 = self.scroll_y + view_h();
        self.laid.focusables.iter().position(|f| f.y1 >= y0 && f.y0 <= y1)
    }

    fn ensure_focus_visible(&mut self) {
        let Some(fi) = self.focus else { return };
        let Some(item) = self.laid.focusables.get(fi) else { return };
        let vh = view_h();
        let mut target = self.scroll_y;
        if item.y0 < target + 8 {
            target = (item.y0 - 12).max(0);
        } else if item.y1 > target + vh - 20 {
            target = (item.y1 - vh + 24).max(0);
        }
        self.set_scroll(target);
    }

    fn queue_images(&mut self, jar: &CookieJar) {
        let mut to_fetch = Vec::new();
        for (src, _) in &self.doc.images {
            if !self.images.contains_key(src) && self.img_requested.insert(src.clone()) {
                to_fetch.push(src.clone());
                if to_fetch.len() >= MAX_INLINE_IMAGES {
                    break;
                }
            }
        }
        if !to_fetch.is_empty() {
            self.img_job = Some(start_img_job(to_fetch, self.url.clone(), jar.clone()));
        }
    }
}

fn view_h() -> i32 {
    BODY_H - TOP_BAR_H
}

// ---------------------------------------------------------------- Browser screen

#[derive(Clone, Copy, PartialEq, Eq)]
enum HomeTab {
    Bookmarks,
    History,
    Tabs,
}

enum Modal {
    None,
    Address(Field),
    FormEdit { ctrl_idx: usize, field: Field, label: String, password: bool },
    Find { field: Field },
    Menu(List),
    Links(List),
    Tabs(List),
    Bookmarks(List),
    History(List),
    Info,
}

pub struct Browser {
    tabs: Vec<Tab>,
    cur: usize,
    jar: CookieJar,
    marks: Vec<Bookmark>,
    history: Vec<Bookmark>,
    home_tab: HomeTab,
    home_list: List,
    show_images: bool,
    modal: Modal,
    find_query: String,
    find_hits: Vec<i32>,
    find_idx: usize,
    pending_img_screen: Option<Box<dyn Screen>>,
    initial_url: Option<String>,
    dl_dir: PathBuf,
}

impl Browser {
    pub fn new() -> Self {
        Self::with_url(None)
    }

    pub fn with_url(url: Option<String>) -> Self {
        Browser {
            tabs: vec![Tab::new()],
            cur: 0,
            jar: CookieJar::new(),
            marks: Vec::new(),
            history: Vec::new(),
            home_tab: HomeTab::Bookmarks,
            home_list: List::new(),
            show_images: true,
            modal: Modal::None,
            find_query: String::new(),
            find_hits: Vec::new(),
            find_idx: 0,
            pending_img_screen: None,
            initial_url: url,
            dl_dir: PathBuf::from("/sdcard/Downloads"),
        }
    }

    fn tab(&self) -> &Tab {
        &self.tabs[self.cur]
    }
    fn tab_mut(&mut self) -> &mut Tab {
        &mut self.tabs[self.cur]
    }

    fn sync_home_list(&mut self) {
        self.home_list.n = match self.home_tab {
            HomeTab::Bookmarks => self.marks.len() + 1, // row 0 = Search / Address bar
            HomeTab::History => self.history.len(),
            HomeTab::Tabs => self.tabs.len() + usize::from(self.tabs.len() < MAX_TABS),
        };
        if self.home_list.n == 0 {
            self.home_list.sel = 0;
        } else if self.home_list.sel >= self.home_list.n {
            self.home_list.sel = self.home_list.n - 1;
        }
    }

    fn open_address(&mut self, prefill: &str) {
        let mut f = Field { s: prefill.into(), tap: MultiTap::new(Mode::Lower, true), max: 240 };
        f.tap.settle();
        self.modal = Modal::Address(f);
    }

    fn navigate_current(&mut self, url: String, post_body: Option<Vec<u8>>, push_back: bool) {
        let jar = self.jar.clone();
        let dl_dir = self.dl_dir.clone();
        self.find_query.clear();
        self.find_hits.clear();
        self.tab_mut().load(url, post_body, push_back, &jar, dl_dir);
    }

    fn menu_items(&self) -> Vec<(&'static str, String)> {
        let t = self.tab();
        let is_marked = !t.url.is_empty() && self.marks.iter().any(|m| m.url == t.url);
        let mut v = vec![
            ("addr", "Address / Search".into()),
            ("tabs", format!("Tabs ({}/{MAX_TABS})", self.tabs.len())),
        ];
        if !t.is_home() {
            if let Some(vid) = http::extract_youtube_id(&t.url) {
                v.push(("yt", format!("Watch in YouTube ({vid})")));
            }
            v.push(("links", format!("Links ({})", t.doc.links.len())));
            v.push(("find", "Find in page".into()));
            v.push(("reader", format!("Reader mode: {}", if t.reader_mode { "ON" } else { "OFF" })));
            v.push(("images", format!("Images: {}", if self.show_images { "ON" } else { "OFF" })));
            v.push(("mark", if is_marked { "Remove bookmark".into() } else { "Bookmark page".into() }));
            if !t.forward.is_empty() {
                v.push(("fwd", "Forward".into()));
            }
            v.push(("reload", "Reload".into()));
            v.push(("home", "Start page".into()));
            v.push(("info", "Page info".into()));
        }
        v.push(("marks", format!("Bookmarks ({})", self.marks.len())));
        v.push(("hist", format!("History ({})", self.history.len())));
        v
    }

    fn activate_focused(&mut self, cx: &mut Cx) -> Nav {
        let Some(fi) = self.tab().focus else { return Nav::Stay };
        let Some(action) = self.tab().laid.focusables.get(fi).map(|f| f.action.clone()) else { return Nav::Stay };
        match action {
            FocusAction::Link(href) => {
                self.navigate_current(href, None, true);
            }
            FocusAction::Control(ci) => {
                let kind = match self.tab().doc.controls.get(ci) {
                    Some(c) => c.kind.clone(),
                    None => return Nav::Stay,
                };
                match kind {
                    ControlKind::Text { password, placeholder } => {
                        let cur_val = self.tab().doc.controls[ci].value.clone();
                        let mut f = Field { s: cur_val, tap: MultiTap::new(Mode::Lower, true), max: 200 };
                        f.tap.settle();
                        self.modal = Modal::FormEdit { ctrl_idx: ci, field: f, label: placeholder, password };
                    }
                    ControlKind::Textarea { placeholder } => {
                        let cur_val = self.tab().doc.controls[ci].value.clone();
                        let mut f = Field { s: cur_val, tap: MultiTap::new(Mode::Lower, false), max: 500 };
                        f.tap.settle();
                        self.modal = Modal::FormEdit { ctrl_idx: ci, field: f, label: placeholder, password: false };
                    }
                    ControlKind::Checkbox { checked } => {
                        if let ControlKind::Checkbox { checked: c } = &mut self.tab_mut().doc.controls[ci].kind {
                            *c = !checked;
                        }
                    }
                    ControlKind::Radio { .. } => {
                        let (fidx, name) = {
                            let c = &self.tab().doc.controls[ci];
                            (c.form_idx, c.name.clone())
                        };
                        for (idx, c) in self.tab_mut().doc.controls.iter_mut().enumerate() {
                            if c.form_idx == fidx && c.name == name {
                                if let ControlKind::Radio { checked, .. } = &mut c.kind {
                                    *checked = idx == ci;
                                }
                            }
                        }
                    }
                    ControlKind::Select { options, selected } => {
                        if !options.is_empty() {
                            let next = (selected + 1) % options.len();
                            let val = options[next].0.clone();
                            let ctrl = &mut self.tab_mut().doc.controls[ci];
                            ctrl.value = val;
                            if let ControlKind::Select { selected: s, .. } = &mut ctrl.kind {
                                *s = next;
                            }
                        }
                    }
                    ControlKind::Submit { .. } => {
                        let fidx = self.tab().doc.controls[ci].form_idx;
                        if let Some((url, body)) = html::build_form_submit(&self.tab().doc, fidx, Some(ci)) {
                            self.navigate_current(url, body, true);
                        }
                    }
                }
            }
            FocusAction::Image { src, link } => {
                if let Some(img) = self.tab().images.get(&src).cloned() {
                    let name = src.rsplit('/').next().unwrap_or("image").split('?').next().unwrap_or("image");
                    return Nav::Push(Box::new(ImageView::new(name, img.kind, img.raw.len() as u64, None, Some(img.raw))));
                } else if let Some(href) = link {
                    self.navigate_current(href, None, true);
                } else {
                    // Fetch this image on demand even if images are off
                    let jar = self.jar.clone();
                    let referer = self.tab().url.clone();
                    self.show_images = true;
                    self.tab_mut().img_requested.insert(src.clone());
                    self.tab_mut().img_job = Some(start_img_job(vec![src], referer, jar));
                    cx.say("Loading image...");
                }
            }
        }
        Nav::Stay
    }

    fn step_scroll(&mut self, dir: i32) {
        let vh = view_h();
        let t = self.tab_mut();
        let max_s = (t.laid.total_h - vh).max(0);

        if dir > 0 {
            // Try moving focus to the next interactive item within ~1.2 screenfuls ahead
            let cur_y = t.focus.and_then(|i| t.laid.focusables.get(i)).map_or(t.scroll_y - 1, |f| f.y0);
            let next_start = t.focus.map_or(0, |i| i + 1);
            let limit_y = t.scroll_y + vh + 48;
            if let Some(rel) = t.laid.focusables[next_start..].iter().position(|f| f.y0 >= cur_y && f.y0 <= limit_y) {
                t.focus = Some(next_start + rel);
                t.ensure_focus_visible();
                return;
            }
            let next_y = (t.scroll_y + 42).min(max_s);
            t.set_scroll(next_y);
            if t.focus.is_some_and(|i| t.laid.focusables[i].y1 < t.scroll_y) {
                t.focus = t.first_visible_focus();
            }
        } else {
            let cur_end = t.focus.unwrap_or(t.laid.focusables.len());
            let limit_y = t.scroll_y - 48;
            if let Some(idx) = t.laid.focusables[..cur_end].iter().rposition(|f| f.y1 >= limit_y && f.y0 <= t.scroll_y + vh) {
                t.focus = Some(idx);
                t.ensure_focus_visible();
                return;
            }
            let next_y = (t.scroll_y - 42).max(0);
            t.set_scroll(next_y);
            if t.focus.is_some_and(|i| t.laid.focusables[i].y0 > t.scroll_y + vh) {
                t.focus = t.first_visible_focus();
            }
        }
    }

    fn page_scroll(&mut self, dir: i32) {
        let vh = view_h();
        let step = (vh - 28).max(40);
        let t = self.tab_mut();
        let target = t.scroll_y + dir * step;
        t.set_scroll(target);
        t.focus = t.first_visible_focus();
    }

    fn handle_modal(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match &mut self.modal {
            Modal::None => return Nav::Stay,
            Modal::Address(f) => {
                match e {
                    Ev::Press(Key::SoftL | Key::Ok) => {
                        let raw = f.s.trim().to_string();
                        self.modal = Modal::None;
                        if !raw.is_empty() {
                            let url = http::smart_url(&raw);
                            self.navigate_current(url, None, true);
                        }
                    }
                    Ev::Press(Key::SoftR) if f.s.is_empty() => self.modal = Modal::None,
                    _ => {
                        f.key(e);
                    }
                }
                return Nav::Stay;
            }
            Modal::FormEdit { ctrl_idx, field, .. } => {
                match e {
                    Ev::Press(Key::SoftL | Key::Ok) => {
                        let ci = *ctrl_idx;
                        let val = field.s.clone();
                        self.modal = Modal::None;
                        let auto_submit = {
                            let t = self.tab_mut();
                            if let Some(c) = t.doc.controls.get_mut(ci) {
                                c.value = val;
                                let fidx = c.form_idx;
                                // Auto-submit if this form has only 1 text input (search boxes!)
                                let text_count = t
                                    .doc
                                    .controls
                                    .iter()
                                    .filter(|x| x.form_idx == fidx && matches!(x.kind, ControlKind::Text { .. } | ControlKind::Textarea { .. }))
                                    .count();
                                if text_count == 1 && matches!(e, Ev::Press(Key::SoftL)) {
                                    Some(fidx)
                                } else {
                                    None
                                }
                            } else {
                                None
                            }
                        };
                        if let Some(fidx) = auto_submit {
                            if let Some((url, body)) = html::build_form_submit(&self.tab().doc, fidx, None) {
                                self.navigate_current(url, body, true);
                            }
                        }
                    }
                    Ev::Press(Key::SoftR) if field.s.is_empty() => self.modal = Modal::None,
                    _ => {
                        field.key(e);
                    }
                }
                return Nav::Stay;
            }
            Modal::Find { field } => {
                match e {
                    Ev::Press(Key::SoftL | Key::Ok) => {
                        let q = field.s.trim().to_string();
                        self.modal = Modal::None;
                        self.find_query = q.clone();
                        self.find_hits = layout::find_matches(&self.tab().laid, &q);
                        self.find_idx = 0;
                        if let Some(&y) = self.find_hits.first() {
                            self.tab_mut().set_scroll((y - 12).max(0));
                            cx.say(format!("{} match(es)", self.find_hits.len()));
                        } else if !q.is_empty() {
                            cx.say("No matches");
                        }
                    }
                    Ev::Press(Key::SoftR) if field.s.is_empty() => self.modal = Modal::None,
                    _ => {
                        field.key(e);
                    }
                }
                return Nav::Stay;
            }
            Modal::Menu(l) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = Modal::None,
                    Ev::Press(Key::Ok) => {
                        let sel = l.sel;
                        let items = self.menu_items();
                        let tag = items.get(sel).map(|x| x.0).unwrap_or("");
                        self.modal = Modal::None;
                        return self.run_menu_action(tag, cx);
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            Modal::Links(l) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = Modal::None,
                    Ev::Press(Key::Ok) => {
                        let sel = l.sel;
                        self.modal = Modal::None;
                        if let Some((_, href)) = self.tab().doc.links.get(sel).cloned() {
                            self.navigate_current(href, None, true);
                        }
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            Modal::Tabs(l) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = Modal::None,
                    Ev::Press(Key::SoftL) => {
                        // Close selected tab (if > 1)
                        let sel = l.sel;
                        if sel < self.tabs.len() && self.tabs.len() > 1 {
                            self.tabs.remove(sel);
                            if self.cur >= self.tabs.len() {
                                self.cur = self.tabs.len() - 1;
                            }
                            l.n = self.tabs.len() + usize::from(self.tabs.len() < MAX_TABS);
                            l.sel = l.sel.min(l.n.saturating_sub(1));
                            self.sync_home_list();
                        }
                    }
                    Ev::Press(Key::Ok) => {
                        let sel = l.sel;
                        self.modal = Modal::None;
                        if sel < self.tabs.len() {
                            self.cur = sel;
                        } else if self.tabs.len() < MAX_TABS {
                            self.tabs.push(Tab::new());
                            self.cur = self.tabs.len() - 1;
                        }
                        self.sync_home_list();
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            Modal::Bookmarks(l) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = Modal::None,
                    Ev::Press(Key::SoftL) => {
                        let sel = l.sel;
                        if sel < self.marks.len() {
                            self.marks.remove(sel);
                            save_bookmarks(cx, &self.marks);
                            l.n = self.marks.len();
                            l.sel = l.sel.min(l.n.saturating_sub(1));
                        }
                    }
                    Ev::Press(Key::Ok) => {
                        let sel = l.sel;
                        self.modal = Modal::None;
                        if let Some(m) = self.marks.get(sel).cloned() {
                            self.navigate_current(m.url, None, true);
                        }
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            Modal::History(l) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = Modal::None,
                    Ev::Press(Key::SoftL) => {
                        self.history.clear();
                        let _ = crate::cardq::put(cx.path("browser_history.txt"), String::new(), crate::cardq::When::Now);
                        l.n = 0;
                        l.sel = 0;
                    }
                    Ev::Press(Key::Ok) => {
                        let sel = l.sel;
                        self.modal = Modal::None;
                        if let Some(h) = self.history.get(sel).cloned() {
                            self.navigate_current(h.url, None, true);
                        }
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            Modal::Info => {
                if matches!(e, Ev::Press(Key::SoftR | Key::Ok)) {
                    self.modal = Modal::None;
                }
                return Nav::Stay;
            }
        }
    }

    fn run_menu_action(&mut self, tag: &str, cx: &mut Cx) -> Nav {
        match tag {
            "addr" => {
                let u = self.tab().url.clone();
                self.open_address(&u);
            }
            "tabs" => {
                let mut l = List::new();
                l.n = self.tabs.len() + usize::from(self.tabs.len() < MAX_TABS);
                l.sel = self.cur;
                self.modal = Modal::Tabs(l);
            }
            "yt" => {
                if let Some(vid) = http::extract_youtube_id(&self.tab().url) {
                    return Nav::Push(Box::new(super::youtube::YouTube::new(&vid)));
                }
            }
            "links" => {
                let mut l = List::new();
                l.n = self.tab().doc.links.len();
                self.modal = Modal::Links(l);
            }
            "find" => {
                let mut f = Field { s: self.find_query.clone(), tap: MultiTap::new(Mode::Lower, false), max: 60 };
                f.tap.settle();
                self.modal = Modal::Find { field: f };
            }
            "reader" => {
                let imgs = self.show_images;
                let t = self.tab_mut();
                t.reader_mode = !t.reader_mode;
                t.reparse_reader(imgs);
                cx.say(if self.tab().reader_mode { "Reader mode ON" } else { "Reader mode OFF" });
            }
            "images" => {
                self.show_images = !self.show_images;
                let on = self.show_images;
                let jar = self.jar.clone();
                self.tab_mut().relayout(on);
                if on {
                    self.tab_mut().queue_images(&jar);
                }
                cx.say(if on { "Images ON" } else { "Images OFF" });
            }
            "mark" => {
                let url = self.tab().url.clone();
                let title = self.tab().title.clone();
                if let Some(pos) = self.marks.iter().position(|m| m.url == url) {
                    self.marks.remove(pos);
                    save_bookmarks(cx, &self.marks);
                    cx.say("Bookmark removed");
                } else if !url.is_empty() {
                    self.marks.insert(0, Bookmark { title, url });
                    save_bookmarks(cx, &self.marks);
                    cx.say("Bookmarked");
                }
                self.sync_home_list();
            }
            "fwd" => {
                if let Some(u) = self.tab_mut().forward.pop() {
                    let cur = self.tab().url.clone();
                    if !cur.is_empty() {
                        self.tab_mut().back.push(cur);
                    }
                    self.navigate_current(u, None, false);
                }
            }
            "reload" => {
                let u = self.tab().url.clone();
                if !u.is_empty() {
                    self.navigate_current(u, None, false);
                }
            }
            "home" => {
                let t = self.tab_mut();
                if !t.url.is_empty() {
                    t.back.push(t.url.clone());
                }
                t.url.clear();
                t.title = "New Tab".into();
                t.loading = None;
                t.err = None;
                self.sync_home_list();
            }
            "info" => {
                self.modal = Modal::Info;
            }
            "marks" => {
                let mut l = List::new();
                l.n = self.marks.len();
                self.modal = Modal::Bookmarks(l);
            }
            "hist" => {
                let mut l = List::new();
                l.n = self.history.len();
                self.modal = Modal::History(l);
            }
            _ => {}
        }
        Nav::Stay
    }
}

impl Screen for Browser {
    fn title(&self) -> String {
        if self.tab().is_home() {
            "Browser".into()
        } else {
            self.tab().title.clone()
        }
    }

    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match &self.modal {
            Modal::Address(f) => ("Go".into(), f.tap.label().into(), if f.s.is_empty() { "Cancel".into() } else { "Del".into() }),
            Modal::FormEdit { field, .. } => ("Submit".into(), "Done".into(), if field.s.is_empty() { "Cancel".into() } else { "Del".into() }),
            Modal::Find { field } => ("Find".into(), field.tap.label().into(), if field.s.is_empty() { "Cancel".into() } else { "Del".into() }),
            Modal::Menu(_) | Modal::Links(_) => (String::new(), "Open".into(), "Back".into()),
            Modal::Tabs(_) => (if self.tabs.len() > 1 { "Close".into() } else { String::new() }, "Switch".into(), "Back".into()),
            Modal::Bookmarks(_) => ("Delete".into(), "Open".into(), "Back".into()),
            Modal::History(_) => ("Clear".into(), "Open".into(), "Back".into()),
            Modal::Info => (String::new(), "OK".into(), "Back".into()),
            Modal::None => {
                if self.tab().is_home() {
                    ("Search".into(), "Open".into(), "Back".into())
                } else {
                    let mid = if self.tab().loading.is_some() {
                        "Stop".into()
                    } else if let Some(fi) = self.tab().focus {
                        match self.tab().laid.focusables.get(fi).map(|f| &f.action) {
                            Some(FocusAction::Link(_)) => "Open".into(),
                            Some(FocusAction::Control(ci)) => match self.tab().doc.controls.get(*ci).map(|c| &c.kind) {
                                Some(ControlKind::Text { .. } | ControlKind::Textarea { .. }) => "Edit".into(),
                                Some(ControlKind::Submit { .. }) => "Submit".into(),
                                _ => "Toggle".into(),
                            },
                            Some(FocusAction::Image { .. }) => "View".into(),
                            None => String::new(),
                        }
                    } else {
                        String::new()
                    };
                    ("Menu".into(), mid, if self.tab().back.is_empty() { "Home".into() } else { "Back".into() })
                }
            }
        }
    }

    fn enter(&mut self, cx: &mut Cx) {
        self.dl_dir = if cx.host { cx.data.join("downloads") } else { PathBuf::from("/sdcard/Downloads") };
        if self.marks.is_empty() {
            self.marks = load_bookmarks(cx);
        }
        if self.history.is_empty() {
            self.history = load_history(cx);
        }
        self.sync_home_list();
        if let Some(u) = self.initial_url.take() {
            let url = http::smart_url(&u);
            self.navigate_current(url, None, false);
        }
    }

    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        if !matches!(self.modal, Modal::None) {
            return self.handle_modal(e, cx);
        }

        // Start page (Home)
        if self.tab().is_home() {
            match e {
                Ev::Press(Key::Left) => {
                    self.home_tab = match self.home_tab {
                        HomeTab::Bookmarks => HomeTab::Tabs,
                        HomeTab::History => HomeTab::Bookmarks,
                        HomeTab::Tabs => HomeTab::History,
                    };
                    self.home_list.sel = 0;
                    self.sync_home_list();
                    return Nav::Stay;
                }
                Ev::Press(Key::Right) => {
                    self.home_tab = match self.home_tab {
                        HomeTab::Bookmarks => HomeTab::History,
                        HomeTab::History => HomeTab::Tabs,
                        HomeTab::Tabs => HomeTab::Bookmarks,
                    };
                    self.home_list.sel = 0;
                    self.sync_home_list();
                    return Nav::Stay;
                }
                Ev::Press(Key::SoftL | Key::Hash) => {
                    self.open_address("");
                    return Nav::Stay;
                }
                Ev::Press(Key::SoftR) => return Nav::Pop,
                Ev::Press(Key::Ok) => {
                    match self.home_tab {
                        HomeTab::Bookmarks => {
                            if self.home_list.sel == 0 {
                                self.open_address("");
                            } else if let Some(m) = self.marks.get(self.home_list.sel - 1).cloned() {
                                self.navigate_current(m.url, None, true);
                            }
                        }
                        HomeTab::History => {
                            if let Some(h) = self.history.get(self.home_list.sel).cloned() {
                                self.navigate_current(h.url, None, true);
                            }
                        }
                        HomeTab::Tabs => {
                            if self.home_list.sel < self.tabs.len() {
                                self.cur = self.home_list.sel;
                            } else if self.tabs.len() < MAX_TABS {
                                self.tabs.push(Tab::new());
                                self.cur = self.tabs.len() - 1;
                                self.open_address("");
                            }
                        }
                    }
                    return Nav::Stay;
                }
                _ => {}
            }
            if let Some(k) = arrow(e) {
                self.home_list.key(k);
            }
            return Nav::Stay;
        }

        // Active page view
        match e {
            Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => self.step_scroll(1),
            Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => self.step_scroll(-1),
            Ev::Press(Key::Right) | Ev::Repeat(Key::Right) | Ev::Press(Key::Digit(6)) => self.page_scroll(1),
            Ev::Press(Key::Left) | Ev::Repeat(Key::Left) | Ev::Press(Key::Digit(4)) => self.page_scroll(-1),
            Ev::Press(Key::Digit(1)) => {
                let t = self.tab_mut();
                t.set_scroll(0);
                t.focus = t.first_visible_focus();
            }
            Ev::Press(Key::Digit(7)) => {
                let vh = view_h();
                let t = self.tab_mut();
                let bot = (t.laid.total_h - vh).max(0);
                t.set_scroll(bot);
                t.focus = t.first_visible_focus();
            }
            Ev::Press(Key::Digit(3)) if !self.find_hits.is_empty() => {
                self.find_idx = (self.find_idx + 1) % self.find_hits.len();
                let y = self.find_hits[self.find_idx];
                self.tab_mut().set_scroll((y - 12).max(0));
            }
            Ev::Press(Key::Digit(0)) => {
                return self.run_menu_action("images", cx);
            }
            Ev::Press(Key::Hash) => {
                let u = self.tab().url.clone();
                self.open_address(&u);
            }
            Ev::Press(Key::Star) => {
                let u = self.tab().url.clone();
                self.navigate_current(u, None, false);
            }
            Ev::Press(Key::SoftL) => {
                let mut l = List::new();
                l.n = self.menu_items().len();
                self.modal = Modal::Menu(l);
            }
            Ev::Press(Key::Ok) => {
                if self.tab().loading.is_some() {
                    self.tab_mut().loading = None;
                    self.tab_mut().err = Some("Stopped".into());
                } else {
                    return self.activate_focused(cx);
                }
            }
            Ev::Long(Key::SoftR) => return Nav::Pop,
            Ev::Press(Key::SoftR) => {
                if let Some(prev) = self.tab_mut().back.pop() {
                    let cur = self.tab().url.clone();
                    if !cur.is_empty() {
                        self.tab_mut().forward.push(cur);
                    }
                    self.navigate_current(prev, None, false);
                } else {
                    let t = self.tab_mut();
                    t.url.clear();
                    t.title = "New Tab".into();
                    t.loading = None;
                    t.err = None;
                    self.sync_home_list();
                }
            }
            _ => {}
        }
        Nav::Stay
    }

    fn advance(&mut self, dt: f64) -> bool {
        let mut moving = self.home_list.advance(dt);
        moving |= self.tab_mut().scroll_anim.advance(dt);
        match &mut self.modal {
            Modal::Menu(l) | Modal::Links(l) | Modal::Tabs(l) | Modal::Bookmarks(l) | Modal::History(l) => moving |= l.advance(dt),
            _ => {}
        }
        if self.tab().loading.is_some() {
            moving = true;
        }
        moving
    }

    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if let Some(s) = self.pending_img_screen.take() {
            return Nav::Push(s);
        }
        let show_imgs = self.show_images;
        let jar = self.jar.clone();
        // Poll active tab's page fetch
        let page_done = self.tab().loading.as_ref().and_then(|j| j.rx.try_recv().ok());
        if let Some(res) = page_done {
            self.tab_mut().loading = None;
            match res {
                PageResult::Html { final_url, code, content_type, raw_html, bytes, truncated } => {
                    let reader = self.tab().reader_mode;
                    let doc = html::parse(&raw_html, &final_url, reader);
                    let title = if doc.title.is_empty() { http::host_of(&final_url).to_string() } else { doc.title.clone() };
                    push_history(cx, &mut self.history, &title, &final_url);
                    {
                        let t = self.tab_mut();
                        t.url = final_url;
                        t.title = title;
                        t.code = code;
                        t.content_type = content_type;
                        t.bytes = bytes;
                        t.truncated = truncated;
                        t.raw_html = Some(raw_html);
                        t.doc = doc;
                        t.relayout(show_imgs);
                        t.focus = t.first_visible_focus();
                        if show_imgs {
                            t.queue_images(&jar);
                        }
                    }
                }
                PageResult::PlainText { final_url, code, content_type, text, bytes } => {
                    let title = http::host_of(&final_url).to_string();
                    push_history(cx, &mut self.history, &title, &final_url);
                    let mut doc = Document { title: title.clone(), base_url: final_url.clone(), ..Default::default() };
                    doc.blocks.push(html::Block::Code { text });
                    let t = self.tab_mut();
                    t.url = final_url;
                    t.title = title;
                    t.code = code;
                    t.content_type = content_type;
                    t.bytes = bytes;
                    t.truncated = false;
                    t.doc = doc;
                    t.relayout(show_imgs);
                }
                PageResult::DirectImage { final_url, kind, bytes } => {
                    let name = final_url.rsplit('/').next().unwrap_or("image").split('?').next().unwrap_or("image").to_string();
                    let sz = bytes.len() as u64;
                    // Go back to previous page or home after closing image
                    if let Some(prev) = self.tab_mut().back.pop() {
                        self.tab_mut().url = prev;
                    } else {
                        self.tab_mut().url.clear();
                    }
                    self.pending_img_screen = Some(Box::new(ImageView::new(&name, kind, sz, None, Some(bytes))));
                }
                PageResult::Downloaded { name, kb } => {
                    if let Some(prev) = self.tab_mut().back.pop() {
                        self.tab_mut().url = prev;
                    } else {
                        self.tab_mut().url.clear();
                    }
                    cx.say(format!("Saved {name} ({kb} KB)"));
                }
                PageResult::Err(e) => {
                    self.tab_mut().err = Some(e);
                }
            }
        }
        // Poll inline image loader
        let mut new_imgs = Vec::new();
        if let Some(job) = &self.tab().img_job {
            while let Ok(item) = job.rx.try_recv() {
                new_imgs.push(item);
            }
        }
        if !new_imgs.is_empty() {
            let t = self.tab_mut();
            for (url, img) in new_imgs {
                t.images.insert(url, img);
            }
            t.relayout(show_imgs);
        }
        Nav::Stay
    }

    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        if self.tab().is_home() {
            self.draw_home(g, cx);
        } else {
            self.draw_page(g, cx);
        }
        self.draw_modal(g, t);
    }
}

impl Browser {
    fn draw_home(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        // Tab pills: Bookmarks | History | Tabs
        let tabs = [(HomeTab::Bookmarks, "Marks"), (HomeTab::History, "History"), (HomeTab::Tabs, "Tabs")];
        let tw_each = (W - 2 * GUTTER - 8) / 3;
        for (i, (ht, lbl)) in tabs.iter().enumerate() {
            let x = GUTTER + i as i32 * (tw_each + 4);
            let active = self.home_tab == *ht;
            let bg = if active { t.accent } else { t.panel };
            let fg = if active { t.on_accent } else { t.dim };
            ui::button(g, x, 4, tw_each, 20, 7, bg, lbl, fg);
        }

        let net_ok = cx.host || crate::net::data_route();
        let list_y = if !net_ok {
            g.tx_center(&R11, W / 2, 36, "No internet route (turn on Data or Wi-Fi)", t.warn);
            42
        } else {
            30
        };
        let list_h = BODY_H - list_y - 18;

        match self.home_tab {
            HomeTab::Bookmarks => {
                let marks = &self.marks;
                self.home_list.draw(g, t, GUTTER, list_y, W - 2 * GUTTER, list_h, 28, |g, i, y, sel| {
                    if i == 0 {
                        g.icon(CX0, y + 7, &ICON_SEARCH, if sel { t.accent } else { t.dim });
                        g.tx_fit(&M11, CX0 + 20, y + 18, "Search or enter URL...", W - 44, if sel { t.ink } else { t.dim });
                    } else {
                        let m = &marks[i - 1];
                        g.icon(CX0, y + 7, &ICON_GLOBE, if sel { t.accent } else { t.dim });
                        g.tx_fit(&M11, CX0 + 20, y + 13, &m.title, W - 44, t.ink);
                        g.tx_fit(&R11, CX0 + 20, y + 24, http::host_of(&m.url), W - 44, t.dim);
                    }
                });
            }
            HomeTab::History => {
                if self.history.is_empty() {
                    g.tx_center(&R11, W / 2, list_y + 40, "No history yet", t.dim);
                } else {
                    let hist = &self.history;
                    self.home_list.draw(g, t, GUTTER, list_y, W - 2 * GUTTER, list_h, 28, |g, i, y, sel| {
                        let h = &hist[i];
                        g.icon(CX0, y + 7, &ICON_HISTORY, if sel { t.accent } else { t.dim });
                        g.tx_fit(&M11, CX0 + 20, y + 13, &h.title, W - 44, t.ink);
                        g.tx_fit(&R11, CX0 + 20, y + 24, http::host_of(&h.url), W - 44, t.dim);
                    });
                }
            }
            HomeTab::Tabs => {
                let ntabs = self.tabs.len();
                let cur = self.cur;
                let labels: Vec<(String, String)> = self.tabs.iter().map(|tb| (tb.title.clone(), if tb.url.is_empty() { "Start page".into() } else { http::host_of(&tb.url).into() })).collect();
                self.home_list.draw(g, t, GUTTER, list_y, W - 2 * GUTTER, list_h, 28, |g, i, y, sel| {
                    if i < ntabs {
                        g.icon(CX0, y + 7, &ICON_GLOBE, if i == cur { t.accent } else { t.dim });
                        g.tx_fit(&M11, CX0 + 20, y + 13, &labels[i].0, W - 44, if sel || i == cur { t.ink } else { t.dim });
                        g.tx_fit(&R11, CX0 + 20, y + 24, &labels[i].1, W - 44, t.dim);
                    } else {
                        g.icon(CX0, y + 7, &ICON_PLUS, t.accent);
                        g.tx(&M11, CX0 + 20, y + 18, "New tab", t.accent);
                    }
                });
            }
        }
        g.tx_center(&R11, W / 2, BODY_H - 4, "HTTPS verified · gzip · forms · images · # URL", t.dim);
    }

    fn draw_page(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let tab = self.tab();

        // Compact URL / chrome bar
        g.fill(0, 0, W, TOP_BAR_H, t.panel);
        g.hline(0, TOP_BAR_H - 1, W, t.edge);
        let https = tab.url.starts_with("https://");
        g.icon(4, 4, if https { &ICON_LOCK } else { &ICON_GLOBE }, if https { t.ok } else { t.dim });
        let badge = format!("{}/{}", self.cur + 1, self.tabs.len());
        let bw = crate::gfx::tw(&M11, &badge) + 8;
        g.rr(W - bw - 4, 3, bw, 15, 5, t.card, 255);
        g.tx_center(&M11, W - bw / 2 - 4, 14, &badge, t.accent);
        let label = if tab.reader_mode { format!("R · {}", tab.title) } else { tab.title.clone() };
        g.tx_fit(&M11, 22, 15, &label, W - bw - 30, t.ink);

        if tab.loading.is_some() {
            // Animated loading progress sweep on bottom edge of URL bar
            let ms = tab.started.elapsed().as_millis() as i32;
            let bar_w = 64;
            let x = ((ms / 8) % (W + bar_w)) - bar_w;
            g.fill(x.max(0), TOP_BAR_H - 2, bar_w, 2, t.accent);
            g.tx_center(&M11, W / 2, TOP_BAR_H + 56, "Loading page...", t.accent);
            g.tx_fit(&R11, 14, TOP_BAR_H + 76, http::host_of(&tab.url), W - 28, t.dim);
            g.tx_center(&R11, W / 2, TOP_BAR_H + 104, "OK: stop   #: address", t.dim);
            return;
        }

        if let Some(err) = &tab.err {
            g.tx(&SB13, 12, TOP_BAR_H + 26, "Page could not load", t.danger);
            for (i, line) in layout::wrap_px(&R11, err, W - 24).iter().take(6).enumerate() {
                g.tx(&R11, 12, TOP_BAR_H + 46 + i as i32 * 14, line, t.ink);
            }
            g.tx(&R11, 12, TOP_BAR_H + 144, "* Reload   # Address   Back: previous", t.dim);
            return;
        }

        let hl = if self.find_query.is_empty() { None } else { Some(self.find_query.as_str()) };
        let vis_scroll = tab.scroll_anim.value().round() as i32;
        layout::draw(g, t, &tab.doc, &tab.laid, &tab.images, TOP_BAR_H, view_h(), vis_scroll, tab.focus, hl);

        // Helpful hint for near-empty JS-only pages
        if tab.doc.blocks.len() <= 2 && tab.laid.total_h < 84 && tab.raw_html.as_deref().is_some_and(|h| h.contains("<script")) {
            let hy = (TOP_BAR_H + tab.laid.total_h + 18).min(BODY_H - 44);
            g.tx_center(&R11, W / 2, hy, "This site may rely on JavaScript.", t.dim);
            g.tx_center(&R11, W / 2, hy + 14, "Try Reader mode or a lite site.", t.dim);
        }

        // Focused link URL preview strip at bottom of page
        if let Some(fi) = tab.focus {
            if let Some(FocusAction::Link(href)) = tab.laid.focusables.get(fi).map(|f| &f.action) {
                let preview = format!("→ {}", http::link_preview(href));
                g.fill_a(0, BODY_H - 14, W, 14, t.bar, 235);
                g.hline(0, BODY_H - 14, W, t.edge);
                g.tx_fit(&R11, 6, BODY_H - 3, &preview, W - 12, t.dim);
            }
        }
    }

    fn draw_modal(&mut self, g: &mut Canvas, t: &crate::theme::Theme) {
        if matches!(self.modal, Modal::None) {
            return;
        }
        let menu_items = if matches!(self.modal, Modal::Menu(_)) { self.menu_items() } else { Vec::new() };
        ui::scrim(g, t);
        match &mut self.modal {
            Modal::None => {}
            Modal::Address(f) => {
                ui::raised(g, t, 8, 22, W - 16, 152);
                g.tx(&M11, 18, 40, "Address or Search", t.accent);
                g.rr(16, 48, W - 32, 62, 8, t.ground, 255);
                g.rr_ring(16, 48, W - 32, 62, 8, 1.0, t.accent);
                let lines = super::kit::wrap(&f.s, 32);
                let start = lines.len().saturating_sub(4);
                for (i, l) in lines[start..].iter().enumerate() {
                    g.text(22, 54 + i as i32 * 13, l, t.ink);
                }
                if super::blink() {
                    let last = lines.last().map_or("", |s| s.as_str());
                    let lx = 22 + crate::gfx::tw(&R11, last).min(W - 50);
                    let ly = 54 + (lines.len().saturating_sub(start).saturating_sub(1)) as i32 * 13;
                    g.fill(lx, ly, 2, 11, t.accent);
                }
                if let Some((set, idx)) = f.tap.pending() {
                    super::pending_row(g, t, 18, 116, &set, idx);
                }
                g.tx(&R11, 18, 144, "Words search DuckDuckGo Lite", t.dim);
                g.tx(&R11, 18, 160, "1 = . - / _ :   # = mode   Hold Del = clear", t.dim);
            }
            Modal::FormEdit { field, label, password, .. } => {
                ui::raised(g, t, 8, 24, W - 16, 138);
                g.tx_fit(&M11, 18, 42, label, W - 36, t.accent);
                g.rr(16, 50, W - 32, 48, 8, t.ground, 255);
                g.rr_ring(16, 50, W - 32, 48, 8, 1.0, t.accent);
                let shown = if *password { "•".repeat(field.s.chars().count()) } else { field.s.clone() };
                let lines = super::kit::wrap(&shown, 32);
                let start = lines.len().saturating_sub(3);
                for (i, l) in lines[start..].iter().enumerate() {
                    g.text(22, 56 + i as i32 * 13, l, t.ink);
                }
                if let Some((set, idx)) = field.tap.pending() {
                    super::pending_row(g, t, 18, 104, &set, idx);
                }
                g.tx(&R11, 18, 134, "OK: keep   Left: submit   #: mode", t.dim);
            }
            Modal::Find { field } => {
                ui::raised(g, t, 10, 44, W - 20, 96);
                g.tx(&M11, 20, 62, "Find in page (3 = next match)", t.accent);
                g.rr(18, 70, W - 36, 28, 7, t.ground, 255);
                g.rr_ring(18, 70, W - 36, 28, 7, 1.0, t.accent);
                field.draw(g, t, 24, 79, 30, super::blink());
            }
            Modal::Menu(l) => {
                ui::raised(g, t, 10, 12, W - 20, BODY_H - 24);
                g.tx(&M11, 20, 29, "Browser menu", t.dim);
                l.draw(g, t, 14, 34, W - 28, BODY_H - 52, ROW + 8, |g, i, y, sel| {
                    g.tx_fit(&M11, 22, y + 14, &menu_items[i].1, W - 48, if sel { t.accent } else { t.ink });
                });
            }
            Modal::Links(l) => {
                let links = self.tabs[self.cur].doc.links.clone();
                ui::raised(g, t, 6, 10, W - 12, BODY_H - 20);
                g.tx(&M11, 16, 27, &format!("{} links", links.len()), t.dim);
                l.draw(g, t, 10, 32, W - 20, BODY_H - 48, 28, |g, i, y, sel| {
                    g.tx_fit(&M11, 16, y + 12, &links[i].0, W - 36, if sel { t.accent } else { t.ink });
                    g.tx_fit(&R11, 16, y + 24, http::host_of(&links[i].1), W - 36, t.dim);
                });
            }
            Modal::Tabs(l) => {
                let labels: Vec<(String, String)> = self.tabs.iter().map(|tb| (tb.title.clone(), if tb.url.is_empty() { "Start page".into() } else { http::host_of(&tb.url).into() })).collect();
                let cur = self.cur;
                ui::raised(g, t, 10, 20, W - 20, BODY_H - 40);
                g.tx(&M11, 20, 37, &format!("Tabs ({}/{MAX_TABS})", labels.len()), t.dim);
                l.draw(g, t, 14, 42, W - 28, BODY_H - 68, 28, |g, i, y, _| {
                    if i < labels.len() {
                        let mark = if i == cur { "● " } else { "  " };
                        g.tx_fit(&M11, 20, y + 12, &format!("{mark}{}", labels[i].0), W - 44, if i == cur { t.accent } else { t.ink });
                        g.tx_fit(&R11, 28, y + 24, &labels[i].1, W - 52, t.dim);
                    } else {
                        g.tx(&M11, 20, y + 18, "+ New tab", t.accent);
                    }
                });
            }
            Modal::Bookmarks(l) => {
                let marks = self.marks.clone();
                ui::raised(g, t, 8, 12, W - 16, BODY_H - 24);
                g.tx(&M11, 18, 29, "Bookmarks", t.dim);
                l.draw(g, t, 12, 34, W - 24, BODY_H - 52, 28, |g, i, y, sel| {
                    g.tx_fit(&M11, 18, y + 12, &marks[i].title, W - 40, if sel { t.accent } else { t.ink });
                    g.tx_fit(&R11, 18, y + 24, http::host_of(&marks[i].url), W - 40, t.dim);
                });
            }
            Modal::History(l) => {
                let hist = self.history.clone();
                ui::raised(g, t, 8, 12, W - 16, BODY_H - 24);
                g.tx(&M11, 18, 29, "History", t.dim);
                l.draw(g, t, 12, 34, W - 24, BODY_H - 52, 28, |g, i, y, sel| {
                    g.tx_fit(&M11, 18, y + 12, &hist[i].title, W - 40, if sel { t.accent } else { t.ink });
                    g.tx_fit(&R11, 18, y + 24, http::host_of(&hist[i].url), W - 40, t.dim);
                });
            }
            Modal::Info => {
                let tb = &self.tabs[self.cur];
                ui::raised(g, t, 10, 26, W - 20, 178);
                g.tx(&M11, 20, 44, "Page Info", t.accent);
                let mut y = 62;
                let rows = [
                    format!("Status: HTTP {}", tb.code),
                    format!("TLS: {}", if tb.url.starts_with("https://") { "Verified HTTPS" } else { "Plain HTTP" }),
                    format!("Size: {} KB{}", tb.bytes / 1024, if tb.truncated { " (trimmed)" } else { "" }),
                    format!("Type: {}", tb.content_type.split(';').next().unwrap_or("unknown")),
                    format!("Links: {}  Images: {}  Cookies: {}", tb.doc.links.len(), tb.doc.images.len(), self.jar.len()),
                ];
                for r in rows {
                    g.tx_fit(&R11, 20, y, &r, W - 40, t.ink);
                    y += 16;
                }
                for l in layout::wrap_px(&R11, &tb.url, W - 40).iter().take(3) {
                    g.tx(&R11, 20, y, l, t.dim);
                    y += 13;
                }
            }
        }
    }
}
