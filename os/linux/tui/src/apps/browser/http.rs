//! Browser HTTP session helpers: in-memory cookie jar, smart URL/search bar,
//! form URL encoding, YouTube URL detection, and verified HTTPS/gzip fetching
//! over `crate::net`.

use crate::net::{self, HttpResp};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

/// Mobile-friendly User-Agent so sites serve compact responsive / mobile HTML
/// instead of massive desktop JS bundles.
pub const BROWSER_UA: &str = "Mozilla/5.0 (Linux; Mobile; WeaverOS/1.0) AppleWebKit/537.36 (KHTML, like Gecko) Mobile Safari/537.36";

/// Default search engine (lightweight pure-HTML DuckDuckGo Lite).
pub const SEARCH_URL: &str = "https://lite.duckduckgo.com/lite/?q=";

/// Max HTML/text response kept in RAM (512 KB, plenty for mobile web on 42 MB RAM).
pub const MAX_PAGE_BYTES: usize = 512 * 1024;
/// Max single inline image download (1 MB).
pub const MAX_IMG_BYTES: usize = 1024 * 1024;

#[derive(Clone, Debug)]
struct Cookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    secure: bool,
}

/// Session cookie jar shared across tabs. Bounded to 128 cookies so memory stays small.
#[derive(Default, Clone)]
pub struct CookieJar {
    inner: Arc<Mutex<Vec<Cookie>>>,
}

impl CookieJar {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.inner.lock().map_or(0, |v| v.len())
    }

    /// Store `Set-Cookie` headers returned from `url`.
    pub fn store(&self, url: &str, set_cookies: &[String]) {
        let Some((req_host, req_path, _)) = split_url(url) else { return };
        let Ok(mut jar) = self.inner.lock() else { return };
        for raw in set_cookies {
            let mut parts = raw.split(';');
            let Some(nv) = parts.next() else { continue };
            let Some((name, val)) = nv.split_once('=') else { continue };
            let (name, val) = (name.trim(), val.trim());
            if name.is_empty() {
                continue;
            }
            let mut domain = req_host.to_ascii_lowercase();
            let mut path = default_cookie_path(&req_path);
            let mut secure = false;
            let mut expired = false;
            for attr in parts {
                let attr = attr.trim();
                if attr.eq_ignore_ascii_case("secure") {
                    secure = true;
                } else if let Some((k, v)) = attr.split_once('=') {
                    let (k, v) = (k.trim().to_ascii_lowercase(), v.trim());
                    match k.as_str() {
                        "domain" => {
                            let d = v.trim_start_matches('.').to_ascii_lowercase();
                            if !d.is_empty() && domain_matches(&req_host, &d) {
                                domain = d;
                            }
                        }
                        "path" if v.starts_with('/') => path = v.to_string(),
                        "max-age" if v.parse::<i64>().is_ok_and(|n| n <= 0) => expired = true,
                        _ => {}
                    }
                }
            }
            jar.retain(|c| !(c.name == name && c.domain == domain && c.path == path));
            if !expired {
                if jar.len() >= 128 {
                    jar.remove(0);
                }
                jar.push(Cookie { name: name.into(), value: val.into(), domain, path, secure });
            }
        }
    }

    /// Build the `Cookie` header value for `url`, if any cookies apply.
    pub fn header_for(&self, url: &str) -> Option<String> {
        let (host, path, is_https) = split_url(url)?;
        let jar = self.inner.lock().ok()?;
        let mut pairs = Vec::new();
        for c in jar.iter() {
            if c.secure && !is_https {
                continue;
            }
            if domain_matches(&host, &c.domain) && path_matches(&path, &c.path) {
                pairs.push(format!("{}={}", c.name, c.value));
            }
        }
        if pairs.is_empty() { None } else { Some(pairs.join("; ")) }
    }

    pub fn clear(&self) {
        if let Ok(mut jar) = self.inner.lock() {
            jar.clear();
        }
    }
}

fn split_url(url: &str) -> Option<(String, String, bool)> {
    let url = url.split('#').next().unwrap_or(url);
    let (https, rest) = if let Some(r) = url.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("http://") {
        (false, r)
    } else {
        return None;
    };
    let (hp, pq) = match rest.find(['/', '?']) {
        Some(i) if rest.as_bytes()[i] == b'/' => (&rest[..i], &rest[i..]),
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    let host = hp.split(':').next().unwrap_or(hp).to_ascii_lowercase();
    let path = pq.split('?').next().unwrap_or("/");
    let path = if path.starts_with('/') { path.to_string() } else { format!("/{path}") };
    Some((host, path, https))
}

fn default_cookie_path(req_path: &str) -> String {
    match req_path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => req_path[..i].to_string(),
    }
}

fn domain_matches(host: &str, domain: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let d = domain.to_ascii_lowercase();
    h == d || (h.len() > d.len() && h.ends_with(&d) && h.as_bytes()[h.len() - d.len() - 1] == b'.')
}

fn path_matches(req_path: &str, cookie_path: &str) -> bool {
    if cookie_path == "/" {
        return true;
    }
    req_path == cookie_path
        || (req_path.starts_with(cookie_path)
            && (cookie_path.ends_with('/') || req_path.as_bytes().get(cookie_path.len()) == Some(&b'/')))
}

/// Turn user address-bar input into a URL:
/// - explicit `http://` or `https://` -> as-is
/// - looks like a domain/IP/localhost -> `https://...`
/// - anything else (search terms, spaces, single word without dot) -> DuckDuckGo Lite search
pub fn smart_url(input: &str) -> String {
    let s = input.trim();
    if s.is_empty() {
        return String::new();
    }
    if s.starts_with("http://") || s.starts_with("https://") {
        return s.to_string();
    }
    if !s.contains(char::is_whitespace) {
        let host_part = s.split(['/', '?', '#']).next().unwrap_or(s);
        let host_only = host_part.split(':').next().unwrap_or(host_part);
        let is_local = host_only.eq_ignore_ascii_case("localhost") || host_only.starts_with("127.") || host_only.starts_with("192.168.") || host_only.starts_with("10.");
        if is_local {
            return format!("http://{s}");
        }
        if host_only.contains('.') && !host_only.starts_with('.') && !host_only.ends_with('.') {
            return format!("https://{s}");
        }
    }
    format!("{SEARCH_URL}{}", net::url_encode(s))
}

/// Backwards-compatible alias for fixing bare URLs.
pub fn fix_url(s: &str) -> String {
    smart_url(s)
}

/// Encode form `(name, value)` pairs as `application/x-www-form-urlencoded`.
pub fn encode_form(fields: &[(String, String)]) -> String {
    fields
        .iter()
        .filter(|(k, _)| !k.is_empty())
        .map(|(k, v)| format!("{}={}", net::url_encode(k), net::url_encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

/// Fetch a web page or form submission with verified HTTPS, gzip, cookies, and cancel support.
/// If a bare `https://` URL fails to connect on TLS and `allow_http_fallback` is true, tries `http://`.
pub fn fetch_page(
    method: &str,
    url: &str,
    body: &[u8],
    content_type: Option<&str>,
    referer: Option<&str>,
    jar: &CookieJar,
    max_bytes: usize,
    cancel: Option<&AtomicBool>,
) -> Result<HttpResp, String> {
    let mut hdrs: Vec<(&str, String)> = vec![
        ("User-Agent", BROWSER_UA.into()),
        ("Accept", "text/html,application/xhtml+xml,text/plain,image/jpeg,image/png,image/gif,*/*;q=0.8".into()),
        ("Accept-Language", "en-US,en;q=0.9,ar;q=0.8".into()),
    ];
    if let Some(ct) = content_type {
        hdrs.push(("Content-Type", ct.into()));
    }
    if let Some(r) = referer {
        hdrs.push(("Referer", r.into()));
    }
    if let Some(c) = jar.header_for(url) {
        hdrs.push(("Cookie", c));
    }
    let resp = net::fetch_url(method, url, &hdrs, body, max_bytes, cancel)?;
    if !resp.set_cookies.is_empty() {
        jar.store(&resp.final_url, &resp.set_cookies);
    }
    Ok(resp)
}

/// Extract a YouTube 11-character video ID from common YouTube URLs.
pub fn extract_youtube_id(url: &str) -> Option<String> {
    let url = url.trim();
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?;
    let (host, path_q) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let cand = if host == "youtu.be" || host == "www.youtu.be" {
        path_q.split(['?', '#', '/']).next()?
    } else if host.ends_with("youtube.com") || host.ends_with("youtube-nocookie.com") {
        if let Some(r) = path_q.strip_prefix("shorts/").or_else(|| path_q.strip_prefix("embed/")).or_else(|| path_q.strip_prefix("live/")) {
            r.split(['?', '#', '/']).next()?
        } else if let Some((_, q)) = path_q.split_once('?') {
            q.split('&')
                .find_map(|p| p.strip_prefix("v="))?
                .split('#')
                .next()?
        } else {
            return None;
        }
    } else {
        return None;
    };
    if cand.len() == 11 && cand.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_') {
        Some(cand.to_string())
    } else {
        None
    }
}

/// Short display host for top chrome bar.
pub fn host_of(url: &str) -> &str {
    let r = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    r.split(['/', '?']).next().unwrap_or(r)
}

/// Compact host + path preview for focused links (fits 240 px footer bar).
pub fn link_preview(url: &str) -> String {
    let r = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    let r = r.strip_prefix("www.").unwrap_or(r);
    r.trim_end_matches('/').to_string()
}

/// True if this response should be saved to `/sdcard/Downloads/` rather than
/// displayed as a web page.
pub fn is_downloadable(url: &str, content_type: &str) -> bool {
    let ct = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    if matches!(
        ct.as_str(),
        "application/octet-stream"
            | "application/pdf"
            | "application/zip"
            | "application/x-zip-compressed"
            | "application/gzip"
            | "application/wasm"
            | "application/epub+zip"
    ) || ct.starts_with("audio/")
        || ct.starts_with("video/")
    {
        return true;
    }
    if ct.contains("html") || ct.starts_with("text/") || ct.starts_with("image/") || ct.contains("json") || ct.contains("xml") {
        return false;
    }
    let path = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
    [".mp3", ".wav", ".ogg", ".flac", ".m4a", ".zip", ".gz", ".tar", ".pdf", ".epub", ".wasm", ".bin"]
        .iter()
        .any(|ext| path.ends_with(ext))
}

/// Safe filename derived from a download URL and Content-Type.
pub fn download_name(url: &str, content_type: &str) -> String {
    let path = url.split(['?', '#']).next().unwrap_or("");
    let raw = path.rsplit('/').next().unwrap_or("").trim();
    let safe: String = raw
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_') { c } else { '_' })
        .take(48)
        .collect();
    let safe = safe.trim_matches('.');
    if !safe.is_empty() && safe.contains('.') {
        return safe.to_string();
    }
    let ct = content_type.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    let ext = match ct.as_str() {
        "audio/mpeg" => "mp3",
        "audio/wav" | "audio/x-wav" => "wav",
        "audio/ogg" => "ogg",
        "application/pdf" => "pdf",
        "application/zip" | "application/x-zip-compressed" => "zip",
        "application/epub+zip" => "epub",
        "application/wasm" => "wasm",
        _ => "bin",
    };
    let stem = if safe.is_empty() { "download" } else { safe };
    format!("{stem}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smart_url_distinguishes_urls_and_searches() {
        assert_eq!(smart_url("https://example.com"), "https://example.com");
        assert_eq!(smart_url("http://example.com/a"), "http://example.com/a");
        assert_eq!(smart_url("wikipedia.org"), "https://wikipedia.org");
        assert_eq!(smart_url("127.0.0.1:8790/health"), "http://127.0.0.1:8790/health");
        assert_eq!(smart_url("cairo weather"), "https://lite.duckduckgo.com/lite/?q=cairo+weather");
        assert_eq!(smart_url("rust"), "https://lite.duckduckgo.com/lite/?q=rust");
    }

    #[test]
    fn cookie_jar_scoping_and_updates() {
        let jar = CookieJar::new();
        jar.store(
            "https://sub.example.com/app/login",
            &[
                "sid=abc123; Path=/; Secure".into(),
                "prefs=dark; Domain=.example.com; Path=/".into(),
                "scoped=1; Path=/app".into(),
            ],
        );
        let h_https = jar.header_for("https://sub.example.com/app/home").unwrap();
        assert!(h_https.contains("sid=abc123"));
        assert!(h_https.contains("prefs=dark"));
        assert!(h_https.contains("scoped=1"));
        // HTTP must not send Secure cookie
        let h_http = jar.header_for("http://sub.example.com/app/home").unwrap();
        assert!(!h_http.contains("sid=abc123"));
        assert!(h_http.contains("prefs=dark"));
        // Sibling domain gets domain cookie only
        let h_other = jar.header_for("https://other.example.com/").unwrap();
        assert_eq!(h_other, "prefs=dark");
        // Different site gets nothing
        assert!(jar.header_for("https://evil.com/").is_none());
        // Max-Age=0 deletes cookie
        jar.store("https://sub.example.com/app/logout", &["sid=; Path=/; Max-Age=0".into()]);
        assert!(!jar.header_for("https://sub.example.com/app/home").unwrap().contains("sid="));
    }

    #[test]
    fn youtube_id_detection() {
        assert_eq!(extract_youtube_id("https://www.youtube.com/watch?v=dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(extract_youtube_id("https://youtu.be/dQw4w9WgXcQ?t=10").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(extract_youtube_id("https://m.youtube.com/shorts/dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(extract_youtube_id("https://example.com/watch?v=dQw4w9WgXcQ"), None);
    }

    #[test]
    fn downloadable_detection_and_safe_names() {
        assert!(is_downloadable("https://example.com/song.mp3", "audio/mpeg"));
        assert!(is_downloadable("https://example.com/file?id=1", "application/pdf"));
        assert!(is_downloadable("https://example.com/app.wasm", ""));
        assert!(!is_downloadable("https://example.com/index.html", "text/html; charset=utf-8"));
        assert!(!is_downloadable("https://example.com/pic.jpg", "image/jpeg"));
        assert_eq!(download_name("https://example.com/a/b/my track.mp3?x=1", "audio/mpeg"), "my_track.mp3");
        assert_eq!(download_name("https://example.com/dl?id=9", "application/pdf"), "dl.pdf");
    }
}
