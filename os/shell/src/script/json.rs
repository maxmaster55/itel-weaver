//! JSON for `save`/`load`: an app's saved data is one JSON object per app.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use super::value::{fmt_num, Value};

/// Largest saved-data file.
pub const MAX_JSON: usize = 200 * 1024;

/// JSON text, or None when it would be longer than `MAX_JSON`.
pub fn to_json(v: &Value) -> Option<String> {
    let mut s = String::new();
    write(v, &mut s, 0);
    (s.len() <= MAX_JSON).then_some(s)
}

fn write(v: &Value, out: &mut String, depth: u32) {
    if out.len() > MAX_JSON {
        return;
    }
    if depth > 32 {
        out.push_str("null");
        return;
    }
    match v {
        Value::Nil => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Num(n) => {
            if n.is_finite() {
                // Shortest text that reads back exactly (str() rounds).
                if *n == libm::trunc(*n) && libm::fabs(*n) < 1e15 {
                    out.push_str(&fmt_num(*n))
                } else {
                    let _ = write!(out, "{}", n);
                }
            } else {
                out.push_str("null")
            }
        }
        Value::Str(s) => quote(s, out),
        Value::List(l) => {
            out.push('[');
            for (i, x) in l.borrow().iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(x, out, depth + 1);
            }
            out.push(']');
        }
        Value::Map(m) => {
            out.push('{');
            for (i, (k, x)) in m.borrow().iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                quote(k, out);
                out.push(':');
                write(x, out, depth + 1);
            }
            out.push('}');
        }
    }
}

fn quote(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Parse JSON. None on any error (a damaged save file loads as empty).
pub fn from_json(s: &str) -> Option<Value> {
    let b = s.as_bytes();
    let mut i = 0;
    let v = parse(b, &mut i, 0)?;
    skip_ws(b, &mut i);
    (i == b.len()).then_some(v)
}

fn skip_ws(b: &[u8], i: &mut usize) {
    while *i < b.len() && matches!(b[*i], b' ' | b'\n' | b'\r' | b'\t') {
        *i += 1;
    }
}

fn parse(b: &[u8], i: &mut usize, depth: u32) -> Option<Value> {
    if depth > 32 {
        return None;
    }
    skip_ws(b, i);
    match *b.get(*i)? {
        b'n' => lit(b, i, "null", Value::Nil),
        b't' => lit(b, i, "true", Value::Bool(true)),
        b'f' => lit(b, i, "false", Value::Bool(false)),
        b'"' => Some(Value::string(string(b, i)?)),
        b'[' => {
            *i += 1;
            let mut items = Vec::new();
            skip_ws(b, i);
            if b.get(*i) == Some(&b']') {
                *i += 1;
                return Some(Value::list(items));
            }
            loop {
                items.push(parse(b, i, depth + 1)?);
                skip_ws(b, i);
                match *b.get(*i)? {
                    b',' => *i += 1,
                    b']' => {
                        *i += 1;
                        return Some(Value::list(items));
                    }
                    _ => return None,
                }
            }
        }
        b'{' => {
            *i += 1;
            let mut items: Vec<(Rc<str>, Value)> = Vec::new();
            skip_ws(b, i);
            if b.get(*i) == Some(&b'}') {
                *i += 1;
                return Some(Value::map(items));
            }
            loop {
                skip_ws(b, i);
                if b.get(*i) != Some(&b'"') {
                    return None;
                }
                let k = string(b, i)?;
                skip_ws(b, i);
                if b.get(*i) != Some(&b':') {
                    return None;
                }
                *i += 1;
                let v = parse(b, i, depth + 1)?;
                if let Some(slot) = items.iter_mut().find(|(x, _)| **x == *k) {
                    slot.1 = v;
                } else {
                    items.push((Rc::from(k.as_str()), v));
                }
                skip_ws(b, i);
                match *b.get(*i)? {
                    b',' => *i += 1,
                    b'}' => {
                        *i += 1;
                        return Some(Value::map(items));
                    }
                    _ => return None,
                }
            }
        }
        _ => {
            let start = *i;
            while *i < b.len() && matches!(b[*i], b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9') {
                *i += 1;
            }
            let t = core::str::from_utf8(&b[start..*i]).ok()?;
            t.parse::<f64>().ok().map(Value::Num)
        }
    }
}

fn lit(b: &[u8], i: &mut usize, word: &str, v: Value) -> Option<Value> {
    if b[*i..].starts_with(word.as_bytes()) {
        *i += word.len();
        Some(v)
    } else {
        None
    }
}

fn string(b: &[u8], i: &mut usize) -> Option<String> {
    *i += 1; // opening quote
    let mut out: Vec<u8> = Vec::new();
    loop {
        let c = *b.get(*i)?;
        *i += 1;
        match c {
            b'"' => return String::from_utf8(out).ok(),
            b'\\' => {
                let e = *b.get(*i)?;
                *i += 1;
                match e {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    b'b' => out.push(8),
                    b'f' => out.push(12),
                    b'/' => out.push(b'/'),
                    b'\\' => out.push(b'\\'),
                    b'"' => out.push(b'"'),
                    b'u' => {
                        let h = core::str::from_utf8(b.get(*i..*i + 4)?).ok()?;
                        let mut cp = u32::from_str_radix(h, 16).ok()?;
                        *i += 4;
                        if (0xD800..0xDC00).contains(&cp) && b.get(*i..*i + 2) == Some(b"\\u") {
                            let h2 = core::str::from_utf8(b.get(*i + 2..*i + 6)?).ok()?;
                            let lo = u32::from_str_radix(h2, 16).ok()?;
                            if (0xDC00..0xE000).contains(&lo) {
                                cp = 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00);
                                *i += 6;
                            }
                        }
                        let ch = char::from_u32(cp).unwrap_or('\u{FFFD}');
                        let mut buf = [0u8; 4];
                        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    _ => return None,
                }
            }
            c => out.push(c),
        }
    }
}
