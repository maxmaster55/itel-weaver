//! Weather & Prayer Times for WeaverOS:
//! - Live weather & 4-day forecast via Open-Meteo (free, no API key, tiny JSON, verified HTTPS)
//! - Daily Islamic prayer times via Aladhan API (Egyptian General Authority of Survey default)
//! - Offline JSON cache (`<data>/weather_cache.json`) so last forecast & prayer times stay visible offline
//! - Preset cities (Cairo, Giza, Alexandria, Mansoura, Dubai, Riyadh, Mecca, London, New York) + worldwide city search.

use super::{arrow, Field};
use crate::app::{Cx, Nav, Screen};
use crate::gfx::{assets::*, mix, Canvas, W};
use crate::input::{Ev, Key};
use crate::net;
use crate::t9::Mode;
use crate::ui::{self, List, BODY_H, GUTTER, ROW};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct City {
    pub name: String,
    pub country: String,
    pub lat: f64,
    pub lon: f64,
    pub method: u8,
}

impl City {
    fn label(&self) -> String {
        if self.country.is_empty() {
            self.name.clone()
        } else {
            format!("{}, {}", self.name, self.country)
        }
    }
}

const PRESETS: &[(&str, &str, f64, f64, u8)] = &[
    ("Cairo", "Egypt", 30.0444, 31.2357, 5),
    ("Giza", "Egypt", 30.0131, 31.2089, 5),
    ("Alexandria", "Egypt", 31.2001, 29.9187, 5),
    ("Mansoura", "Egypt", 31.0409, 31.3785, 5),
    ("Dubai", "UAE", 25.2048, 55.2708, 8),
    ("Riyadh", "Saudi", 24.7136, 46.6753, 4),
    ("Mecca", "Saudi", 21.3891, 39.8579, 4),
    ("London", "UK", 51.5072, -0.1276, 3),
    ("New York", "US", 40.7128, -74.0060, 2),
];

fn default_city() -> City {
    let (n, c, lat, lon, m) = PRESETS[0];
    City { name: n.into(), country: c.into(), lat, lon, method: m }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct DayForecast {
    pub date: String,
    pub code: u8,
    pub hi: i32,
    pub lo: i32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct WeatherData {
    pub temp_c: i32,
    pub feels_c: i32,
    pub humidity: u8,
    pub wind_kmh: i32,
    pub code: u8,
    pub days: Vec<DayForecast>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct PrayerTimes {
    pub date_label: String,
    pub fajr: String,
    pub sunrise: String,
    pub dhuhr: String,
    pub asr: String,
    pub maghrib: String,
    pub isha: String,
}

impl PrayerTimes {
    pub fn rows(&self) -> [(&'static str, &str); 6] {
        [
            ("Fajr", &self.fajr),
            ("Sunrise", &self.sunrise),
            ("Dhuhr", &self.dhuhr),
            ("Asr", &self.asr),
            ("Maghrib", &self.maghrib),
            ("Isha", &self.isha),
        ]
    }
    pub fn is_empty(&self) -> bool {
        self.fajr.is_empty() && self.dhuhr.is_empty()
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Cache {
    city: City,
    weather: Option<WeatherData>,
    prayers: Option<PrayerTimes>,
    updated_hm: String,
    /// Local date (`yyyymmdd`) the prayer times were fetched for; 0 = unknown
    /// (old cache files), which counts as stale.
    #[serde(default)]
    prayers_ymd: u32,
}

impl Default for Cache {
    fn default() -> Self {
        Cache { city: default_city(), weather: None, prayers: None, updated_hm: String::new(), prayers_ymd: 0 }
    }
}

/// Today's local date as `yyyymmdd`.
fn today_ymd() -> u32 {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    (tm.tm_year as u32 + 1900) * 10000 + (tm.tm_mon as u32 + 1) * 100 + tm.tm_mday as u32
}

/// Cached prayer times are only good for the day they were fetched for.
fn prayers_stale(fetched_ymd: u32, today: u32) -> bool {
    fetched_ymd != today
}

fn load_cache(cx: &Cx) -> Cache {
    let raw = super::read_state_file(&cx.path("weather_cache.json")).unwrap_or_default();
    serde_json::from_str(&raw).unwrap_or_default()
}

fn save_cache(cx: &Cx, c: &Cache) {
    if let Ok(s) = serde_json::to_string(c) {
        let _ = crate::cardq::put(cx.path("weather_cache.json"), s, crate::cardq::When::Now);
    }
}

// ---------------------------------------------------------------- API parsing

pub fn wmo_label(code: u8) -> &'static str {
    match code {
        0 => "Clear sky",
        1 => "Mainly clear",
        2 => "Partly cloudy",
        3 => "Overcast",
        45 | 48 => "Fog",
        51 | 53 | 55 => "Drizzle",
        56 | 57 => "Freezing drizzle",
        61 => "Light rain",
        63 => "Rain",
        65 => "Heavy rain",
        66 | 67 => "Freezing rain",
        71 | 73 | 75 | 77 => "Snow",
        80 | 81 | 82 => "Rain showers",
        85 | 86 => "Snow showers",
        95 => "Thunderstorm",
        96 | 99 => "Thunderstorm + hail",
        _ => "Cloudy",
    }
}

fn clean_hhmm(s: &str) -> String {
    let t = s.split_whitespace().next().unwrap_or(s).trim();
    // `get` (not `[..5]`): a multi-byte char inside the first 5 bytes must not panic
    if let (Some(h5), true) = (t.get(..5), t.as_bytes().get(2) == Some(&b':')) {
        h5.to_string()
    } else {
        t.to_string()
    }
}

fn parse_hhmm(s: &str) -> Option<u32> {
    let (h, m) = s.trim().split_once(':')?;
    let hh: u32 = h.parse().ok()?;
    let mm: u32 = m.get(..2).unwrap_or(m).parse().ok()?;
    if hh < 24 && mm < 60 { Some(hh * 60 + mm) } else { None }
}

/// Given current local `(hh, mm)`, returns `(index_into_rows, name, time_str, mins_left)`.
pub fn next_prayer(pt: &PrayerTimes, hh: u8, mm: u8) -> Option<(usize, &'static str, String, u32)> {
    let now = hh as u32 * 60 + mm as u32;
    let rows = pt.rows();
    for (i, (name, time)) in rows.iter().enumerate() {
        if let Some(m) = parse_hhmm(time) {
            if m > now {
                return Some((i, *name, (*time).to_string(), m - now));
            }
        }
    }
    // Past Isha: wrap to tomorrow's Fajr
    let fajr_m = parse_hhmm(rows[0].1)?;
    Some((0, rows[0].0, rows[0].1.to_string(), (24 * 60 - now) + fajr_m))
}

pub fn format_countdown(mins: u32) -> String {
    let h = mins / 60;
    let m = mins % 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else {
        format!("{m}m")
    }
}

pub fn parse_open_meteo(bytes: &[u8]) -> Result<WeatherData, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("weather json: {e}"))?;
    let cur = v.get("current").ok_or("missing current weather")?;
    let temp_c = cur.get("temperature_2m").and_then(Value::as_f64).ok_or("missing temp")?.round() as i32;
    let feels_c = cur.get("apparent_temperature").and_then(Value::as_f64).map_or(temp_c, |x| x.round() as i32);
    let humidity = cur.get("relative_humidity_2m").and_then(Value::as_f64).map_or(0, |x| x.clamp(0.0, 100.0).round() as u8);
    let wind_kmh = cur.get("wind_speed_10m").and_then(Value::as_f64).map_or(0, |x| x.round() as i32);
    let code = cur.get("weather_code").and_then(Value::as_u64).unwrap_or(0) as u8;

    let mut days = Vec::new();
    if let Some(daily) = v.get("daily") {
        let times = daily.get("time").and_then(Value::as_array);
        let codes = daily.get("weather_code").and_then(Value::as_array);
        let highs = daily.get("temperature_2m_max").and_then(Value::as_array);
        let lows = daily.get("temperature_2m_min").and_then(Value::as_array);
        if let (Some(ts), Some(cs), Some(hs), Some(ls)) = (times, codes, highs, lows) {
            let n = ts.len().min(cs.len()).min(hs.len()).min(ls.len()).min(4);
            for i in 0..n {
                days.push(DayForecast {
                    date: ts[i].as_str().unwrap_or("").to_string(),
                    code: cs[i].as_u64().unwrap_or(0) as u8,
                    hi: hs[i].as_f64().unwrap_or(0.0).round() as i32,
                    lo: ls[i].as_f64().unwrap_or(0.0).round() as i32,
                });
            }
        }
    }
    Ok(WeatherData { temp_c, feels_c, humidity, wind_kmh, code, days })
}

pub fn parse_aladhan(bytes: &[u8]) -> Result<PrayerTimes, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| format!("prayer json: {e}"))?;
    let data = v.get("data").ok_or("missing prayer data")?;
    let t = data.get("timings").ok_or("missing timings")?;
    let get = |k: &str| t.get(k).and_then(Value::as_str).map(clean_hhmm).unwrap_or_default();
    let date_label = data
        .pointer("/date/readable")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let pt = PrayerTimes {
        date_label,
        fajr: get("Fajr"),
        sunrise: get("Sunrise"),
        dhuhr: get("Dhuhr"),
        asr: get("Asr"),
        maghrib: get("Maghrib"),
        isha: get("Isha"),
    };
    if pt.is_empty() {
        return Err("empty timings".into());
    }
    Ok(pt)
}

fn method_for_country(cc: &str) -> u8 {
    match cc.to_ascii_uppercase().as_str() {
        "EG" | "SD" | "LY" => 5,
        "SA" => 4,
        "AE" | "KW" | "QA" | "BH" | "OM" => 8,
        "US" | "CA" => 2,
        "TR" => 13,
        _ => 3,
    }
}

pub fn parse_geocoding(bytes: &[u8]) -> Vec<City> {
    let Ok(v) = serde_json::from_slice::<Value>(bytes) else { return Vec::new() };
    let Some(arr) = v.get("results").and_then(Value::as_array) else { return Vec::new() };
    let mut out = Vec::new();
    for x in arr.iter().take(6) {
        let Some(name) = x.get("name").and_then(Value::as_str) else { continue };
        let Some(lat) = x.get("latitude").and_then(Value::as_f64) else { continue };
        let Some(lon) = x.get("longitude").and_then(Value::as_f64) else { continue };
        let country = x.get("country").and_then(Value::as_str).unwrap_or("").to_string();
        let cc = x.get("country_code").and_then(Value::as_str).unwrap_or("");
        out.push(City { name: name.into(), country, lat, lon, method: method_for_country(cc) });
    }
    out
}

fn short_date(iso: &str, idx: usize) -> String {
    if idx == 0 {
        return "Today".into();
    }
    if idx == 1 {
        return "Tomorrow".into();
    }
    // "YYYY-MM-DD" -> "MM-DD"
    iso.get(5..10).unwrap_or(iso).to_string()
}

// ---------------------------------------------------------------- async jobs

struct FetchOutcome {
    weather: Result<WeatherData, String>,
    prayers: Result<PrayerTimes, String>,
}

struct FetchJob {
    rx: Receiver<FetchOutcome>,
    cancel: Arc<AtomicBool>,
}

impl Drop for FetchJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn start_fetch(city: City) -> FetchJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let _ = std::thread::Builder::new().name("weather-fetch".into()).stack_size(384 * 1024).spawn(move || {
        let w_url = format!(
            "https://api.open-meteo.com/v1/forecast?latitude={:.4}&longitude={:.4}&current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code,wind_speed_10m&daily=weather_code,temperature_2m_max,temperature_2m_min&timezone=auto&forecast_days=4",
            city.lat, city.lon
        );
        let weather = match net::fetch_url("GET", &w_url, &[], &[], 64 * 1024, Some(&c2)) {
            Ok(r) if r.code < 400 => parse_open_meteo(&r.body),
            Ok(r) => Err(format!("Weather HTTP {}", r.code)),
            Err(e) => Err(e),
        };
        let prayers = if c2.load(Ordering::Relaxed) {
            Err("cancelled".into())
        } else {
            let p_url = format!(
                "https://api.aladhan.com/v1/timings?latitude={:.4}&longitude={:.4}&method={}",
                city.lat, city.lon, city.method
            );
            match net::fetch_url("GET", &p_url, &[], &[], 64 * 1024, Some(&c2)) {
                Ok(r) if r.code < 400 => parse_aladhan(&r.body),
                Ok(r) => Err(format!("Prayer HTTP {}", r.code)),
                Err(e) => Err(e),
            }
        };
        let _ = tx.send(FetchOutcome { weather, prayers });
    });
    FetchJob { rx, cancel }
}

struct GeoJob {
    rx: Receiver<Result<Vec<City>, String>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for GeoJob {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn start_geo(query: String) -> GeoJob {
    let (tx, rx) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let c2 = cancel.clone();
    let _ = std::thread::Builder::new().name("weather-geo".into()).stack_size(384 * 1024).spawn(move || {
        let url = format!(
            "https://geocoding-api.open-meteo.com/v1/search?name={}&count=6&language=en&format=json",
            net::url_encode(&query)
        );
        let res = match net::fetch_url("GET", &url, &[], &[], 64 * 1024, Some(&c2)) {
            Ok(r) if r.code < 400 => Ok(parse_geocoding(&r.body)),
            Ok(r) => Err(format!("Search HTTP {}", r.code)),
            Err(e) => Err(e),
        };
        let _ = tx.send(res);
    });
    GeoJob { rx, cancel }
}

// ---------------------------------------------------------------- UI Screen

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Weather,
    Prayer,
}

enum Modal {
    None,
    Cities { list: List, items: Vec<City>, searching: bool },
    Search(Field),
}

pub struct Weather {
    cache: Cache,
    tab: Tab,
    fetch: Option<FetchJob>,
    geo: Option<GeoJob>,
    started: Instant,
    err: Option<String>,
    modal: Modal,
    loaded: bool,
}

impl Weather {
    pub fn new() -> Self {
        Weather {
            cache: Cache::default(),
            tab: Tab::Weather,
            fetch: None,
            geo: None,
            started: Instant::now(),
            err: None,
            modal: Modal::None,
            loaded: false,
        }
    }

    fn refresh(&mut self) {
        self.err = None;
        self.started = Instant::now();
        self.fetch = Some(start_fetch(self.cache.city.clone()));
    }

    fn open_presets(&mut self) {
        let items: Vec<City> = PRESETS
            .iter()
            .map(|&(n, c, lat, lon, m)| City { name: n.into(), country: c.into(), lat, lon, method: m })
            .collect();
        let mut list = List::new();
        list.n = items.len() + 1; // row 0 = Search city...
        self.modal = Modal::Cities { list, items, searching: false };
    }
}

impl Screen for Weather {
    fn title(&self) -> String {
        match self.tab {
            Tab::Weather => "Weather".into(),
            Tab::Prayer => "Prayer times".into(),
        }
    }

    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match &self.modal {
            Modal::Search(f) => ("Search".into(), f.tap.label().into(), if f.s.is_empty() { "Cancel".into() } else { "Del".into() }),
            Modal::Cities { .. } => ("Search".into(), "Select".into(), "Back".into()),
            Modal::None => ("City".into(), if self.fetch.is_some() { "Stop".into() } else { "Refresh".into() }, "Back".into()),
        }
    }

    fn enter(&mut self, cx: &mut Cx) {
        if !self.loaded {
            self.loaded = true;
            self.cache = load_cache(cx);
            // Auto-refresh on real phone when an internet route is up (skip on host tests to keep offline tests instant/deterministic)
            if !cx.host && net::data_route() {
                self.refresh();
            }
        }
    }

    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match &mut self.modal {
            Modal::Search(f) => {
                match e {
                    Ev::Press(Key::SoftL | Key::Ok) => {
                        let q = f.s.trim().to_string();
                        if q.is_empty() {
                            self.modal = Modal::None;
                        } else {
                            let mut list = List::new();
                            list.n = 0;
                            self.modal = Modal::Cities { list, items: Vec::new(), searching: true };
                            self.geo = Some(start_geo(q));
                        }
                    }
                    Ev::Press(Key::SoftR) if f.s.is_empty() => self.modal = Modal::None,
                    _ => {
                        f.key(e);
                    }
                }
                return Nav::Stay;
            }
            Modal::Cities { list, items, searching } => {
                if let Some(k) = arrow(e) {
                    list.key(k);
                    return Nav::Stay;
                }
                match e {
                    Ev::Press(Key::SoftR) => {
                        self.geo = None;
                        self.modal = Modal::None;
                    }
                    Ev::Press(Key::SoftL | Key::Hash) => {
                        self.geo = None;
                        self.modal = Modal::Search(Field::new(Mode::Lower, 60));
                    }
                    Ev::Press(Key::Ok) if !*searching => {
                        let sel = list.sel;
                        let is_preset_list = list.n == items.len() + 1;
                        if is_preset_list && sel == 0 {
                            self.modal = Modal::Search(Field::new(Mode::Lower, 60));
                        } else {
                            let idx = if is_preset_list { sel - 1 } else { sel };
                            if let Some(city) = items.get(idx).cloned() {
                                self.cache.city = city;
                                self.cache.weather = None;
                                self.cache.prayers = None;
                                self.cache.prayers_ymd = 0;
                                save_cache(cx, &self.cache);
                                self.modal = Modal::None;
                                self.refresh();
                            }
                        }
                    }
                    _ => {}
                }
                return Nav::Stay;
            }
            Modal::None => {}
        }

        match e {
            Ev::Press(Key::Left | Key::Right) => {
                self.tab = if self.tab == Tab::Weather { Tab::Prayer } else { Tab::Weather };
            }
            Ev::Press(Key::SoftL) => self.open_presets(),
            Ev::Press(Key::Hash) => self.modal = Modal::Search(Field::new(Mode::Lower, 60)),
            Ev::Press(Key::Ok | Key::Star) => {
                if self.fetch.is_some() {
                    self.fetch = None;
                    cx.say("Stopped");
                } else {
                    self.refresh();
                }
            }
            Ev::Press(Key::SoftR) => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn advance(&mut self, dt: f64) -> bool {
        let mut mv = false;
        if let Modal::Cities { list, .. } = &mut self.modal {
            mv |= list.advance(dt);
        }
        // The "Sync..." dots and "Searching" text change at the 4 Hz idle
        // redraw; no need to pin the loop at frame rate while waiting on 2G.
        mv
    }

    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if let Some(job) = &self.fetch {
            if let Some(out) = poll_job(&job.rx, |e| FetchOutcome { weather: Err(e.clone()), prayers: Err(e) }) {
                self.fetch = None;
                let mut any_ok = false;
                let mut first_err: Option<String> = None;
                match out.weather {
                    Ok(w) => {
                        self.cache.weather = Some(w);
                        any_ok = true;
                    }
                    Err(e) => first_err = Some(e),
                }
                match out.prayers {
                    Ok(p) => {
                        self.cache.prayers = Some(p);
                        self.cache.prayers_ymd = today_ymd();
                        any_ok = true;
                    }
                    Err(e) => {
                        if first_err.is_none() {
                            first_err = Some(e);
                        }
                    }
                }
                if any_ok {
                    let (hh, mm, _) = crate::local_hm();
                    self.cache.updated_hm = format!("{hh:02}:{mm:02}");
                    self.err = None;
                    save_cache(cx, &self.cache);
                } else {
                    self.err = first_err;
                }
            }
        }
        if let Some(job) = &self.geo {
            if let Some(res) = poll_job(&job.rx, Err) {
                self.geo = None;
                match res {
                    Ok(cities) => {
                        if cities.is_empty() {
                            cx.say("No cities found");
                            self.open_presets();
                        } else {
                            let mut list = List::new();
                            list.n = cities.len();
                            self.modal = Modal::Cities { list, items: cities, searching: false };
                        }
                    }
                    Err(e) => {
                        cx.say(format!("Search failed: {e}"));
                        self.open_presets();
                    }
                }
            }
        }
        Nav::Stay
    }

    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        // Top 2-tab switch: Weather | Prayer
        let tw = (W - 2 * GUTTER - 6) / 2;
        for (i, (tb, lbl)) in [(Tab::Weather, "Weather"), (Tab::Prayer, "Prayer")].iter().enumerate() {
            let x = GUTTER + i as i32 * (tw + 6);
            let active = self.tab == *tb;
            ui::button(g, x, 3, tw, 19, 7, if active { t.accent } else { t.panel }, lbl, if active { t.on_accent } else { t.dim });
        }

        // City header bar
        let sub_y = 26;
        g.tx_fit(&M11, GUTTER + 2, sub_y + 11, &self.cache.city.label(), W - 2 * GUTTER - 68, t.ink);
        let status = if self.fetch.is_some() {
            let dots = (self.started.elapsed().as_millis() / 300 % 4) as usize;
            format!("Sync{}", ".".repeat(dots))
        } else if !self.cache.updated_hm.is_empty() {
            format!("@ {}", self.cache.updated_hm)
        } else {
            "Offline".into()
        };
        g.tx_right(&R11, W - GUTTER - 2, sub_y + 11, &status, if self.fetch.is_some() { t.accent } else { t.dim });

        match self.tab {
            Tab::Weather => self.draw_weather(g, cx),
            Tab::Prayer => self.draw_prayer(g, cx),
        }

        // Modals
        if !matches!(self.modal, Modal::None) {
            ui::scrim(g, t);
            match &mut self.modal {
                Modal::None => {}
                Modal::Search(f) => {
                    ui::raised(g, t, 8, 36, W - 16, 108);
                    g.tx(&M11, 18, 54, "Search city", t.accent);
                    g.rr(16, 62, W - 32, 28, 8, t.ground, 255);
                    g.rr_ring(16, 62, W - 32, 28, 8, 1.0, t.accent);
                    f.draw(g, t, 22, 71, 30, super::blink());
                    g.tx(&R11, 18, 130, "OK / Left: search worldwide", t.dim);
                }
                Modal::Cities { list, items, searching } => {
                    ui::raised(g, t, 10, 16, W - 20, BODY_H - 32);
                    g.tx(&M11, 20, 34, if *searching { "Searching cities..." } else { "Choose city" }, t.accent);
                    if *searching {
                        g.tx_center(&R11, W / 2, BODY_H / 2, "Contacting Open-Meteo...", t.dim);
                    } else {
                        let is_preset = list.n == items.len() + 1;
                        list.draw(g, t, 14, 40, W - 28, BODY_H - 64, ROW + 8, |g, i, y, sel| {
                            if is_preset && i == 0 {
                                g.tx(&M11, 22, y + 14, "+ Search another city...", t.accent);
                            } else {
                                let c = &items[if is_preset { i - 1 } else { i }];
                                g.tx_fit(&M11, 22, y + 14, &c.label(), W - 52, if sel { t.accent } else { t.ink });
                            }
                        });
                    }
                }
            }
        }
    }
}

impl Weather {
    fn draw_weather(&self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let Some(w) = &self.cache.weather else {
            ui::panel(g, t, GUTTER, 46, W - 2 * GUTTER, 128, "Forecast");
            if self.fetch.is_some() {
                g.tx_center(&M13, W / 2, 102, "Loading forecast...", t.accent);
            } else if let Some(err) = &self.err {
                g.tx_center(&M13, W / 2, 92, "Could not refresh", t.danger);
                g.tx_fit(&R11, 18, 114, err, W - 36, t.dim);
            } else {
                g.tx_center(&M13, W / 2, 96, "No cached forecast yet", t.ink);
                g.tx_center(&R11, W / 2, 118, "Press OK to refresh", t.dim);
            }
            g.tx_center(&R11, W / 2, BODY_H - 10, "◄/► Prayer times  ·  City: change", t.dim);
            return;
        };

        // Hero current conditions card
        let hy = 44;
        g.rr(GUTTER, hy, W - 2 * GUTTER, 82, 10, t.panel, 255);
        g.rr_ring(GUTTER, hy, W - 2 * GUTTER, 82, 10, 1.0, t.edge);
        g.icon(GUTTER + 14, hy + 14, &ICON20_SUN, t.accent);
        g.tx(&SB16, GUTTER + 42, hy + 30, &format!("{}°C", w.temp_c), t.ink);
        g.tx_fit(&M11, GUTTER + 104, hy + 28, wmo_label(w.code), W - GUTTER - 114, t.accent);
        g.hline(GUTTER + 10, hy + 46, W - 2 * GUTTER - 20, t.edge);
        g.tx(&R11, GUTTER + 12, hy + 64, &format!("Feels {}°", w.feels_c), t.dim);
        g.tx_center(&R11, W / 2, hy + 64, &format!("Hum {}%", w.humidity), t.dim);
        g.tx_right(&R11, W - GUTTER - 12, hy + 64, &format!("{} km/h", w.wind_kmh), t.dim);

        // 4-day forecast list
        let fy = hy + 90;
        let mut y = fy;
        for (i, d) in w.days.iter().take(4).enumerate() {
            if y + 24 > BODY_H - 14 {
                break;
            }
            g.rr(GUTTER, y, W - 2 * GUTTER, 22, 6, if i == 0 { mix(t.panel, t.accent, 235) } else { t.panel }, 255);
            g.tx(&M11, GUTTER + 8, y + 15, &short_date(&d.date, i), if i == 0 { t.accent } else { t.ink });
            g.tx_fit(&R11, GUTTER + 72, y + 15, wmo_label(d.code), 84, t.dim);
            g.tx_right(&M11, W - GUTTER - 8, y + 15, &format!("{}°/{}°", d.lo, d.hi), t.ink);
            y += 26;
        }
        g.tx_center(&R11, W / 2, BODY_H - 4, "◄/► Prayer times  ·  OK Refresh", t.dim);
    }

    fn draw_prayer(&self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let Some(pt) = &self.cache.prayers else {
            ui::panel(g, t, GUTTER, 46, W - 2 * GUTTER, 128, "Prayer times");
            if self.fetch.is_some() {
                g.tx_center(&M13, W / 2, 102, "Loading prayer times...", t.accent);
            } else if let Some(err) = &self.err {
                g.tx_center(&M13, W / 2, 92, "Could not refresh", t.danger);
                g.tx_fit(&R11, 18, 114, err, W - 36, t.dim);
            } else {
                g.tx_center(&M13, W / 2, 96, "No prayer times cached", t.ink);
                g.tx_center(&R11, W / 2, 118, "Press OK to refresh", t.dim);
            }
            g.tx_center(&R11, W / 2, BODY_H - 10, "◄/► Weather  ·  City: change", t.dim);
            return;
        };

        let (hh, mm, _) = crate::local_hm();
        // Yesterday's times: no countdown (it would count to a time that has
        // passed), until a refresh succeeds.
        let stale = prayers_stale(self.cache.prayers_ymd, today_ymd());
        let next = if stale { None } else { next_prayer(pt, hh, mm) };

        // Next-prayer countdown highlight banner
        let by = 44;
        g.rr(GUTTER, by, W - 2 * GUTTER, 36, 9, t.panel, 255);
        g.rr_ring(GUTTER, by, W - 2 * GUTTER, 36, 9, 1.0, t.accent);
        if let Some((_, name, time, mins)) = &next {
            g.tx(&M11, GUTTER + 10, by + 15, &format!("Next: {name} at {time}"), t.accent);
            g.tx(&R11, GUTTER + 10, by + 29, &format!("In {}  ·  {}", format_countdown(*mins), pt.date_label), t.dim);
        } else if stale {
            g.tx(&M11, GUTTER + 10, by + 15, "Old times (not today)", t.danger);
            g.tx(&R11, GUTTER + 10, by + 29, &format!("{}  ·  OK refresh", pt.date_label), t.dim);
        } else {
            g.tx(&M11, GUTTER + 10, by + 22, &pt.date_label, t.ink);
        }

        let next_idx = next.as_ref().map(|x| x.0);
        let mut y = by + 44;
        for (i, (name, time)) in pt.rows().iter().enumerate() {
            let is_next = next_idx == Some(i);
            let bg = if is_next { mix(t.accent, t.panel, 45) } else { t.panel };
            g.rr(GUTTER, y, W - 2 * GUTTER, 22, 6, bg, 255);
            if is_next {
                g.rr_ring(GUTTER, y, W - 2 * GUTTER, 22, 6, 1.0, t.accent);
            }
            g.tx(&M11, GUTTER + 10, y + 15, name, if is_next { t.accent } else { t.ink });
            g.tx_right(&SB13, W - GUTTER - 10, y + 15, time, if is_next { t.ink } else { mix(t.ink, t.dim, 200) });
            y += 26;
        }
        g.tx_center(&R11, W / 2, BODY_H - 4, "◄/► Weather  ·  OK Refresh", t.dim);
    }
}

/// Poll a job channel; a closed one (thread failed to spawn or panicked)
/// becomes an error result built by `lost` instead of an endless spinner.
fn poll_job<T>(rx: &std::sync::mpsc::Receiver<T>, lost: impl FnOnce(String) -> T) -> Option<T> {
    use std::sync::mpsc::TryRecvError;
    match rx.try_recv() {
        Ok(v) => Some(v),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(lost("fetch stopped unexpectedly".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_hhmm_is_panic_free() {
        assert_eq!(clean_hhmm("05:12 (EET)"), "05:12");
        assert_eq!(clean_hhmm("5:12"), "5:12");
        assert_eq!(clean_hhmm("ab:\u{20ac}"), "ab:\u{20ac}"); // a 3-byte char straddles byte 5
        assert_eq!(clean_hhmm("a:"), "a:");
    }

    #[test]
    fn cached_prayers_stale_unless_today() {
        assert!(!prayers_stale(20261125, 20261125));
        assert!(prayers_stale(20261124, 20261125));
        assert!(prayers_stale(0, 20261125));
    }

    #[test]
    fn closed_channel_becomes_error() {
        let (tx, rx) = std::sync::mpsc::channel::<Result<u8, String>>();
        assert!(poll_job(&rx, Err).is_none());
        drop(tx);
        assert!(matches!(poll_job(&rx, Err), Some(Err(_))));
    }

    #[test]
    fn parses_open_meteo_and_aladhan_json() {
        let om = br#"{
            "current": {"temperature_2m": 24.6, "apparent_temperature": 25.1, "relative_humidity_2m": 48, "weather_code": 1, "wind_speed_10m": 14.2},
            "daily": {
                "time": ["2026-11-25", "2026-11-26"],
                "weather_code": [0, 2],
                "temperature_2m_max": [26.4, 23.1],
                "temperature_2m_min": [15.2, 14.0]
            }
        }"#;
        let w = parse_open_meteo(om).unwrap();
        assert_eq!((w.temp_c, w.feels_c, w.humidity, w.wind_kmh, w.code), (25, 25, 48, 14, 1));
        assert_eq!(w.days.len(), 2);
        assert_eq!((w.days[0].lo, w.days[0].hi), (15, 26));
        assert_eq!(wmo_label(w.code), "Mainly clear");

        let al = br#"{
            "data": {
                "timings": {"Fajr": "04:58 (EET)", "Sunrise": "06:28", "Dhuhr": "11:42", "Asr": "14:35", "Maghrib": "16:55", "Isha": "18:16"},
                "date": {"readable": "25 Nov 2026"}
            }
        }"#;
        let p = parse_aladhan(al).unwrap();
        assert_eq!(p.fajr, "04:58");
        assert_eq!(p.maghrib, "16:55");
        assert_eq!(p.date_label, "25 Nov 2026");

        // At 12:15 -> next is Asr at 14:35 (140 mins = 2h 20m)
        let (idx, name, tm, mins) = next_prayer(&p, 12, 15).unwrap();
        assert_eq!((idx, name, tm.as_str(), mins), (3, "Asr", "14:35", 140));
        assert_eq!(format_countdown(mins), "2h 20m");

        // At 22:00 -> wraps to tomorrow's Fajr at 04:58 (418 mins = 6h 58m)
        let (idx2, name2, _, mins2) = next_prayer(&p, 22, 0).unwrap();
        assert_eq!((idx2, name2, mins2), (0, "Fajr", 418));
    }

    #[test]
    fn parses_geocoding_and_assigns_prayer_method() {
        let g = br#"{"results":[{"name":"Cairo","country":"Egypt","country_code":"EG","latitude":30.04,"longitude":31.23},{"name":"Riyadh","country":"Saudi Arabia","country_code":"SA","latitude":24.71,"longitude":46.67}]}"#;
        let v = parse_geocoding(g);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].method, 5);
        assert_eq!(v[1].method, 4);
    }
}
