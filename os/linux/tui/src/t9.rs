//! Typing on a phone keypad.
//!
//! `MultiTap` is classic multi-tap: 2 = a b c 2, tap again within a second
//! for the next letter; hold for the digit; # cycles abc / ABC / 123.
//!
//! `Dict` is the shell's predictive completion: one press per letter (any
//! letter on the key), and the words whose keys start with what was typed
//! come up ranked: exact length first, then by how often they were used.
//! Words come from the shell's commands, the files where the shell is, the
//! history, and a built-in list for this phone.

use crate::input::{Ev, Key};
use std::time::{Duration, Instant};

pub const TEXT: [&str; 10] = [" 0+", ".,?!-'@1", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9"];
pub const SHELL: [&str; 10] = [" 0+", ".-/_:=~,1", "abc2", "def3", "ghi4", "jkl5", "mno6", "pqrs7", "tuv8", "wxyz9"];
/// The Arabic phone keypad (the Nokia layout sold in Egypt): 2 ب ت ث ة,
/// 3 ا أ إ آ ء ؤ ئ ى, 4 س ش ص ض, 5 د ذ ر ز, 6 ج ح خ, 7 ن ه و ي,
/// 8 ف ق ك ل م, 9 ط ظ ع غ; 1 punctuation, 0 space.
pub const ARABIC: [&str; 10] = [
    " 0",
    ".\u{060C}\u{061F}!:-'@1",
    "\u{0628}\u{062A}\u{062B}\u{0629}2",
    "\u{0627}\u{0623}\u{0625}\u{0622}\u{0621}\u{0624}\u{0626}\u{0649}3",
    "\u{0633}\u{0634}\u{0635}\u{0636}4",
    "\u{062F}\u{0630}\u{0631}\u{0632}5",
    "\u{062C}\u{062D}\u{062E}6",
    "\u{0646}\u{0647}\u{0648}\u{064A}7",
    "\u{0641}\u{0642}\u{0643}\u{0644}\u{0645}8",
    "\u{0637}\u{0638}\u{0639}\u{063A}9",
];
pub const SYMBOLS: &str = "|>&;$\"'()<!?#%*+@\\[]{}^`";
const TAP: Duration = Duration::from_millis(1000);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Lower,
    Upper,
    Digit,
    /// the Arabic keypad
    Arabic,
}

/// The last letter mode chosen in a text field: a new field starts in
/// Arabic when the owner typed Arabic last.
static ARABIC_LAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn arabic_last() -> bool {
    ARABIC_LAST.load(std::sync::atomic::Ordering::Relaxed)
}

#[derive(Debug, PartialEq)]
pub enum Edit {
    Insert(char),
    /// replace the character typed last (next letter on the same key)
    Replace(char),
}

pub struct MultiTap {
    pub mode: Mode,
    last: Option<Key>,
    idx: usize,
    at: Instant,
    shell: bool,
}

impl MultiTap {
    pub fn new(mode: Mode, shell: bool) -> Self {
        // text fields open in Arabic after Arabic was typed last
        let mode = if !shell && matches!(mode, Mode::Lower | Mode::Upper) && arabic_last() { Mode::Arabic } else { mode };
        MultiTap { mode, last: None, idx: 0, at: Instant::now(), shell }
    }
    pub fn label(&self) -> &'static str {
        match self.mode {
            Mode::Lower => "abc",
            Mode::Upper => "ABC",
            Mode::Digit => "123",
            Mode::Arabic => "\u{0639}\u{0631}\u{0628}\u{064A}",
        }
    }
    /// Set the mode (an app asking for Arabic or Latin input).
    #[allow(dead_code)]
    pub fn set_mode(&mut self, m: Mode) {
        self.mode = m;
        self.last = None;
    }
    fn set(&self, k: Key) -> Option<&'static str> {
        match k {
            Key::Digit(d) if self.mode == Mode::Arabic => Some(ARABIC[d as usize]),
            Key::Digit(d) => Some(if self.shell { SHELL[d as usize] } else { TEXT[d as usize] }),
            Key::Star => Some(SYMBOLS),
            _ => None,
        }
    }
    fn case(&self, c: char) -> char {
        if self.mode == Mode::Upper {
            c.to_ascii_uppercase()
        } else {
            c
        }
    }
    /// The letters of the key being tapped and which one is next, while a
    /// tap is still open (for the hint row).
    pub fn pending(&self) -> Option<(Vec<char>, usize)> {
        let k = self.last?;
        if self.at.elapsed() > TAP || self.mode == Mode::Digit {
            return None;
        }
        Some((self.set(k)?.chars().map(|c| self.case(c)).collect(), self.idx))
    }
    /// `pending`, with the moment the open tap closes (a view, built once
    /// per key, paints the letters until then).
    pub fn pending_until(&self) -> Option<(Vec<char>, usize, Instant)> {
        let (set, idx) = self.pending()?;
        Some((set, idx, self.at + TAP))
    }
    /// Close the open tap (another key was used).
    pub fn settle(&mut self) {
        self.last = None;
    }
    /// A key; Some(edit) if it typed, Some(None) for a mode change.
    pub fn key(&mut self, e: Ev) -> Option<Option<Edit>> {
        match e {
            Ev::Long(Key::Digit(d)) if self.mode != Mode::Digit && self.last == Some(Key::Digit(d)) => {
                self.last = None;
                Some(Some(Edit::Replace((b'0' + d) as char)))
            }
            Ev::Press(Key::Hash) => {
                // # cycles abc, ABC, Arabic (not in the shell), 123
                self.mode = match self.mode {
                    Mode::Lower => Mode::Upper,
                    Mode::Upper if self.shell => Mode::Digit,
                    Mode::Upper => Mode::Arabic,
                    Mode::Arabic => Mode::Digit,
                    Mode::Digit => Mode::Lower,
                };
                if !self.shell && self.mode != Mode::Digit {
                    ARABIC_LAST.store(self.mode == Mode::Arabic, std::sync::atomic::Ordering::Relaxed);
                }
                self.last = None;
                Some(None)
            }
            Ev::Press(k @ (Key::Digit(_) | Key::Star)) => {
                if self.mode == Mode::Digit {
                    self.last = None;
                    return Some(Some(Edit::Insert(match k {
                        Key::Digit(d) => (b'0' + d) as char,
                        _ => '*',
                    })));
                }
                let set: Vec<char> = self.set(k)?.chars().collect();
                if self.last == Some(k) && self.at.elapsed() < TAP && set.len() > 1 {
                    self.idx = (self.idx + 1) % set.len();
                    self.at = Instant::now();
                    return Some(Some(Edit::Replace(self.case(set[self.idx]))));
                }
                self.last = Some(k);
                self.idx = 0;
                self.at = Instant::now();
                Some(Some(Edit::Insert(self.case(set[0]))))
            }
            Ev::Long(Key::Digit(_)) | Ev::Release(_) | Ev::Repeat(_) => None,
            _ => {
                self.last = None;
                None
            }
        }
    }
}

/// Apply an edit to a string buffer, keeping at most `max` characters.
pub fn apply(s: &mut String, e: Edit, max: usize) {
    match e {
        Edit::Insert(c) => {
            if s.chars().count() < max {
                s.push(c)
            }
        }
        Edit::Replace(c) => {
            s.pop();
            s.push(c);
        }
    }
}

// ---------------------------------------------------------------- predictive

/// The key a character is on (shell layout).
pub fn key_of(c: char) -> u8 {
    let c = c.to_ascii_lowercase();
    for (d, set) in SHELL.iter().enumerate() {
        if set.contains(c) && c != ' ' {
            return d as u8;
        }
    }
    1 // everything else (symbols) lives on 1 for prediction
}

/// The keys typed fit the start of `w` (one key per letter).
pub fn fits(w: &str, seq: &[u8]) -> bool {
    w.chars().count() >= seq.len() && w.chars().zip(seq).all(|(c, &k)| key_of(c) == k)
}

/// Commands and words a phone shell often needs, before any history.
const BUILTIN: &[&str] = &[
    "ls", "cd", "cat", "ps", "top", "free", "df", "du", "dmesg", "mount", "umount", "ip", "ping", "echo", "grep", "head", "tail",
    "less", "more", "vi", "rm", "cp", "mv", "mkdir", "rmdir", "touch", "chmod", "kill", "killall", "pidof", "uptime", "date", "reboot",
    "poweroff", "sync", "clear", "exit", "wget", "nc", "telnet", "find", "wc", "sort", "uniq", "sed", "awk", "tr", "env", "export",
    "which", "uname", "hostname", "ifconfig", "route", "netstat", "watch", "sleep", "true", "false", "test", "sh", "phoned", "atc",
    "gsmdspd", "mocord", "status", "start", "stop", "restart", "data", "on", "off", "log", "run", "-l", "-la", "-a", "-h", "-n", "-f",
    "-r", "-rf", "-c", "-i", "-q", "-t", "/sdcard", "/", "./", "../", "/tmp", "/proc", "/sys", "/dev", "/bin", "/etc", "/sdcard/.weaveros", "addr",
    "link", "show", "dev", "mdm0", "usb0", "AT+CSQ", "AT+CREG?", "AT+COPS?", "AT+CGATT?", "8.8.8.8", "1.1.1.1", "--help", "|", "&&",
    ">", "2>&1", "&", "/proc/meminfo", "/proc/cpuinfo", "cpuinfo", "meminfo", "interrupts", "power_supply", "battery", "capacity",
];

#[derive(Default)]
pub struct Dict {
    words: Vec<(String, u32)>, // word, score
}

impl Dict {
    pub fn new() -> Dict {
        let mut d = Dict::default();
        for (i, w) in BUILTIN.iter().enumerate() {
            d.add(w, 40 - (i as u32 * 40 / BUILTIN.len() as u32));
        }
        d
    }
    pub fn add(&mut self, w: &str, score: u32) {
        if w.is_empty() || w.len() > 60 {
            return;
        }
        match self.words.iter_mut().find(|(x, _)| x == w) {
            Some(e) => e.1 = e.1.saturating_add(score),
            None => self.words.push((w.to_string(), score)),
        }
    }
    #[allow(dead_code)]
    pub fn add_many<'a>(&mut self, ws: impl IntoIterator<Item = &'a str>, score: u32) {
        for w in ws {
            self.add(w, score);
        }
    }
    #[allow(dead_code)]
    pub fn len(&self) -> usize {
        self.words.len()
    }
    /// Words whose key sequence starts with `seq`, best first.
    pub fn candidates(&self, seq: &[u8], limit: usize) -> Vec<String> {
        if seq.is_empty() {
            return Vec::new();
        }
        let mut m: Vec<(&str, u32, bool)> = self
            .words
            .iter()
            .filter(|(w, _)| fits(w, seq))
            .map(|(w, s)| (w.as_str(), *s, w.chars().count() == seq.len()))
            .collect();
        // whole words first, then the most used, then the shortest
        crate::sort::by(&mut m, |a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)).then(a.0.len().cmp(&b.0.len())).then(a.0.cmp(b.0)));
        m.into_iter().take(limit).map(|x| x.0.to_string()).collect()
    }
    /// The letters to show when nothing matches: the first letter of each key.
    pub fn fallback(seq: &[u8]) -> String {
        seq.iter().map(|&k| SHELL[k as usize].chars().next().unwrap_or('?')).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_of_letters() {
        assert_eq!(key_of('a'), 2);
        assert_eq!(key_of('s'), 7);
        assert_eq!(key_of('/'), 1);
        assert_eq!(key_of('3'), 3);
    }
    #[test]
    fn predicts_commands() {
        let mut d = Dict::new();
        // l=5 s=7
        assert_eq!(d.candidates(&[5, 7], 3)[0], "ls");
        // p=7 h=4 o=6 n=6 e=3 d=3 -> phoned
        assert_eq!(d.candidates(&[7, 4, 6, 6, 3, 3], 3)[0], "phoned");
        // history wins over the built-in order
        d.add("pkill", 500);
        assert_eq!(d.candidates(&[7], 1)[0], "pkill");
        // /sdcard starts with key 1, and a bare 1 offers the root first
        assert!(d.candidates(&[1, 7, 3], 5).iter().any(|w| w == "/sdcard"));
        assert_eq!(d.candidates(&[1], 1)[0], "/");
    }
    #[test]
    fn multitap_cycles_and_holds() {
        let mut t = MultiTap::new(Mode::Lower, true);
        assert_eq!(t.key(Ev::Press(Key::Digit(2))), Some(Some(Edit::Insert('a'))));
        assert_eq!(t.key(Ev::Press(Key::Digit(2))), Some(Some(Edit::Replace('b'))));
        assert_eq!(t.key(Ev::Long(Key::Digit(2))), Some(Some(Edit::Replace('2'))));
        assert_eq!(t.key(Ev::Press(Key::Digit(0))), Some(Some(Edit::Insert(' '))));
    }
    #[test]
    fn arabic_keypad() {
        let mut t = MultiTap::new(Mode::Lower, false);
        t.key(Ev::Press(Key::Hash));
        t.key(Ev::Press(Key::Hash));
        assert_eq!(t.mode, Mode::Arabic);
        // 8 8 8 8 = lam
        assert_eq!(t.key(Ev::Press(Key::Digit(8))), Some(Some(Edit::Insert('\u{0641}'))));
        t.key(Ev::Press(Key::Digit(8)));
        t.key(Ev::Press(Key::Digit(8)));
        assert_eq!(t.key(Ev::Press(Key::Digit(8))), Some(Some(Edit::Replace('\u{0644}'))));
        t.key(Ev::Press(Key::Hash));
        assert_eq!(t.mode, Mode::Digit);
        t.key(Ev::Press(Key::Hash));
        // the shell never offers Arabic
        let mut s = MultiTap::new(Mode::Lower, true);
        s.key(Ev::Press(Key::Hash));
        s.key(Ev::Press(Key::Hash));
        assert_eq!(s.mode, Mode::Digit);
    }
}
