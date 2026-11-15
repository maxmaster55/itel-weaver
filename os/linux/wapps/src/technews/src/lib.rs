//! Tech News: fetches the Hacker News front page over the internet and lists
//! the headlines. Up/Down pick, OK reads the full headline, Refresh reloads.
#![no_std]

use core::fmt::Write;
use weaver_phone::http;
use weaver_sdk::{app, draw_text, ink, key, set_softkeys, Buf};

const URL: &str = "https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage=20&attributesToRetrieve=title&attributesToHighlight=";
const MAXN: usize = 20;
const TL: usize = 120;

static mut TITLES: [[u8; TL]; MAXN] = [[0; TL]; MAXN];
static mut LENS: [usize; MAXN] = [0; MAXN];
static mut N: usize = 0;
static mut SEL: usize = 0;
static mut DETAIL: bool = false;
static mut STATE: u8 = 0; // 0 idle, 1 loading, 2 done, 3 error
static mut ERRNO: i32 = 0;

fn start() {
    let r = http::get(URL);
    unsafe {
        if r == 0 {
            STATE = 1;
        } else {
            STATE = 3;
            ERRNO = r;
        }
    }
}

fn init() {
    start();
}

fn parse() {
    static mut BUF: [u8; 12288] = [0; 12288];
    let buf = unsafe { &mut *core::ptr::addr_of_mut!(BUF) };
    let data = http::body(buf);
    let pat = b"\"title\":\"";
    let mut n = 0usize;
    let mut i = 0usize;
    while i + pat.len() < data.len() && n < MAXN {
        if &data[i..i + pat.len()] != pat {
            i += 1;
            continue;
        }
        i += pat.len();
        let mut out = [0u8; TL];
        let mut o = 0usize;
        while i < data.len() && data[i] != b'"' {
            let c = data[i];
            if c == b'\\' && i + 1 < data.len() {
                let e = data[i + 1];
                i += 2;
                let ch = match e {
                    b'n' | b't' | b'r' => b' ',
                    b'u' => {
                        i += 4.min(data.len() - i);
                        b'?'
                    }
                    other => other,
                };
                if o < TL {
                    out[o] = ch;
                    o += 1;
                }
                continue;
            }
            if o < TL {
                out[o] = c;
                o += 1;
            }
            i += 1;
        }
        // do not end in the middle of a UTF-8 character
        while o > 0 && core::str::from_utf8(&out[..o]).is_err() {
            o -= 1;
        }
        unsafe {
            TITLES[n] = out;
            LENS[n] = o;
        }
        n += 1;
    }
    unsafe {
        N = n;
        SEL = 0;
        STATE = if n > 0 { 2 } else { 3 };
        ERRNO = 0;
    }
}

fn title(i: usize) -> &'static str {
    unsafe {
        let t = &*core::ptr::addr_of!(TITLES);
        let l = &*core::ptr::addr_of!(LENS);
        core::str::from_utf8(&t[i][..l[i]]).unwrap_or("?")
    }
}

/// First `max` characters of `s`, and the rest.
fn take(s: &str, max: usize) -> (&str, &str) {
    match s.char_indices().nth(max) {
        Some((b, _)) => s.split_at(b),
        None => (s, ""),
    }
}

fn render(_t: i32) {
    unsafe {
        if STATE == 1 {
            match http::poll() {
                http::READY => {
                    if http::status() == 200 {
                        parse();
                    } else {
                        STATE = 3;
                        ERRNO = http::status();
                    }
                }
                http::FAILED => {
                    STATE = 3;
                    ERRNO = -1;
                }
                _ => {}
            }
        }
    }
    draw_text(1, 1, "TECH NEWS", ink::PINK);
    let (state, n, sel, detail) = unsafe { (STATE, N, SEL, DETAIL) };
    match state {
        1 => {
            set_softkeys("", "", "Back");
            draw_text(1, 4, "Loading headlines...", ink::DIM);
            draw_text(1, 6, "Mobile data can be slow.", ink::GHOST);
        }
        3 => {
            set_softkeys("Retry", "Retry", "Back");
            draw_text(1, 4, "Could not load the news.", ink::ALERT);
            let mut b = Buf::<40>::new();
            let _ = write!(b, "error {}", unsafe { ERRNO });
            draw_text(1, 5, b.as_str(), ink::DIM);
            draw_text(1, 7, "Check mobile data/Wi-Fi.", ink::DIM);
        }
        2 if detail => {
            set_softkeys("Refresh", "List", "Back");
            let mut b = Buf::<16>::new();
            let _ = write!(b, "{}/{}", sel + 1, n);
            draw_text(34, 1, b.as_str(), ink::DIM);
            let mut rest = title(sel);
            let mut row = 3;
            while !rest.is_empty() && row < 22 {
                let (line, r) = take(rest, 37);
                draw_text(1, row, line, ink::INK);
                rest = r;
                row += 1;
            }
            draw_text(1, 23, "Up/Down: next headline", ink::GHOST);
        }
        2 => {
            set_softkeys("Refresh", "Read", "Back");
            let mut b = Buf::<16>::new();
            let _ = write!(b, "{}/{}", sel + 1, n);
            draw_text(34, 1, b.as_str(), ink::DIM);
            // 2 rows per headline, 10 headlines on screen
            let first = if sel >= 10 { sel - 9 } else { 0 };
            let mut row = 3;
            for i in first..n.min(first + 10) {
                let (l1, r) = take(title(i), 36);
                let (l2, _) = take(r, 36);
                let on = i == sel;
                let c = if on { ink::INK } else { ink::MID };
                draw_text(1, row, if on { ">" } else { " " }, ink::PINK);
                draw_text(3, row, l1, c);
                draw_text(3, row + 1, l2, ink::DIM);
                row += 2;
            }
        }
        _ => {}
    }
}

fn on_key(k: i32) -> bool {
    let (state, n) = unsafe { (STATE, N) };
    match k {
        key::SOFT_L if state != 1 => {
            start();
            true
        }
        key::OK | key::CALL => {
            if state == 3 {
                start();
            } else if state == 2 {
                unsafe { DETAIL = !DETAIL };
            }
            true
        }
        key::DOWN | key::RIGHT if state == 2 && n > 0 => {
            unsafe { SEL = (SEL + 1) % n };
            true
        }
        key::UP | key::LEFT if state == 2 && n > 0 => {
            unsafe { SEL = (SEL + n - 1) % n };
            true
        }
        key::SOFT_R if unsafe { DETAIL } => {
            unsafe { DETAIL = false };
            true
        }
        _ => false,
    }
}

app! {
    manifest: r#"{"id":"technews","name":"Tech News","short":"NEWS","group":"tools","capabilities":["screen"],"perms":["net"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
