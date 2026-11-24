//! To-Do list: a check mark beside each task, finished tasks move to an archive.
#![no_std]

use core::fmt::Write;
use weaver_sdk::{app, ink, key, prefs, px, set_softkeys, text, Buf};

const N: usize = 16; // active tasks
const A: usize = 24; // archived tasks
const L: usize = 44; // bytes per task

#[derive(Clone, Copy)]
struct Item {
    s: [u8; L],
    n: usize,
    done: bool,
}
const EMPTY: Item = Item { s: [0; L], n: 0, done: false };

static mut ITEMS: [Item; N] = [EMPTY; N];
static mut CNT: usize = 0;
static mut ARCH: [Item; A] = [EMPTY; A];
static mut ACNT: usize = 0;
static mut SEL: usize = 0;
static mut MODE: u8 = 0; // 0 list, 1 add, 2 archive
static mut ASEL: usize = 0;

fn items() -> &'static mut [Item; N] {
    unsafe { &mut *core::ptr::addr_of_mut!(ITEMS) }
}
fn arch() -> &'static mut [Item; A] {
    unsafe { &mut *core::ptr::addr_of_mut!(ARCH) }
}

fn make(t: &str, done: bool) -> Item {
    let mut it = EMPTY;
    let mut n = 0;
    for c in t.chars() {
        let w = c.len_utf8();
        if n + w > L || c == '\n' {
            break;
        }
        c.encode_utf8(&mut it.s[n..n + w]);
        n += w;
    }
    it.n = n;
    it.done = done;
    it
}
fn txt(it: &Item) -> &str {
    core::str::from_utf8(&it.s[..it.n]).unwrap_or("")
}

fn save() {
    let mut b = [0u8; N * (L + 2)];
    let mut n = 0;
    for it in &items()[..unsafe { CNT }] {
        b[n] = if it.done { b'1' } else { b'0' };
        b[n + 1..n + 1 + it.n].copy_from_slice(&it.s[..it.n]);
        b[n + 1 + it.n] = b'\n';
        n += it.n + 2;
    }
    prefs::set("todo", core::str::from_utf8(&b[..n]).unwrap_or(""));
    let mut c = [0u8; A * (L + 2)];
    let mut m = 0;
    for it in &arch()[..unsafe { ACNT }] {
        c[m] = b'1';
        c[m + 1..m + 1 + it.n].copy_from_slice(&it.s[..it.n]);
        c[m + 1 + it.n] = b'\n';
        m += it.n + 2;
    }
    prefs::set("arch", core::str::from_utf8(&c[..m]).unwrap_or(""));
}

fn load() {
    let mut b = [0u8; N * (L + 2)];
    for l in prefs::get("todo", &mut b).split('\n') {
        if l.len() > 1 && unsafe { CNT } < N {
            items()[unsafe { CNT }] = make(&l[1..], l.starts_with('1'));
            unsafe { CNT += 1 };
        }
    }
    let mut c = [0u8; A * (L + 2)];
    for l in prefs::get("arch", &mut c).split('\n') {
        if l.len() > 1 && unsafe { ACNT } < A {
            arch()[unsafe { ACNT }] = make(&l[1..], true);
            unsafe { ACNT += 1 };
        }
    }
}

fn init() {
    load();
}

fn archive_sel() {
    let (c, s) = unsafe { (CNT, SEL) };
    if s >= c {
        return;
    }
    let it = items()[s];
    // newest first; the oldest falls off when full
    let ac = unsafe { ACNT };
    let a = arch();
    let keep = if ac < A { ac } else { A - 1 };
    for i in (0..keep).rev() {
        a[i + 1] = a[i];
    }
    a[0] = it;
    unsafe { ACNT = keep + 1 };
    for i in s..c - 1 {
        items()[i] = items()[i + 1];
    }
    unsafe {
        CNT = c - 1;
        if SEL >= CNT && SEL > 0 {
            SEL -= 1;
        }
    }
}

fn row(y: i32, it: &Item, mark: bool, sel: bool, check: bool) {
    if sel {
        px::rect(8, y - 3, 464, 30, ink::RAISED);
    }
    if check {
        px::frame(16, y + 2, 20, 20, 2, ink::MID);
        if mark {
            px::line(19, y + 13, 25, y + 19, ink::OK);
            px::line(25, y + 19, 34, y + 5, ink::OK);
            px::line(19, y + 14, 25, y + 20, ink::OK);
            px::line(25, y + 20, 34, y + 6, ink::OK);
        }
    }
    let c = if mark { ink::DIM } else { ink::INK };
    let t = txt(it);
    let mut f = [0u8; 120];
    let t = weaver_phone::arabic::fit(t, px::T_13, 400, &mut f);
    let x = if weaver_phone::arabic::is_rtl(t) { 468 - px::text_width(t, px::T_13) } else { 50 };
    px::text(x, y, t, px::T_13, c);
}

fn render(_t: i32) {
    let mode = unsafe { MODE };
    let mut h = Buf::<40>::new();
    match mode {
        1 => {
            set_softkeys("Save", "Save", "Del");
            px::text(16, 10, "New task", px::T_15, ink::PINK);
            let mut b = [0u8; 120];
            let s = text::get(&mut b);
            px::frame(8, 60, 464, 44, 2, ink::STROKE_STRONG);
            if s.is_empty() {
                px::text(20, 70, "type here", px::T_13, ink::GHOST);
            } else {
                px::text(20, 70, s, px::T_13, ink::INK);
            }
            px::text(16, 130, "# abc / ABC / \u{0639}\u{0631}\u{0628}\u{064A}", px::T_11, ink::DIM);
            px::text(16, 160, "Red key: close", px::T_11, ink::GHOST);
        }
        2 => {
            set_softkeys("Clear", "", "Back");
            let ac = unsafe { ACNT };
            let _ = write!(h, "Archive ({ac})");
            px::text(16, 10, h.as_str(), px::T_15, ink::PINK);
            if ac == 0 {
                px::text(16, 70, "Nothing archived yet", px::T_13, ink::DIM);
            }
            let sel = unsafe { ASEL };
            let first = if sel > 9 { sel - 9 } else { 0 };
            for (r, i) in (first..ac).take(10).enumerate() {
                row(60 + r as i32 * 34, &arch()[i], true, i == sel, false);
            }
        }
        _ => {
            let (c, sel) = unsafe { (CNT, SEL) };
            set_softkeys("Add", "Check", "Back");
            let _ = write!(h, "To-Do ({c})");
            px::text(16, 10, h.as_str(), px::T_15, ink::PINK);
            if c == 0 {
                px::text(16, 70, "No tasks. Press Add.", px::T_13, ink::DIM);
            }
            let first = if sel > 8 { sel - 8 } else { 0 };
            for (r, i) in (first..c).take(9).enumerate() {
                let it = items()[i];
                row(60 + r as i32 * 34, &it, it.done, i == sel, true);
            }
            px::text(8, 372, "OK check  7 archive  * arch.all", px::T_11, ink::GHOST);
            px::text(8, 396, "# open archive", px::T_11, ink::GHOST);
        }
    }
}

fn on_key(k: i32) -> bool {
    match unsafe { MODE } {
        1 => match k {
            key::HASH => text::cycle_mode(),
            key::SOFT_L | key::OK => {
                text::commit();
                let mut b = [0u8; 120];
                let s = text::get(&mut b);
                if !s.is_empty() && unsafe { CNT } < N {
                    items()[unsafe { CNT }] = make(s, false);
                    unsafe { CNT += 1; SEL = CNT - 1 };
                    save();
                }
                unsafe { MODE = 0 };
            }
            key::SOFT_R => {
                let mut b = [0u8; 8];
                if text::get(&mut b).is_empty() {
                    unsafe { MODE = 0 };
                } else {
                    text::backspace();
                }
            }
            key::STAR => {
                text::key('*');
            }
            _ if (key::DIGIT..key::DIGIT + 10).contains(&k) => {
                text::key((b'0' + (k - key::DIGIT) as u8) as char);
            }
            _ => return false,
        },
        2 => {
            let ac = unsafe { ACNT };
            match k {
                key::UP => unsafe { ASEL = ASEL.saturating_sub(1) },
                key::DOWN => unsafe {
                    if ASEL + 1 < ac {
                        ASEL += 1
                    }
                },
                key::SOFT_L => {
                    unsafe { ACNT = 0; ASEL = 0 };
                    save();
                }
                key::SOFT_R | key::HASH => unsafe { MODE = 0 },
                _ => return false,
            }
        }
        _ => {
            let c = unsafe { CNT };
            match k {
                key::UP => unsafe { SEL = SEL.saturating_sub(1) },
                key::DOWN => unsafe {
                    if SEL + 1 < c {
                        SEL += 1
                    }
                },
                key::OK => {
                    let s = unsafe { SEL };
                    if s < c {
                        items()[s].done = !items()[s].done;
                        save();
                    }
                }
                key::SOFT_L => {
                    text::begin(L);
                    unsafe { MODE = 1 };
                }
                k if k == key::DIGIT + 7 => {
                    archive_sel();
                    save();
                }
                key::STAR => {
                    let mut i = 0;
                    while i < unsafe { CNT } {
                        if items()[i].done {
                            unsafe { SEL = i };
                            archive_sel();
                        } else {
                            i += 1;
                        }
                    }
                    unsafe { SEL = 0 };
                    save();
                }
                key::HASH => unsafe { MODE = 2 },
                _ => return false,
            }
        }
    }
    true
}

app! {
    manifest: r#"{"id":"todo","name":"To-Do","short":"TODO","group":"tools","capabilities":["screen","prefs","text.input"],"perms":[]}"#,
    init: init,
    render: render,
    on_key: on_key,
}
