# weaver-rt

**Load WebAssembly modules without freezing your UI.** `weaver-rt` reads
and compiles `.wasm` files (with [wasmi](https://github.com/wasmi-labs/wasmi))
on a background thread. Your frame loop asks for a module, keeps drawing,
and polls for the result; it never waits on the disk or the compiler.

```toml
[dependencies]
weaver-rt = { git = "https://github.com/maxmaster55/weaver-rt" }
wasmi = "0.47"
```

```rust,no_run
use weaver_rt::{Loader, ScanEvent};

let loader = Loader::new(wasmi::Engine::default())?;

// Load one module while the UI keeps running.
loader.begin_load("apps/clock.wasm")?;
let prepared = loop {
    // ... draw a frame ...
    if let Some(result) = loader.poll_load() {
        break result?;
    }
};
println!("compiled {} bytes", prepared.size);

// Or compile a whole folder of apps, one event per frame.
loader.begin_scan("apps")?;
loop {
    match loader.poll_scan() {
        Some(ScanEvent::Module(path, Ok(_))) => println!("ready: {path}"),
        Some(ScanEvent::Module(path, Err(e))) => println!("skipped {path}: {e}"),
        Some(ScanEvent::Done(_problems)) => break,
        None => { /* draw a frame */ }
    }
}
# Ok::<(), String>(())
```

## What it does

- **Never blocks the caller.** `poll_load` and `poll_scan` use `try_lock`
  and return `None` until something is ready.
- **Latest request wins.** Starting a new load or scan supersedes the old
  one; its results are dropped. `cancel_load` forgets the current load.
- **Caches compiled modules.** Up to 8 modules or 32 MiB, reused while
  the file's size and modification time are unchanged.
- **Bounded.** Modules over 16 MiB, folders over 4,096 entries and more
  than 256 apps are refused with a readable message, so a bad folder can't
  exhaust memory.
- **Scans gently.** A folder scan compiles one module per poll, so a big
  folder doesn't hog the worker.

## What it leaves to you

Instantiating modules, linking imports, enforcing capabilities, fuel and
memory limits all stay with the host. For apps written against the Loom
host, see [weaver-sdk](https://github.com/maxmaster55/weaver-sdk), where
the import list is the capability list.

This crate was extracted from the WeaverOS host; [PRIOR-ART.md](PRIOR-ART.md)
records where the code came from.

## License

MIT.
