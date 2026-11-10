//! Values: nil, booleans, numbers, text, lists and maps. Lists and maps are
//! shared by reference (like JavaScript or Python); `==` compares them by
//! content.

use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;
use core::cell::RefCell;
use core::fmt::Write;

pub type List = Rc<RefCell<Vec<Value>>>;
/// Keys keep their insertion order.
pub type Map = Rc<RefCell<Vec<(Rc<str>, Value)>>>;

#[derive(Clone, Debug, Default)]
pub enum Value {
    #[default]
    Nil,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    List(List),
    Map(Map),
}

/// Dropping a deeply nested list (`l = [l]` in a loop) would recurse once
/// per level and overflow the phone's stack. Take the children out and
/// drop them from a loop instead.
impl Drop for Value {
    fn drop(&mut self) {
        let mut stack: Vec<Value> = Vec::new();
        take_children(self, &mut stack);
        while let Some(mut v) = stack.pop() {
            take_children(&mut v, &mut stack);
            // `v` now has no children left that only it owned.
        }
    }
}

fn take_children(v: &mut Value, stack: &mut Vec<Value>) {
    match v {
        Value::List(l) if Rc::strong_count(l) == 1 => {
            if let Ok(mut b) = l.try_borrow_mut() {
                stack.append(&mut b);
            }
        }
        Value::Map(m) if Rc::strong_count(m) == 1 => {
            if let Ok(mut b) = m.try_borrow_mut() {
                stack.extend(b.drain(..).map(|(_, x)| x));
            }
        }
        _ => {}
    }
}

impl Value {
    pub fn str(s: &str) -> Value {
        Value::Str(Rc::from(s))
    }

    pub fn string(s: String) -> Value {
        Value::Str(Rc::from(s))
    }

    pub fn list(v: Vec<Value>) -> Value {
        Value::List(Rc::new(RefCell::new(v)))
    }

    pub fn map(v: Vec<(Rc<str>, Value)>) -> Value {
        Value::Map(Rc::new(RefCell::new(v)))
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Nil => "nil",
            Value::Bool(_) => "bool",
            Value::Num(_) => "number",
            Value::Str(_) => "text",
            Value::List(_) => "list",
            Value::Map(_) => "map",
        }
    }

    /// nil, false, 0 and "" are false; everything else is true.
    pub fn truthy(&self) -> bool {
        match self {
            Value::Nil => false,
            Value::Bool(b) => *b,
            Value::Num(n) => *n != 0.0,
            Value::Str(s) => !s.is_empty(),
            _ => true,
        }
    }

    pub fn as_num(&self) -> Option<f64> {
        match self {
            Value::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// Text form, as `str()` gives it.
    pub fn to_text(&self) -> String {
        let mut s = String::new();
        self.write_text(&mut s, 0);
        s
    }

    fn write_text(&self, out: &mut String, depth: u32) {
        // Shared or cyclic lists could print exponentially much; stop at
        // the text limit.
        if out.len() > super::builtins::MAX_TEXT {
            return;
        }
        match self {
            Value::Nil => out.push_str("nil"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Num(n) => out.push_str(&fmt_num(*n)),
            Value::Str(s) => out.push_str(s),
            Value::List(l) => {
                if depth > 8 {
                    out.push_str("[...]");
                    return;
                }
                out.push('[');
                for (i, v) in l.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    v.write_text(out, depth + 1);
                }
                out.push(']');
            }
            Value::Map(m) => {
                if depth > 8 {
                    out.push_str("{...}");
                    return;
                }
                out.push('{');
                for (i, (k, v)) in m.borrow().iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(k);
                    out.push_str(": ");
                    v.write_text(out, depth + 1);
                }
                out.push('}');
            }
        }
    }

    /// Content equality (numbers by value, lists and maps item by item).
    pub fn equals(&self, other: &Value) -> bool {
        let mut budget = 100_000u32;
        self.eq_depth(other, 0, &mut budget)
    }

    /// Visits at most `budget` values (shared lists could fan out
    /// exponentially); past that the values count as different.
    fn eq_depth(&self, other: &Value, depth: u32, budget: &mut u32) -> bool {
        if depth > 16 || *budget == 0 {
            return false;
        }
        *budget -= 1;
        match (self, other) {
            (Value::Nil, Value::Nil) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Num(a), Value::Num(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::List(a), Value::List(b)) => {
                if Rc::ptr_eq(a, b) {
                    return true;
                }
                let (a, b) = (a.borrow(), b.borrow());
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.eq_depth(y, depth + 1, budget))
            }
            (Value::Map(a), Value::Map(b)) => {
                if Rc::ptr_eq(a, b) {
                    return true;
                }
                let (a, b) = (a.borrow(), b.borrow());
                a.len() == b.len()
                    && a.iter().all(|(k, v)| b.iter().any(|(k2, v2)| k == k2 && v.eq_depth(v2, depth + 1, budget)))
            }
            _ => false,
        }
    }
}

pub fn map_get(m: &Map, key: &str) -> Value {
    m.borrow().iter().find(|(k, _)| &**k == key).map(|(_, v)| v.clone()).unwrap_or(Value::Nil)
}

pub fn map_set(m: &Map, key: &str, v: Value) {
    let mut m = m.borrow_mut();
    if let Some(slot) = m.iter_mut().find(|(k, _)| &**k == key) {
        slot.1 = v;
    } else {
        m.push((Rc::from(key), v));
    }
}

/// Numbers print without a trailing ".0"; fractions with up to 6 decimals.
pub fn fmt_num(n: f64) -> String {
    if n.is_nan() {
        return String::from("nan");
    }
    if n.is_infinite() {
        return String::from(if n > 0.0 { "inf" } else { "-inf" });
    }
    if n == libm::trunc(n) && libm::fabs(n) < 1e15 {
        let mut s = String::new();
        let _ = write!(s, "{}", n as i64);
        return s;
    }
    let mut s = String::new();
    let _ = write!(s, "{:.6}", n);
    while s.ends_with('0') {
        s.pop();
    }
    if s.ends_with('.') {
        s.pop();
    }
    if s == "-0" {
        s = String::from("0");
    }
    s
}

/// Strict number syntax shared with the hub's checker: optional sign,
/// digits with an optional fraction, optional exponent. Spaces around are
/// allowed. Anything else is not a number.
pub fn parse_num(s: &str) -> Option<f64> {
    let t = s.trim();
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let ds = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let mut digits = i - ds;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let fs = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        digits += i - fs;
    }
    if digits == 0 {
        return None;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let es = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == es {
            return None;
        }
    }
    if i != b.len() {
        return None;
    }
    t.parse().ok()
}

/// Rough work size of a value, for charging steps: items in a list or map,
/// or 16 bytes of text per unit.
pub fn size(v: &Value) -> u32 {
    match v {
        Value::Str(s) => (s.len() / 16) as u32,
        Value::List(l) => l.try_borrow().map(|b| b.len() as u32).unwrap_or(0),
        Value::Map(m) => m.try_borrow().map(|b| b.len() as u32).unwrap_or(0),
        _ => 0,
    }
}
