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
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Most bytes held in RAM at once.
pub const MAX_BYTES: usize = 256 * 1024;
/// Least time between two writes of one lazy file.
pub const LAZY: Duration = Duration::from_secs(60);
/// A write that failed (card gone) is tried again after this.
const RETRY: Duration = Duration::from_secs(30);
/// Cap open FDs waiting for off-thread `sync_all()` before upgrading to `sync(2)`.
const MAX_SYNC_FILES: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum When {
    Now,
    Lazy,
}

#[derive(Clone, Debug, PartialEq)]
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

/// Replace `p` atomically in the page cache and return the open file so
/// `f.sync_all()` can run off the UI thread.
fn write_put_nosync(p: &Path, data: &[u8]) -> io::Result<std::fs::File> {
    if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        if !d.exists() {
            std::fs::create_dir_all(d)?;
        }
    }
    let tmp = tmp_of(p);
    let r = (|| {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(data)?;
        std::fs::rename(&tmp, p)?;
        Ok(f)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r
}

fn write_append_nosync(p: &Path, data: &[u8]) -> io::Result<std::fs::File> {
    if let Some(d) = p.parent().filter(|d| !d.as_os_str().is_empty()) {
        if !d.exists() {
            std::fs::create_dir_all(d)?;
        }
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(p)?;
    f.write_all(data)?;
    Ok(f)
}

fn write_op_nosync(p: &Path, op: &Op) -> io::Result<Option<std::fs::File>> {
    match op {
        Op::Put(b) => write_put_nosync(p, b).map(Some),
        Op::Append(b) => write_append_nosync(p, b).map(Some),
        Op::Remove => match std::fs::remove_file(p) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(None),
        },
    }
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
    fn has_due(&self, now: Instant) -> bool {
        self.items.iter().any(|i| i.due <= now)
    }
    fn next_due(&self) -> Option<Instant> {
        self.items.iter().map(|i| i.due).min()
    }
    /// Take the first queued item ready to write (skipping paths currently in
    /// direct write-through so two writes to one path never race on `.cq~`).
    fn take_next(&mut self, now: Instant, all: bool, active: &[PathBuf]) -> Option<Item> {
        let i = self.items.iter().position(|it| (all || it.due <= now) && !active.iter().any(|a| a == &it.path))?;
        let it = self.items.remove(i);
        self.bytes = self.items.iter().map(|x| x.op.bytes()).sum();
        Some(it)
    }
    /// Put a failed item back at the front of its path's order with a retry
    /// delay, without clobbering a newer write that arrived while it was in flight.
    fn requeue_failed(&mut self, mut failed: Item, retry_at: Instant) {
        failed.due = retry_at;
        match self.items.iter().position(|i| i.path == failed.path) {
            None => {
                let _ = self.queue(&failed.path, failed.op, failed.when, failed.due);
            }
            Some(idx) => {
                let cur = &mut self.items[idx];
                match (&failed.op, &cur.op) {
                    (Op::Put(old), Op::Append(newer)) => {
                        let mut merged = old.clone();
                        merged.extend_from_slice(newer);
                        cur.op = Op::Put(merged);
                    }
                    (Op::Append(old), Op::Append(newer)) => {
                        let mut merged = old.clone();
                        merged.extend_from_slice(newer);
                        cur.op = Op::Append(merged);
                    }
                    (Op::Remove, Op::Append(newer)) => {
                        cur.op = Op::Put(newer.clone());
                    }
                    // a newer Put or Remove supersedes the failed write
                    _ => {}
                }
                self.bytes = self.items.iter().map(|x| x.op.bytes()).sum();
            }
        }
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

/// Shared state between callers (UI / modem / apps) and the dedicated
/// background `cardq-io` flusher thread. No `f.sync_all()` or `libc::sync()`
/// ever runs while holding this mutex or on the UI thread.
struct State {
    q: Queue,
    /// Item currently being written by `cardq-io` (outside the mutex).
    in_flight: Option<(PathBuf, Op)>,
    /// Paths currently in fast page-cache write-through (outside the mutex).
    active: Vec<PathBuf>,
    /// Open files from fast write-through awaiting off-thread `f.sync_all()`.
    sync_files: Vec<std::fs::File>,
    /// A `sync(2)` requested for `cardq-io`.
    want_sync: bool,
    /// Write all queued items (including lazy) on `cardq-io` without blocking caller.
    async_flush: bool,
    /// Generation counters so synchronous `flush()` (exit / poweroff) can wait.
    flush_req: u64,
    flush_done: u64,
    started: bool,
}

impl State {
    const fn new() -> State {
        State {
            q: Queue { items: Vec::new(), last: Vec::new(), call: false, sync_due: false, bytes: 0 },
            in_flight: None,
            active: Vec::new(),
            sync_files: Vec::new(),
            want_sync: false,
            async_flush: false,
            flush_req: 0,
            flush_done: 0,
            started: false,
        }
    }
    fn in_flight_is(&self, p: &Path) -> bool {
        self.in_flight.as_ref().is_some_and(|(ip, _)| ip == p)
    }
}

static STATE: Mutex<State> = Mutex::new(State::new());
static WORK_CV: Condvar = Condvar::new();
static DONE_CV: Condvar = Condvar::new();
/// `sync(2)` at the sync points; off in `--host` runs and tests.
static SYNC: AtomicBool = AtomicBool::new(true);

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|p| p.into_inner())
}

fn ensure_worker(s: &mut State) {
    if !s.started {
        s.started = true;
        let res = std::thread::Builder::new().name("cardq-io".into()).stack_size(64 * 1024).spawn(flusher_loop);
        if res.is_err() {
            s.started = false;
        }
    }
}

fn flusher_loop() {
    enum Job {
        Item { item: Item, force_all: bool },
        SyncFile(std::fs::File),
        SyncFs { complete_flush: Option<u64> },
        DoneFlush(u64),
    }
    loop {
        let job = {
            let mut s = state();
            loop {
                let force = s.flush_done < s.flush_req;
                let in_call = s.q.in_call();
                let now = Instant::now();

                // 1. Drain one due (or forced) queued item outside the lock.
                let st = &mut *s;
                let next_item = if force {
                    st.q.take_next(now, true, &st.active)
                } else if !in_call {
                    st.q.take_next(now, st.async_flush, &st.active)
                } else {
                    None
                };
                if let Some(item) = next_item {
                    s.in_flight = Some((item.path.clone(), item.op.clone()));
                    break Job::Item { item, force_all: force };
                }

                // 2. Finish off-thread `f.sync_all()` from fast write-throughs.
                if (force || !in_call) && !s.sync_files.is_empty() {
                    let f = s.sync_files.remove(0);
                    break Job::SyncFile(f);
                }

                // 3. Complete a synchronous `flush()` once no active write-throughs remain.
                if force {
                    if !s.active.is_empty() {
                        s = WORK_CV.wait(s).unwrap_or_else(|p| p.into_inner());
                        continue;
                    }
                    let target = s.flush_req;
                    s.want_sync = false;
                    s.async_flush = false;
                    s.q.sync_due = false;
                    if SYNC.load(Ordering::Relaxed) {
                        break Job::SyncFs { complete_flush: Some(target) };
                    } else {
                        break Job::DoneFlush(target);
                    }
                }

                // 4. Post-call or screen-off `sync(2)` when idle (never during a call).
                if !in_call {
                    if s.q.items.is_empty() {
                        s.async_flush = false;
                    }
                    let post_call_sync = s.q.sync_due && s.q.items.is_empty();
                    let want = s.want_sync || post_call_sync;
                    if want {
                        s.want_sync = false;
                        if post_call_sync {
                            s.q.sync_due = false;
                        }
                        if SYNC.load(Ordering::Relaxed) {
                            break Job::SyncFs { complete_flush: None };
                        }
                        continue;
                    }
                    if let Some(next_due) = s.q.next_due() {
                        let wait = next_due.saturating_duration_since(now);
                        if wait.is_zero() {
                            continue;
                        }
                        s = WORK_CV.wait_timeout(s, wait).unwrap_or_else(|p| p.into_inner()).0;
                        continue;
                    }
                }

                s = WORK_CV.wait(s).unwrap_or_else(|p| p.into_inner());
            }
        };

        // Run all blocking disk I/O outside STATE and off the UI thread.
        match job {
            Job::Item { item, force_all } => {
                let r = write_op(&item.path, &item.op);
                let now = Instant::now();
                let mut s = state();
                s.in_flight = None;
                match r {
                    Ok(()) => {
                        if item.when == When::Lazy {
                            s.q.stamp(&item.path, now);
                        }
                        if debug() {
                            say("cardq: wrote 1 held file(s)".into());
                        }
                    }
                    Err(_) if !force_all => {
                        // Stop an async drain pass on error so the 30 s RETRY backoff is respected.
                        s.async_flush = false;
                        s.q.requeue_failed(item, now + RETRY);
                    }
                    Err(_) => {}
                }
                DONE_CV.notify_all();
            }
            Job::SyncFile(f) => {
                let _ = f.sync_all();
            }
            Job::SyncFs { complete_flush } => {
                sync_fs();
                if let Some(target) = complete_flush {
                    let mut s = state();
                    s.flush_done = s.flush_done.max(target);
                    DONE_CV.notify_all();
                }
            }
            Job::DoneFlush(target) => {
                let mut s = state();
                s.flush_done = s.flush_done.max(target);
                DONE_CV.notify_all();
            }
        }
    }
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

fn submit(p: &Path, op: Op, when: When) -> io::Result<()> {
    let now = Instant::now();
    let mut s = state();
    note_held(&s.q, p);
    let due = if when == When::Lazy { s.q.lazy_due(p, now) } else { now };
    let held = s.q.in_call() || s.q.pending(p) || s.in_flight_is(p) || s.active.iter().any(|a| a == p);
    if held || due > now {
        let r = s.q.queue(p, op, when, due);
        if !s.q.in_call() && due <= now {
            ensure_worker(&mut s);
            WORK_CV.notify_all();
        }
        return r;
    }
    // Fast page-cache write-through outside the lock; `f.sync_all()` runs on `cardq-io`.
    s.active.push(p.to_path_buf());
    drop(s);
    let r = write_op_nosync(p, &op);
    let mut s = state();
    if let Some(i) = s.active.iter().position(|a| a == p) {
        s.active.swap_remove(i);
    }
    let wake_flush = s.flush_done < s.flush_req || s.q.pending(p);
    let out = match r {
        Ok(file) => {
            if when == When::Lazy {
                s.q.stamp(p, now);
            }
            if let Some(f) = file {
                if s.sync_files.len() < MAX_SYNC_FILES {
                    s.sync_files.push(f);
                } else {
                    s.want_sync = true;
                }
                ensure_worker(&mut s);
                WORK_CV.notify_all();
            } else if wake_flush {
                ensure_worker(&mut s);
                WORK_CV.notify_all();
            }
            Ok(())
        }
        Err(e) => {
            if wake_flush {
                ensure_worker(&mut s);
                WORK_CV.notify_all();
            }
            Err(e)
        }
    };
    DONE_CV.notify_all();
    out
}

pub fn put(p: impl AsRef<Path>, data: impl Into<Vec<u8>>, when: When) -> io::Result<()> {
    submit(p.as_ref(), Op::Put(data.into()), when)
}
pub fn append(p: impl AsRef<Path>, data: impl Into<Vec<u8>>, when: When) -> io::Result<()> {
    submit(p.as_ref(), Op::Append(data.into()), when)
}
pub fn remove(p: impl AsRef<Path>, when: When) -> io::Result<()> {
    submit(p.as_ref(), Op::Remove, when)
}
pub fn read_to_string(p: impl AsRef<Path>) -> io::Result<String> {
    read_to_string_path(p.as_ref())
}
fn read_to_string_path(p: &Path) -> io::Result<String> {
    let mut s = state();
    loop {
        if s.active.iter().any(|a| a == p) {
            s = DONE_CV.wait(s).unwrap_or_else(|e| e.into_inner());
            continue;
        }
        if let Some(op) = s.q.items.iter().find(|i| i.path == p).map(|i| &i.op) {
            match op {
                Op::Put(b) => return Ok(String::from_utf8_lossy(b).into_owned()),
                Op::Remove => return Err(io::ErrorKind::NotFound.into()),
                Op::Append(b) => {
                    if s.in_flight_is(p) {
                        s = DONE_CV.wait(s).unwrap_or_else(|e| e.into_inner());
                        continue;
                    }
                    let tail = String::from_utf8_lossy(b).into_owned();
                    drop(s);
                    let mut out = std::fs::read_to_string(p).unwrap_or_default();
                    out.push_str(&tail);
                    return Ok(out);
                }
            }
        }
        if let Some((ip, op)) = &s.in_flight {
            if ip == p {
                match op {
                    Op::Put(b) => return Ok(String::from_utf8_lossy(b).into_owned()),
                    Op::Remove => return Err(io::ErrorKind::NotFound.into()),
                    Op::Append(_) => {
                        s = DONE_CV.wait(s).unwrap_or_else(|e| e.into_inner());
                        continue;
                    }
                }
            }
        }
        drop(s);
        return std::fs::read_to_string(p);
    }
}
pub fn pending(p: impl AsRef<Path>) -> bool {
    let p = p.as_ref();
    let s = state();
    s.q.pending(p) || s.in_flight_is(p) || s.active.iter().any(|a| a == p)
}
/// Does anything wait to be written?
pub fn waiting() -> bool {
    let s = state();
    s.q.queued_files() > 0 || s.in_flight.is_some()
}
/// Tell the queue whether a call is up (every loop turn is fine).
pub fn set_call(on: bool) {
    let mut s = state();
    if s.q.in_call() == on {
        return;
    }
    if on {
        s.q.set_call(true);
        if debug() {
            say("cardq: call up".into());
        }
    } else {
        // Log before clearing `call` and waking `cardq-io` so strace sees
        // `cardq: call over` strictly before any post-call file syscall.
        if debug() {
            say("cardq: call over".into());
        }
        s.q.set_call(false);
        ensure_worker(&mut s);
        WORK_CV.notify_all();
    }
}
/// Wake the background flusher if anything is due; never blocks on disk I/O.
/// Call it every loop turn.
pub fn tick() {
    let mut s = state();
    if s.q.in_call() {
        return;
    }
    let now = Instant::now();
    if s.q.has_due(now) || s.q.sync_due || !s.sync_files.is_empty() || s.want_sync {
        ensure_worker(&mut s);
        WORK_CV.notify_all();
    }
}
/// Request a full flush + `sync(2)` on the background flusher without blocking
/// the UI thread (screen off).
pub fn flush_async() {
    let mut s = state();
    s.async_flush = true;
    s.want_sync = true;
    ensure_worker(&mut s);
    WORK_CV.notify_all();
}
/// Write everything and `sync(2)`, waiting for the background flusher to
/// finish (clean exit, power off).
pub fn flush() {
    let mut s = state();
    ensure_worker(&mut s);
    if !s.started {
        // Worker spawn failed: drain synchronously instead of waiting forever.
        s.q.flush();
        return;
    }
    s.flush_req += 1;
    let target = s.flush_req;
    WORK_CV.notify_all();
    while s.flush_done < target {
        s = DONE_CV.wait(s).unwrap_or_else(|p| p.into_inner());
    }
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

    #[test]
    fn background_flusher_writes_lazy_and_syncs_off_thread() {
        no_sync();
        let d = dir("bg");
        let f = d.join("lazy.txt");
        put(&f, b"first".to_vec(), When::Lazy).unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"first");
        // second lazy write is queued, not yet on disk
        put(&f, b"second".to_vec(), When::Lazy).unwrap();
        assert_eq!(read_to_string(&f).unwrap(), "second");
        flush_async();
        flush();
        assert_eq!(std::fs::read(&f).unwrap(), b"second");
        assert!(!pending(&f));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn requeue_failed_merges_without_clobbering_newer_writes() {
        let d = dir("requeue");
        let f = d.join("log.txt");
        let (mut q, t) = (Queue::new(), Instant::now());
        q.set_call(true);
        q.append(&f, b"one\n".to_vec(), When::Now, t).unwrap();
        let taken = q.take_next(t, true, &[]).unwrap();
        // a newer append arrived while `taken` was in flight
        q.append(&f, b"two\n".to_vec(), When::Now, t).unwrap();
        q.requeue_failed(taken, ms(t, 30_000));
        assert_eq!(q.read_to_string(&f).unwrap(), "one\ntwo\n");
        // a newer Put supersedes a failed write
        let taken = q.take_next(t, true, &[]).unwrap();
        q.put(&f, b"fresh".to_vec(), When::Now, t).unwrap();
        q.requeue_failed(taken, ms(t, 30_000));
        assert_eq!(q.read_to_string(&f).unwrap(), "fresh");
        let _ = std::fs::remove_dir_all(&d);
    }
}
