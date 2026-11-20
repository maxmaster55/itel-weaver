//! KEY=value files on the card (`agent.conf`, `claude.conf`, `modem.conf`):
//! reading the pairs and rewriting one line without touching the others.

/// The `KEY=value` pairs of a file's text: comments (`#`) and lines without
/// `=` are skipped; keys and values are trimmed and a value loses its quotes.
pub fn pairs(text: &str) -> impl Iterator<Item = (&str, String)> {
    text.lines().filter_map(|l| {
        let l = l.trim();
        if l.starts_with('#') {
            return None;
        }
        let (k, v) = l.split_once('=')?;
        Some((k.trim(), v.trim().trim_matches('"').to_string()))
    })
}

/// `text` with the line for `key` set to `val` (added at the end when
/// missing); every other line, comments included, stays as it was.
pub fn set_line(text: &str, key: &str, val: &str) -> String {
    let mut out = String::new();
    let mut done = false;
    for l in text.lines() {
        let mine = l.split_once('=').is_some_and(|(k, _)| k.trim() == key) && !l.trim_start().starts_with('#');
        if mine {
            if !done {
                out += &format!("{key}={val}\n");
                done = true;
            }
        } else {
            out += l;
            out.push('\n');
        }
    }
    if !done {
        out += &format!("{key}={val}\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn read_and_rewrite() {
        let t = "# note\napi_key = \"k-1\"\nmodel=claude-opus-5-5\njunk\n";
        let p: Vec<_> = pairs(t).collect();
        assert_eq!(p, vec![("api_key", "k-1".to_string()), ("model", "claude-opus-5-5".to_string())]);
        assert_eq!(set_line(t, "model", "claude-haiku-5-5"), "# note\napi_key = \"k-1\"\nmodel=claude-haiku-5-5\njunk\n");
        assert_eq!(set_line("a=1\n", "b", "2"), "a=1\nb=2\n");
    }
}
