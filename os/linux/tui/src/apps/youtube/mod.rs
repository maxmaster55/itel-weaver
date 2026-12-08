//! YouTube app for WeaverOS:
//! - Browse topics & search YouTube directly via InnerTube API (or fast compact `yt-relay`)
//! - Async 72×42 JPEG thumbnails with Arabic RTL & proportional Inter typography
//! - Live Video + Audio (`WYT1` stream: 160×90@2.5fps EDGE / 240×135@8fps Wi-Fi)
//! - Live Audio-Only streaming (~2-3 KB/s on EDGE, keeps playing in background!)
//! - Offline MP3 download to `/sdcard/YouTube/` (played via `crate::media`)
//! - Saved videos, watch history, related "Up Next" videos, full description, fullscreen mode.

pub mod api;
pub mod player;

pub use player::background;

use super::fview::image::{decode_jpeg, fit_copy};
use super::{arrow, dur, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::media;
use crate::t9::{Mode, MultiTap};
use crate::ui::{self, List, BODY_H, GUTTER, ROW};
use api::{Conf, Quality, VideoDetails, VideoItem};
use player::{DownloadJob, PlayMode, VideoFrame};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::sync::Arc;
use std::time::Instant;

const THUMB_W: u32 = 72;
const THUMB_H: u32 = 42;
const MAX_THUMBS: usize = 24;
const STAGE_H: i32 = 135; // 240x135 = exact 16:9!

const TOPICS: &[(&str, &str)] = &[
    ("Trending", "trending today"),
    ("News", "world news live"),
    ("Music", "top music hits"),
    ("Tech", "tech review"),
    ("Quran", "quran recitation"),
    ("Science", "science documentary"),
];

// ---------------------------------------------------------------- persistence

fn load_saved(cx: &Cx) -> Vec<VideoItem> {
    let raw = super::read_state_file(&cx.path("youtube_saved.txt")).unwrap_or_default();
    let mut out = Vec::new();
    for line in raw.lines() {
        let p: Vec<&str> = line.split('\t').collect();
        if p.len() >= 2 && p[0].len() == 11 {
            let duration = p.get(3).copied().unwrap_or("").to_string();
            let duration_s = api::parse_duration_s(&duration);
            out.push(VideoItem {
                id: p[0].into(),
                title: p[1].into(),
                channel: p.get(2).copied().unwrap_or("").into(),
                duration,
                duration_s,
                views: p.get(4).copied().unwrap_or("").into(),
                published: String::new(),
            });
        }
    }
    out
}

fn save_saved(cx: &Cx, items: &[VideoItem]) {
    let mut s = String::new();
    for v in items.iter().take(60) {
        let clean = |x: &str| x.replace(['\t', '\n', '\r'], " ");
        s.push_str(&format!("{}\t{}\t{}\t{}\t{}\n", v.id, clean(&v.title), clean(&v.channel), clean(&v.duration), clean(&v.views)));
    }
    let _ = crate::cardq::put(cx.path("youtube_saved.txt"), s, crate::cardq::When::Now);
}

fn load_searches(cx: &Cx) -> Vec<String> {
    super::read_state_file(&cx.path("youtube_searches.txt"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(8)
        .map(String::from)
        .collect()
}

fn push_search(cx: &Cx, recent: &mut Vec<String>, q: &str) {
    let q = q.trim();
    if q.is_empty() {
        return;
    }
    recent.retain(|x| !x.eq_ignore_ascii_case(q));
    recent.insert(0, q.to_string());
    recent.truncate(8);
    let mut s = String::new();
    for x in recent.iter() {
        s.push_str(&x.replace(['\n', '\r'], " "));
        s.push('\n');
    }
    let _ = crate::cardq::put(cx.path("youtube_searches.txt"), s, crate::cardq::When::Now);
}

// ---------------------------------------------------------------- async jobs

struct SearchJob {
    rx: Receiver<Result<(Vec<VideoItem>, bool), String>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for SearchJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn start_search(relay: String, query: String) -> SearchJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let _ = std::thread::Builder::new().name("yt-search".into()).stack_size(512 * 1024).spawn(move || {
        let _ = tx.send(api::search(&relay, &query, Some(&c2)));
    });
    SearchJob { rx, cancel }
}

/// A finished-or-lost worker: `Err` when its channel closed without a result
/// (the thread failed to spawn or panicked), so callers stop waiting.
fn poll<T>(rx: &Receiver<T>) -> Option<Result<T, String>> {
    match rx.try_recv() {
        Ok(v) => Some(Ok(v)),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("worker stopped".into())),
    }
}

/// Keep a menu's `List` in step with the items that are shown now. The item
/// set can change while the menu is open (playback ends: "full"/"stop" vanish;
/// "now"/"stop" shift the rest), so `last` remembers the tags the user last
/// saw and `sel` follows the same tag to its new place (or is clamped).
fn resync_menu(l: &mut List, last: &mut Vec<&'static str>, now: &[&'static str]) {
    if last.as_slice() == now {
        return;
    }
    let cur = last.get(l.sel).copied();
    l.n = now.len();
    l.sel = cur.and_then(|t| now.iter().position(|x| *x == t)).unwrap_or(l.sel).min(l.n.saturating_sub(1));
    *last = now.to_vec();
}

struct DetailsJob {
    rx: Receiver<Result<(VideoDetails, bool), String>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for DetailsJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn start_details(relay: String, id: String) -> DetailsJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let _ = std::thread::Builder::new().name("yt-info".into()).stack_size(512 * 1024).spawn(move || {
        let _ = tx.send(api::details_serialized(&relay, &id, &c2));
    });
    DetailsJob { rx, cancel }
}

struct Thumb {
    w: u32,
    h: u32,
    px: Vec<u16>,
}

struct ThumbJob {
    rx: Receiver<(String, Thumb)>,
    cancel: Arc<AtomicBool>,
}

impl Drop for ThumbJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn start_thumbs(relay: String, relay_ok: bool, ids: Vec<String>, tw: u32, th: u32) -> ThumbJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let _ = std::thread::Builder::new().name("yt-thumbs".into()).stack_size(384 * 1024).spawn(move || {
        for id in ids {
            if c2.load(Ordering::Relaxed) {
                break;
            }
            let url = api::thumb_url(&relay, relay_ok, &id, tw, th);
            let Ok(resp) = crate::net::fetch_url("GET", &url, &[], &[], 256 * 1024, Some(&c2)) else { continue };
            if resp.code >= 400 || resp.body.is_empty() {
                continue;
            }
            if let Ok(pic) = decode_jpeg(std::io::Cursor::new(&resp.body)) {
                let (w, h, px) = fit_copy(&pic, tw, th);
                if tx.send((id, Thumb { w, h, px })).is_err() {
                    break;
                }
            }
        }
    });
    ThumbJob { rx, cancel }
}

// ---------------------------------------------------------------- main YouTube screen

#[derive(Clone, Copy, PartialEq, Eq)]
enum TabKind {
    Feed,
    Saved,
    Offline,
}

enum HomeModal {
    None,
    Search(Field),
    RelayEdit(Field),
    Topics(List),
    Menu(List, Vec<&'static str>),
}

pub struct YouTube {
    conf: Conf,
    tab: TabKind,
    topic_idx: usize,
    query: String,
    items: Vec<VideoItem>,
    saved: Vec<VideoItem>,
    offline: Vec<PathBuf>,
    recent_searches: Vec<String>,
    list: List,
    search_job: Option<SearchJob>,
    started: Instant,
    err: Option<String>,
    relay_ok: bool,
    relay_media: bool,
    relay_check: Option<Receiver<(bool, bool)>>,
    thumbs: HashMap<String, Thumb>,
    thumb_req: HashSet<String>,
    thumb_job: Option<ThumbJob>,
    modal: HomeModal,
    initial_vid: Option<String>,
}

impl YouTube {
    pub fn new(arg: &str) -> Self {
        let initial_vid = if api::valid_id(arg) {
            Some(arg.to_string())
        } else {
            super::browser::http::extract_youtube_id(arg)
        };
        YouTube {
            conf: Conf::default(),
            tab: TabKind::Feed,
            topic_idx: 0,
            query: TOPICS[0].0.into(),
            items: Vec::new(),
            saved: Vec::new(),
            offline: Vec::new(),
            recent_searches: Vec::new(),
            list: List::new(),
            search_job: None,
            started: Instant::now(),
            err: None,
            relay_ok: false,
            relay_media: false,
            relay_check: None,
            thumbs: HashMap::new(),
            thumb_req: HashSet::new(),
            thumb_job: None,
            modal: HomeModal::None,
            initial_vid,
        }
    }

    fn sync_list(&mut self) {
        self.list.n = match self.tab {
            TabKind::Feed => self.items.len(),
            TabKind::Saved => self.saved.len(),
            TabKind::Offline => self.offline.len(),
        };
        if self.list.n == 0 {
            self.list.sel = 0;
        } else if self.list.sel >= self.list.n {
            self.list.sel = self.list.n - 1;
        }
    }

    fn run_search(&mut self, label: String, q: String) {
        self.tab = TabKind::Feed;
        self.query = label;
        self.err = None;
        self.items.clear();
        self.list.sel = 0;
        self.list.n = 0;
        self.started = Instant::now();
        self.search_job = Some(start_search(self.conf.relay.clone(), q));
    }

    fn check_relay_async(&mut self) {
        let relay = self.conf.relay.clone();
        let (tx, rx) = channel();
        let _ = std::thread::Builder::new().name("yt-health".into()).stack_size(256 * 1024).spawn(move || {
            let _ = tx.send(api::check_relay(&relay, None));
        });
        self.relay_check = Some(rx);
    }

    fn queue_visible_thumbs(&mut self) {
        let list = match self.tab {
            TabKind::Feed => &self.items,
            TabKind::Saved => &self.saved,
            TabKind::Offline => return,
        };
        let mut need = Vec::new();
        for v in list.iter().take(12) {
            if !self.thumbs.contains_key(&v.id) && self.thumb_req.insert(v.id.clone()) {
                need.push(v.id.clone());
            }
        }
        if !need.is_empty() {
            self.thumb_job = Some(start_thumbs(self.conf.relay.clone(), self.relay_ok, need, THUMB_W, THUMB_H));
        }
    }

    fn open_watch(&mut self, item: VideoItem) -> Nav {
        // Stop background list thumbnail fetches so EDGE bandwidth goes 100% to Watch/stream
        self.thumb_job = None;
        Nav::Push(Box::new(Watch::new(item, self.conf.clone(), self.relay_ok, self.relay_media)))
    }

    fn topic_entries(&self) -> Vec<(String, String, bool)> {
        let mut out = Vec::new();
        for q in &self.recent_searches {
            out.push((q.clone(), q.clone(), true));
        }
        for (lbl, q) in TOPICS {
            out.push(((*lbl).into(), (*q).into(), false));
        }
        out
    }

    fn menu_items(&self) -> Vec<(&'static str, String)> {
        let mut v = vec![
            ("search", "Search YouTube".into()),
            ("topics", if self.recent_searches.is_empty() { "Browse topics".into() } else { "Topics & Recent".into() }),
            ("quality", format!("Quality: {}", self.conf.quality.label())),
            ("autoplay", format!("Autoplay: {}", if self.conf.autoplay { "ON" } else { "OFF" })),
            ("relay", format!("Relay: {}", if self.relay_ok { "Connected" } else { "Configure" })),
        ];
        if player::status().active {
            v.insert(0, ("now", "Now playing".into()));
            v.push(("stop", "Stop playback".into()));
        }
        v
    }

    fn menu_tags(&self) -> Vec<&'static str> {
        self.menu_items().iter().map(|x| x.0).collect()
    }

    /// Re-sync an open menu with the current items (see `resync_menu`).
    fn sync_menu(&mut self) {
        if matches!(self.modal, HomeModal::Menu(..)) {
            let now = self.menu_tags();
            if let HomeModal::Menu(l, last) = &mut self.modal {
                resync_menu(l, last, &now);
            }
        }
    }
}

impl Screen for YouTube {
    fn title(&self) -> String {
        "YouTube".into()
    }

    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match &self.modal {
            HomeModal::Search(f) => ("Go".into(), f.tap.label().into(), if f.s.is_empty() { "Cancel".into() } else { "Del".into() }),
            HomeModal::RelayEdit(f) => ("Save".into(), f.tap.label().into(), if f.s.is_empty() { "Cancel".into() } else { "Del".into() }),
            HomeModal::Topics(_) | HomeModal::Menu(..) => (String::new(), "Select".into(), "Back".into()),
            HomeModal::None => {
                let mid = match self.tab {
                    TabKind::Feed => if self.items.is_empty() { "Search".into() } else { "Watch".into() },
                    TabKind::Saved => if self.saved.is_empty() { String::new() } else { "Watch".into() },
                    TabKind::Offline => if self.offline.is_empty() { String::new() } else { "Play".into() },
                };
                ("Menu".into(), mid, "Back".into())
            }
        }
    }

    fn enter(&mut self, cx: &mut Cx) {
        self.conf = Conf::load(&cx.data);
        self.saved = load_saved(cx);
        self.offline = player::list_offline(cx.host, &cx.data);
        self.recent_searches = load_searches(cx);
        self.sync_list();
        if self.relay_check.is_none() && !self.relay_ok {
            self.check_relay_async();
        }
        if self.items.is_empty() && self.search_job.is_none() && self.err.is_none() && self.initial_vid.is_none() {
            let (lbl, q) = TOPICS[self.topic_idx];
            self.run_search(lbl.into(), q.into());
        }
    }

    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        self.sync_menu();
        match &mut self.modal {
            HomeModal::Search(f) => {
                match e {
                    Ev::Press(Key::SoftL | Key::Ok) => {
                        let q = f.s.trim().to_string();
                        self.modal = HomeModal::None;
                        if !q.is_empty() {
                            push_search(cx, &mut self.recent_searches, &q);
                            self.run_search(q.clone(), q);
                        }
                    }
                    Ev::Press(Key::SoftR) if f.s.is_empty() => self.modal = HomeModal::None,
                    _ => {
                        f.key(e);
                    }
                }
                return Nav::Stay;
            }
            HomeModal::RelayEdit(f) => {
                match e {
                    Ev::Press(Key::SoftL | Key::Ok) => {
                        self.conf.relay = f.s.trim().trim_end_matches('/').to_string();
                        self.conf.save(&cx.data);
                        self.modal = HomeModal::None;
                        self.relay_ok = false;
                        self.relay_media = false;
                        self.check_relay_async();
                        cx.say("Relay saved");
                    }
                    Ev::Press(Key::SoftR) if f.s.is_empty() => self.modal = HomeModal::None,
                    _ => {
                        f.key(e);
                    }
                }
                return Nav::Stay;
            }
            HomeModal::Topics(l) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = HomeModal::None,
                    Ev::Press(Key::Ok) => {
                        let idx = l.sel;
                        self.modal = HomeModal::None;
                        let entries = self.topic_entries();
                        if let Some((lbl, q, is_recent)) = entries.get(idx).cloned() {
                            if !is_recent {
                                self.topic_idx = idx.saturating_sub(self.recent_searches.len()).min(TOPICS.len() - 1);
                            }
                            self.run_search(lbl, q);
                        }
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            HomeModal::Menu(l, _) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = HomeModal::None,
                    Ev::Press(Key::Ok) => {
                        let sel = l.sel;
                        self.modal = HomeModal::None;
                        let items = self.menu_items();
                        let tag = items.get(sel).map(|x| x.0).unwrap_or("");
                        match tag {
                            "now" => {
                                let st = player::status();
                                if !st.video_id.is_empty() {
                                    let it = VideoItem {
                                        id: st.video_id,
                                        title: st.title,
                                        channel: String::new(),
                                        duration: dur(st.dur_s as u64),
                                        duration_s: st.dur_s,
                                        views: String::new(),
                                        published: String::new(),
                                    };
                                    return self.open_watch(it);
                                }
                            }
                            "search" => {
                                self.modal = HomeModal::Search(Field::new(Mode::Lower, 120));
                            }
                            "topics" => {
                                let mut tl = List::new();
                                tl.n = self.topic_entries().len();
                                tl.sel = 0;
                                self.modal = HomeModal::Topics(tl);
                            }
                            "quality" => {
                                self.conf.quality = match self.conf.quality {
                                    Quality::Auto => Quality::Edge,
                                    Quality::Edge => Quality::Wifi,
                                    Quality::Wifi => Quality::Auto,
                                };
                                self.conf.save(&cx.data);
                                cx.say(format!("Quality: {}", self.conf.quality.label()));
                            }
                            "autoplay" => {
                                self.conf.autoplay = !self.conf.autoplay;
                                self.conf.save(&cx.data);
                                cx.say(if self.conf.autoplay { "Autoplay ON" } else { "Autoplay OFF" });
                            }
                            "relay" => {
                                let mut f = Field { s: self.conf.relay.clone(), tap: MultiTap::new(Mode::Lower, true), max: 160 };
                                f.tap.settle();
                                self.modal = HomeModal::RelayEdit(f);
                            }
                            "stop" => {
                                player::stop();
                                media::stop();
                                cx.say("Stopped");
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            HomeModal::None => {}
        }

        match e {
            Ev::Press(Key::Left) => {
                self.tab = match self.tab {
                    TabKind::Feed => TabKind::Offline,
                    TabKind::Saved => TabKind::Feed,
                    TabKind::Offline => TabKind::Saved,
                };
                self.list.sel = 0;
                self.sync_list();
                self.queue_visible_thumbs();
            }
            Ev::Press(Key::Right) => {
                self.tab = match self.tab {
                    TabKind::Feed => TabKind::Saved,
                    TabKind::Saved => TabKind::Offline,
                    TabKind::Offline => TabKind::Feed,
                };
                self.list.sel = 0;
                self.sync_list();
                self.queue_visible_thumbs();
            }
            Ev::Press(Key::SoftL) => {
                let mut l = List::new();
                let tags = self.menu_tags();
                l.n = tags.len();
                self.modal = HomeModal::Menu(l, tags);
            }
            Ev::Press(Key::Hash) => {
                self.modal = HomeModal::Search(Field::new(Mode::Lower, 120));
            }
            Ev::Press(Key::Star) => {
                let q = self.query.clone();
                if !q.is_empty() {
                    self.run_search(q.clone(), q);
                }
            }
            Ev::Press(Key::Ok) => match self.tab {
                TabKind::Feed => {
                    if let Some(it) = self.items.get(self.list.sel).cloned() {
                        return self.open_watch(it);
                    } else {
                        self.modal = HomeModal::Search(Field::new(Mode::Lower, 120));
                    }
                }
                TabKind::Saved => {
                    if let Some(it) = self.saved.get(self.list.sel).cloned() {
                        return self.open_watch(it);
                    }
                }
                TabKind::Offline => {
                    if !self.offline.is_empty() {
                        player::stop();
                        cx.snd.stop();
                        media::play_list(self.offline.clone(), self.list.sel, cx.host);
                        cx.say("Playing offline audio");
                    }
                }
            },
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {
                if let Some(k) = arrow(e) {
                    self.list.key(k);
                }
            }
        }
        Nav::Stay
    }

    fn advance(&mut self, dt: f64) -> bool {
        let mut mv = self.list.advance(dt);
        match &mut self.modal {
            HomeModal::Topics(l) | HomeModal::Menu(l, _) => mv |= l.advance(dt),
            _ => {}
        }
        if self.search_job.is_some() {
            mv = true;
        }
        mv
    }

    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if let Some(vid) = self.initial_vid.take() {
            let it = VideoItem { id: vid.clone(), title: format!("Video {vid}"), channel: String::new(), duration: String::new(), duration_s: 0, views: String::new(), published: String::new() };
            return self.open_watch(it);
        }
        self.sync_menu();
        if let Some(rx) = &self.relay_check {
            if let Some(res) = poll(rx) {
                let (ok, media_ok) = res.unwrap_or((false, false));
                self.relay_ok = ok;
                self.relay_media = media_ok;
                self.relay_check = None;
            }
        }
        if let Some(job) = &self.search_job {
            if let Some(res) = poll(&job.rx) {
                self.search_job = None;
                match res.and_then(|r| r) {
                    Ok((items, used_relay)) => {
                        if used_relay {
                            self.relay_ok = true;
                        }
                        self.items = items;
                        self.err = if self.items.is_empty() { Some("No videos found".into()) } else { None };
                        self.sync_list();
                        self.queue_visible_thumbs();
                    }
                    Err(e) => {
                        self.err = Some(e);
                    }
                }
            }
        }
        if let Some(job) = &self.thumb_job {
            // a closed channel just means the thumbnails are done (or lost)
            while let Ok((id, th)) = job.rx.try_recv() {
                if self.thumbs.len() >= MAX_THUMBS {
                    if let Some(k) = self.thumbs.keys().next().cloned() {
                        self.thumbs.remove(&k);
                    }
                }
                self.thumbs.insert(id, th);
            }
        }
        let _ = cx;
        Nav::Stay
    }

    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        self.sync_menu();
        // Top tab strip
        let tabs = [(TabKind::Feed, "Feed"), (TabKind::Saved, "Saved"), (TabKind::Offline, "Offline")];
        let tw_each = (W - 2 * GUTTER - 8) / 3;
        for (i, (tk, lbl)) in tabs.iter().enumerate() {
            let x = GUTTER + i as i32 * (tw_each + 4);
            let active = self.tab == *tk;
            ui::button(g, x, 3, tw_each, 19, 7, if active { t.accent } else { t.panel }, lbl, if active { t.on_accent } else { t.dim });
        }

        // Sub-header: query/topic + relay badge
        let sub_y = 26;
        let badge_txt = if self.relay_ok {
            if self.relay_media { "RELAY" } else { "LITE" }
        } else {
            "DIRECT"
        };
        let badge_col = if self.relay_media { t.ok } else if self.relay_ok { t.accent } else { t.dim };
        let bw = crate::gfx::tw(&M11, badge_txt) + 8;
        g.rr(W - GUTTER - bw, sub_y, bw, 14, 4, t.panel, 255);
        g.tx_center(&M11, W - GUTTER - bw / 2, sub_y + 11, badge_txt, badge_col);
        let sub_lbl = match self.tab {
            TabKind::Feed => format!("Search: {}", self.query),
            TabKind::Saved => format!("Saved ({})", self.saved.len()),
            TabKind::Offline => format!("Offline MP3s ({})", self.offline.len()),
        };
        g.tx_fit(&M11, GUTTER + 2, sub_y + 11, &sub_lbl, W - 2 * GUTTER - bw - 8, t.dim);

        let list_y = 44;
        let now_h = if player::status().active || media::indicator().is_some() { 20 } else { 0 };
        let list_h = BODY_H - list_y - now_h - 2;

        match self.tab {
            TabKind::Feed | TabKind::Saved => {
                if self.tab == TabKind::Feed && self.search_job.is_some() {
                    let dots = (self.started.elapsed().as_millis() / 300 % 4) as usize;
                    g.tx_center(&M11, W / 2, list_y + 58, &format!("Loading YouTube{}", ".".repeat(dots)), t.accent);
                    g.tx_center(&R11, W / 2, list_y + 78, "# Search  ·  Menu: Topics", t.dim);
                } else if self.tab == TabKind::Feed && self.err.is_some() {
                    g.tx_center(&M11, W / 2, list_y + 44, "Could not load videos", t.danger);
                    if let Some(e) = &self.err {
                        g.tx_fit(&R11, 14, list_y + 66, e, W - 28, t.dim);
                    }
                    g.tx_center(&R11, W / 2, list_y + 92, "* Retry   # Search", t.dim);
                } else {
                    let items = if self.tab == TabKind::Feed { &self.items } else { &self.saved };
                    if items.is_empty() {
                        g.tx_center(&R11, W / 2, list_y + 50, if self.tab == TabKind::Saved { "No saved videos yet" } else { "Press # to search YouTube" }, t.dim);
                    } else {
                        let thumbs = &self.thumbs;
                        self.list.draw(g, t, GUTTER, list_y, W - 2 * GUTTER, list_h, 50, |g, i, y, sel| {
                            let v = &items[i];
                            let tx = GUTTER + 4;
                            let ty = y + 4;
                            g.rr(tx, ty, THUMB_W as i32, THUMB_H as i32, 5, t.ground, 255);
                            if let Some(th) = thumbs.get(&v.id) {
                                let ox = tx + (THUMB_W as i32 - th.w as i32) / 2;
                                let oy = ty + (THUMB_H as i32 - th.h as i32) / 2;
                                g.blit(ox, oy, th.w as i32, th.h as i32, &th.px, th.w as usize);
                            } else {
                                g.icon(tx + (THUMB_W as i32 - 14) / 2, ty + (THUMB_H as i32 - 14) / 2, &ICON_PLAY, if sel { t.accent } else { t.dim });
                            }
                            if !v.duration.is_empty() {
                                let dw = (crate::gfx::tw(&R11, &v.duration) + 6).min(THUMB_W as i32 - 4);
                                g.fill_a(tx + THUMB_W as i32 - dw - 2, ty + THUMB_H as i32 - 13, dw, 11, 0x000000, 200);
                                g.tx_right(&R11, tx + THUMB_W as i32 - 4, ty + THUMB_H as i32 - 4, &v.duration, 0xffffff);
                            }
                            let rx = tx + THUMB_W as i32 + 6;
                            let rw = W - GUTTER - rx - 6;
                            let lines = super::browser::layout::wrap_px(&M11, &v.title, rw);
                            for (li, l) in lines.iter().take(2).enumerate() {
                                g.tx_fit_dir(&M11, rx, y + 13 + li as i32 * 13, l, rw, if sel { t.ink } else { mix(t.ink, t.dim, 220) });
                            }
                            let meta = if v.views.is_empty() { v.channel.clone() } else { format!("{} · {}", v.channel, v.views) };
                            g.tx_fit(&R11, rx, y + 43, &meta, rw, t.dim);
                        });
                    }
                }
            }
            TabKind::Offline => {
                if self.offline.is_empty() {
                    g.tx_center(&R11, W / 2, list_y + 48, "No offline downloads yet", t.dim);
                    g.tx_center(&R11, W / 2, list_y + 66, "Open a video -> Download MP3", t.dim);
                } else {
                    let files = &self.offline;
                    self.list.draw(g, t, GUTTER, list_y, W - 2 * GUTTER, list_h, 28, |g, i, y, sel| {
                        let name = files[i].file_stem().map_or(String::new(), |s| s.to_string_lossy().into_owned());
                        g.icon(GUTTER + 8, y + 7, &ICON_MUSIC, if sel { t.accent } else { t.dim });
                        g.tx_fit(&M11, GUTTER + 28, y + 18, &name, W - 2 * GUTTER - 36, t.ink);
                    });
                }
            }
        }

        // Now playing mini-bar
        if now_h > 0 {
            let st = player::status();
            let ny = BODY_H - now_h;
            g.fill(0, ny, W, now_h, t.card);
            g.hline(0, ny, W, t.accent);
            let txt = if st.active {
                format!("{} · {} {}", if st.paused { "Paused" } else { "Playing" }, dur(st.pos_ms / 1000), st.title)
            } else {
                "Offline audio playing".into()
            };
            g.tx_fit(&M11, 8, ny + 14, &txt, W - 16, t.accent);
        }

        // Modals
        if !matches!(self.modal, HomeModal::None) {
            let menu_items = if matches!(self.modal, HomeModal::Menu(..)) { self.menu_items() } else { Vec::new() };
            let topic_entries = if matches!(self.modal, HomeModal::Topics(_)) { self.topic_entries() } else { Vec::new() };
            ui::scrim(g, t);
            match &mut self.modal {
                HomeModal::None => {}
                HomeModal::Search(f) => {
                    ui::raised(g, t, 8, 36, W - 16, 112);
                    g.tx(&M11, 18, 54, "Search YouTube", t.accent);
                    g.rr(16, 62, W - 32, 30, 8, t.ground, 255);
                    g.rr_ring(16, 62, W - 32, 30, 8, 1.0, t.accent);
                    f.draw(g, t, 22, 72, 31, super::blink());
                    g.tx(&R11, 18, 134, "OK / Left: search   #: En/Ar/123", t.dim);
                }
                HomeModal::RelayEdit(f) => {
                    ui::raised(g, t, 8, 30, W - 16, 136);
                    g.tx(&M11, 18, 48, "yt-relay URL", t.accent);
                    g.rr(16, 56, W - 32, 46, 8, t.ground, 255);
                    g.rr_ring(16, 56, W - 32, 46, 8, 1.0, t.accent);
                    for (i, l) in super::kit::wrap(&f.s, 32).iter().take(3).enumerate() {
                        g.text(22, 62 + i as i32 * 13, l, t.ink);
                    }
                    if let Some((set, idx)) = f.tap.pending() {
                        super::pending_row(g, t, 18, 108, &set, idx);
                    }
                    g.tx(&R11, 18, 136, "Default: http://127.0.0.1:8790", t.dim);
                    g.tx(&R11, 18, 152, "Leave empty for direct-only mode", t.dim);
                }
                HomeModal::Topics(l) => {
                    ui::raised(g, t, 14, 24, W - 28, BODY_H - 48);
                    g.tx(&M11, 24, 42, "Topics & Recent", t.dim);
                    l.draw(g, t, 18, 48, W - 36, BODY_H - 78, ROW + 8, |g, i, y, sel| {
                        let Some((lbl, _, is_recent)) = topic_entries.get(i) else { return };
                        let is_recent = *is_recent;
                        let txt = if is_recent { format!("↺ {lbl}") } else { lbl.clone() };
                        g.tx_fit(&M11, 26, y + 14, &txt, W - 56, if sel { t.accent } else if is_recent { t.ink } else { mix(t.ink, t.dim, 220) });
                    });
                }
                HomeModal::Menu(l, _) => {
                    ui::raised(g, t, 12, 24, W - 24, BODY_H - 48);
                    g.tx(&M11, 22, 42, "YouTube menu", t.dim);
                    l.draw(g, t, 16, 48, W - 32, BODY_H - 78, ROW + 8, |g, i, y, sel| {
                        let Some(item) = menu_items.get(i) else { return };
                        g.tx_fit(&M11, 24, y + 14, &item.1, W - 52, if sel { t.accent } else { t.ink });
                    });
                }
            }
        }
    }
}

// ---------------------------------------------------------------- Watch / Player Screen

enum WatchModal {
    None,
    Menu(List, Vec<&'static str>),
    Desc { lines: Vec<String>, top: usize },
    Related(List),
}

struct Watch {
    item: VideoItem,
    details: Option<VideoDetails>,
    details_job: Option<DetailsJob>,
    conf: Conf,
    relay_ok: bool,
    relay_media: bool,
    poster: Option<Thumb>,
    poster_job: Option<ThumbJob>,
    last_frame_seq: u32,
    cur_frame: Option<VideoFrame>,
    fullscreen: bool,
    action_sel: usize, // 0=Video, 1=Audio, 2=Save, 3=Download
    saved: bool,
    dl_job: Option<DownloadJob>,
    modal: WatchModal,
    hud_until: Instant,
    last_mode: PlayMode,
    pending_autoplay: Option<PlayMode>,
    autoplayed: bool,
}

impl Watch {
    fn new(item: VideoItem, conf: Conf, relay_ok: bool, relay_media: bool) -> Self {
        Watch {
            item,
            details: None,
            details_job: None,
            conf,
            relay_ok,
            relay_media,
            poster: None,
            poster_job: None,
            last_frame_seq: 0,
            cur_frame: None,
            fullscreen: false,
            action_sel: 0,
            saved: false,
            dl_job: None,
            modal: WatchModal::None,
            hud_until: Instant::now() + std::time::Duration::from_secs(4),
            last_mode: PlayMode::Video,
            pending_autoplay: None,
            autoplayed: false,
        }
    }

    fn new_autoplay(item: VideoItem, conf: Conf, relay_ok: bool, relay_media: bool, mode: PlayMode) -> Self {
        let mut w = Self::new(item, conf, relay_ok, relay_media);
        w.last_mode = mode;
        w.pending_autoplay = Some(mode);
        w
    }

    fn is_this_playing(&self) -> bool {
        let st = player::status();
        st.active && st.video_id == self.item.id
    }

    fn start_play(&mut self, mode: PlayMode, cx: &mut Cx) {
        if self.conf.relay.is_empty() {
            cx.say("Set yt-relay URL in Menu for playback");
            return;
        }
        // Cancel pending poster download so EDGE bandwidth goes 100% to media streaming
        self.poster_job = None;
        self.last_mode = mode;
        self.autoplayed = false;
        cx.snd.stop();
        let q = self.conf.quality.effective(cx.host).to_string();
        let dur_s = self.details.as_ref().map_or(self.item.duration_s, |d| d.duration_s.max(self.item.duration_s));
        let title = self.details.as_ref().filter(|d| !d.title.is_empty()).map_or(self.item.title.clone(), |d| d.title.clone());
        player::start(self.conf.relay.clone(), self.item.id.clone(), title, dur_s, mode, q, 0, cx.host);
        self.hud_until = Instant::now() + std::time::Duration::from_secs(4);
    }

    fn menu_items(&self) -> Vec<(&'static str, String)> {
        let mut v = vec![
            ("video", format!("Watch Video ({})", self.conf.quality.label())),
            ("audio", "Play Audio (low data)".into()),
            ("dl", if self.dl_job.is_some() { "Cancel download".into() } else { "Download offline MP3".into() }),
            ("quality", format!("Quality: {}", self.conf.quality.label())),
            ("autoplay", format!("Autoplay: {}", if self.conf.autoplay { "ON" } else { "OFF" })),
            ("desc", "Description".into()),
            ("related", format!("Related ({})", self.details.as_ref().map_or(0, |d| d.related.len()))),
            ("save", if self.saved { "Remove from Saved".into() } else { "Save video".into() }),
        ];
        if self.is_this_playing() {
            v.push(("full", if self.fullscreen { "Exit fullscreen".into() } else { "Fullscreen video".into() }));
            v.push(("stop", "Stop playback".into()));
        }
        v
    }

    fn menu_tags(&self) -> Vec<&'static str> {
        self.menu_items().iter().map(|x| x.0).collect()
    }

    /// Re-sync an open menu with the current items (see `resync_menu`).
    fn sync_menu(&mut self) {
        if matches!(self.modal, WatchModal::Menu(..)) {
            let now = self.menu_tags();
            if let WatchModal::Menu(l, last) = &mut self.modal {
                resync_menu(l, last, &now);
            }
        }
    }
}

impl Screen for Watch {
    fn title(&self) -> String {
        if self.fullscreen {
            String::new()
        } else {
            self.details.as_ref().filter(|d| !d.title.is_empty()).map_or(self.item.title.clone(), |d| d.title.clone())
        }
    }

    fn keeps_awake(&self) -> bool {
        let st = player::status();
        st.active && !st.paused && st.mode == PlayMode::Video && st.video_id == self.item.id
    }

    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match &self.modal {
            WatchModal::Menu(..) | WatchModal::Related(_) => (String::new(), "Select".into(), "Back".into()),
            WatchModal::Desc { .. } => (String::new(), String::new(), "Back".into()),
            WatchModal::None => {
                let mid = if self.is_this_playing() {
                    if player::status().paused { "Play".into() } else { "Pause".into() }
                } else {
                    match self.action_sel {
                        0 => "Watch".into(),
                        1 => "Audio".into(),
                        2 => if self.saved { "Unsave".into() } else { "Save".into() },
                        _ => "Save MP3".into(),
                    }
                };
                ("Options".into(), mid, "Back".into())
            }
        }
    }

    fn enter(&mut self, cx: &mut Cx) {
        self.saved = load_saved(cx).iter().any(|v| v.id == self.item.id);
        if self.details.is_none() && self.details_job.is_none() {
            self.details_job = Some(start_details(self.conf.relay.clone(), self.item.id.clone()));
        }
        if self.poster.is_none() && self.poster_job.is_none() {
            self.poster_job = Some(start_thumbs(self.conf.relay.clone(), self.relay_ok, vec![self.item.id.clone()], W as u32, STAGE_H as u32));
        }
    }

    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        self.sync_menu();
        self.hud_until = Instant::now() + std::time::Duration::from_secs(4);
        match &mut self.modal {
            WatchModal::Desc { lines, top } => {
                let rows = ((BODY_H - 44) / 14).max(1) as usize;
                let max = lines.len().saturating_sub(rows);
                match e {
                    Ev::Press(Key::Down) | Ev::Repeat(Key::Down) => *top = (*top + 1).min(max),
                    Ev::Press(Key::Up) | Ev::Repeat(Key::Up) => *top = top.saturating_sub(1),
                    Ev::Press(Key::SoftR | Key::Ok) => self.modal = WatchModal::None,
                    _ => {}
                }
                return Nav::Stay;
            }
            WatchModal::Related(l) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = WatchModal::None,
                    Ev::Press(Key::Ok) => {
                        let sel = l.sel;
                        self.modal = WatchModal::None;
                        if let Some(next) = self.details.as_ref().and_then(|d| d.related.get(sel)).cloned() {
                            return Nav::Replace(Box::new(Watch::new(next, self.conf.clone(), self.relay_ok, self.relay_media)));
                        }
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            WatchModal::Menu(l, _) => {
                if let Some(k) = arrow(e) {
                    l.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => self.modal = WatchModal::None,
                    Ev::Press(Key::Ok) => {
                        let sel = l.sel;
                        self.modal = WatchModal::None;
                        let items = self.menu_items();
                        let tag = items.get(sel).map(|x| x.0).unwrap_or("");
                        match tag {
                            "video" => self.start_play(PlayMode::Video, cx),
                            "audio" => self.start_play(PlayMode::Audio, cx),
                            "dl" => {
                                if self.dl_job.is_some() {
                                    self.dl_job = None;
                                    cx.say("Download cancelled");
                                } else {
                                    let q = self.conf.quality.effective(cx.host).to_string();
                                    let dir = player::offline_dir(cx.host, &cx.data);
                                    self.dl_job = Some(player::start_download(self.conf.relay.clone(), self.item.id.clone(), self.item.title.clone(), q, dir));
                                    cx.say("Downloading MP3...");
                                }
                            }
                            "quality" => {
                                self.conf.quality = match self.conf.quality {
                                    Quality::Auto => Quality::Edge,
                                    Quality::Edge => Quality::Wifi,
                                    Quality::Wifi => Quality::Auto,
                                };
                                self.conf.save(&cx.data);
                                cx.say(format!("Quality: {}", self.conf.quality.label()));
                            }
                            "autoplay" => {
                                self.conf.autoplay = !self.conf.autoplay;
                                self.conf.save(&cx.data);
                                cx.say(if self.conf.autoplay { "Autoplay ON" } else { "Autoplay OFF" });
                            }
                            "desc" => {
                                let txt = self.details.as_ref().map(|d| d.description.as_str()).filter(|s| !s.is_empty()).unwrap_or("No description available.");
                                let lines = super::browser::layout::wrap_px(&R11, txt, W - 36);
                                self.modal = WatchModal::Desc { lines, top: 0 };
                            }
                            "related" => {
                                let mut rl = List::new();
                                rl.n = self.details.as_ref().map_or(0, |d| d.related.len());
                                if rl.n > 0 {
                                    self.modal = WatchModal::Related(rl);
                                } else {
                                    cx.say("No related videos yet");
                                }
                            }
                            "save" => {
                                let mut sv = load_saved(cx);
                                if self.saved {
                                    sv.retain(|v| v.id != self.item.id);
                                    self.saved = false;
                                    cx.say("Removed from Saved");
                                } else {
                                    sv.insert(0, self.item.clone());
                                    self.saved = true;
                                    cx.say("Saved");
                                }
                                save_saved(cx, &sv);
                            }
                            "full" => self.fullscreen = !self.fullscreen,
                            "stop" => {
                                player::stop();
                                self.fullscreen = false;
                            }
                            _ => {}
                        }
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            WatchModal::None => {}
        }

        let playing = self.is_this_playing();
        match e {
            Ev::Press(Key::SoftL) => {
                let mut l = List::new();
                let tags = self.menu_tags();
                l.n = tags.len();
                self.modal = WatchModal::Menu(l, tags);
            }
            Ev::Press(Key::SoftR) => {
                if self.fullscreen {
                    self.fullscreen = false;
                } else {
                    // Stop video frames when leaving, but let Audio-only mode keep playing in background!
                    if playing && player::status().mode == PlayMode::Video {
                        player::stop();
                    }
                    return Nav::Pop;
                }
            }
            Ev::Press(Key::Ok) => {
                if playing {
                    player::toggle_pause();
                } else {
                    match self.action_sel {
                        0 => self.start_play(PlayMode::Video, cx),
                        1 => self.start_play(PlayMode::Audio, cx),
                        2 => {
                            let mut sv = load_saved(cx);
                            if self.saved {
                                sv.retain(|v| v.id != self.item.id);
                                self.saved = false;
                                cx.say("Removed");
                            } else {
                                sv.insert(0, self.item.clone());
                                self.saved = true;
                                cx.say("Saved");
                            }
                            save_saved(cx, &sv);
                        }
                        _ => {
                            if self.dl_job.is_none() {
                                let q = self.conf.quality.effective(cx.host).to_string();
                                let dir = player::offline_dir(cx.host, &cx.data);
                                self.dl_job = Some(player::start_download(self.conf.relay.clone(), self.item.id.clone(), self.item.title.clone(), q, dir));
                                cx.say("Downloading MP3...");
                            }
                        }
                    }
                }
            }
            Ev::Press(Key::Left) => {
                if playing {
                    player::seek_by(-15);
                } else {
                    self.action_sel = self.action_sel.saturating_sub(1);
                }
            }
            Ev::Press(Key::Right) => {
                if playing {
                    player::seek_by(15);
                } else {
                    self.action_sel = (self.action_sel + 1).min(3);
                }
            }
            Ev::Press(Key::Up | Key::Digit(2)) => {
                let v = (media::volume() + 1).min(10);
                media::set_volume(v);
                cx.say(format!("Volume {v}/10"));
            }
            Ev::Press(Key::Down | Key::Digit(8)) => {
                let v = media::volume().saturating_sub(1);
                media::set_volume(v);
                cx.say(format!("Volume {v}/10"));
            }
            Ev::Press(Key::Digit(0) | Key::Digit(5)) if playing => {
                self.fullscreen = !self.fullscreen;
            }
            _ => {}
        }
        Nav::Stay
    }

    fn advance(&mut self, dt: f64) -> bool {
        let mut mv = false;
        match &mut self.modal {
            WatchModal::Menu(l, _) | WatchModal::Related(l) => mv |= l.advance(dt),
            _ => {}
        }
        // Only video needs frames at the stream's rate. Audio playback and
        // downloads only change a time/KB counter, which the loop's idle
        // redraw (4x a second, with the tick) already refreshes; a full
        // redraw + IPC copy every frame would compete with MP3 decode on one core.
        let st = player::status();
        if st.active && !st.paused && st.mode == PlayMode::Video && st.video_id == self.item.id {
            mv = true;
        }
        mv
    }

    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if let Some(mode) = self.pending_autoplay.take() {
            self.start_play(mode, cx);
        }
        self.sync_menu();
        if let Some(job) = &self.details_job {
            if let Some(res) = poll(&job.rx) {
                self.details_job = None;
                if let Ok((d, used_relay)) = res.and_then(|r| r) {
                    if used_relay {
                        self.relay_ok = true;
                    }
                    if !d.title.is_empty() {
                        self.item.title = d.title.clone();
                    }
                    if !d.channel.is_empty() {
                        self.item.channel = d.channel.clone();
                    }
                    if !d.views.is_empty() {
                        self.item.views = d.views.clone();
                    }
                    self.details = Some(d);
                }
            }
        }
        if let Some(job) = &self.poster_job {
            match poll(&job.rx) {
                Some(Ok((_, th))) => {
                    self.poster = Some(th);
                    self.poster_job = None;
                }
                Some(Err(_)) => self.poster_job = None,
                None => {}
            }
        }
        if let Some((seq, fr)) = player::take_frame(self.last_frame_seq) {
            self.last_frame_seq = seq;
            self.cur_frame = Some(fr);
        }
        if let Some(dl) = &self.dl_job {
            if let Some(res) = poll(&dl.done) {
                self.dl_job = None;
                match res.and_then(|r| r) {
                    Ok(path) => {
                        cx.say("Saved to /sdcard/YouTube");
                        player::stop();
                        cx.snd.stop();
                        media::play_list(vec![path], 0, cx.host);
                    }
                    Err(e) => cx.say(format!("Download failed: {e}")),
                }
            }
        }
        // Autoplay next related video when current stream finishes cleanly
        if self.conf.autoplay && !self.autoplayed {
            let st = player::status();
            if !st.active && st.ended && st.video_id == self.item.id {
                if let Some(next) = self.details.as_ref().and_then(|d| d.related.first()).cloned() {
                    self.autoplayed = true;
                    cx.say(format!("Up next: {}", next.title));
                    return Nav::Replace(Box::new(Watch::new_autoplay(next, self.conf.clone(), self.relay_ok, self.relay_media, self.last_mode)));
                }
            }
        }
        Nav::Stay
    }

    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        self.sync_menu();
        let st = player::status();
        let playing_this = st.active && st.video_id == self.item.id;

        if self.fullscreen && playing_this {
            g.fill(0, 0, W, BODY_H, 0x000000);
            if let Some(fr) = &self.cur_frame {
                blit_scaled_center(g, fr, 0, 0, W, BODY_H);
            } else if let Some(p) = &self.poster {
                let ox = (W - p.w as i32) / 2;
                let oy = (BODY_H - p.h as i32) / 2;
                g.blit(ox, oy, p.w as i32, p.h as i32, &p.px, p.w as usize);
            }
            if Instant::now() < self.hud_until || st.paused || st.buffering {
                g.fill_a(0, BODY_H - 28, W, 28, 0x000000, 180);
                let state = if st.buffering { "Buffering..." } else if st.paused { "Paused" } else { "Playing" };
                g.tx(&M11, 8, BODY_H - 10, &format!("{state}  {} / {}", dur(st.pos_ms / 1000), dur(st.dur_s as u64)), 0xffffff);
                g.tx_right(&R11, W - 8, BODY_H - 10, "0: exit", 0xcccccc);
            }
            return;
        }

        // 16:9 cinema stage (240 x 135)
        g.fill(0, 0, W, STAGE_H, 0x0a0c10);
        if playing_this && st.mode == PlayMode::Video {
            if let Some(fr) = &self.cur_frame {
                blit_scaled_center(g, fr, 0, 0, W, STAGE_H);
            } else if let Some(p) = &self.poster {
                let ox = (W - p.w as i32) / 2;
                let oy = (STAGE_H - p.h as i32) / 2;
                g.blit(ox, oy, p.w as i32, p.h as i32, &p.px, p.w as usize);
            }
        } else if let Some(p) = &self.poster {
            let ox = (W - p.w as i32) / 2;
            let oy = (STAGE_H - p.h as i32) / 2;
            g.blit(ox, oy, p.w as i32, p.h as i32, &p.px, p.w as usize);
        } else {
            g.icon((W - 20) / 2, (STAGE_H - 20) / 2, &ICON20_PLAY, t.accent);
        }

        // Overlay badge on stage
        if playing_this {
            g.fill_a(0, STAGE_H - 22, W, 22, 0x000000, 185);
            let pos_s = st.pos_ms / 1000;
            let total_s = st.dur_s.max(self.item.duration_s) as u64;
            let bar_w = W - 16;
            g.fill(8, STAGE_H - 18, bar_w, 3, 0x333842);
            if total_s > 0 {
                let fill = (bar_w as u64 * pos_s.min(total_s) / total_s) as i32;
                g.fill(8, STAGE_H - 18, fill, 3, t.accent);
            }
            let badge = if st.buffering {
                format!("Buffering ({} KB)...", st.kb_recv)
            } else if st.paused {
                "Paused".into()
            } else if st.mode == PlayMode::Video {
                format!("VIDEO {} · {} KB", st.quality.to_uppercase(), st.kb_recv)
            } else {
                format!("AUDIO {} · {} KB", st.quality.to_uppercase(), st.kb_recv)
            };
            g.tx(&R11, 8, STAGE_H - 4, &badge, 0xffffff);
            let time_s = if total_s > 0 { format!("{}/{}", dur(pos_s), dur(total_s)) } else { dur(pos_s) };
            g.tx_right(&R11, W - 8, STAGE_H - 4, &time_s, 0xdddddd);
        } else if let Some(err) = &st.error {
            if st.video_id == self.item.id {
                g.fill_a(0, STAGE_H - 22, W, 22, 0x300000, 210);
                g.tx_fit(&R11, 8, STAGE_H - 6, err, W - 16, t.danger);
            }
        }

        // Metadata section
        let mut y = STAGE_H + 14;
        let lines = super::browser::layout::wrap_px(&SB13, &self.item.title, W - 16);
        for l in lines.iter().take(2) {
            g.tx_fit_dir(&SB13, 8, y, l, W - 16, t.ink);
            y += 16;
        }
        let meta = if self.item.views.is_empty() {
            self.item.channel.clone()
        } else {
            format!("{} · {}", self.item.channel, self.item.views)
        };
        g.tx_fit(&R11, 8, y, &meta, W - 16, t.dim);
        y += 14;

        // Download progress bar if active
        if let Some(dl) = &self.dl_job {
            let kb = dl.kb.load(Ordering::Relaxed);
            g.tx(&M11, 8, y + 4, &format!("Downloading MP3... {kb} KB"), t.accent);
            y += 18;
        }

        // Quick action pills when idle, or transport hint when playing
        if playing_this {
            g.tx_center(&R11, W / 2, BODY_H - 26, "OK: Play/Pause · ◄/►: ±15s · ▲/▼: Vol", t.dim);
            g.tx_center(&R11, W / 2, BODY_H - 12, "0: Fullscreen · Back keeps Audio playing", t.dim);
        } else {
            let pills = ["Watch", "Audio", if self.saved { "Saved" } else { "Save" }, "MP3"];
            let pw = (W - 2 * GUTTER - 12) / 4;
            let py = (BODY_H - 36).max(y + 4);
            for (i, lbl) in pills.iter().enumerate() {
                let x = GUTTER + i as i32 * (pw + 4);
                let sel = self.action_sel == i;
                ui::button(g, x, py, pw, 22, 7, if sel { t.accent } else { t.panel }, lbl, if sel { t.on_accent } else { t.ink });
            }
            let hint = if self.relay_ok {
                "Watch: video+audio · Audio: 2-3 KB/s EDGE"
            } else {
                "Relay offline: configure in Options -> Relay"
            };
            g.tx_center(&R11, W / 2, BODY_H - 4, hint, t.dim);
        }

        // Modals
        if !matches!(self.modal, WatchModal::None) {
            let menu_items = if matches!(self.modal, WatchModal::Menu(..)) { self.menu_items() } else { Vec::new() };
            ui::scrim(g, t);
            match &mut self.modal {
                WatchModal::None => {}
                WatchModal::Menu(l, _) => {
                    ui::raised(g, t, 10, 14, W - 20, BODY_H - 28);
                    g.tx(&M11, 20, 32, "Video options", t.dim);
                    l.draw(g, t, 14, 38, W - 28, BODY_H - 58, ROW + 8, |g, i, y, sel| {
                        let Some(item) = menu_items.get(i) else { return };
                        g.tx_fit(&M11, 22, y + 14, &item.1, W - 48, if sel { t.accent } else { t.ink });
                    });
                }
                WatchModal::Desc { lines, top } => {
                    ui::raised(g, t, 8, 12, W - 16, BODY_H - 24);
                    g.tx(&M11, 18, 30, "Description", t.accent);
                    let rows = ((BODY_H - 44) / 14).max(1) as usize;
                    for (i, l) in lines.iter().skip(*top).take(rows).enumerate() {
                        g.tx_fit_dir(&R11, 18, 46 + i as i32 * 14, l, W - 36, t.ink);
                    }
                }
                WatchModal::Related(l) => {
                    let rel = self.details.as_ref().map(|d| d.related.clone()).unwrap_or_default();
                    ui::raised(g, t, 8, 12, W - 16, BODY_H - 24);
                    g.tx(&M11, 18, 30, "Up Next", t.accent);
                    l.draw(g, t, 12, 36, W - 24, BODY_H - 56, 30, |g, i, y, sel| {
                        let Some(r) = rel.get(i) else { return };
                        g.tx_fit_dir(&M11, 18, y + 12, &r.title, W - 40, if sel { t.accent } else { t.ink });
                        g.tx_fit(&R11, 18, y + 25, &format!("{} · {}", r.channel, r.duration), W - 40, t.dim);
                    });
                }
            }
        }
    }
}

/// Fast nearest-neighbour RGB565 aspect-preserving blit into box `(bx, by, bw, bh)`.
fn blit_scaled_center(g: &mut Canvas, fr: &VideoFrame, bx: i32, by: i32, bw: i32, bh: i32) {
    if fr.w == 0 || fr.h == 0 || fr.px.len() < (fr.w * fr.h) as usize {
        return;
    }
    if fr.w as i32 == bw && fr.h as i32 == bh {
        g.blit(bx, by, bw, bh, &fr.px, fr.w as usize);
        return;
    }
    // Preserve aspect ratio
    let scale_w = bw as u64 * fr.h as u64;
    let scale_h = bh as u64 * fr.w as u64;
    let (dw, dh) = if scale_w <= scale_h {
        (bw, ((bw as u64 * fr.h as u64) / fr.w as u64).max(1) as i32)
    } else {
        (((bh as u64 * fr.w as u64) / fr.h as u64).max(1) as i32, bh)
    };
    let ox = bx + (bw - dw) / 2;
    let oy = by + (bh - dh) / 2;
    let mut row = vec![0u16; dw as usize];
    for y in 0..dh {
        let sy = (y as u64 * fr.h as u64 / dh as u64).min(fr.h as u64 - 1) as usize;
        let src_row = &fr.px[sy * fr.w as usize..(sy + 1) * fr.w as usize];
        for x in 0..dw {
            let sx = (x as u64 * fr.w as u64 / dw as u64).min(fr.w as u64 - 1) as usize;
            row[x as usize] = src_row[sx];
        }
        g.blit(ox, oy + y, dw, 1, &row, dw as usize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(n: usize, sel: usize) -> List {
        let mut l = List::new();
        l.n = n;
        l.sel = sel;
        l
    }

    #[test]
    fn menu_shrinks_without_dangling_index() {
        let mut last = vec!["a", "b", "c", "full", "stop"];
        let mut l = list(5, 4); // "stop" selected
        resync_menu(&mut l, &mut last, &["a", "b", "c"]);
        assert_eq!((l.n, l.sel), (3, 2));
        assert_eq!(last, ["a", "b", "c"]);
    }

    #[test]
    fn menu_selection_follows_its_item() {
        let mut last = vec!["search", "topics"];
        let mut l = list(2, 1); // "topics"
        resync_menu(&mut l, &mut last, &["now", "search", "topics", "stop"]);
        assert_eq!((l.n, l.sel), (4, 2));
        // unchanged set: nothing moves
        resync_menu(&mut l, &mut last, &["now", "search", "topics", "stop"]);
        assert_eq!(l.sel, 2);
        // the selected item vanished: clamped
        resync_menu(&mut l, &mut last, &["search"]);
        assert_eq!((l.n, l.sel), (1, 0));
    }

    #[test]
    fn poll_maps_disconnect_to_error() {
        let (tx, rx) = channel::<u8>();
        assert!(poll(&rx).is_none());
        tx.send(7).unwrap();
        assert_eq!(poll(&rx), Some(Ok(7)));
        drop(tx);
        assert!(matches!(poll(&rx), Some(Err(_))));
    }
}
