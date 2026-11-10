//! Source text to tokens.

use alloc::string::String;
use alloc::vec::Vec;

use super::Error;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    /// Punctuation and operators, e.g. "(", "==", "+=".
    P(&'static str),
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub tok: Tok,
    pub line: u32,
}

/// Longest first, so "==" wins over "=".
const PUNCT: [&str; 34] = [
    "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "%=", "++", "--", "(", ")", "{", "}", "[", "]", ",",
    ";", ":", ".", "=", "<", ">", "+", "-", "*", "/", "%", "!", "?", "&",
];

/// Source files larger than this are refused (the phone keeps the AST in RAM).
pub const MAX_SOURCE: usize = 64 * 1024;

pub fn lex(src: &str) -> Result<Vec<Token>, Error> {
    if src.len() > MAX_SOURCE {
        return Err(Error::new(0, "the app is too big (64 KB at most)"));
    }
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    let mut line = 1u32;
    while i < b.len() {
        let c = b[i];
        if c == b'\n' {
            line += 1;
            i += 1;
            continue;
        }
        if c == b' ' || c == b'\t' || c == b'\r' {
            i += 1;
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'/') || c == b'#' && b.get(i + 1) == Some(&b'!') {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == b'/' && b.get(i + 1) == Some(&b'*') {
            i += 2;
            loop {
                if i + 1 >= b.len() {
                    return Err(Error::new(line, "comment is not closed (missing */)"));
                }
                if b[i] == b'\n' {
                    line += 1;
                }
                if b[i] == b'*' && b[i + 1] == b'/' {
                    i += 2;
                    break;
                }
                i += 1;
            }
            continue;
        }
        if c.is_ascii_digit() || c == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit()) {
            let start = i;
            if c == b'0' && matches!(b.get(i + 1), Some(b'x') | Some(b'X')) {
                i += 2;
                let hs = i;
                while i < b.len() && b[i].is_ascii_hexdigit() {
                    i += 1;
                }
                if i == hs {
                    return Err(Error::new(line, "bad hex number"));
                }
                let v = u64::from_str_radix(&src[hs..i], 16).map_err(|_| Error::new(line, "hex number too big"))?;
                out.push(Token { tok: Tok::Num(v as f64), line });
                continue;
            }
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i < b.len() && b[i] == b'.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit()) {
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    i = j;
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                }
            }
            let v: f64 = src[start..i].parse().map_err(|_| Error::new(line, "bad number"))?;
            out.push(Token { tok: Tok::Num(v), line });
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            out.push(Token { tok: Tok::Ident(String::from(&src[start..i])), line });
            continue;
        }
        if c == b'"' || c == b'\'' {
            let q = c;
            let start_line = line;
            i += 1;
            let mut s = String::new();
            loop {
                if i >= b.len() {
                    return Err(Error::new(start_line, "text is not closed (missing quote)"));
                }
                let ch = b[i];
                if ch == q {
                    i += 1;
                    break;
                }
                if ch == b'\n' {
                    return Err(Error::new(start_line, "text is not closed before the end of the line"));
                }
                if ch == b'\\' {
                    let e = *b.get(i + 1).ok_or_else(|| Error::new(line, "bad escape"))?;
                    match e {
                        b'n' => s.push('\n'),
                        b't' => s.push('\t'),
                        b'\\' => s.push('\\'),
                        b'"' => s.push('"'),
                        b'\'' => s.push('\''),
                        b'0' => s.push('\0'),
                        _ => return Err(Error::new(line, "unknown escape (use \\n \\t \\\\ \\\" \\')")),
                    }
                    i += 2;
                    continue;
                }
                // Copy one UTF-8 character.
                let len = utf8_len(ch);
                let end = (i + len).min(b.len());
                s.push_str(core::str::from_utf8(&b[i..end]).map_err(|_| Error::new(line, "bad text encoding"))?);
                i = end;
            }
            out.push(Token { tok: Tok::Str(s), line });
            continue;
        }
        let rest = &src[i..];
        match PUNCT.iter().find(|p| rest.starts_with(**p)) {
            Some(p) => {
                out.push(Token { tok: Tok::P(p), line });
                i += p.len();
            }
            None => {
                let ch = rest.chars().next().unwrap_or('?');
                return Err(Error::new(line, alloc::format!("unexpected character '{ch}'")));
            }
        }
    }
    out.push(Token { tok: Tok::Eof, line });
    Ok(out)
}

fn utf8_len(b: u8) -> usize {
    match b {
        0xF0..=0xFF => 4,
        0xE0..=0xEF => 3,
        0xC0..=0xDF => 2,
        _ => 1,
    }
}
