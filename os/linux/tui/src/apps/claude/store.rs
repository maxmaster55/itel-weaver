//! Conversations on the card: `<data>/claude/index.tsv` and one
//! `<id>.jsonl` per conversation (a line per message). Two small appends per
//! exchange, none while text streams; limits as in the design (4.6).

use super::api::{Msg, Role};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

/// The 51st conversation removes the oldest.
pub const MAX_CONVS: usize = 50;
/// A conversation file past this is cut to its last COMPACT_TO bytes.
pub const COMPACT_AT: usize = 96 << 10;
pub const COMPACT_TO: usize = 64 << 10;
const TITLE_CHARS: usize = 40;

/// One stored message. `r`: "u" (user), "a" (Claude), "n" (the phone's own note).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    pub r: String,
    pub t: String,
    #[serde(default)]
    pub ts: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

impl Line {
    pub fn user(t: &str, ts: i64) -> Line {
        Line { r: "u".into(), t: t.into(), ts, stop: None, model: None }
    }
    pub fn assistant(t: &str, ts: i64, stop: &str, model: &str) -> Line {
        Line { r: "a".into(), t: t.into(), ts, stop: Some(stop.into()), model: (!model.is_empty()).then(|| model.into()) }
    }
    /// A note of the phone's own; `stop` "refusal" marks a declined exchange.
    pub fn note(t: &str, ts: i64, stop: Option<&str>) -> Line {
        Line { r: "n".into(), t: t.into(), ts, stop: stop.map(Into::into), model: None }
    }
}

/// One row of the conversation list.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub id: String,
    pub updated: i64,
    pub model: String,
    pub n: usize,
    pub title: String,
}

pub struct Store {
    dir: PathBuf,
}

impl Store {
    pub fn open(data: &Path) -> Store {
        Store { dir: data.join("claude") }
    }

    fn file(&self, id: &str) -> PathBuf {
        // ids are ours (digits and a dash); never a path
        let safe: String = id.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        self.dir.join(format!("{safe}.jsonl"))
    }

    /// Newest first.
    pub fn list(&self) -> Vec<Entry> {
        let mut v: Vec<Entry> = std::fs::read_to_string(self.dir.join("index.tsv"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let f: Vec<&str> = l.splitn(5, '\t').collect();
                (f.len() == 5).then(|| Entry { id: f[0].into(), updated: f[1].parse().unwrap_or(0), model: f[2].into(), n: f[3].parse().unwrap_or(0), title: f[4].into() })
            })
            .collect();
        v.sort_by(|a, b| b.updated.cmp(&a.updated).then(b.id.cmp(&a.id)));
        v
    }

    fn save_index(&self, v: &[Entry]) -> Result<(), String> {
        let text: String = v.iter().map(|e| format!("{}\t{}\t{}\t{}\t{}\n", e.id, e.updated, e.model, e.n, e.title)).collect();
        write_atomic(&self.dir.join("index.tsv"), text.as_bytes())
    }

    /// The conversation a new one would remove, if the list is full.
    pub fn would_evict(&self) -> Option<Entry> {
        let l = self.list();
        (l.len() >= MAX_CONVS).then(|| l.last().cloned()).flatten()
    }

    /// Start a conversation (id `YYYYMMDD-HHMMSS` of `ts`, local time); the
    /// oldest is removed when this is the 51st. Returns the id.
    pub fn create(&self, ts: i64) -> Result<String, String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("claude: {e}"))?;
        let mut l = self.list();
        let mut t = ts;
        let id = loop {
            let id = stamp(t);
            if !l.iter().any(|e| e.id == id) && !self.file(&id).exists() {
                break id;
            }
            t += 1;
        };
        while l.len() >= MAX_CONVS {
            if let Some(old) = l.pop() {
                let _ = std::fs::remove_file(self.file(&old.id));
            }
        }
        l.insert(0, Entry { id: id.clone(), updated: ts, model: String::new(), n: 0, title: String::new() });
        self.save_index(&l)?;
        Ok(id)
    }

    pub fn load(&self, id: &str) -> Vec<Line> {
        std::fs::read_to_string(self.file(id)).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
    }

    /// Append one message, update the list row, compact when over the limit.
    pub fn append(&self, id: &str, line: &Line) -> Result<(), String> {
        std::fs::create_dir_all(&self.dir).map_err(|e| format!("claude: {e}"))?;
        let p = self.file(id);
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p).map_err(|e| format!("claude: {e}"))?;
        let mut s = serde_json::to_string(line).map_err(|e| e.to_string())?;
        s.push('\n');
        f.write_all(s.as_bytes()).map_err(|e| format!("claude: {e}"))?;
        drop(f);
        let size = std::fs::metadata(&p).map_or(0, |m| m.len() as usize);
        if size > COMPACT_AT {
            self.compact(&p)?;
        }
        let n = std::fs::read_to_string(&p).map_or(0, |t| t.lines().count());
        let mut l = self.list();
        let Some(e) = l.iter_mut().find(|e| e.id == id) else { return Ok(()) };
        e.updated = line.ts.max(e.updated);
        e.n = n;
        if line.r == "a" {
            if let Some(m) = &line.model {
                e.model = m.clone();
            }
        }
        if e.title.is_empty() && line.r == "u" {
            e.title = title_of(&line.t);
        }
        self.save_index(&l)
    }

    /// Keep the last COMPACT_TO bytes, from a line start.
    fn compact(&self, p: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(p).map_err(|e| e.to_string())?;
        let mut keep = 0;
        let mut start = text.len();
        for l in text.split_inclusive('\n').rev() {
            if keep + l.len() > COMPACT_TO {
                break;
            }
            keep += l.len();
            start -= l.len();
        }
        write_atomic(p, text[start..].as_bytes())
    }

    pub fn delete(&self, id: &str) -> Result<(), String> {
        let mut l = self.list();
        l.retain(|e| e.id != id);
        let _ = std::fs::remove_file(self.file(id));
        self.save_index(&l)
    }

    pub fn delete_all(&self) -> Result<(), String> {
        for e in self.list() {
            let _ = std::fs::remove_file(self.file(&e.id));
        }
        self.save_index(&[])
    }
}

fn write_atomic(p: &Path, b: &[u8]) -> Result<(), String> {
    let mut tmp = p.as_os_str().to_owned();
    tmp.push(".tmp");
    std::fs::write(&tmp, b).and_then(|_| std::fs::rename(&tmp, p)).map_err(|e| format!("claude: {e}"))
}

/// The first 40 characters of the first user turn, on one line.
fn title_of(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TITLE_CHARS).collect()
}

/// `YYYYMMDD-HHMMSS`, local time.
fn stamp(ts: i64) -> String {
    let t = ts as libc::time_t;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    format!("{:04}{:02}{:02}-{:02}{:02}{:02}", tm.tm_year + 1900, tm.tm_mon + 1, tm.tm_mday, tm.tm_hour, tm.tm_min, tm.tm_sec)
}

/// The turns to send. Notes are left out, and so is an exchange Claude
/// declined (the user turn before a "refusal" note). Then the window: it
/// starts at the first turn and, whenever what is kept passes `budget`
/// bytes, the oldest turns go until at most half the budget remains, not one
/// at a time: the start moves rarely, so the sent prefix stays identical for
/// several turns and the prompt cache can hit. The newest turn always stays.
pub fn history(lines: &[Line], budget: usize) -> Vec<Msg> {
    let mut turns: Vec<Msg> = Vec::new();
    for l in lines {
        match l.r.as_str() {
            "u" => turns.push(Msg { role: Role::User, text: l.t.clone() }),
            "a" => turns.push(Msg { role: Role::Assistant, text: l.t.clone() }),
            "n" if l.stop.as_deref() == Some("refusal") => {
                if turns.last().is_some_and(|m| m.role == Role::User) {
                    turns.pop();
                }
            }
            _ => {}
        }
    }
    let (mut start, mut sum) = (0, 0);
    for i in 0..turns.len() {
        sum += turns[i].text.len();
        if sum > budget {
            while sum > budget / 2 && start < i {
                sum -= turns[start].text.len();
                start += 1;
            }
        }
    }
    turns.split_off(start)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("claude-store-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn roundtrip_and_index() {
        let d = tmp("rt");
        let s = Store::open(&d);
        let id = s.create(1_700_000_000).unwrap();
        assert_eq!(id.len(), 15);
        s.append(&id, &Line::user("What is\nthe capital of Egypt, in a really long sentence indeed?", 1_700_000_001)).unwrap();
        s.append(&id, &Line::assistant("Cairo.", 1_700_000_005, "end_turn", "claude-opus-5-5")).unwrap();
        s.append(&id, &Line::note("Claude declined to answer that.", 1_700_000_009, Some("refusal"))).unwrap();
        let l = s.list();
        assert_eq!(l.len(), 1);
        assert_eq!((l[0].n, l[0].updated, l[0].model.as_str()), (3, 1_700_000_009, "claude-opus-5-5"));
        assert_eq!(l[0].title.chars().count(), 40);
        assert!(!l[0].title.contains('\n'));
        let lines = s.load(&id);
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[1].stop.as_deref(), Some("end_turn"));
        let raw = std::fs::read_to_string(d.join("claude").join(format!("{id}.jsonl"))).unwrap();
        assert!(raw.lines().next().unwrap().starts_with(r#"{"r":"u","t":"#));
        s.delete(&id).unwrap();
        assert!(s.list().is_empty() && s.load(&id).is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_51st_conversation_removes_the_oldest() {
        let d = tmp("lim");
        let s = Store::open(&d);
        let first = s.create(1_700_000_000).unwrap();
        for i in 1..MAX_CONVS as i64 {
            s.create(1_700_000_000 + i * 10).unwrap();
        }
        assert_eq!(s.list().len(), MAX_CONVS);
        assert_eq!(s.would_evict().unwrap().id, first);
        s.append(&first, &Line::user("x", 1_700_000_999)).unwrap();
        // the oldest by update time is now another one
        assert_ne!(s.would_evict().unwrap().id, first);
        let gone = s.would_evict().unwrap().id;
        s.create(1_800_000_000).unwrap();
        assert_eq!(s.list().len(), MAX_CONVS);
        assert!(s.list().iter().all(|e| e.id != gone) && !s.file(&gone).exists());
        s.delete_all().unwrap();
        assert!(s.list().is_empty());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_big_file_is_cut_to_its_tail() {
        let d = tmp("cmp");
        let s = Store::open(&d);
        let id = s.create(1_700_000_000).unwrap();
        let big = "x".repeat(4000);
        for i in 0..30 {
            s.append(&id, &Line::user(&format!("{i} {big}"), 1_700_000_000 + i)).unwrap();
        }
        let p = s.file(&id);
        let size = std::fs::metadata(&p).unwrap().len() as usize;
        assert!(size <= COMPACT_AT, "{size}");
        let lines = s.load(&id);
        // whole lines only, newest kept
        assert!(lines.last().unwrap().t.starts_with("29 "));
        assert!(lines.iter().all(|l| l.r == "u"));
        assert!(lines.len() < 30);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn history_leaves_out_notes_and_declined_exchanges() {
        let l = vec![
            Line::user("a", 1),
            Line::assistant("b", 2, "end_turn", ""),
            Line::user("bad", 3),
            Line::note("Claude declined to answer that.", 4, Some("refusal")),
            Line::note("Connection lost", 5, None),
            Line::user("c", 6),
        ];
        let h = history(&l, 1000);
        assert_eq!(h.iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
    }

    #[test]
    fn trimming_keeps_a_stable_prefix() {
        // 300-byte turns, 4 KB budget
        let mut lines: Vec<Line> = Vec::new();
        let mut starts = Vec::new();
        for i in 0..30 {
            lines.push(if i % 2 == 0 { Line::user(&format!("{i:02}{}", "u".repeat(298)), i) } else { Line::assistant(&format!("{i:02}{}", "a".repeat(298)), i, "end_turn", "") });
            let h = history(&lines, 4096);
            assert!(h.iter().map(|m| m.text.len()).sum::<usize>() <= 4096);
            assert_eq!(h.last().unwrap().text[..2], format!("{i:02}"));
            starts.push(lines.len() - h.len());
        }
        assert!(starts.windows(2).all(|w| w[0] <= w[1]));
        // the start moves rarely (each move drops down to half the budget)
        let moves = starts.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(moves <= 3, "{starts:?}");
        // some run of five consecutive requests shares one first turn
        assert!(starts.windows(5).any(|w| w.iter().all(|s| *s == w[0])), "{starts:?}");
        // a small budget still sends the newest turn
        assert_eq!(history(&lines, 10).len(), 1);
    }
}
