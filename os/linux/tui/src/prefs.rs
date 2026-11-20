//! The settings file, `<data>/settings.toml`: only the values that differ
//! from `Prefs::default()` are written, saves are atomic (write, then
//! rename), unknown keys are ignored and a missing key is its default.
//!
//! This is the file weaver-settings wrote before (same format, same rules),
//! kept by a few lines of toml + serde in the core instead: weaver-settings
//! merges through serde_json, and the resident core carries no JSON
//! (docs/design-rune-drawer-claude.md 1.3: ~110 KB of x86-64 code).

use crate::app::Prefs;
use std::path::{Path, PathBuf};

pub struct Store {
    /// None: not saved (the file could not be read: it is left alone)
    path: Option<PathBuf>,
    cur: Prefs,
    /// the keys the file sets (a value differing from its default)
    set: toml::Table,
}

fn table(p: &Prefs) -> toml::Table {
    toml::Table::try_from(p).unwrap_or_default()
}

impl Store {
    /// Read `file`; a missing file is all defaults. Err for a file that
    /// cannot be read or parsed.
    pub fn open(file: &Path) -> Result<Store, String> {
        let text = match std::fs::read_to_string(file) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.to_string()),
        };
        // keys this build does not know are ignored (serde's default)
        let cur: Prefs = toml::from_str(&text).map_err(|e| e.to_string())?;
        let mut s = Store { path: Some(file.into()), cur, set: toml::Table::new() };
        s.set = s.diff();
        Ok(s)
    }
    /// Defaults, never saved (the file was unreadable).
    pub fn in_memory(p: Prefs) -> Store {
        Store { path: None, cur: p, set: toml::Table::new() }
    }
    pub fn get(&self) -> &Prefs {
        &self.cur
    }
    /// The values that differ from the defaults.
    fn diff(&self) -> toml::Table {
        let d = table(&Prefs::default());
        table(&self.cur).into_iter().filter(|(k, v)| d.get(k) != Some(v)).collect()
    }
    /// The file sets `key` to something other than its default.
    pub fn is_set(&self, key: &str) -> bool {
        self.set.contains_key(key)
    }
    /// Change and save.
    pub fn update(&mut self, f: impl FnOnce(&mut Prefs)) -> std::io::Result<()> {
        f(&mut self.cur);
        self.save()
    }
    /// Every setting to its default.
    pub fn reset_all(&mut self) -> std::io::Result<()> {
        self.cur = Prefs::default();
        self.save()
    }
    fn save(&mut self) -> std::io::Result<()> {
        self.set = self.diff();
        let Some(path) = &self.path else { return Ok(()) };
        let text = toml::to_string(&self.set).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e.to_string()))?;
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_are_written_and_read_back() {
        let dir = std::env::temp_dir().join(format!("prefs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("settings.toml");
        let _ = std::fs::remove_file(&f);
        let mut s = Store::open(&f).unwrap();
        assert_eq!(s.get().theme, "Ember");
        assert!(!s.is_set("brightness"));
        s.update(|p| {
            p.brightness = 55;
            p.sim1_name = "Work \"line\"".into();
        })
        .unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("brightness = 55") && !text.contains("theme"), "{text}");
        let s2 = Store::open(&f).unwrap();
        assert_eq!((s2.get().brightness, s2.get().sim1_name.as_str()), (55, "Work \"line\""));
        assert!(s2.is_set("brightness") && !s2.is_set("theme"));
        // a value set back to its default leaves the file
        let mut s3 = s2;
        s3.update(|p| p.brightness = 80).unwrap();
        assert!(!std::fs::read_to_string(&f).unwrap().contains("brightness"));
        // unknown keys and a file weaver-settings wrote read the same way
        std::fs::write(&f, "old_key = 3\nkeylight = false\n").unwrap();
        let s4 = Store::open(&f).unwrap();
        assert!(!s4.get().keylight && s4.is_set("keylight") && !s4.is_set("old_key"));
        // a broken file is an error (the caller keeps defaults, saves nothing)
        std::fs::write(&f, "brightness = = 1").unwrap();
        assert!(Store::open(&f).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
