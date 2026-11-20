//! cardq: every small write the UI makes to the SD card goes through here
//! (docs/design-rune-drawer-claude.md, 1.1 and 1.6).
//!
//! Why: the GSM DSP's 4.6 ms deadline is missed when mocord's page fault
//! waits on the card (`dsp assert 0x1c20`), so while a call is up (ringing
//! counts) the UI process must not touch the card at all. Writes made then
//! are held in RAM and written after the call, atomically.
//!
//! - [`When::Now`]: user-initiated or small state that must not be lost
//!   (settings, notifications, messages, the call log). Written at once,
//!   or, in a call, at the first [`tick`] after it.
//! - [`When::Lazy`]: state nobody waits for (drafts, benchmarks, positions).
//!   Written at most once per [`LAZY`] per file: the first write goes
//!   through, later ones wait and coalesce.
//!
//! Writes replace (`put`: temp file, `sync_all`, rename, so a power cut
//! leaves the old file or the new one, never a 0-byte FAT file) or append
//! (`append`: `sync_all`). Several queued writes to one file become one.
//! Memory is bounded by [`MAX_BYTES`]; when it is full a lazy entry is
//! dropped first, else the new write is refused (`Err`).
//!
//! Sync points: a call ending (after the queue is written), the screen
//! turning off and [`flush`] at exit or power off each end with `sync(2)`,
//! since the card is mounted without `flush` (rootfs/init).
//!
//! One queue per process (the core and each `wtui-apps` process have their
//! own); [`Queue`] is the testable part.

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Most bytes held in RAM at once.
pub const MAX_BYTES: usize = 256 * 1024;
/// Least time between two writes of one lazy file.
pub const LAZY: Duration = Duration::from_secs(60);
/// A write that failed (card gone) is tried again after this.
const RETRY: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum When {
    Now,
    Lazy,
}

#[derive(Debug, PartialEq)]
enum Op {
    Put(Vec<u8>),
    Append(Vec<u8>),
    Remove,
}

impl Op {
    fn bytes(&self) -> usize {
        match self {
            Op::Put(b) | Op::Append(b) => b.len(),
            Op::Remove => 0,
        }
    }
}

struct Item {
    path: PathBuf,
    op: Op,
    when: When,
    /// not before this (lazy files: the last write + LAZY; failures: +RETRY)
    due: Instant,
}

#[derive(Default)]
pub struct Queue {
    items: Vec<Item>,
    /// last write per lazy file
    last: Vec<(PathBuf, Instant)>,
    call: bool,
    sync_due: bool,
    bytes: usize,
}

fn tmp_of(p: &Path) -> PathBuf {
    let mut n = p.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    n.push(".cq~");
    p.with_file_name(n)
}

/// Replace `p` atomically and durably.
fn write_put(p: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        if !d.exists() {
            std::fs::create_dir_all(d)?;
        }
    }
    let tmp = tmp_of(p);
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
        drop(f);
        std::fs::rename(&tmp, p)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

fn write_append(p: &Path, data: &[u8]) -> io::Result<()> {
    if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        if !d.exists() {
            std::fs::create_dir_all(d)?;
        }
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p)?;
    f.write_all(data)?;
    f.sync_all()
}

fn write_op(p: &Path, op: &Op) -> io::Result<()> {
    match op {
        Op::Put(b) => write_put(p, b),
        Op::Append(b) => write_append(p, b),
        Op::Remove => match std::fs::remove_file(p) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        },
    }
}

impl Queue {
    pub fn new() -> Queue {
        Queue::default()
    }

    /// Replace the file's content.
    pub fn put(&mut self, p: &Path, data: Vec<u8>, when: When, now: Instant) -> io::Result<()> {
        self.add(p, Op::Put(data), when, now)
    }
    /// Add to the end of the file (made if missing).
    pub fn append(&mut self, p: &Path, data: Vec<u8>, when: When, now: Instant) -> io::Result<()> {
        self.add(p, Op::Append(data), when, now)
    }
    /// Delete the file.
    pub fn remove(&mut self, p: &Path, when: When, now: Instant) -> io::Result<()> {
        self.add(p, Op::Remove, when, now)
    }

    fn lazy_due(&self, p: &Path, now: Instant) -> Instant {
        self.last.iter().find(|l| l.0 == p).map_or(now, |l| l.1 + LAZY)
    }

    fn add(&mut self, p: &Path, op: Op, when: When, now: Instant) -> io::Result<()> {
        let due = if when == When::Lazy { self.lazy_due(p, now) } else { now };
        let held = self.call || self.items.iter().any(|i| i.path == p);
        if !held && due <= now {
            // nothing in the way: write through, the caller sees the result
            let r = write_op(p, &op);
            if r.is_ok() && when == When::Lazy {
                self.stamp(p, now);
            }
            return r;
        }
        self.queue(p, op, when, due)
    }

    fn stamp(&mut self, p: &Path, now: Instant) {
        match self.last.iter_mut().find(|l| l.0 == p) {
            Some(l) => l.1 = now,
            None => {
                if self.last.len() >= 64 {
                    self.last.remove(0);
                }
                self.last.push((p.to_path_buf(), now));
            }
        }
    }

    /// Merge `op` into the entry for `p` (the order of writes to one file is
    /// kept), within the memory bound.
    fn queue(&mut self, p: &Path, op: Op, when: When, due: Instant) -> io::Result<()> {
        let at = self.items.iter().position(|i| i.path == p);
        let old = at.map_or(0, |i| self.items[i].op.bytes());
        // what the entry would hold afterwards
        let new_len = match (&op, at.map(|i| &self.items[i].op)) {
            (Op::Append(b), Some(Op::Put(o) | Op::Append(o))) => o.len() + b.len(),
            (o, _) => o.bytes(),
        };
        while self.bytes - old + new_len > MAX_BYTES {
            // drop the oldest lazy entry that is not this file's
            match self.items.iter().position(|i| i.when == When::Lazy && i.path != p) {
                Some(k) => {
                    self.bytes -= self.items[k].op.bytes();
                    self.items.remove(k);
                }
                None => return Err(io::Error::new(io::ErrorKind::OutOfMemory, "cardq: queue full")),
            }
        }
        let at = self.items.iter().position(|i| i.path == p);
        match at {
            None => self.items.push(Item { path: p.to_path_buf(), op, when, due }),
            Some(i) => {
                let it = &mut self.items[i];
                it.op = match (std::mem::replace(&mut it.op, Op::Remove), op) {
                    (Op::Put(mut a), Op::Append(b)) => {
                        a.extend_from_slice(&b);
                        Op::Put(a)
                    }
                    (Op::Append(mut a), Op::Append(b)) => {
                        a.extend_from_slice(&b);
                        Op::Append(a)
                    }
                    // a file removed, then added to: it starts again
                    (Op::Remove, Op::Append(b)) => Op::Put(b),
                    (_, o) => o,
                };
                if when == When::Now {
                    it.when = When::Now;
                    it.due = it.due.min(due);
                }
            }
        }
        self.bytes = self.items.iter().map(|i| i.op.bytes()).sum();
        Ok(())
    }

    /// A call is up (ringing included) or over. The end of a call arms a
    /// `sync(2)` for the [`tick`](Self::tick) that has written the queue.
    pub fn set_call(&mut self, on: bool) {
        if self.call && !on {
            self.sync_due = true;
        }
        self.call = on;
    }
    pub fn in_call(&self) -> bool {
        self.call
    }

    /// Write what is due. Never during a call. Returns true when a
    /// `sync(2)` is wanted (a call ended and everything is written).
    pub fn tick(&mut self, now: Instant) -> bool {
        if self.call {
            return false;
        }
        self.write_due(now, false);
        let sync = self.sync_due && self.items.is_empty();
        if sync {
            self.sync_due = false;
        }
        sync
    }

    /// Write everything now (exit, power off, screen off), call or not.
    pub fn flush(&mut self) {
        self.write_due(Instant::now(), true);
    }

    fn write_due(&mut self, now: Instant, all: bool) {
        let mut keep = Vec::new();
        for mut it in std::mem::take(&mut self.items) {
            if !all && it.due > now {
                keep.push(it);
                continue;
            }
            match write_op(&it.path, &it.op) {
                Ok(()) => {
                    if it.when == When::Lazy {
                        self.stamp(&it.path, now);
                    }
                }
                Err(_) if !all => {
                    it.due = now + RETRY;
                    keep.push(it);
                }
                Err(_) => {}
            }
        }
        self.items = keep;
        self.bytes = self.items.iter().map(|i| i.op.bytes()).sum();
    }

    /// Is something for `p` still waiting?
    pub fn pending(&self, p: &Path) -> bool {
        self.items.iter().any(|i| i.path == p)
    }
    pub fn queued_bytes(&self) -> usize {
        self.bytes
    }
    pub fn queued_files(&self) -> usize {
        self.items.len()
    }

    /// The file as it will be once the queue is written.
    pub fn read_to_string(&self, p: &Path) -> io::Result<String> {
        match self.items.iter().find(|i| i.path == p).map(|i| &i.op) {
            Some(Op::Put(b)) => Ok(String::from_utf8_lossy(b).into_owned()),
            Some(Op::Remove) => Err(io::ErrorKind::NotFound.into()),
            Some(Op::Append(b)) => {
                let mut s = std::fs::read_to_string(p).unwrap_or_default();
                s.push_str(&String::from_utf8_lossy(b));
                Ok(s)
            }
            None => std::fs::read_to_string(p),
        }
    }
}

// ---------------------------------------------------------------- the process's queue

static Q: Mutex<Queue> = Mutex::new(Queue { items: Vec::new(), last: Vec::new(), call: false, sync_due: false, bytes: 0 });
/// `sync(2)` at the sync points; off in `--host` runs and tests.
static SYNC: AtomicBool = AtomicBool::new(true);

fn q() -> MutexGuard<'static, Queue> {
    Q.lock().unwrap_or_else(|p| p.into_inner())
}

/// No `sync(2)` from here on (PC runs).
pub fn no_sync() {
    SYNC.store(false, Ordering::Relaxed);
}

fn sync_fs() {
    if SYNC.load(Ordering::Relaxed) {
        // SAFETY: sync takes no arguments.
        unsafe { libc::sync() };
    }
}

/// `WTUI_DEBUG=1`: say on stderr when a call starts and ends and what is
/// held (tests/cardcall.rs reads this together with strace).
fn debug() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("WTUI_DEBUG").is_some())
}
/// One write(2) per line, so strace shows it whole.
fn say(msg: String) {
    let _ = io::stderr().write_all((msg + "\n").as_bytes());
}
fn note_held(q: &Queue, p: &Path) {
    if q.in_call() && debug() {
        say(format!("cardq: held {}", p.display()));
    }
}

pub fn put(p: impl AsRef<Path>, data: impl Into<Vec<u8>>, when: When) -> io::Result<()> {
    let mut q = q();
    note_held(&q, p.as_ref());
    q.put(p.as_ref(), data.into(), when, Instant::now())
}
pub fn append(p: impl AsRef<Path>, data: impl Into<Vec<u8>>, when: When) -> io::Result<()> {
    let mut q = q();
    note_held(&q, p.as_ref());
    q.append(p.as_ref(), data.into(), when, Instant::now())
}
pub fn remove(p: impl AsRef<Path>, when: When) -> io::Result<()> {
    let mut q = q();
    note_held(&q, p.as_ref());
    q.remove(p.as_ref(), when, Instant::now())
}
pub fn read_to_string(p: impl AsRef<Path>) -> io::Result<String> {
    q().read_to_string(p.as_ref())
}
pub fn pending(p: impl AsRef<Path>) -> bool {
    q().pending(p.as_ref())
}
/// Does anything wait to be written?
pub fn waiting() -> bool {
    q().queued_files() > 0
}
/// Tell the queue whether a call is up (every loop turn is fine).
pub fn set_call(on: bool) {
    let mut q = q();
    if q.in_call() != on && debug() {
        say(format!("cardq: call {}", if on { "up" } else { "over" }));
    }
    q.set_call(on);
}
/// Write what is due; cheap when nothing waits. Call it every loop turn.
pub fn tick() {
    let mut q = q();
    let had = q.queued_files();
    let sync = q.tick(Instant::now());
    let wrote = had - q.queued_files();
    drop(q);
    if wrote > 0 && debug() {
        say(format!("cardq: wrote {wrote} held file(s)"));
    }
    if sync {
        sync_fs();
    }
}
/// Write everything and `sync(2)`: exit, power off, screen off.
pub fn flush() {
    q().flush();
    sync_fs();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(n: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("wtui-cardq-{n}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }
    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }

    #[test]
    fn writes_through_when_idle() {
        let d = dir("idle");
        let (mut q, t) = (Queue::new(), Instant::now());
        q.put(&d.join("a"), b"1".to_vec(), When::Now, t).unwrap();
        q.append(&d.join("a"), b"2".to_vec(), When::Now, t).unwrap();
        assert_eq!(std::fs::read(d.join("a")).unwrap(), b"12");
        assert_eq!(q.queued_files(), 0);
        assert!(!d.join("a.cq~").exists());
    }

    #[test]
    fn a_call_holds_writes_and_the_end_flushes_them() {
        let d = dir("call");
        let (mut q, t) = (Queue::new(), Instant::now());
        q.put(&d.join("n"), b"old".to_vec(), When::Now, t).unwrap();
        q.set_call(true);
        q.put(&d.join("n"), b"new1".to_vec(), When::Now, t).unwrap();
        q.put(&d.join("n"), b"new2".to_vec(), When::Now, t).unwrap();
        q.append(&d.join("calls"), b"a\n".to_vec(), When::Now, t).unwrap();
        q.append(&d.join("calls"), b"b\n".to_vec(), When::Now, t).unwrap();
        q.put(&d.join("lazy"), b"x".to_vec(), When::Lazy, t).unwrap();
        // nothing reached the card, not even during a long call's ticks
        assert_eq!(std::fs::read(d.join("n")).unwrap(), b"old");
        assert!(!d.join("calls").exists() && !d.join("lazy").exists());
        assert!(!q.tick(ms(t, 600_000)));
        assert!(!d.join("calls").exists());
        assert_eq!(q.queued_files(), 3);
        // coalesced, and reads see what will be there
        assert_eq!(q.read_to_string(&d.join("n")).unwrap(), "new2");
        assert_eq!(q.read_to_string(&d.join("calls")).unwrap(), "a\nb\n");
        assert!(q.pending(&d.join("calls")));
        q.set_call(false);
        assert!(q.tick(ms(t, 600_001)), "a sync is due after the call");
        assert_eq!(std::fs::read(d.join("n")).unwrap(), b"new2");
        assert_eq!(std::fs::read(d.join("calls")).unwrap(), b"a\nb\n");
        assert_eq!(std::fs::read(d.join("lazy")).unwrap(), b"x");
        assert_eq!(q.queued_files(), 0);
        assert!(!q.tick(ms(t, 600_002)), "one sync per call");
    }

    #[test]
    fn lazy_files_are_written_once_a_minute() {
        let d = dir("lazy");
        let (mut q, t) = (Queue::new(), Instant::now());
        let f = d.join("draft");
        q.put(&f, b"1".to_vec(), When::Lazy, t).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"1"); // the first goes through
        q.put(&f, b"2".to_vec(), When::Lazy, ms(t, 1_000)).unwrap();
        q.put(&f, b"3".to_vec(), When::Lazy, ms(t, 2_000)).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"1");
        q.tick(ms(t, 30_000));
        assert_eq!(std::fs::read(&f).unwrap(), b"1");
        q.tick(ms(t, 61_000));
        assert_eq!(std::fs::read(&f).unwrap(), b"3");
        // a Now write to a waiting lazy file goes out with the next tick
        q.put(&f, b"4".to_vec(), When::Lazy, ms(t, 62_000)).unwrap();
        q.put(&f, b"5".to_vec(), When::Now, ms(t, 62_000)).unwrap();
        q.tick(ms(t, 62_001));
        assert_eq!(std::fs::read(&f).unwrap(), b"5");
    }

    #[test]
    fn flush_writes_everything_at_exit() {
        let d = dir("flush");
        let (mut q, t) = (Queue::new(), Instant::now());
        q.put(&d.join("a"), b"1".to_vec(), When::Lazy, t).unwrap();
        q.put(&d.join("a"), b"2".to_vec(), When::Lazy, t).unwrap();
        q.set_call(true);
        q.put(&d.join("b"), b"3".to_vec(), When::Now, t).unwrap();
        q.flush();
        assert_eq!(std::fs::read(d.join("a")).unwrap(), b"2");
        assert_eq!(std::fs::read(d.join("b")).unwrap(), b"3");
        assert_eq!(q.queued_bytes(), 0);
    }

    #[test]
    fn replacing_is_atomic_and_leaves_no_temp_file() {
        let d = dir("atomic");
        let f = d.join("s.toml");
        std::fs::write(&f, "old").unwrap();
        // a stale temp file from a crash does not matter
        std::fs::write(tmp_of(&f), "half").unwrap();
        // a failing write (the target is a directory) keeps the old state and no temp
        let bad = d.join("dir");
        std::fs::create_dir(&bad).unwrap();
        assert!(write_put(&bad, b"x").is_err());
        assert!(bad.is_dir() && !tmp_of(&bad).exists());
        write_put(&f, b"new").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"new");
        assert!(!tmp_of(&f).exists());
        // the content is complete before the name appears: the temp file is
        // a different name, so a reader of `f` sees old or new, never a part
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        assert!(!names.iter().any(|n| n.ends_with(".cq~")), "{names:?}");
    }

    #[test]
    fn remove_then_append_starts_the_file_again() {
        let d = dir("rm");
        let (mut q, t) = (Queue::new(), Instant::now());
        std::fs::write(d.join("f"), "old").unwrap();
        q.set_call(true);
        q.remove(&d.join("f"), When::Now, t).unwrap();
        assert!(q.read_to_string(&d.join("f")).is_err());
        q.append(&d.join("f"), b"x".to_vec(), When::Now, t).unwrap();
        assert_eq!(q.read_to_string(&d.join("f")).unwrap(), "x");
        q.set_call(false);
        q.tick(t);
        assert_eq!(std::fs::read(d.join("f")).unwrap(), b"x");
    }

    #[test]
    fn memory_is_bounded() {
        let d = dir("bound");
        let (mut q, t) = (Queue::new(), Instant::now());
        q.set_call(true);
        q.put(&d.join("lazy"), vec![1; MAX_BYTES / 2], When::Lazy, t).unwrap();
        q.put(&d.join("a"), vec![2; MAX_BYTES / 2], When::Now, t).unwrap();
        // full: the lazy entry makes room
        q.put(&d.join("b"), vec![3; 1000], When::Now, t).unwrap();
        assert!(!q.pending(&d.join("lazy")));
        assert!(q.queued_bytes() <= MAX_BYTES);
        // appends to one file cannot grow it past the bound either
        let mut n = 0;
        while q.append(&d.join("calls"), vec![4; 4096], When::Now, t).is_ok() {
            n += 1;
            assert!(n < 1000);
        }
        assert!(q.queued_bytes() <= MAX_BYTES);
        // nothing already queued was lost by the refusal
        assert!(q.pending(&d.join("a")) && q.pending(&d.join("b")));
        // a replacement of the big entry is fine (it frees its own bytes)
        q.put(&d.join("a"), vec![5; 10], When::Now, t).unwrap();
        assert!(q.queued_bytes() <= MAX_BYTES);
    }

    #[test]
    fn a_failed_write_is_kept_and_tried_again() {
        let d = dir("fail");
        let (mut q, t) = (Queue::new(), Instant::now());
        let f = d.join("gone").join("x");
        std::fs::write(d.join("gone"), "a file where the folder should be").unwrap();
        q.set_call(true);
        q.put(&f, b"keep".to_vec(), When::Now, t).unwrap();
        q.set_call(false);
        q.tick(t);
        assert!(q.pending(&f));
        std::fs::remove_file(d.join("gone")).unwrap();
        q.tick(ms(t, 1_000)); // too soon
        assert!(q.pending(&f));
        q.tick(ms(t, 31_000));
        assert_eq!(std::fs::read(&f).unwrap(), b"keep");
    }
}
