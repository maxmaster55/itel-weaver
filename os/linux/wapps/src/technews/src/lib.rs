//! Tech News: fetches the Hacker News front page over HTTP and lists the
//! headlines. UP/DOWN select, OK reads the full headline, * refreshes.
#![no_std]

use core::fmt::Write;
use weaver_phone::{http, ASKING, DENIED};
use weaver_sdk::{app, draw_text, ink, key, set_softkeys, Buf};

const URL: &str = "https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage=15&attributesToRetrieve=title,points&attributesToHighlight=none";
const MAXN: usize = 15;
const TL: usize = 110;

static mut TITLES: [[u8; TL]; MAXN] = [[0; TL]; MAXN];
static mut LENS: [usize; MAXN] = [0; MAXN];
static mut N: usize = 0;
static mut SEL: usize = 0;
static mut DETAIL: bool = false;
// 0 idle, 1 loading, 2 done, 3 failed, 4 asking, 5 denied
static mut STATE: i32 = 0;
static mut CODE: i32 = 0;
static mut BUF: [u8; 8192] = [0; 8192];

fn start() {
    let r = http::get(URL);
    unsafe {
        STATE = if r == 0 { 1 } else if r == ASKING { 4 } else if r == DENIED { 5 } else { 3 };
        CODE = r;
    }
}

fn parse(s: &[u8]) {
    let key_pat = b"\"title\":\"";
    let mut n = 0;
    let mut i = 0;
    while i + key_pat.len() < s.len() && n < MAXN {
        if &s[i..i + key_pat.len()] != key_pat {
            i += 1;
            continue;
        }
        i += key_pat.len();
        let mut l = 0;
        while i < s.len() && s[i] != b'"' {
            let mut c = s[i];
            if c == b'\\' && i + 1 < s.len() {
                i += 1;
                c = match s[i] {
                    b'n' | b't' | b'r' => b' ',
                    b'u' => {
                        i += 4;
                        b'?'
                    }
                    o => o,
                };
            }
            if l < TL {
                unsafe { TITLES[n][l] = c };
                l += 1;
            }
            i += 1;
        }
        unsafe { LENS[n] = l };
        n += 1;
    }
    unsafe { N = n };
}

fn title(i: usize) -> &'static str {
    unsafe {
        let b = &TITLES[i][..LENS[i]];
        match core::str::from_utf8(b) {
            Ok(s) => s,
            Err(e) => core::str::from_utf8(&b[..e.valid_up_to()]).unwrap_or(""),
        }
    }
}

fn clip(s: &str, cols: usize) -> &str {
    match s.char_indices().nth(cols) {
        Some((i, _)) => &s[..i],
        None => s,
    }
}

fn init() {
    start();
}

fn render(_t: i32) {
    unsafe {
        if STATE == 1 {
            match http::poll() {
                http::READY => {
                    if http::status() == 200 {
                        let n = http::len().max(0) as usize;
                        let n = n.min(BUF.len());
                        let b = http::body(&mut BUF[..n]);
                        let l = b.len();
                        parse(&BUF[..l]);
                        STATE = if N > 0 { 2 } else { 3 };
                    } else {
                        CODE = http::status();
                        STATE = 3;
                    }
                }
                http::FAILED => STATE = 3,
                _ => {}
            }
        } else if STATE == 4 {
            start(); // owner may have answered
        }
    }
    draw_text(1, 0, "TECH NEWS", ink::PINK);
    draw_text(1, 1, "Hacker News front page", ink::DIM);
    let st = unsafe { STATE };
    match st {
        1 => {
            set_softkeys("", "", "Back");
            draw_text(1, 6, "loading... (slow on mobile data)", ink::DIM);
        }
        4 => {
            set_softkeys("", "", "Back");
            draw_text(1, 6, "Allow internet access?", ink::AMBER);
        }
        5 => {
            set_softkeys("", "", "Back");
            draw_text(1, 6, "Internet access denied.", ink::ALERT);
            draw_text(1, 7, "Allow it in Settings > Apps.", ink::DIM);
        }
        3 | 0 => {
            set_softkeys("Retry", "Retry", "Back");
            let mut b = Buf::<40>::new();
            let _ = write!(b, "Could not load news ({})", unsafe { CODE });
            draw_text(1, 6, b.as_str(), ink::ALERT);
            draw_text(1, 7, "Check mobile data, press OK.", ink::DIM);
        }
        _ => {
            let (n, sel, detail) = unsafe { (N, SEL, DETAIL) };
            if detail {
                set_softkeys("Back", "List", "Back");
                let mut b = Buf::<24>::new();
                let _ = write!(b, "{}/{}", sel + 1, n);
                draw_text(1, 3, b.as_str(), ink::DIM);
                let mut rest = title(sel);
                let mut row = 5;
                while !rest.is_empty() && row < 22 {
                    let mut cut = rest.len();
                    if let Some((i, _)) = rest.char_indices().nth(37) {
                        cut = i;
                        // prefer breaking at a space
                        if let Some(sp) = rest[..i].rfind(' ') {
                            if sp > 10 {
                                cut = sp;
                            }
                        }
                    }
                    draw_text(1, row, rest[..cut].trim_end(), ink::INK);
                    rest = rest[cut..].trim_start();
                    row += 1;
                }
            } else {
                set_softkeys("Refresh", "Read", "Back");
                let first = if sel >= 10 { sel - 9 } else { 0 };
                let mut row = 3;
                for i in first..n.min(first + 10) {
                    let on = i == sel;
                    let mut b = Buf::<8>::new();
                    let _ = write!(b, "{:>2}", i + 1);
                    draw_text(0, row, b.as_str(), ink::DIM);
                    let t = clip(title(i), 34);
                    draw_text(3, row, t, if on { ink::PINK } else { ink::INK });
                    if on {
                        draw_text(2, row, ">", ink::PINK);
                        let rest = &title(i)[t.len()..];
                        if !rest.is_empty() {
                            draw_text(3, row + 1, clip(rest, 34), ink::MID);
                            row += 1;
                        }
                    }
                    row += 1;
                    if row > 23 {
                        break;
                    }
                }
            }
        }
    }
}

fn on_key(k: i32) -> bool {
    unsafe {
        let st = STATE;
        match k {
            key::SOFT_L | key::STAR if st != 1 && !(DETAIL && k == key::SOFT_L) => {
                DETAIL = false;
                SEL = 0;
                start();
            }
            key::SOFT_L => DETAIL = false,
            key::OK => {
                if st == 2 {
                    DETAIL = !DETAIL;
                } else if st != 1 {
                    start();
                }
            }
            key::UP if st == 2 => {
                if SEL > 0 {
                    SEL -= 1;
                }
            }
            key::DOWN if st == 2 => {
                if SEL + 1 < N {
                    SEL += 1;
                }
            }
            key::SOFT_R if DETAIL => DETAIL = false,
            _ => return false,
        }
    }
    true
}

app! {
    manifest: r#"{"id":"technews","name":"Tech News","short":"NEWS","group":"tools","capabilities":["screen"],"perms":["net"]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
