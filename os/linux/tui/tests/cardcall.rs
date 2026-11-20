//! Phase 3 (docs/design-rune-drawer-claude.md, section 7): while a call is up
//! the core writes nothing under `--data` (the card). The core runs under
//! strace with a fake incoming call; the call log and the missed-call
//! notification are made while it is up (red rejects it), are held by cardq
//! (`WTUI_DEBUG=1` says so on stderr, which strace records in order with the
//! file calls) and reach the files only after the call is over.
//!
//! Needs `strace`; says so and passes without it (the CI box has none).

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn wait<T>(limit: Duration, mut f: impl FnMut() -> Option<T>) -> Option<T> {
    let end = Instant::now() + limit;
    loop {
        if let Some(v) = f() {
            return Some(v);
        }
        if Instant::now() > end {
            return None;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn children_of(pid: u32) -> Vec<i32> {
    std::fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .filter_map(|e| {
            let p: i32 = e.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(format!("/proc/{p}/stat")).ok()?;
            let rest = stat.split_once(") ")?.1;
            (rest.split(' ').nth(1)? == pid.to_string()).then_some(p)
        })
        .collect()
}

/// Does this strace line change something under `data`?
fn writes_data(line: &str, data: &str) -> bool {
    if !line.contains(data) || line.contains("wtui.sock") || line.contains("fake-ring") {
        return false;
    }
    if line.starts_with("openat(") || line.contains(" openat(") {
        return ["O_WRONLY", "O_RDWR", "O_CREAT", "O_APPEND", "O_TRUNC"].iter().any(|f| line.contains(f));
    }
    ["rename", "unlink", "mkdir", "truncate", "write(", "fsync", "fdatasync"].iter().any(|c| line.contains(c))
}

#[test]
fn the_core_writes_nothing_to_the_card_while_a_call_is_up() {
    if Command::new("strace").arg("-V").stdout(Stdio::null()).status().is_err() {
        eprintln!("cardcall: strace not installed, skipped");
        return;
    }
    let dir: PathBuf = std::env::temp_dir().join(format!("wtui-cardcall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let data = dir.join("data");
    std::fs::create_dir_all(&data).unwrap();
    std::fs::write(data.join("settings.toml"), "devlink = false\n").unwrap();
    let fifo = dir.join("keys");
    let trace = dir.join("strace.txt");
    let err = std::fs::File::create(dir.join("err.log")).unwrap();
    let mut strace = Command::new("strace")
        .args(["-f", "-y", "-s", "60", "-qq", "-e", "trace=openat,rename,renameat,renameat2,unlink,unlinkat,mkdir,mkdirat,truncate,ftruncate,fsync,fdatasync,write,pwrite64", "-o"])
        .arg(&trace)
        .arg(env!("CARGO_BIN_EXE_wtui"))
        .args(["--fbout"])
        .arg(dir.join("fb.raw"))
        .arg("--keys")
        .arg(&fifo)
        .args(["--fake", "--host", "--data"])
        .arg(&data)
        .env("WTUI_DEBUG", "1")
        .env("WTUI_APPS_BIN", env!("CARGO_BIN_EXE_wtui"))
        .stdin(Stdio::null())
        .stderr(err)
        .spawn()
        .unwrap();
    let say = |msg: &str| std::fs::read_to_string(dir.join("err.log")).unwrap_or_default().contains(msg);
    let keys = wait(Duration::from_secs(15), || {
        use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
        let ok = std::fs::metadata(&fifo).is_ok_and(|m| m.file_type().is_fifo()) && dir.join("fb.raw").exists();
        ok.then(|| std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&fifo).ok()).flatten()
    });
    let result = (|| {
        let mut keys = keys.ok_or("the core did not start")?;
        std::thread::sleep(Duration::from_millis(1500)); // idle
        std::fs::write(data.join("fake-ring"), "").unwrap();
        wait(Duration::from_secs(10), || say("cardq: call up").then_some(())).ok_or("no call came")?;
        // ringing for a while, then red: the call log and the missed-call
        // notification are made now, with the call still up
        std::thread::sleep(Duration::from_millis(3000));
        keys.write_all(b"e").unwrap();
        wait(Duration::from_secs(10), || say("cardq: call over").then_some(())).ok_or("the call did not end")?;
        wait(Duration::from_secs(10), || (data.join("calls.txt").exists() && data.join("notifs.txt").exists()).then_some(())).ok_or("the held files never reached the card")?;
        Ok::<(), &str>(())
    })();
    // stop the core and strace; the trace is complete once strace exits
    for p in children_of(strace.id()) {
        unsafe { libc::kill(p, libc::SIGTERM) };
    }
    let _ = wait(Duration::from_secs(10), || strace.try_wait().ok().flatten());
    let _ = strace.kill();
    let _ = strace.wait();
    let log = std::fs::read_to_string(dir.join("err.log")).unwrap_or_default();
    if let Err(e) = result {
        panic!("{e}; log:\n{log}");
    }
    let trace_text = std::fs::read_to_string(&trace).unwrap();
    let ds = data.to_str().unwrap();
    let (mut up, mut writes_up, mut writes_after, mut held_seen) = (false, Vec::new(), 0, Vec::new());
    for l in trace_text.lines() {
        if l.contains("cardq: call up") {
            up = true;
        } else if l.contains("cardq: call over") {
            up = false;
        } else if l.contains("cardq: held") {
            held_seen.push(l.to_string());
        } else if writes_data(l, ds) {
            if up {
                writes_up.push(l.to_string());
            } else if !held_seen.is_empty() {
                writes_after += 1;
            }
        }
    }
    assert!(writes_up.is_empty(), "the core wrote under --data during the call:\n{}", writes_up.join("\n"));
    assert!(held_seen.iter().any(|l| l.contains("calls.txt")), "the call log was not held: {held_seen:?}");
    assert!(held_seen.iter().any(|l| l.contains("notifs.txt")), "the notification was not held: {held_seen:?}");
    assert!(writes_after > 0, "nothing was written after the call (strace saw no file calls)");
    let calls = std::fs::read_to_string(data.join("calls.txt")).unwrap();
    assert!(calls.starts_with("m +201001234567 "), "{calls:?}");
    assert!(std::fs::read_to_string(data.join("notifs.txt")).unwrap().contains("Missed call"));
    // no half-written temp file is left behind
    assert!(!std::fs::read_dir(&data).unwrap().flatten().any(|e| e.file_name().to_string_lossy().ends_with(".cq~")));
    let _ = std::fs::remove_dir_all(&dir);
}
