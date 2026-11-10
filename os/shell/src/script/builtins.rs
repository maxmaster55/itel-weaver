//! Built-in functions. `PURE_FNS` need nothing from the phone; `HOST_FNS`
//! (drawing, sound, storage...) are carried out by the [`super::Host`].
//! Each entry is (name, fewest arguments, most arguments).

use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::cmp::Ordering;

use super::value::{fmt_num, map_get, parse_num, Value};

pub const MAX_LIST: usize = 20_000;
pub const MAX_TEXT: usize = 100_000;

pub const PURE_FNS: [(&str, u8, u8); 51] = [
    ("len", 1, 1),
    ("str", 1, 1),
    ("num", 1, 1),
    ("int", 1, 1),
    ("floor", 1, 1),
    ("ceil", 1, 1),
    ("round", 1, 1),
    ("abs", 1, 1),
    ("min", 1, 255),
    ("max", 1, 255),
    ("sqrt", 1, 1),
    ("pow", 2, 2),
    ("sin", 1, 1),
    ("cos", 1, 1),
    ("atan2", 2, 2),
    ("rand", 0, 2),
    ("clamp", 3, 3),
    ("push", 2, 2),
    ("pop", 1, 1),
    ("insert", 3, 3),
    ("remove", 2, 2),
    ("contains", 2, 2),
    ("index_of", 2, 2),
    ("slice", 2, 3),
    ("keys", 1, 1),
    ("values", 1, 1),
    ("has", 2, 2),
    ("del", 2, 2),
    ("split", 1, 2),
    ("join", 1, 2),
    ("upper", 1, 1),
    ("lower", 1, 1),
    ("trim", 1, 1),
    ("replace", 3, 3),
    ("starts_with", 2, 2),
    ("ends_with", 2, 2),
    ("repeat", 2, 2),
    ("pad_start", 2, 3),
    ("pad_end", 2, 3),
    ("fixed", 2, 2),
    ("range", 1, 3),
    ("sort", 1, 1),
    ("reverse", 1, 1),
    ("type", 1, 1),
    ("code", 1, 1),
    ("chr", 1, 1),
    ("copy", 1, 1),
    ("sign", 1, 1),
    ("is_num", 1, 1),
    ("tan", 1, 1),
    ("log", 1, 1),
];

pub const HOST_FNS: [(&str, u8, u8); 27] = [
    ("clear", 0, 1),
    ("rect", 4, 5),
    ("frame", 4, 5),
    ("circle", 3, 4),
    ("pixel", 2, 3),
    ("line", 4, 5),
    ("text", 3, 4),
    ("label", 3, 4),
    ("mono", 3, 4),
    ("big", 3, 4),
    ("ctext", 2, 3),
    ("wrap", 4, 5),
    ("text_width", 1, 1),
    ("line_height", 0, 0),
    ("title", 1, 1),
    ("panel", 4, 5),
    ("glow", 4, 6),
    ("menu", 3, 3),
    ("softkeys", 1, 3),
    ("toast", 1, 1),
    ("beep", 0, 1),
    ("exit", 0, 0),
    ("prompt", 2, 3),
    ("time", 0, 0),
    ("now", 0, 0),
    ("save", 2, 2),
    ("load", 1, 2),
];

type R = Result<Value, String>;

fn num(v: &Value, f: &str) -> Result<f64, String> {
    v.as_num().ok_or_else(|| format!("{f} needs a number, not {}", v.type_name()))
}

/// Whole numbers for built-ins are kept within 32 bits, so no arithmetic
/// on them can overflow.
const INT_MAX: f64 = 2147483647.0;

fn int(v: &Value, f: &str) -> Result<i64, String> {
    let n = num(v, f)?;
    if n != libm::trunc(n) || !n.is_finite() {
        return Err(format!("{f} needs a whole number, not {}", fmt_num(n)));
    }
    if !(-INT_MAX..=INT_MAX).contains(&n) {
        return Err(format!("{f} needs a number between -2147483647 and 2147483647"));
    }
    Ok(n as i64)
}

fn text<'a>(v: &'a Value, f: &str) -> Result<&'a Rc<str>, String> {
    match v {
        Value::Str(s) => Ok(s),
        _ => Err(format!("{f} needs text, not {}", v.type_name())),
    }
}

fn check_len(n: usize) -> Result<(), String> {
    if n > MAX_LIST {
        Err(format!("list too long (more than {MAX_LIST} items)"))
    } else {
        Ok(())
    }
}

fn check_text(s: String) -> R {
    if s.len() > MAX_TEXT {
        Err(String::from("text too long"))
    } else {
        Ok(Value::string(s))
    }
}

/// Python-style index: negative counts from the end. None when out of range.
pub fn norm_index(i: i64, len: usize) -> Option<usize> {
    let j = if i < 0 { i + len as i64 } else { i };
    if j >= 0 && (j as usize) < len {
        Some(j as usize)
    } else {
        None
    }
}

fn slice_bounds(a: i64, b: Option<i64>, len: usize) -> (usize, usize) {
    let fix = |i: i64| -> usize {
        let j = if i < 0 { i + len as i64 } else { i };
        j.clamp(0, len as i64) as usize
    };
    let s = fix(a);
    let e = b.map(fix).unwrap_or(len);
    (s, e.max(s))
}

pub fn compare(a: &Value, b: &Value) -> Result<Ordering, String> {
    match (a, b) {
        (Value::Num(x), Value::Num(y)) => Ok(x.partial_cmp(y).unwrap_or(Ordering::Equal)),
        (Value::Str(x), Value::Str(y)) => Ok(x.cmp(y)),
        _ => Err(format!("cannot compare {} with {}", a.type_name(), b.type_name())),
    }
}

/// xorshift32; never zero.
pub fn next_rand(state: &mut u32) -> u32 {
    let mut x = *state;
    if x == 0 {
        x = 0x9E37_79B9;
    }
    x ^= x << 13;
    x ^= x >> 17;
    x ^= x << 5;
    *state = x;
    x
}

fn rand_below(state: &mut u32, n: i64) -> i64 {
    ((next_rand(state) as u64 * n as u64) >> 32) as i64
}

pub fn call_pure(id: usize, a: &[Value], rng: &mut u32) -> R {
    let name = PURE_FNS[id].0;
    let f = name;
    Ok(match name {
        "len" => Value::Num(match &a[0] {
            Value::Str(s) => s.chars().count() as f64,
            Value::List(l) => l.borrow().len() as f64,
            Value::Map(m) => m.borrow().len() as f64,
            v => return Err(format!("len needs text, a list or a map, not {}", v.type_name())),
        }),
        "str" => check_text(a[0].to_text())?,
        "num" => match &a[0] {
            Value::Num(n) => Value::Num(*n),
            Value::Str(s) => parse_num(s).map(Value::Num).unwrap_or(Value::Nil),
            Value::Bool(b) => Value::Num(if *b { 1.0 } else { 0.0 }),
            _ => Value::Nil,
        },
        "int" => match &a[0] {
            Value::Num(n) => Value::Num(libm::trunc(*n)),
            Value::Str(s) => parse_num(s).map(|n| Value::Num(libm::trunc(n))).unwrap_or(Value::Nil),
            Value::Bool(b) => Value::Num(if *b { 1.0 } else { 0.0 }),
            _ => Value::Nil,
        },
        "is_num" => Value::Bool(matches!(&a[0], Value::Num(_)) || matches!(&a[0], Value::Str(s) if parse_num(s).is_some())),
        "floor" => Value::Num(libm::floor(num(&a[0], f)?)),
        "ceil" => Value::Num(libm::ceil(num(&a[0], f)?)),
        "round" => Value::Num(libm::floor(num(&a[0], f)? + 0.5)),
        "abs" => Value::Num(libm::fabs(num(&a[0], f)?)),
        "sign" => {
            let n = num(&a[0], f)?;
            Value::Num(if n > 0.0 { 1.0 } else if n < 0.0 { -1.0 } else { 0.0 })
        }
        "sqrt" => Value::Num(libm::sqrt(num(&a[0], f)?)),
        "pow" => Value::Num(libm::pow(num(&a[0], f)?, num(&a[1], f)?)),
        "sin" => Value::Num(libm::sin(num(&a[0], f)?)),
        "cos" => Value::Num(libm::cos(num(&a[0], f)?)),
        "tan" => Value::Num(libm::tan(num(&a[0], f)?)),
        "log" => Value::Num(libm::log(num(&a[0], f)?)),
        "atan2" => Value::Num(libm::atan2(num(&a[0], f)?, num(&a[1], f)?)),
        "clamp" => {
            let (x, lo, hi) = (num(&a[0], f)?, num(&a[1], f)?, num(&a[2], f)?);
            Value::Num(if x < lo { lo } else if x > hi { hi } else { x })
        }
        "min" | "max" => {
            let items: Vec<Value> = if a.len() == 1 {
                match &a[0] {
                    Value::List(l) => l.borrow().clone(),
                    v => alloc::vec![v.clone()],
                }
            } else {
                a.to_vec()
            };
            let mut best: Option<f64> = None;
            for v in &items {
                let n = num(v, f)?;
                best = Some(match best {
                    None => n,
                    Some(b) if (name == "min") == (n < b) => n,
                    Some(b) => b,
                });
            }
            best.map(Value::Num).ok_or_else(|| format!("{f} of an empty list"))?
        }
        "rand" => match a.len() {
            0 => Value::Num(next_rand(rng) as f64 / 4294967296.0),
            1 => {
                let n = int(&a[0], f)?;
                if n <= 0 {
                    return Err(String::from("rand(n) needs n above 0"));
                }
                Value::Num(rand_below(rng, n) as f64)
            }
            _ => {
                let (lo, hi) = (int(&a[0], f)?, int(&a[1], f)?);
                if hi < lo {
                    return Err(String::from("rand(a, b) needs a <= b"));
                }
                Value::Num((lo + rand_below(rng, hi - lo + 1)) as f64)
            }
        },
        "push" => match &a[0] {
            Value::List(l) => {
                check_len(l.borrow().len() + 1)?;
                l.borrow_mut().push(a[1].clone());
                a[0].clone()
            }
            v => return Err(format!("push needs a list, not {}", v.type_name())),
        },
        "pop" => match &a[0] {
            Value::List(l) => l.borrow_mut().pop().unwrap_or(Value::Nil),
            v => return Err(format!("pop needs a list, not {}", v.type_name())),
        },
        "insert" => match &a[0] {
            Value::List(l) => {
                let len = l.borrow().len();
                check_len(len + 1)?;
                let i = int(&a[1], f)?;
                let i = if i < 0 { (i + len as i64).max(0) } else { i.min(len as i64) } as usize;
                l.borrow_mut().insert(i, a[2].clone());
                a[0].clone()
            }
            v => return Err(format!("insert needs a list, not {}", v.type_name())),
        },
        "remove" => match &a[0] {
            Value::List(l) => {
                let len = l.borrow().len();
                let i = int(&a[1], f)?;
                match norm_index(i, len) {
                    Some(i) => l.borrow_mut().remove(i),
                    None => return Err(format!("remove: index {i} is outside the list (length {len})")),
                }
            }
            v => return Err(format!("remove needs a list, not {}", v.type_name())),
        },
        "contains" => Value::Bool(match &a[0] {
            Value::List(l) => l.borrow().iter().any(|x| x.equals(&a[1])),
            Value::Str(s) => s.contains(a[1].to_text().as_str()),
            Value::Map(m) => m.borrow().iter().any(|(k, _)| **k == *a[1].to_text()),
            v => return Err(format!("contains needs a list, text or map, not {}", v.type_name())),
        }),
        "index_of" => Value::Num(match &a[0] {
            Value::List(l) => l.borrow().iter().position(|x| x.equals(&a[1])).map(|i| i as f64).unwrap_or(-1.0),
            Value::Str(s) => {
                let needle = a[1].to_text();
                match s.find(needle.as_str()) {
                    Some(b) => s[..b].chars().count() as f64,
                    None => -1.0,
                }
            }
            v => return Err(format!("index_of needs a list or text, not {}", v.type_name())),
        }),
        "slice" => {
            let start = int(&a[1], f)?;
            let end = if a.len() > 2 && !matches!(a[2], Value::Nil) { Some(int(&a[2], f)?) } else { None };
            match &a[0] {
                Value::List(l) => {
                    let l = l.borrow();
                    let (s, e) = slice_bounds(start, end, l.len());
                    Value::list(l[s..e].to_vec())
                }
                Value::Str(t) => {
                    let n = t.chars().count();
                    let (s, e) = slice_bounds(start, end, n);
                    Value::string(t.chars().skip(s).take(e - s).collect())
                }
                v => return Err(format!("slice needs a list or text, not {}", v.type_name())),
            }
        }
        "keys" => match &a[0] {
            Value::Map(m) => Value::list(m.borrow().iter().map(|(k, _)| Value::Str(k.clone())).collect()),
            v => return Err(format!("keys needs a map, not {}", v.type_name())),
        },
        "values" => match &a[0] {
            Value::Map(m) => Value::list(m.borrow().iter().map(|(_, v)| v.clone()).collect()),
            v => return Err(format!("values needs a map, not {}", v.type_name())),
        },
        "has" => match &a[0] {
            Value::Map(m) => {
                let k = a[1].to_text();
                Value::Bool(m.borrow().iter().any(|(x, _)| **x == *k))
            }
            v => return Err(format!("has needs a map, not {}", v.type_name())),
        },
        "del" => match &a[0] {
            Value::Map(m) => {
                let k = a[1].to_text();
                let old = map_get(m, &k);
                m.borrow_mut().retain(|(x, _)| **x != *k);
                old
            }
            v => return Err(format!("del needs a map, not {}", v.type_name())),
        },
        "split" => {
            let s = text(&a[0], f)?;
            let parts: Vec<Value> = if a.len() == 1 {
                s.split_whitespace().map(Value::str).collect()
            } else {
                let sep = text(&a[1], f)?;
                if sep.is_empty() {
                    s.chars().map(|c| Value::string(c.to_string())).collect()
                } else {
                    s.split(&**sep).map(Value::str).collect()
                }
            };
            check_len(parts.len())?;
            Value::list(parts)
        }
        "join" => match &a[0] {
            Value::List(l) => {
                let sep = if a.len() > 1 { text(&a[1], f)?.to_string() } else { String::new() };
                let mut out = String::new();
                for (i, v) in l.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(&sep);
                    }
                    out.push_str(&v.to_text());
                    if out.len() > MAX_TEXT {
                        return Err(String::from("text too long"));
                    }
                }
                Value::string(out)
            }
            v => return Err(format!("join needs a list, not {}", v.type_name())),
        },
        "upper" => Value::string(text(&a[0], f)?.to_uppercase()),
        "lower" => Value::string(text(&a[0], f)?.to_lowercase()),
        "trim" => Value::str(text(&a[0], f)?.trim()),
        "replace" => {
            let s = text(&a[0], f)?;
            let from = a[1].to_text();
            let to = a[2].to_text();
            if from.is_empty() {
                return Err(String::from("replace needs something to look for"));
            }
            // Size the result before building it.
            let hits = s.matches(from.as_str()).count();
            if s.len() - hits * from.len() + hits * to.len() > MAX_TEXT {
                return Err(String::from("text too long"));
            }
            Value::string(s.replace(from.as_str(), &to))
        }
        "starts_with" => Value::Bool(text(&a[0], f)?.starts_with(a[1].to_text().as_str())),
        "ends_with" => Value::Bool(text(&a[0], f)?.ends_with(a[1].to_text().as_str())),
        "repeat" => {
            let s = text(&a[0], f)?;
            let n = int(&a[1], f)?.max(0) as usize;
            if s.len().saturating_mul(n) > MAX_TEXT {
                return Err(String::from("text too long"));
            }
            Value::string(s.repeat(n))
        }
        "pad_start" | "pad_end" => {
            let s = a[0].to_text();
            let n = int(&a[1], f)?.clamp(0, 1000) as usize;
            let ch = if a.len() > 2 { a[2].to_text() } else { String::from(" ") };
            let fill = ch.chars().next().unwrap_or(' ');
            let have = s.chars().count();
            if have >= n {
                Value::string(s)
            } else {
                let pad: String = core::iter::repeat_n(fill, n - have).collect();
                Value::string(if name == "pad_start" { pad + &s } else { s + &pad })
            }
        }
        "fixed" => {
            let x = num(&a[0], f)?;
            let d = int(&a[1], f)?.clamp(0, 10) as usize;
            if !x.is_finite() {
                Value::string(fmt_num(x))
            } else {
                let mut s = format!("{:.*}", d, x);
                if s.starts_with('-') && s[1..].bytes().all(|c| c == b'0' || c == b'.') {
                    s.remove(0);
                }
                Value::string(s)
            }
        }
        "range" => {
            let (lo, hi, step) = match a.len() {
                1 => (0, int(&a[0], f)?, 1),
                2 => (int(&a[0], f)?, int(&a[1], f)?, 1),
                _ => (int(&a[0], f)?, int(&a[1], f)?, int(&a[2], f)?),
            };
            if step == 0 {
                return Err(String::from("range step cannot be 0"));
            }
            let count = if step > 0 { (hi - lo + step - 1).max(0) / step } else { (lo - hi - step - 1).max(0) / -step };
            check_len(count as usize)?;
            Value::list((0..count).map(|i| Value::Num((lo + i * step) as f64)).collect())
        }
        "sort" => match &a[0] {
            Value::List(l) => {
                {
                    let v = l.borrow();
                    let all_num = v.iter().all(|x| matches!(x, Value::Num(_)));
                    let all_str = v.iter().all(|x| matches!(x, Value::Str(_)));
                    if !all_num && !all_str {
                        return Err(String::from("sort needs a list of only numbers or only text"));
                    }
                }
                l.borrow_mut().sort_by(|x, y| compare(x, y).unwrap_or(Ordering::Equal));
                a[0].clone()
            }
            v => return Err(format!("sort needs a list, not {}", v.type_name())),
        },
        "reverse" => match &a[0] {
            Value::List(l) => {
                l.borrow_mut().reverse();
                a[0].clone()
            }
            Value::Str(s) => Value::string(s.chars().rev().collect()),
            v => return Err(format!("reverse needs a list or text, not {}", v.type_name())),
        },
        "type" => Value::str(a[0].type_name()),
        "code" => {
            let s = text(&a[0], f)?;
            s.chars().next().map(|c| Value::Num(c as u32 as f64)).unwrap_or(Value::Nil)
        }
        "chr" => {
            let n = int(&a[0], f)?;
            let c = u32::try_from(n).ok().and_then(char::from_u32).ok_or_else(|| String::from("chr: not a character code"))?;
            Value::string(c.to_string())
        }
        "copy" => match &a[0] {
            Value::List(l) => Value::list(l.borrow().clone()),
            Value::Map(m) => Value::map(m.borrow().clone()),
            v => v.clone(),
        },
        _ => return Err(format!("{name} is not available")),
    })
}
