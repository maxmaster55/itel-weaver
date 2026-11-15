//! Tech News: fetches the Hacker News front page over mobile data and lists headlines.
#![no_std]

use core::fmt::Write;
use weaver_phone::{http, ASKING};
use weaver_sdk::{app, draw_text, ink, key, set_softkeys, Buf, Column};

const MAXN: usize = 12;
const TL: usize = 100;
const URL: &str = "https://hn.algolia.com/api/v1/search?tags=front_page&hitsPerPage=12&attributesToRetrieve=title&attributesToHighlight=";

#[derive(Clone, Copy, PartialEq)]
enum St { Idle, Loading, Ready, Failed }

static mut ST: St = St::Idle;
static mut ASK: bool = false;
static mut CODE: i32 = 0;
static mut N: usize = 0;
static mut SEL: usize = 0;
static mut TITLES: [[u8; TL]; MAXN] = [[0; TL]; MAXN];
static mut LENS: [usize; MAXN] = [0; MAXN];
static mut BODY: [u8; 6144] = [0; 6144];

fn parse(body: &[u8]) {
    let pat = b"\"title\":\"";
    let (titles, lens) = unsafe { (&mut *core::ptr::addr_of_mut!(TITLES), &mut *core::ptr::addr_of_mut!(LENS)) };
    let mut n = 0;
    let mut i = 0;
    while i + pat.len() < body.len() && n < MAXN {
        if &body[i..i + pat.len()] != pat { i += 1; continue; }
        i += pat.len();
        let mut l = 0;
        while i < body.len() && body[i] != b'"' {
            let c = body[i];
            if c == b'\\' && i + 1 < body.len() {
                let e = body[i + 1];
                i += 2;
                let o = match e {
                    b'n' | b't' => b' ',
                    b'u' => { i += 4; b'\'' }
                    x => x,
                };
                if l < TL { titles[n][l] = o; l += 1; }
                continue;
            }
            if l < TL { titles[n][l] = c; l += 1; }
            i += 1;
        }
        lens[n] = l;
        n += 1;
    }
    unsafe { N = n };
}

fn title(i: usize) -> &'static str {
    unsafe {
        let t: &'static [[u8; TL]; MAXN] = &*core::ptr::addr_of!(TITLES);
        let l = (*core::ptr::addr_of!(LENS))[i];
        let b = &t[i][..l];
        match core::str::from_utf8(b) {
            Ok(s) => s,
            Err(e) => core::str::from_utf8_unchecked(&b[..e.valid_up_to()]),
        }
    }
}

fn cut(s: &str, max: usize) -> usize {
    if s.len() <= max { return s.len(); }
    let mut e = max;
    while !s.is_char_boundary(e) { e -= 1; }
    e
}

fn fetch() {
    let r = http::get(URL);
    unsafe {
        ASK = r == ASKING;
        if r == 0 { ST = St::Loading; } else if r != ASKING { ST = St::Failed; CODE = r; }
    }
}

fn render(_t: i32) {
    set_softkeys("Refresh", "Refresh", "Back");
    let mut c = Column::new();
    c.title("Tech News");
    unsafe {
        if ST == St::Idle { fetch(); }
        if ST == St::Loading {
            match http::poll() {
                http::READY => {
                    let b = &mut *core::ptr::addr_of_mut!(BODY);
                    let got = http::body(b).len();
                    if http::status() == 200 {
                        parse(&b[..got]);
                        SEL = 0;
                        ST = St::Ready;
                    } else { CODE = http::status(); ST = St::Failed; }
                }
                http::FAILED => { CODE = -1; ST = St::Failed; }
                _ => {}
            }
        }
        match ST {
            St::Idle | St::Loading => {
                if ASK { draw_text(1, 4, "Allow internet access?", ink::AMBER); }
                else { draw_text(1, 4, "loading... (mobile data is slow)", ink::DIM); }
            }
            St::Failed => {
                let mut b = Buf::<40>::new();
                let _ = write!(b, "Failed ({}). OK retries.", { let c = CODE; c });
                draw_text(1, 4, b.as_str(), ink::ALERT);
            }
            St::Ready => {
                if N == 0 { draw_text(1, 4, "No headlines. OK retries.", ink::DIM); return; }
                // show 6 headlines of 2 lines each, scrolled to the selection
                let first = if SEL >= 6 { SEL - 5 } else { 0 };
                let mut row = 2;
                let mut i = first;
                while i < N && row < 24 {
                    let s = title(i);
                    let col = if i == SEL { ink::PINK } else { ink::INK };
                    let a = cut(s, 36);
                    let mut nb = Buf::<4>::new();
                    let _ = write!(nb, "{}", if i == SEL { ">" } else { " " });
                    draw_text(0, row, nb.as_str(), col);
                    draw_text(2, row, &s[..a], col);
                    let rest = &s[a..];
                    if !rest.is_empty() {
                        let r = rest.trim_start();
                        let b = cut(r, 36);
                        draw_text(2, row + 1, &r[..b], col);
                    }
                    row += 3;
                    i += 1;
                }
                let mut p = Buf::<16>::new();
                let _ = write!(p, "{}/{}", SEL + 1, { let n = N; n });
                draw_text(33, 1, p.as_str(), ink::DIM);
            }
        }
    }
}

fn on_key(k: i32) -> bool {
    unsafe {
        match k {
            key::UP => { if SEL > 0 { SEL -= 1; } true }
            key::DOWN => { if SEL + 1 < N { SEL += 1; } true }
            key::OK | key::SOFT_L => { if ST != St::Loading { ST = St::Idle; } true }
            _ => false,
        }
    }
}

app! {
    manifest: r#"{"id":"technews","name":"Tech News","short":"NEWS","group":"tools","capabilities":["screen"],"perms":["net"]}"#,
    init: || {},
    render: render,
    on_key: on_key,
}
