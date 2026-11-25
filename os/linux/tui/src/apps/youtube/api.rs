//! YouTube API client: works standalone via YouTube's direct InnerTube JSON API
//! (search, trending, video details, related videos, JPEG thumbnails) AND
//! transparently accelerates through `yt-relay` (`http://127.0.0.1:8790` over
//! the phone's SSH tunnel, configurable in `<data>/youtube.conf`) for ultra-low
//! EDGE bandwidth search, tiny 1.5 KB thumbnails, and live MP3 / WYT1 video+audio
//! transcoding.

use crate::net;
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::AtomicBool;

pub const DEFAULT_RELAY: &str = "http://127.0.0.1:8790";
const INNERTUBE_SEARCH: &str = "https://www.youtube.com/youtubei/v1/search?prettyPrint=false";
const INNERTUBE_NEXT: &str = "https://www.youtube.com/youtubei/v1/next?prettyPrint=false";
/// Cap for direct InnerTube replies. They are parsed into a `serde_json::Value`
/// (about 2-4x the text) on a phone with ~6 MB free, so keep this small; a reply
/// that hits it is reported as an error rather than parsed half-way. (The
/// nested renderer tree is searched recursively, so typed structs would not
/// shrink the parse; the lower cap is what bounds memory.)
const INNERTUBE_CAP: usize = 384 * 1024;
const TOO_BIG: &str = "YouTube reply too large for this phone (use the relay)";
const INNERTUBE_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Quality {
    Auto,
    Edge,
    Wifi,
}

impl Quality {
    pub fn as_str(self) -> &'static str {
        match self {
            Quality::Auto => "auto",
            Quality::Edge => "edge",
            Quality::Wifi => "wifi",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Quality::Auto => "Auto",
            Quality::Edge => "EDGE (low data)",
            Quality::Wifi => "Wi-Fi (HQ)",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "edge" => Quality::Edge,
            "wifi" => Quality::Wifi,
            _ => Quality::Auto,
        }
    }
    /// Pick `"edge"` or `"wifi"` for relay requests based on the active network route.
    pub fn effective(self, host: bool) -> &'static str {
        match self {
            Quality::Edge => "edge",
            Quality::Wifi => "wifi",
            Quality::Auto => {
                if host {
                    return "wifi";
                }
                match net::link() {
                    Some(l) if l.starts_with("wlan") || l.starts_with("usb") => "wifi",
                    _ => "edge",
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Conf {
    pub relay: String,
    pub quality: Quality,
    pub autoplay: bool,
}

impl Default for Conf {
    fn default() -> Self {
        Conf { relay: DEFAULT_RELAY.into(), quality: Quality::Auto, autoplay: true }
    }
}

impl Conf {
    pub fn load(data: &Path) -> Self {
        let mut c = Conf::default();
        let text = crate::apps::read_state_file(&data.join("youtube.conf")).unwrap_or_default();
        for (k, v) in crate::conf::pairs(&text) {
            match k {
                "relay" => c.relay = v.trim().trim_end_matches('/').to_string(),
                "quality" => c.quality = Quality::parse(&v),
                "autoplay" => c.autoplay = matches!(v.trim(), "1" | "true" | "on" | "yes"),
                _ => {}
            }
        }
        c
    }
    pub fn save(&self, data: &Path) {
        let s = format!(
            "relay={}\nquality={}\nautoplay={}\n",
            self.relay.trim().trim_end_matches('/'),
            self.quality.as_str(),
            if self.autoplay { "true" } else { "false" }
        );
        let _ = crate::cardq::put(data.join("youtube.conf"), s, crate::cardq::When::Now);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct VideoItem {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: String,
    pub duration_s: u32,
    pub views: String,
    pub published: String,
}

#[derive(Clone, Debug, Default)]
pub struct VideoDetails {
    pub id: String,
    pub title: String,
    pub channel: String,
    pub duration: String,
    pub duration_s: u32,
    pub views: String,
    pub description: String,
    pub related: Vec<VideoItem>,
}

/// Check if the configured `yt-relay` is reachable (returns `(reachable, has_media_tools)`).
pub fn check_relay(relay: &str, cancel: Option<&AtomicBool>) -> (bool, bool) {
    if relay.is_empty() {
        return (false, false);
    }
    let url = format!("{}/health", relay.trim_end_matches('/'));
    let Ok(r) = net::fetch_url("GET", &url, &[], &[], 8192, cancel) else { return (false, false) };
    if r.code != 200 {
        return (false, false);
    }
    if let Ok(v) = serde_json::from_slice::<Value>(&r.body) {
        let ok = v.get("ok").and_then(Value::as_bool).unwrap_or(false);
        let media = v.get("yt_dlp").and_then(Value::as_bool).unwrap_or(false) && v.get("ffmpeg").and_then(Value::as_bool).unwrap_or(false);
        (ok, media)
    } else {
        (false, false)
    }
}

/// Thumbnail URL: prefers tiny relay-resized JPEG when relay is available (saves 90% EDGE data).
pub fn thumb_url(relay: &str, relay_ok: bool, id: &str, w: u32, h: u32) -> String {
    if relay_ok && !relay.is_empty() {
        format!("{}/thumb?id={}&w={w}&h={h}", relay.trim_end_matches('/'), net::url_encode(id))
    } else {
        format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg")
    }
}

/// Search YouTube videos: tries compact relay `/search` first (much smaller over EDGE),
/// then falls back seamlessly to direct YouTube InnerTube API.
pub fn search(relay: &str, query: &str, cancel: Option<&AtomicBool>) -> Result<(Vec<VideoItem>, bool), String> {
    if !relay.is_empty() {
        let url = format!("{}/search?q={}&n=15", relay.trim_end_matches('/'), net::url_encode(query));
        if let Ok(r) = net::fetch_url("GET", &url, &[], &[], 128 * 1024, cancel) {
            if r.code == 200 {
                if let Ok(items) = parse_relay_list(&r.body) {
                    if !items.is_empty() {
                        return Ok((items, true));
                    }
                }
            }
        }
    }
    let items = search_direct(query, cancel)?;
    Ok((items, false))
}

/// Load a video's full details + related videos (tries relay `/info`, falls back to direct InnerTube `/next`).
pub fn details(relay: &str, id: &str, cancel: Option<&AtomicBool>) -> Result<(VideoDetails, bool), String> {
    if !relay.is_empty() {
        let url = format!("{}/info?id={}", relay.trim_end_matches('/'), net::url_encode(id));
        if let Ok(r) = net::fetch_url("GET", &url, &[], &[], 128 * 1024, cancel) {
            if r.code == 200 {
                if let Ok(d) = parse_relay_details(id, &r.body) {
                    if !d.title.is_empty() {
                        return Ok((d, true));
                    }
                }
            }
        }
    }
    let d = details_direct(id, cancel)?;
    Ok((d, false))
}

/// Only one details fetch may hold memory at a time: hopping through related
/// videos spawns one per screen, and each can buffer/parse hundreds of KB.
static DETAILS_GATE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// `details()` for a background job: waits for any earlier details fetch to
/// finish (cancelled ones stop within ~1 s), and skips the work if cancelled
/// while waiting.
pub fn details_serialized(relay: &str, id: &str, cancel: &AtomicBool) -> Result<(VideoDetails, bool), String> {
    let _g = DETAILS_GATE.lock().unwrap_or_else(|e| e.into_inner());
    if cancel.load(std::sync::atomic::Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    details(relay, id, Some(cancel))
}

/// Direct YouTube InnerTube `/youtubei/v1/search`.
pub fn search_direct(query: &str, cancel: Option<&AtomicBool>) -> Result<Vec<VideoItem>, String> {
    let payload = format!(
        r#"{{"context":{{"client":{{"clientName":"WEB","clientVersion":"2.20240718.01.00","hl":"en","gl":"US"}}}},"query":{}}}"#,
        net::json_q(query)
    );
    let hdrs = [
        ("Content-Type", "application/json".into()),
        ("User-Agent", INNERTUBE_UA.into()),
        ("Origin", "https://www.youtube.com".into()),
        ("Referer", "https://www.youtube.com/".into()),
    ];
    let resp = net::fetch_url("POST", INNERTUBE_SEARCH, &hdrs, payload.as_bytes(), INNERTUBE_CAP, cancel)?;
    if resp.code >= 400 {
        return Err(format!("YouTube HTTP {}", resp.code));
    }
    if resp.truncated {
        return Err(TOO_BIG.into());
    }
    let v: Value = serde_json::from_slice(&resp.body).map_err(|e| format!("bad YouTube JSON: {e}"))?;
    let mut out = Vec::new();
    collect_renderers(&v, &mut out);
    Ok(out)
}

/// Direct YouTube InnerTube `/youtubei/v1/next` (title, channel, views, description, related videos).
pub fn details_direct(id: &str, cancel: Option<&AtomicBool>) -> Result<VideoDetails, String> {
    let payload = format!(
        r#"{{"context":{{"client":{{"clientName":"WEB","clientVersion":"2.20240718.01.00","hl":"en","gl":"US"}}}},"videoId":{}}}"#,
        net::json_q(id)
    );
    let hdrs = [
        ("Content-Type", "application/json".into()),
        ("User-Agent", INNERTUBE_UA.into()),
        ("Origin", "https://www.youtube.com".into()),
        ("Referer", format!("https://www.youtube.com/watch?v={id}")),
    ];
    let resp = net::fetch_url("POST", INNERTUBE_NEXT, &hdrs, payload.as_bytes(), INNERTUBE_CAP, cancel)?;
    if resp.code >= 400 {
        return Err(format!("YouTube HTTP {}", resp.code));
    }
    if resp.truncated {
        return Err(TOO_BIG.into());
    }
    let v: Value = serde_json::from_slice(&resp.body).map_err(|e| format!("bad YouTube JSON: {e}"))?;
    Ok(parse_innertube_next(id, &v))
}

fn text_of(v: &Value) -> String {
    if let Some(s) = v.as_str() {
        return s.to_string();
    }
    if let Some(s) = v.get("simpleText").and_then(Value::as_str) {
        return s.to_string();
    }
    if let Some(runs) = v.get("runs").and_then(Value::as_array) {
        let mut s = String::new();
        for r in runs {
            if let Some(t) = r.get("text").and_then(Value::as_str) {
                s.push_str(t);
            }
        }
        return s;
    }
    if let Some(s) = v.get("content").and_then(Value::as_str) {
        return s.to_string();
    }
    String::new()
}

/// A YouTube video id: exactly 11 chars of `[A-Za-z0-9_-]`. Ids from the network
/// end up in file names (`.{id}.mp3.part`), so nothing else may pass.
pub fn valid_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Parse duration strings like "4:12" or "1:02:33" into seconds.
pub fn parse_duration_s(s: &str) -> u32 {
    let mut total = 0u32;
    let mut parts = 0;
    for p in s.trim().split(':') {
        let Ok(n) = p.parse::<u32>() else { return 0 };
        total = total.saturating_mul(60).saturating_add(n);
        parts += 1;
    }
    if parts >= 2 { total } else { 0 }
}

fn parse_renderer(obj: &Value) -> Option<VideoItem> {
    let id = obj.get("videoId")?.as_str()?.to_string();
    if !valid_id(&id) {
        return None;
    }
    let title = obj.get("title").map(text_of).unwrap_or_default();
    if title.is_empty() {
        return None;
    }
    let channel = obj
        .get("ownerText")
        .or_else(|| obj.get("shortBylineText"))
        .or_else(|| obj.get("longBylineText"))
        .map(text_of)
        .unwrap_or_default();
    let duration = obj.get("lengthText").map(text_of).unwrap_or_default();
    let duration_s = parse_duration_s(&duration);
    let views = obj
        .get("shortViewCountText")
        .or_else(|| obj.get("viewCountText"))
        .map(text_of)
        .unwrap_or_default();
    let published = obj.get("publishedTimeText").map(text_of).unwrap_or_default();
    Some(VideoItem { id, title, channel, duration, duration_s, views, published })
}

/// Recursively collect `videoRenderer` and `compactVideoRenderer` items from an InnerTube tree.
pub fn collect_renderers(v: &Value, out: &mut Vec<VideoItem>) {
    if out.len() >= 25 {
        return;
    }
    match v {
        Value::Object(map) => {
            for key in ["videoRenderer", "compactVideoRenderer"] {
                if let Some(vr) = map.get(key) {
                    if let Some(item) = parse_renderer(vr) {
                        if !out.iter().any(|x| x.id == item.id) {
                            out.push(item);
                        }
                    }
                }
            }
            for val in map.values() {
                collect_renderers(val, out);
            }
        }
        Value::Array(arr) => {
            for val in arr {
                collect_renderers(val, out);
            }
        }
        _ => {}
    }
}

pub fn parse_innertube_next(id: &str, v: &Value) -> VideoDetails {
    let mut d = VideoDetails { id: id.into(), ..Default::default() };
    find_primary_secondary(v, &mut d);
    collect_renderers(v, &mut d.related);
    d.related.retain(|x| x.id != id);
    d
}

fn find_primary_secondary(v: &Value, d: &mut VideoDetails) {
    match v {
        Value::Object(map) => {
            if let Some(p) = map.get("videoPrimaryInfoRenderer") {
                if d.title.is_empty() {
                    if let Some(t) = p.get("title") {
                        d.title = text_of(t);
                    }
                }
                if d.views.is_empty() {
                    if let Some(vc) = p.pointer("/viewCount/videoViewCountRenderer/shortViewCount").or_else(|| p.pointer("/viewCount/videoViewCountRenderer/viewCount")) {
                        d.views = text_of(vc);
                    }
                }
            }
            if let Some(s) = map.get("videoSecondaryInfoRenderer") {
                if d.channel.is_empty() {
                    if let Some(c) = s.pointer("/owner/videoOwnerRenderer/title") {
                        d.channel = text_of(c);
                    }
                }
                if d.description.is_empty() {
                    if let Some(desc) = s.get("attributedDescription").or_else(|| s.get("description")) {
                        d.description = text_of(desc);
                    }
                }
            }
            for val in map.values() {
                find_primary_secondary(val, d);
            }
        }
        Value::Array(arr) => {
            for val in arr {
                find_primary_secondary(val, d);
            }
        }
        _ => {}
    }
}

fn parse_relay_list(bytes: &[u8]) -> Result<Vec<VideoItem>, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let arr = v.get("items").and_then(Value::as_array).ok_or("no items")?;
    let mut out = Vec::new();
    for x in arr {
        let Some(id) = x.get("id").and_then(Value::as_str).filter(|i| valid_id(i)) else { continue };
        let title = x.get("title").and_then(Value::as_str).unwrap_or("").to_string();
        if title.is_empty() {
            continue;
        }
        let duration = x.get("duration").and_then(Value::as_str).unwrap_or("").to_string();
        let duration_s = x.get("duration_s").and_then(Value::as_u64).map_or_else(|| parse_duration_s(&duration), |n| n as u32);
        out.push(VideoItem {
            id: id.into(),
            title,
            channel: x.get("channel").and_then(Value::as_str).unwrap_or("").into(),
            duration,
            duration_s,
            views: x.get("views").and_then(Value::as_str).unwrap_or("").into(),
            published: x.get("published").and_then(Value::as_str).unwrap_or("").into(),
        });
    }
    Ok(out)
}

fn parse_relay_details(id: &str, bytes: &[u8]) -> Result<VideoDetails, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let mut d = VideoDetails {
        id: id.into(),
        title: v.get("title").and_then(Value::as_str).unwrap_or("").into(),
        channel: v.get("channel").and_then(Value::as_str).unwrap_or("").into(),
        duration: v.get("duration").and_then(Value::as_str).unwrap_or("").into(),
        duration_s: v.get("duration_s").and_then(Value::as_u64).unwrap_or(0) as u32,
        views: v.get("views").and_then(Value::as_str).unwrap_or("").into(),
        description: v.get("description").and_then(Value::as_str).unwrap_or("").into(),
        related: Vec::new(),
    };
    if d.duration_s == 0 {
        d.duration_s = parse_duration_s(&d.duration);
    }
    if let Some(arr) = v.get("related").and_then(Value::as_array) {
        for x in arr {
            if let (Some(rid), Some(title)) = (x.get("id").and_then(Value::as_str).filter(|i| valid_id(i)), x.get("title").and_then(Value::as_str)) {
                let dur = x.get("duration").and_then(Value::as_str).unwrap_or("").to_string();
                d.related.push(VideoItem {
                    id: rid.into(),
                    title: title.into(),
                    channel: x.get("channel").and_then(Value::as_str).unwrap_or("").into(),
                    duration_s: parse_duration_s(&dur),
                    duration: dur,
                    views: x.get("views").and_then(Value::as_str).unwrap_or("").into(),
                    published: String::new(),
                });
            }
        }
    }
    Ok(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_innertube_search_and_durations() {
        let sample = r#"{
            "contents": {
                "twoColumnSearchResultsRenderer": {
                    "primaryContents": {
                        "sectionListRenderer": {
                            "contents": [{
                                "itemSectionRenderer": {
                                    "contents": [{
                                        "videoRenderer": {
                                            "videoId": "dQw4w9WgXcQ",
                                            "title": {"runs": [{"text": "Never Gonna Give You Up"}]},
                                            "ownerText": {"runs": [{"text": "Rick Astley"}]},
                                            "lengthText": {"simpleText": "3:33"},
                                            "shortViewCountText": {"simpleText": "1.5B views"},
                                            "publishedTimeText": {"simpleText": "15 years ago"}
                                        }
                                    }]
                                }
                            }]
                        }
                    }
                }
            }
        }"#;
        let v: Value = serde_json::from_str(sample).unwrap();
        let mut out = Vec::new();
        collect_renderers(&v, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "dQw4w9WgXcQ");
        assert_eq!(out[0].title, "Never Gonna Give You Up");
        assert_eq!(out[0].channel, "Rick Astley");
        assert_eq!(out[0].duration_s, 213);
        assert_eq!(parse_duration_s("1:02:05"), 3725);
    }

    #[test]
    fn id_validation() {
        assert!(valid_id("dQw4w9WgXcQ"));
        assert!(valid_id("a-_B1234567"));
        assert!(!valid_id("short"));
        assert!(!valid_id("dQw4w9WgXcQ1"));
        assert!(!valid_id("../../etc/pa"));
        assert!(!valid_id("dQw4w9WgXc\u{e9}"));
        assert!(!valid_id("dQw4w9 gXcQ"));
    }

    #[test]
    fn relay_parsers_drop_bad_ids() {
        let j = br#"{"items":[{"id":"../../x/y/zz","title":"Bad"},{"id":"abcDEF12345","title":"Ok"}]}"#;
        let v = parse_relay_list(j).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].id, "abcDEF12345");
        let j = br#"{"title":"T","related":[{"id":"a/b","title":"Bad"},{"id":"abcDEF12345","title":"Ok"}]}"#;
        let d = parse_relay_details("dQw4w9WgXcQ", j).unwrap();
        assert_eq!(d.related.len(), 1);
    }

    #[test]
    fn parses_relay_json_compactly() {
        let j = br#"{"items":[{"id":"abcDEF12345","title":"Test Clip","channel":"Ch","duration":"12:04","views":"10K"}]}"#;
        let v = parse_relay_list(j).unwrap();
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].duration_s, 724);
    }
}
