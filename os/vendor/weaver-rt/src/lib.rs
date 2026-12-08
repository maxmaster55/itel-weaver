//! # weaver-rt
//!
//! Load and compile WebAssembly modules on a background thread so a UI
//! loop never waits for the disk or the compiler. Ask for a module, keep
//! drawing, and poll for the result each frame.
//!
//! ```no_run
//! use weaver_rt::{Loader, ScanEvent};
//!
//! let loader = Loader::new(wasmi::Engine::default())?;
//!
//! // One module.
//! loader.begin_load("apps/clock.wasm")?;
//! loop {
//!     // ... draw a frame ...
//!     if let Some(result) = loader.poll_load() {
//!         let prepared = result?;
//!         println!("compiled {} bytes", prepared.size);
//!         break;
//!     }
//! }
//!
//! // Every module in a folder, one event at a time.
//! loader.begin_scan("apps")?;
//! loop {
//!     match loader.poll_scan() {
//!         Some(ScanEvent::Module(path, Ok(_))) => println!("ready: {path}"),
//!         Some(ScanEvent::Module(path, Err(e))) => println!("{path}: {e}"),
//!         Some(ScanEvent::Done(problems)) => break,
//!         None => { /* draw a frame */ }
//!     }
//! }
//! # Ok::<(), String>(())
//! ```
//!
//! Compiled modules are cached (up to 8 modules or 32 MiB) and reused
//! while the file's size and modification time are unchanged. Modules over
//! 16 MiB and folders over 4096 entries or 256 apps are refused. Starting a
//! new load or scan supersedes the previous one; stale results are dropped.
//! Instantiating, linking imports and enforcing capabilities stay with the
//! caller.
#![warn(missing_docs)]

use std::collections::VecDeque;
use std::io::Read;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex};
use std::time::SystemTime;
use wasmi::{Engine, Module};

const MAX_MODULE_BYTES: usize = 16 * 1024 * 1024;
const CACHE_BYTES: usize = 32 * 1024 * 1024;
const CACHE_ENTRIES: usize = 8;
const MAX_DIRECTORY_ENTRIES: usize = 4096;
const MAX_APPS: usize = 256;

/// A compiled module, ready to instantiate.
#[derive(Clone)]
pub struct Prepared {
    /// The compiled module.
    pub module: Module,
    /// Size of the `.wasm` file in bytes.
    pub size: usize,
}

/// One step of a folder scan from [`Loader::poll_scan`].
pub enum ScanEvent {
    /// A module finished compiling (or failed, with the reason).
    Module(String, Result<Prepared, String>),
    /// The scan is complete; problems reading the folder, if any.
    Done(Vec<String>),
}

#[derive(Default)]
struct State {
    load_generation: u64,
    scan_generation: u64,
    load: Option<(u64, String)>,
    scan: Option<(u64, String)>,
    loaded: Option<Result<Prepared, String>>,
    scanned: Option<ScanEvent>,
    shutdown: bool,
}
#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

/// A background module loader. Dropping it stops the worker thread.
pub struct Loader {
    shared: Arc<Shared>,
}
struct Cached {
    path: String,
    modified: Option<SystemTime>,
    len: u64,
    prepared: Prepared,
}
struct Scan {
    generation: u64,
    paths: VecDeque<String>,
    problems: Vec<String>,
}
enum Work {
    Load(u64, String),
    BeginScan(u64, String),
    NextScan,
}

impl Loader {
    /// Start the worker thread, compiling with `engine`.
    pub fn new(engine: Engine) -> Result<Self, String> {
        let shared = Arc::new(Shared::default());
        let owned = shared.clone();
        std::thread::Builder::new()
            .name("loom-modules".into())
            .spawn(move || {
                let mut cache = VecDeque::<Cached>::new();
                let mut scan: Option<Scan> = None;
                loop {
                    let work = {
                        let Ok(mut state) = owned.state.lock() else {
                            return;
                        };
                        loop {
                            if state.shutdown {
                                return;
                            }
                            if let Some((generation, path)) = state.load.take() {
                                break Work::Load(generation, path);
                            }
                            if let Some((generation, dir)) = state.scan.take() {
                                break Work::BeginScan(generation, dir);
                            }
                            if scan.is_some() && state.scanned.is_none() {
                                break Work::NextScan;
                            }
                            let Ok(next) = owned.wake.wait(state) else {
                                return;
                            };
                            state = next;
                        }
                    };
                    match work {
                        Work::Load(generation, path) => {
                            let result = prepare(&engine, &path, &mut cache);
                            let Ok(mut state) = owned.state.lock() else {
                                return;
                            };
                            if generation == state.load_generation {
                                state.loaded = Some(result);
                            }
                        }
                        Work::BeginScan(generation, dir) => {
                            let (paths, problems) = directory_paths(&dir);
                            scan = Some(Scan {
                                generation,
                                paths,
                                problems,
                            });
                        }
                        Work::NextScan => {
                            let current = scan.as_mut().unwrap();
                            let generation = current.generation;
                            let event = if let Some(path) = current.paths.pop_front() {
                                ScanEvent::Module(path.clone(), prepare(&engine, &path, &mut cache))
                            } else {
                                ScanEvent::Done(std::mem::take(&mut current.problems))
                            };
                            let done = matches!(event, ScanEvent::Done(_));
                            let Ok(mut state) = owned.state.lock() else {
                                return;
                            };
                            if generation == state.scan_generation {
                                state.scanned = Some(event);
                            }
                            if done || generation != state.scan_generation {
                                scan = None;
                            }
                        }
                    }
                }
            })
            .map_err(|error| format!("module worker: {error}"))?;
        Ok(Self { shared })
    }

    /// Start loading and compiling one `.wasm` file. Replaces any load in
    /// progress.
    pub fn begin_load(&self, path: &str) -> Result<(), String> {
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "module worker poisoned")?;
        state.load_generation += 1;
        state.load = Some((state.load_generation, path.to_owned()));
        state.loaded = None;
        self.shared.wake.notify_one();
        Ok(())
    }
    /// The result of the last [`Loader::begin_load`], once it is ready.
    /// Never blocks.
    pub fn poll_load(&self) -> Option<Result<Prepared, String>> {
        self.shared.state.try_lock().ok()?.loaded.take()
    }
    /// Forget the load in progress.
    pub fn cancel_load(&self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.load_generation = state.load_generation.wrapping_add(1);
            state.load = None;
            state.loaded = None;
        }
    }
    /// Start compiling every `.wasm` file in `dir`. Replaces any scan in
    /// progress.
    pub fn begin_scan(&self, dir: &str) -> Result<(), String> {
        let mut state = self
            .shared
            .state
            .lock()
            .map_err(|_| "module worker poisoned")?;
        state.scan_generation += 1;
        state.scan = Some((state.scan_generation, dir.to_owned()));
        state.scanned = None;
        self.shared.wake.notify_one();
        Ok(())
    }
    /// The next scan event, if one is ready. Never blocks; the worker
    /// moves on to the next module once you take an event.
    pub fn poll_scan(&self) -> Option<ScanEvent> {
        let result = self.shared.state.try_lock().ok()?.scanned.take();
        if result.is_some() {
            self.shared.wake.notify_one();
        }
        result
    }
}
impl Drop for Loader {
    fn drop(&mut self) {
        if let Ok(mut state) = self.shared.state.lock() {
            state.shutdown = true;
            self.shared.wake.notify_one();
        }
        // A stalled regular-file driver cannot make dropping the UI wait.
    }
}

fn directory_paths(dir: &str) -> (VecDeque<String>, Vec<String>) {
    let mut problems = Vec::new();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) => return (VecDeque::new(), vec![format!("{dir}: {error}")]),
    };
    let mut paths = Vec::<PathBuf>::new();
    for (index, entry) in entries.enumerate() {
        if index >= MAX_DIRECTORY_ENTRIES {
            problems.push(format!(
                "{dir}: catalogue capped at {MAX_DIRECTORY_ENTRIES} directory entries"
            ));
            break;
        }
        match entry {
            Ok(entry) if entry.path().extension().and_then(|s| s.to_str()) == Some("wasm") => {
                paths.push(entry.path())
            }
            Ok(_) => {}
            Err(error) => problems.push(format!("{dir}: {error}")),
        }
    }
    paths.sort();
    if paths.len() > MAX_APPS {
        paths.truncate(MAX_APPS);
        problems.push(format!("{dir}: catalogue capped at {MAX_APPS} apps"));
    }
    (
        paths
            .into_iter()
            .map(|path| path.display().to_string())
            .collect(),
        problems,
    )
}

fn prepare(engine: &Engine, path: &str, cache: &mut VecDeque<Cached>) -> Result<Prepared, String> {
    let mut file = std::fs::File::open(path).map_err(|error| format!("{path}: {error}"))?;
    let metadata = file
        .metadata()
        .map_err(|error| format!("{path}: {error}"))?;
    if !metadata.is_file() || metadata.len() > MAX_MODULE_BYTES as u64 {
        return Err(format!(
            "{path}: expected a regular Wasm file at most {MAX_MODULE_BYTES} bytes"
        ));
    }
    let modified = metadata.modified().ok();
    if let Some(index) = cache.iter().position(|cached| {
        cached.path == path
            && cached.len == metadata.len()
            && modified.is_some()
            && cached.modified == modified
    }) {
        let hit = cache.remove(index).unwrap();
        let prepared = hit.prepared.clone();
        cache.push_back(hit);
        return Ok(prepared);
    }
    let mut bytes = Vec::new();
    file.by_ref()
        .take((MAX_MODULE_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("{path}: {error}"))?;
    if bytes.len() > MAX_MODULE_BYTES {
        return Err(format!("{path}: module exceeds {MAX_MODULE_BYTES} bytes"));
    }
    let prepared = Prepared {
        module: Module::new(engine, &bytes[..])
            .map_err(|error| format!("{path}: invalid Wasm: {error}"))?,
        size: bytes.len(),
    };
    cache.retain(|cached| cached.path != path);
    while cache.len() >= CACHE_ENTRIES
        || cache
            .iter()
            .map(|cached| cached.prepared.size)
            .sum::<usize>()
            + prepared.size
            > CACHE_BYTES
    {
        cache.pop_front();
    }
    cache.push_back(Cached {
        path: path.to_owned(),
        modified,
        len: metadata.len(),
        prepared: prepared.clone(),
    });
    Ok(prepared)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn loads_valid_module_and_reports_invalid_module() {
        let dir = std::env::temp_dir().join(format!("weaver-rt-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.wasm");
        let bad = dir.join("bad.wasm");
        std::fs::write(
            &good,
            wat::parse_str("(module (func (export \"run\")))").unwrap(),
        )
        .unwrap();
        std::fs::write(&bad, b"invalid").unwrap();
        let loader = Loader::new(Engine::default()).unwrap();
        for (path, expected) in [(&good, true), (&bad, false)] {
            loader.begin_load(path.to_str().unwrap()).unwrap();
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(result) = loader.poll_load() {
                    assert_eq!(result.is_ok(), expected);
                    break;
                }
                assert!(Instant::now() < deadline, "module worker timed out");
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
