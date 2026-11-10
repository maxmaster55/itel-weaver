//! Weave: the small language WeaverOS apps are written in.
//!
//! An app is one text file (`.wapp`). It is short enough for an agent to
//! write in one go and for the phone to run with a tree-walking
//! interpreter. The language and every built-in function are specified in
//! `docs/34-weave-apps.md`; `apps/itel-hub/weave.py` is a second
//! implementation of the same spec that the app builder uses to check
//! generated apps before they reach the phone. Keep the two in step: the
//! shared examples in `apps/weave/` are run by both test suites.
//!
//! - `lex` and `parse` turn source into an AST; `resolve` binds every name
//!   to a local slot, a global slot, a function or a built-in, so typos are
//!   reported when the app is opened, not halfway through a game.
//! - `Vm` runs it. Each call into the app has a step budget, so an endless
//!   loop shows an error instead of freezing the phone.
//! - Drawing and other phone services go through the [`Host`] trait.

mod builtins;
mod json;
mod lex;
mod parse;
mod value;
mod vm;

pub use builtins::{HOST_FNS, PURE_FNS};
pub use json::{from_json, to_json, MAX_JSON};
pub use parse::Program;
pub use value::{map_get, map_set, Value};
pub use vm::{set_mem_probe, Host, Vm};

use alloc::string::String;

/// An error with the source line it happened on (1-based; 0 = unknown).
#[derive(Clone, Debug, PartialEq)]
pub struct Error {
    pub line: u32,
    pub msg: String,
}

impl Error {
    pub fn new(line: u32, msg: impl Into<String>) -> Self {
        Error { line, msg: msg.into() }
    }
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        if self.line > 0 {
            write!(f, "line {}: {}", self.line, self.msg)
        } else {
            f.write_str(&self.msg)
        }
    }
}

/// Parse and resolve an app. Errors carry the line number.
pub fn compile(src: &str) -> Result<Program, Error> {
    let toks = lex::lex(src)?;
    let mut prog = parse::parse(toks)?;
    parse::resolve(&mut prog)?;
    Ok(prog)
}

/// The `// name: ...` header line, if the app has one in its first lines.
pub fn header(src: &str, key: &str) -> Option<String> {
    for line in src.lines().take(12) {
        let l = line.trim();
        let Some(rest) = l.strip_prefix("//") else {
            if l.is_empty() {
                continue;
            }
            break;
        };
        let rest = rest.trim();
        if let Some(v) = rest.strip_prefix(key) {
            if let Some(v) = v.trim_start().strip_prefix(':') {
                let v = v.trim();
                if !v.is_empty() {
                    return Some(String::from(v));
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests;
