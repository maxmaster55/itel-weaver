//! The settings file, `<data>/settings.conf`: one `key=value` line per
//! setting that differs from `Prefs::default()`, saves are atomic (cardq:
//! write, then rename), unknown keys are ignored and a missing key is its
//! default.
//!
//! The format is read and written here by hand: the resident core carries
//! no TOML or serde (docs/design-rune-drawer-claude.md 1.3; toml + serde were
//! ~125 KB of x86-64 code). A value is the rest of the line after the first
//! `=`; strings escape `\` as `\\` and line breaks as `\n`/`\r`.
//!
//! Older builds kept the same keys in `settings.toml` (weaver-settings, then
//! toml + serde). When `settings.conf` is missing, [`Store::open`] reads that
//! file once with [`from_toml`] (the flat subset those writers produced),
//! writes `settings.conf` and removes `settings.toml`.

use crate::app::Prefs;
use std::path::{Path, PathBuf};

/// The settings file in a data directory.
pub const FILE: &str = "settings.conf";
/// The file older builds wrote, read once to migrate.
pub const OLD_TOML: &str = "settings.toml";

/// One setting's value as text.
trait Val {
    fn show(&self) -> String;
    /// false: `s` is not a value of this type (the setting keeps its value)
    fn parse(&mut self, s: &str) -> bool;
}

impl Val for bool {
    fn show(&self) -> String {
        if *self { "true" } else { "false" }.into()
    }
    fn parse(&mut self, s: &str) -> bool {
        match s.trim() {
            "true" => *self = true,
            "false" => *self = false,
            _ => return false,
        }
        true
    }
}

macro_rules! num_val {
    ($($t:ty),*) => {$(
        impl Val for $t {
            fn show(&self) -> String {
                self.to_string()
            }
            fn parse(&mut self, s: &str) -> bool {
                s.trim().parse().map(|v| *self = v).is_ok()
            }
        }
    )*};
}
num_val!(u8, u32, i32);

impl Val for String {
    fn show(&self) -> String {
        let mut o = String::with_capacity(self.len());
        for c in self.chars() {
            match c {
                '\\' => o.push_str("\\\\"),
                '\n' => o.push_str("\\n"),
                '\r' => o.push_str("\\r"),
                c => o.push(c),
            }
        }
        o
    }
    fn parse(&mut self, s: &str) -> bool {
        let mut o = String::with_capacity(s.len());
        let mut it = s.chars();
        while let Some(c) = it.next() {
            if c != '\\' {
                o.push(c);
                continue;
            }
            match it.next() {
                Some('n') => o.push('\n'),
                Some('r') => o.push('\r'),
                Some(c) => o.push(c),
                None => o.push('\\'),
            }
        }
        *self = o;
        true
    }
}

/// The settings by key, in file order: the one list of `Prefs`' fields that
/// are saved (`tests::every_field_is_listed` checks it against serde's view
/// in the card apps' build).
macro_rules! fields {
    ($($k:ident),* $(,)?) => {
        fn vals(p: &Prefs) -> Vec<(&'static str, &dyn Val)> {
            vec![$((stringify!($k), &p.$k as &dyn Val)),*]
        }
        fn vals_mut(p: &mut Prefs) -> Vec<(&'static str, &mut dyn Val)> {
            vec![$((stringify!($k), &mut p.$k as &mut dyn Val)),*]
        }
    };
}
fields!(
    theme, brightness, keylight, timeout_s, keylock, calm, batt_pct, silent, vib_ring, vib_keys, vib_alarm, call_vol,
    ring_tone, ring_vol, msg_tone, auto_time, tz_min, clock24, datefmt, airplane, data, roaming, call_wait, caller_id,
    any_key, redial, lock_pin, saver, auto_saver, usb, dev_comms, dev_files, dev_shell, dev_run, devlink, sim1_name,
    sim2_name, sim2, sim_call, sim_sms, sim_data, auto_update,
);

/// Set `key` from its text; unknown keys and bad values are ignored.
fn set(p: &mut Prefs, key: &str, v: &str) {
    if let Some((_, f)) = vals_mut(p).into_iter().find(|(k, _)| *k == key) {
        f.parse(v);
    }
}

/// Settings from a `settings.conf` text: defaults, then each `key=value`
/// line (blank lines and `#` comments skipped).
pub fn from_conf(text: &str) -> Prefs {
    let mut p = Prefs::default();
    for l in text.lines() {
        let l = l.strip_suffix('\r').unwrap_or(l);
        if l.trim_start().starts_with('#') {
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            set(&mut p, k.trim(), v);
        }
    }
    p
}

/// Settings from an old `settings.toml`: the flat `key = value` documents
/// weaver-settings and toml wrote (booleans, integers, basic `"..."` and
/// literal `'...'` strings, `#` comments). A line it cannot read is skipped,
/// so its setting keeps the default.
pub fn from_toml(text: &str) -> Prefs {
    let mut p = Prefs::default();
    for l in text.lines() {
        let Some((k, v)) = l.split_once('=') else { continue };
        let k = k.trim().trim_matches('"');
        if k.starts_with('#') || k.starts_with('[') {
            continue;
        }
        if let Some(v) = toml_value(v.trim()) {
            set(&mut p, k, &v);
        }
    }
    p
}

/// One TOML value as the text `set` takes (strings already escaped for it).
fn toml_value(v: &str) -> Option<String> {
    if let Some(r) = v.strip_prefix('\'') {
        // literal string: no escapes
        if r.starts_with("''") {
            return None; // multi-line: not written for these settings
        }
        return Some(r[..r.find('\'')?].to_string().show());
    }
    if let Some(r) = v.strip_prefix('"') {
        if r.starts_with("\"\"") {
            return None;
        }
        let mut o = String::new();
        let mut it = r.chars();
        loop {
            match it.next()? {
                '"' => return Some(o.show()),
                '\\' => o.push(match it.next()? {
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'b' => '\u{8}',
                    'f' => '\u{c}',
                    'e' => '\u{1b}',
                    'u' => char::from_u32(u32::from_str_radix(&it.by_ref().take(4).collect::<String>(), 16).ok()?)?,
                    'U' => char::from_u32(u32::from_str_radix(&it.by_ref().take(8).collect::<String>(), 16).ok()?)?,
                    c => c, // \" and \\
                }),
                c => o.push(c),
            }
        }
    }
    // a bare value (number or boolean), up to a comment
    let v = v.split('#').next()?.trim();
    Some(v.replace('_', ""))
}

/// The `key=value` text of the settings that differ from the defaults.
fn to_conf(p: &Prefs) -> String {
    let d = Prefs::default();
    let mut out = String::from("# WeaverOS settings: key=value, only what differs from the defaults\n");
    for ((k, v), (_, dv)) in vals(p).into_iter().zip(vals(&d)) {
        let s = v.show();
        if s != dv.show() {
            out += k;
            out.push('=');
            out += &s;
            out.push('\n');
        }
    }
    out
}

pub struct Store {
    /// None: not saved (the file could not be read: it is left alone)
    path: Option<PathBuf>,
    cur: Prefs,
    /// the keys the file sets (a value differing from its default)
    set: Vec<&'static str>,
}

impl Store {
    /// Read `<data>/settings.conf`, or migrate `settings.toml` when only that
    /// is there (written as settings.conf, then removed); neither is all
    /// defaults. Err for a file that cannot be read.
    pub fn open(data: &Path) -> Result<Store, String> {
        let file = data.join(FILE);
        let old = data.join(OLD_TOML);
        let read = |f: &Path| match crate::cardq::read_to_string(f) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("{}: {e}", f.display())),
        };
        let mut s = Store { path: Some(file.clone()), cur: Prefs::default(), set: Vec::new() };
        if let Some(t) = read(&file)? {
            s.cur = from_conf(&t);
        } else if let Some(t) = read(&old)? {
            s.cur = from_toml(&t);
            // the old file goes only once the new one is written (or queued)
            if s.save().is_ok() {
                let _ = crate::cardq::remove(&old, crate::cardq::When::Now);
            }
        }
        s.set = s.diff();
        Ok(s)
    }
    /// Defaults, never saved (the file was unreadable).
    pub fn in_memory(p: Prefs) -> Store {
        Store { path: None, cur: p, set: Vec::new() }
    }
    pub fn get(&self) -> &Prefs {
        &self.cur
    }
    /// The keys whose values differ from the defaults.
    fn diff(&self) -> Vec<&'static str> {
        let d = Prefs::default();
        vals(&self.cur).into_iter().zip(vals(&d)).filter(|((_, v), (_, dv))| v.show() != dv.show()).map(|((k, _), _)| k).collect()
    }
    /// The file sets `key` to something other than its default.
    pub fn is_set(&self, key: &str) -> bool {
        self.set.contains(&key)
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
        crate::cardq::put(path, to_conf(&self.cur), crate::cardq::When::Now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("prefs-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn only_changes_are_written_and_read_back() {
        let d = dir("rw");
        let f = d.join(FILE);
        let mut s = Store::open(&d).unwrap();
        assert_eq!(s.get().theme, "Ember");
        assert!(!s.is_set("brightness") && !f.exists());
        s.update(|p| {
            p.brightness = 55;
            p.sim1_name = " Work \"line\" = 2\\x\n".into();
            p.tz_min = -150;
        })
        .unwrap();
        let text = std::fs::read_to_string(&f).unwrap();
        assert!(text.contains("\nbrightness=55\n") && text.contains("tz_min=-150\n") && !text.contains("theme"), "{text}");
        assert!(text.contains("sim1_name= Work \"line\" = 2\\\\x\\n\n"), "{text}");
        let s2 = Store::open(&d).unwrap();
        assert_eq!((s2.get().brightness, s2.get().tz_min), (55, -150));
        assert_eq!(s2.get().sim1_name, " Work \"line\" = 2\\x\n");
        assert!(s2.is_set("brightness") && s2.is_set("sim1_name") && !s2.is_set("theme"));
        // a value set back to its default leaves the file
        let mut s3 = s2;
        s3.update(|p| p.brightness = 80).unwrap();
        assert!(!std::fs::read_to_string(&f).unwrap().contains("brightness"));
        // unknown keys, comments, CRLF and bad values are skipped
        std::fs::write(&f, "# hi\r\nold_key=3\r\nkeylight=false\r\nbrightness=lots\r\n ring_vol = 3 \r\n").unwrap();
        let s4 = Store::open(&d).unwrap();
        assert!(!s4.get().keylight && s4.is_set("keylight") && !s4.is_set("old_key"));
        assert_eq!((s4.get().brightness, s4.get().ring_vol), (80, 3));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn settings_toml_is_migrated_once() {
        let d = dir("toml");
        // what toml 1 and weaver-settings wrote: bare, basic and literal strings
        std::fs::write(
            d.join(OLD_TOML),
            "brightness = 55\nkeylight = false # off\ntz_min = -1_20\nsim1_name = 'Work \"line\"'\n\
             sim2_name = \"A\\\\B\\n\\u00e9\\\"\"\nlock_pin = \"1234\"\nold_key = 3\n[table]\nusb = '''x\n",
        )
        .unwrap();
        let s = Store::open(&d).unwrap();
        let p = s.get();
        assert_eq!((p.brightness, p.keylight, p.tz_min), (55, false, -120));
        assert_eq!((p.sim1_name.as_str(), p.sim2_name.as_str(), p.lock_pin.as_str()), ("Work \"line\"", "A\\B\né\"", "1234"));
        assert_eq!(p.usb, "net", "a multi-line string is skipped");
        assert!(s.is_set("lock_pin") && !s.is_set("theme"));
        // written in the new format, the old file gone
        assert!(!d.join(OLD_TOML).exists());
        let again = Store::open(&d).unwrap();
        assert_eq!((again.get().sim2_name.as_str(), again.get().tz_min), ("A\\B\né\"", -120));
        // settings.conf wins over a settings.toml that comes back
        std::fs::write(d.join(OLD_TOML), "brightness = 10\n").unwrap();
        assert_eq!(Store::open(&d).unwrap().get().brightness, 55);
        // a toml with nothing but defaults still moves over
        let d2 = dir("toml2");
        std::fs::write(d2.join(OLD_TOML), "theme = \"Ember\"\n").unwrap();
        assert!(!Store::open(&d2).unwrap().is_set("theme"));
        assert!(d2.join(FILE).exists() && !d2.join(OLD_TOML).exists());
        let _ = std::fs::remove_dir_all(&d);
        let _ = std::fs::remove_dir_all(&d2);
    }

    /// The card apps still see `Prefs` through serde (devlink's /settings):
    /// both views list the same keys.
    #[cfg(feature = "apps")]
    #[test]
    fn every_field_is_listed() {
        let v = serde_json::to_value(Prefs::default()).unwrap();
        let mut serde_keys: Vec<&str> = v.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        let mut ours: Vec<&str> = vals(&Prefs::default()).into_iter().map(|(k, _)| k).collect();
        serde_keys.sort_unstable();
        ours.sort_unstable();
        assert_eq!(serde_keys, ours);
    }
}
