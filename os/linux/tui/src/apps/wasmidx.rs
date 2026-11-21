//! The wasm app index, `<data>/wapps/index.tsv` (docs/design-rune-drawer-claude.md
//! 3.1): one line per wasm app, `path, mtime, size, id, name`, tab
//! separated. The core has no wasm runtime, so a launcher in the core (the
//! drawer of phase 5) lists wasm apps from here; `wtui-apps wasm --index`
//! and the Apps app (wapps.rs, after each scan) write it. A file missing
//! from the index, or changed since (`stale`), shows under its file name
//! until the next index run.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub path: PathBuf,
    /// seconds since 1970 and bytes, as the file was when indexed
    pub mtime: i64,
    pub size: u64,
    /// the app's manifest id and name
    pub id: String,
    pub name: String,
}

/// Where wasm apps are: the ones that come with the image, and the card's.
pub const DIRS: [&str; 2] = ["/usr/share/weaveros/apps", "/sdcard/apps"];

/// The folders to look for wasm apps in: `$WTUI_APPS` on a PC, else `DIRS`.
pub fn dirs() -> Vec<PathBuf> {
    match std::env::var_os("WTUI_APPS") {
        Some(d) => vec![d.into()],
        None => DIRS.iter().map(PathBuf::from).collect(),
    }
}

/// The `.wasm` files in these folders, sorted.
pub fn files(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = dirs
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "wasm"))
        .collect();
    crate::apps::registry::small_sort(&mut v);
    v
}

pub fn file(data: &Path) -> PathBuf {
    data.join("wapps/index.tsv")
}

/// (mtime, size) of a file now.
pub fn stamp(p: &Path) -> Option<(i64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(p).ok()?;
    Some((m.mtime(), m.size()))
}

impl Entry {
    /// The file changed or went since it was indexed.
    pub fn stale(&self) -> bool {
        stamp(&self.path) != Some((self.mtime, self.size))
    }
}

fn clean(s: &str) -> String {
    s.chars().map(|c| if c == '\t' || c == '\n' || c == '\r' { ' ' } else { c }).collect()
}

pub fn parse(text: &str) -> Vec<Entry> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(5, '\t').collect();
            Some(Entry { path: f.first()?.into(), mtime: f.get(1)?.parse().ok()?, size: f.get(2)?.parse().ok()?, id: f.get(3)?.to_string(), name: f.get(4)?.to_string() })
        })
        .collect()
}

pub fn format(list: &[Entry]) -> String {
    list.iter().map(|e| format!("{}\t{}\t{}\t{}\t{}\n", clean(&e.path.to_string_lossy()), e.mtime, e.size, clean(&e.id), clean(&e.name))).collect()
}

/// The index (empty when there is none).
pub fn read(data: &Path) -> Vec<Entry> {
    std::fs::read_to_string(file(data)).map(|t| parse(&t)).unwrap_or_default()
}

/// Write it whole, write-then-rename.
pub fn write(data: &Path, list: &[Entry]) -> std::io::Result<()> {
    let f = file(data);
    if let Some(d) = f.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = f.with_extension("tmp");
    std::fs::write(&tmp, format(list))?;
    std::fs::rename(tmp, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_sees_changes() {
        let dir = std::env::temp_dir().join(format!("wasmidx-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let app = dir.join("hello.wasm");
        std::fs::write(&app, b"\0asm....").unwrap();
        let (mtime, size) = stamp(&app).unwrap();
        let e = Entry { path: app.clone(), mtime, size, id: "hello".into(), name: "Hello\tworld".into() };
        write(&dir, &[e.clone()]).unwrap();
        let back = read(&dir);
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].name, "Hello world", "tabs in a name do not break the line");
        assert!(!back[0].stale());
        std::fs::write(&app, b"\0asm..........").unwrap();
        assert!(back[0].stale(), "a changed file is stale");
        assert!(parse("garbage\n\tx\n").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
