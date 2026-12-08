//! devlink `POST /run`: run one allowed tool with a time limit (docs/phone-agent.md).
//!
//! Unlike `/shell` (a full `sh -c`, owner-gated), this takes a program and
//! arguments, never a shell line: no pipes, redirects, globbing or `;`, so
//! the check below sees exactly what runs. The program must be on [`TOOLS`]
//! (the static tools on the card, /sdcard/.weaveros/tools/bin) or [`APPLETS`]
//! (busybox). Interpreters (sh, awk, lua, env, xargs, timeout...) are not on
//! the list: they would run anything. The owner's switch is
//! Settings > Developer > "Agent: run tools" (off by default).
//!
//! Refused whatever the program (see [`check`], tested below): flash and
//! raw memory (`mtd`, `ubi`, `/dev/mem`, any /dev node but null, zero and
//! the random ones), the radio side (`mocord`, `phoned`), `wota`, and the
//! reboot, poweroff, halt and shutdown commands, also as an argument of
//! another program. Programs that write may not touch /proc, /sys, /etc,
//! the system directories or /sdcard/.weaveros; `..` is refused everywhere.
//!
//! Also refused: `find -delete`, `tar -C` outside /sdcard, `rm` of /sdcard
//! itself, curl/wget aimed at this phone (loopback, 192.168.7.2, ports 4750
//! and 4760, `--connect-to`, `--resolve`), sqlite3 `-init`/`-cmd` (it always
//! runs with `-safe`). Writing programs may name only /sdcard (not
//! /sdcard/.weaveros); relative paths mean /sdcard (the child's directory).
//! The child runs with a 64 MB address space, 64 MB file size and nice 19,
//! and only one `/run` runs at a time (a second gets 429).
//!
//! Time limit 20 s (1..=120 via `timeout`), output cap 64 KB per stream.
//! Nothing stays running: one child per request, its process group killed
//! on timeout.

use crate::devsvc::{self, Answer, Ctx};
use serde_json::{json, Map, Value};
use std::io::{ErrorKind, Read};
use std::os::fd::{AsRawFd, RawFd};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// The owner's scope (Settings > Developer), copied by `devsvc::sync`.
pub static RUN: AtomicBool = AtomicBool::new(false);

pub const OUT_MAX: usize = 64 << 10;
const TOOLS_BIN: &str = "/sdcard/.weaveros/tools/bin";

/// Static tools on the card (scripts/build-tools.sh).
pub const TOOLS: &[&str] = &["jq", "sqlite3", "curl", "rsync", "file", "bc", "sox", "lame", "unzip", "xz"];

/// Busybox applets: reading, text, files, archives, system facts, network.
pub const APPLETS: &[&str] = &[
    "ls", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep", "sed", "sort", "uniq", "cut", "tr", "paste", "comm", "diff", "cmp", "tac", "rev",
    "nl", "fold", "expand", "split", "stat", "du", "df", "free", "uptime", "date", "cal", "id", "whoami", "uname", "hostname", "ps", "top",
    "pidof", "dmesg", "printenv", "echo", "printf", "true", "false", "basename", "dirname", "readlink", "realpath", "which", "md5sum",
    "sha1sum", "sha256sum", "sha512sum", "cksum", "hexdump", "od", "xxd", "strings", "base64", "seq", "sleep", "expr", "find", "cp", "mv",
    "rm", "mkdir", "rmdir", "touch", "ln", "tar", "gzip", "gunzip", "zcat", "bzip2", "bunzip2", "bzcat", "unxz", "xzcat", "ip", "ifconfig",
    "ping", "nslookup", "wget", "mountpoint", "lsusb", "tee", "install",
];

/// Programs that only read: they may look at /proc, /sys and /etc.
const READERS: &[&str] = &[
    "ls", "cat", "head", "tail", "wc", "grep", "egrep", "fgrep", "sort", "uniq", "cut", "tr", "paste", "comm", "diff", "cmp", "tac", "rev", "nl",
    "fold", "expand", "stat", "du", "df", "free", "uptime", "date", "cal", "id", "whoami", "uname", "hostname", "ps", "top", "pidof", "dmesg",
    "printenv", "echo", "printf", "basename", "dirname", "readlink", "realpath", "which", "md5sum", "sha1sum", "sha256sum", "sha512sum",
    "cksum", "hexdump", "od", "xxd", "strings", "base64", "ip", "ifconfig", "ping", "nslookup", "mountpoint", "lsusb", "file", "jq", "bc",
];

/// Never allowed anywhere in the program or an argument (lower case).
const NEVER: &[&str] = &["mocord", "phoned", "wota", "reboot", "poweroff", "nandwrite", "flash_", "kmem", "mtdblock", "/dev/mem", "/dev/port", "/dev/mtd", "/dev/ubi"];
/// Never allowed as a whole word (so "Rubik" or "asphalt" pass).
const NEVER_WORD: &[&str] = &["halt", "shutdown", "mtd", "ubi"];
/// /dev nodes that are harmless.
const DEV_OK: &[&str] = &["/dev/null", "/dev/zero", "/dev/urandom", "/dev/random", "/dev/stdin", "/dev/stdout", "/dev/stderr"];
/// Places a writing program may not name.
const SYSTEM: &[&str] = &["/proc", "/sys", "/etc", "/bin", "/sbin", "/lib", "/usr", "/sdcard/.weaveros", "/boot", "/root", "/tmp", "/run", "/var", "/mnt"];

/// Split a command line into words: spaces, 'single' and "double" quotes,
/// backslash. Anything else (| ; & < > ` $) stays literal, there is no shell.
pub fn split(s: &str) -> Result<Vec<String>, String> {
    let (mut out, mut cur, mut q, mut any) = (Vec::new(), String::new(), None::<char>, false);
    let mut it = s.chars();
    while let Some(c) = it.next() {
        match (q, c) {
            (None, ' ' | '\t' | '\n') => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            (None, '\'' | '"') => {
                q = Some(c);
                any = true;
            }
            (Some(x), _) if c == x => q = None,
            (Some('\''), _) => cur.push(c),
            (_, '\\') => cur.push(it.next().ok_or("trailing backslash")?),
            _ => {
                cur.push(c);
                any = true;
            }
        }
    }
    if q.is_some() {
        return Err("unclosed quote".into());
    }
    if any {
        out.push(cur);
    }
    Ok(out)
}

fn under(arg: &str, dir: &str) -> bool {
    // Match the directory at the start of a path value (`/tmp`, `--out=/tmp`,
    // `-o/tmp`), never inside a legitimate subpath like `/sdcard/tmp`.
    arg.match_indices(dir).any(|(i, _)| {
        let boundary = i == 0
            || arg.as_bytes()[i - 1] == b'='
            || (arg.starts_with('-') && !arg.starts_with("--") && i == 2);
        let rest = &arg[i + dir.len()..];
        boundary && (rest.is_empty() || rest.starts_with('/'))
    })
}

/// The refusal rule: `Err(why)` when argv (program first) may not run.
pub fn check(argv: &[String]) -> Result<(), String> {
    let prog = argv.first().ok_or("empty command")?;
    if prog.contains('/') {
        return Err("give the program name only (no path)".into());
    }
    let reader = READERS.contains(&prog.as_str());
    for a in argv {
        let l = a.to_lowercase();
        let hit = NEVER.iter().find(|w| l.contains(**w)).or_else(|| NEVER_WORD.iter().find(|w| l.split(|c: char| !c.is_ascii_alphabetic()).any(|t| t == **w)));
        if let Some(w) = hit {
            return Err(format!("refused: '{w}' (flash, radio and power are never reachable)"));
        }
        if a.split(['/', '=']).any(|p| p == "..") {
            return Err("refused: '..' in a path".into());
        }
        if a.contains("/dev/") && !DEV_OK.iter().any(|d| a.contains(d)) || under(a, "/dev") && !DEV_OK.contains(&a.as_str()) {
            return Err("refused: only /dev/null, zero and urandom may be named".into());
        }
        if !reader {
            if let Some(d) = SYSTEM.iter().find(|d| under(a, d)) {
                return Err(format!("refused: {prog} writes, and {d} is not for it"));
            }
        }
    }
    if !TOOLS.contains(&prog.as_str()) && !APPLETS.contains(&prog.as_str()) {
        return Err(format!("{prog} is not on the run list (see GET /run/list)"));
    }
    let has = |w: &[&str]| argv.iter().skip(1).any(|a| w.iter().any(|x| a == x || a.starts_with(&format!("{x}="))));
    let bad = match prog.as_str() {
        "find" => has(&["-exec", "-execdir", "-ok", "-okdir", "-delete"]),
        "tar" => has(&["--to-command", "--use-compress-program", "--checkpoint-action", "--rsh-command", "-I"]),
        "rsync" => argv.iter().skip(1).any(|a| a.starts_with("-e") || a.contains("rsh") || a.contains("rsync-path") || a.contains("::") || a.contains('@')),
        // -init and -cmd run SQL or dot-commands before -safe could judge them
        "sqlite3" => has(&["-init", "--init", "-cmd", "--cmd"]) || argv.iter().skip(1).any(|a| a.trim_start().starts_with('.') || a.to_lowercase().contains("load_extension")),
        "wget" | "curl" => has(&["-K", "--config", "--proxy-cmd", "-P", "--connect-to", "--resolve"]) || argv.iter().skip(1).any(|a| local_target(a)),
        "sed" | "unzip" | "zip" | "xz" | "gzip" | "ls" | "top" => false,
        "ip" | "ifconfig" => argv.iter().skip(1).any(|a| ["add", "del", "set", "flush", "up", "down", "route", "link", "netns", "addr", "replace"].contains(&a.as_str())),
        _ => false,
    };
    if bad {
        return Err(format!("refused: that {prog} option can run other programs or change the system"));
    }
    if !reader {
        for c in path_args(argv) {
            let r = resolve(&c);
            if !DEV_OK.contains(&r.as_str()) && !sd_ok(&r) {
                return Err(format!("refused: {prog} writes, and {c} is outside /sdcard (or inside /sdcard/.weaveros)"));
            }
            if prog == "rm" && r == "/sdcard" {
                return Err("refused: rm of /sdcard itself".into());
            }
        }
        if prog == "tar" {
            // -Cdir, -C dir, --directory=dir, --directory dir
            for (i, a) in argv.iter().enumerate().skip(1) {
                let d = match a.as_str() {
                    "-C" | "--directory" => argv.get(i + 1).map(String::as_str),
                    _ => a.strip_prefix("--directory=").or_else(|| a.strip_prefix("-C")),
                };
                if d.is_some_and(|d| !sd_ok(&resolve(d))) {
                    return Err("refused: tar -C must stay inside /sdcard (not /sdcard/.weaveros)".into());
                }
            }
        }
    }
    Ok(())
}

/// Absolute form of a path argument: relative ones are under /sdcard (the
/// child's directory); `.` and empty parts and trailing slashes are dropped
/// (`..` never gets here, [`check`] refuses it).
fn resolve(p: &str) -> String {
    let abs = if p.starts_with('/') { p.to_string() } else { format!("/sdcard/{p}") };
    let parts: Vec<&str> = abs.split('/').filter(|x| !x.is_empty() && *x != ".").collect();
    format!("/{}", parts.join("/"))
}

/// A writing program may touch /sdcard, but not the card's own /sdcard/.weaveros.
fn sd_ok(r: &str) -> bool {
    let inside = |d: &str| r == d || r.strip_prefix(d).is_some_and(|x| x.starts_with('/'));
    inside("/sdcard") && !inside("/sdcard/.weaveros")
}

/// The arguments that may be paths: plain args, `--opt=value`, and attached
/// short path flags like `-o/path`, `-O/path`, `-t/path`, `-f/path`, `-d/path`.
fn path_args(argv: &[String]) -> Vec<String> {
    argv.iter()
        .skip(1)
        .filter_map(|a| {
            if !a.starts_with('-') {
                Some(a.as_str())
            } else if let Some((_, v)) = a.split_once('=') {
                Some(v)
            } else if a.len() > 2 && matches!(a.as_bytes()[1], b'o' | b'O' | b't' | b'f' | b'd' | b'C') {
                Some(&a[2..])
            } else {
                None
            }
        })
        .filter(|p| !p.is_empty() && !p.contains("://"))
        .map(String::from)
        .collect()
}

/// A curl or wget argument (or `--opt=value`) naming this phone: a loopback or
/// the phone's own address, or the devlink and control ports (4750, 4760).
fn local_target(arg: &str) -> bool {
    let a = if arg.starts_with('-') { arg.split_once('=').map_or("", |x| x.1) } else { arg };
    let a = a.rsplit_once("://").map_or(a, |x| x.1);
    let auth = a.split(['/', '?', '#']).next().unwrap_or("");
    let auth = auth.rsplit_once('@').map_or(auth, |x| x.1).to_lowercase();
    let (host, port) = match auth.strip_prefix('[') {
        Some(r) => r.split_once(']').map_or((r, ""), |(h, p)| (h, p.trim_start_matches(':'))),
        None if auth.matches(':').count() > 1 => (auth.as_str(), ""), // bare IPv6
        None => auth.rsplit_once(':').unwrap_or((auth.as_str(), "")),
    };
    let host = host.trim_end_matches('.');
    let numeric = !host.is_empty() && (host.starts_with("0x") || host.bytes().all(|b| b.is_ascii_digit())); // 0, 2130706433, 0x7f000001
    ["4750", "4760"].contains(&port)
        || numeric
        || host == "localhost"
        || host.ends_with(".localhost")
        || host.starts_with("127.")
        || host == "0.0.0.0"
        || ["::1", "0:0:0:0:0:0:0:1", "::", "192.168.7.2"].contains(&host)
}

/// What a finished child produced.
pub struct Out {
    pub status: Option<i32>,
    pub timed_out: bool,
    pub ms: u64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
    pub cut: bool,
}

fn set_nonblock(fd: RawFd) {
    unsafe {
        let fl = libc::fcntl(fd, libc::F_GETFL);
        if fl >= 0 {
            libc::fcntl(fd, libc::F_SETFL, fl | libc::O_NONBLOCK);
        }
    }
}

/// Drain up to 64 KiB per poll turn from a non-blocking pipe, keeping `cap`
/// bytes and discarding the rest so a fast producer cannot starve the timeout.
fn drain_pipe<R: Read>(slot: &mut Option<R>, dst: &mut Vec<u8>, cap: usize, cut: &mut bool) {
    let Some(r) = slot.as_mut() else { return };
    let mut tmp = [0u8; 4096];
    for _ in 0..16 {
        match r.read(&mut tmp) {
            Ok(0) => {
                *slot = None;
                return;
            }
            Ok(n) => {
                let keep = cap.saturating_sub(dst.len()).min(n);
                if keep > 0 {
                    dst.extend_from_slice(&tmp[..keep]);
                }
                if keep < n {
                    *cut = true;
                }
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => return,
            Err(e) if e.kind() == ErrorKind::Interrupted => continue,
            Err(_) => {
                *slot = None;
                return;
            }
        }
    }
}

/// Run `cmd` with no stdin, in its own process group, for at most `secs`
/// seconds, keeping `cap` bytes of each stream (the rest is drained).
/// Shared by `/run` and `/shell`.
///
/// Uses non-blocking `poll(2)` on the pipes with a short post-exit drain
/// window so a detached grandchild that keeps stdout/stderr open can never
/// hang `exec` or wedge [`Busy`].
pub fn exec(mut cmd: Command, secs: u64, cap: usize) -> std::io::Result<Out> {
    const POST_EXIT_DRAIN: Duration = Duration::from_millis(200);
    let t0 = Instant::now();
    let deadline = t0 + Duration::from_secs(secs);
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn()?;
    let mut out_s = child.stdout.take();
    let mut err_s = child.stderr.take();
    if let Some(s) = &out_s {
        set_nonblock(s.as_raw_fd());
    }
    if let Some(s) = &err_s {
        set_nonblock(s.as_raw_fd());
    }
    let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
    let (mut out_cut, mut err_cut) = (false, false);
    let mut timed_out = false;
    let mut status: Option<Option<i32>> = None;
    let mut exited_at: Option<Instant> = None;

    loop {
        let mut pfds = [libc::pollfd { fd: -1, events: libc::POLLIN, revents: 0 }; 2];
        let mut npfd = 0usize;
        if let Some(s) = &out_s {
            pfds[npfd].fd = s.as_raw_fd();
            npfd += 1;
        }
        if let Some(s) = &err_s {
            pfds[npfd].fd = s.as_raw_fd();
            npfd += 1;
        }
        let wait_ms: i32 = if let Some(at) = exited_at {
            if npfd == 0 {
                break;
            }
            let left = POST_EXIT_DRAIN.saturating_sub(at.elapsed());
            if left.is_zero() {
                break;
            }
            left.as_millis().min(30) as i32
        } else {
            deadline.saturating_duration_since(Instant::now()).as_millis().min(30) as i32
        };
        if npfd > 0 {
            unsafe { libc::poll(pfds.as_mut_ptr(), npfd as _, wait_ms) };
        } else if status.is_none() {
            std::thread::sleep(Duration::from_millis(wait_ms.max(1) as u64));
        }
        drain_pipe(&mut out_s, &mut stdout, cap, &mut out_cut);
        drain_pipe(&mut err_s, &mut stderr, cap, &mut err_cut);

        if status.is_none() {
            match child.try_wait() {
                Ok(Some(s)) => {
                    status = Some(s.code());
                    exited_at = Some(Instant::now());
                    drain_pipe(&mut out_s, &mut stdout, cap, &mut out_cut);
                    drain_pipe(&mut err_s, &mut stderr, cap, &mut err_cut);
                }
                Ok(None) if Instant::now() >= deadline => {
                    // a timeout kills what the child started too
                    unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                    let _ = child.kill();
                    timed_out = true;
                    status = Some(child.wait().ok().and_then(|s| s.code()));
                    exited_at = Some(Instant::now());
                    drain_pipe(&mut out_s, &mut stdout, cap, &mut out_cut);
                    drain_pipe(&mut err_s, &mut stderr, cap, &mut err_cut);
                }
                Ok(None) => {}
                Err(_) => {
                    status = Some(None);
                    exited_at = Some(Instant::now());
                }
            }
        }
        if let Some(at) = exited_at {
            if (out_s.is_none() && err_s.is_none()) || at.elapsed() >= POST_EXIT_DRAIN {
                break;
            }
        }
    }
    drop((out_s, err_s));
    Ok(Out { status: status.flatten(), timed_out, ms: t0.elapsed().as_millis() as u64, cut: out_cut || err_cut, stdout, stderr })
}

/// Variables for the tools' data files on the card (CA bundle, magic database).
fn data_env() -> Vec<(&'static str, String)> {
    let etc = "/sdcard/.weaveros/tools/etc";
    let mut v = Vec::new();
    for (k, f) in [("SSL_CERT_FILE", "ca-bundle.crt"), ("CURL_CA_BUNDLE", "ca-bundle.crt"), ("MAGIC", "magic.mgc")] {
        if Path::new(&format!("{etc}/{f}")).exists() {
            v.push((k, format!("{etc}/{f}")));
        }
    }
    v
}

/// Put the card tools on PATH (after the image's own dirs) and their CA bundle
/// in the environment of wtui, so the Terminal app, `/shell` and wasm-started
/// children see them. Also lets login shells (serial) find them without a new
/// image: /root/.profile is a symlink to the card's tools/env (a few bytes of
/// RAM; ash reads it after /etc/profile). Runs once at start; no thread.
pub fn tools_env() {
    let path = std::env::var("PATH").unwrap_or_else(|_| "/sbin:/bin:/usr/sbin:/usr/bin".into());
    if !path.split(':').any(|p| p == TOOLS_BIN) {
        std::env::set_var("PATH", format!("{path}:{TOOLS_BIN}"));
    }
    for (k, v) in data_env() {
        std::env::set_var(k, v);
    }
    let _ = std::os::unix::fs::symlink("/sdcard/.weaveros/tools/env", "/root/.profile");
}

/// The command to start for an allowed program: a card tool, else a busybox
/// applet (the card's full busybox when it is there, else the image's).
fn command(prog: &str, args: &[String]) -> Command {
    let tool = format!("{TOOLS_BIN}/{prog}");
    let mut c;
    if TOOLS.contains(&prog) && Path::new(&tool).exists() {
        c = Command::new(tool);
    } else {
        let full = format!("{TOOLS_BIN}/busybox-full");
        c = Command::new(if Path::new(&full).exists() { full } else { "/bin/busybox".into() });
        c.arg(prog);
    }
    c.args(prepared(prog, args)).current_dir("/sdcard");
    limit(&mut c);
    c.env("PATH", format!("/sbin:/bin:/usr/sbin:/usr/bin:{TOOLS_BIN}")).env("HOME", "/root").env("TERM", "dumb");
    c.envs(data_env());
    c
}

/// Arguments as run: sqlite3 always gets `-safe` (no dot-commands that run
/// programs or touch files, no extensions), whatever the caller sent.
fn prepared(prog: &str, args: &[String]) -> Vec<String> {
    let mut v = Vec::new();
    if prog == "sqlite3" {
        v.push("-safe".to_string());
    }
    v.extend_from_slice(args);
    v
}

/// Address space limit of a `/run` child. 64 MB: roomy for the static
/// curl, sqlite3, sox and rsync on armv7, small for a runaway (xz at its
/// default preset needs more; use `xz -3` or lower).
const AS_MAX: libc::rlim_t = 64 << 20;
/// Largest file a `/run` child may write.
const FSIZE_MAX: libc::rlim_t = 64 << 20;

/// Before exec in the child: memory and file size limits, lowest priority
/// (only setrlimit and setpriority, both async-signal-safe).
pub fn limit(c: &mut Command) {
    unsafe {
        c.pre_exec(|| {
            for (res, max) in [(libc::RLIMIT_AS, AS_MAX), (libc::RLIMIT_FSIZE, FSIZE_MAX)] {
                let l = libc::rlimit { rlim_cur: max, rlim_max: max };
                if libc::setrlimit(res, &l) != 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            libc::setpriority(libc::PRIO_PROCESS, 0, 19);
            Ok(())
        });
    }
}

/// Only one `/run` or `/shell` at a time (the phone has little RAM and one CPU).
static BUSY: AtomicBool = AtomicBool::new(false);

pub struct Busy;

impl Busy {
    pub fn take() -> Option<Busy> {
        BUSY.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok().map(|_| Busy)
    }
}

impl Drop for Busy {
    fn drop(&mut self) {
        BUSY.store(false, Ordering::Release);
    }
}

/// `GET /run/list`: what may run.
pub fn list() -> Answer {
    let (have, missing): (Vec<&str>, Vec<&str>) = TOOLS.iter().partition(|t| Path::new(&format!("{TOOLS_BIN}/{t}")).exists());
    (200, json!({ "tools": have, "missing": missing, "applets": APPLETS, "enabled": RUN.load(Ordering::Relaxed) }))
}

/// `POST /run`: `cmd` (a command line) or `argv` (a JSON array), `timeout`.
pub fn run(ctx: &Ctx, a: &Map<String, Value>, body: &[u8]) -> Answer {
    if !RUN.load(Ordering::Relaxed) {
        return (403, json!({ "error": "run tools is off: the owner turns it on in Settings > Developer > Agent: run tools" }));
    }
    let argv: Result<Vec<String>, String> = match a.get("argv").and_then(|v| v.as_array()) {
        Some(v) => v.iter().map(|x| x.as_str().map(String::from).ok_or_else(|| "argv must be strings".to_string())).collect(),
        None => split(&devsvc::a_str(a, "cmd").unwrap_or_else(|| String::from_utf8_lossy(body).into_owned())),
    };
    let argv = match argv {
        Ok(v) if !v.is_empty() => v,
        Ok(_) => return (400, json!({ "error": "cmd" })),
        Err(e) => return (400, json!({ "error": e })),
    };
    let line = argv.join(" ").chars().take(160).collect::<String>();
    if let Err(why) = check(&argv) {
        devsvc::audit(&ctx.data, &format!("run REFUSED: {line} ({why})"));
        return (403, json!({ "error": why }));
    }
    let Some(_busy) = Busy::take() else {
        return (429, json!({ "error": "busy: another run is in progress, try again when it ends" }));
    };
    let secs = devsvc::a_i64(a, "timeout").unwrap_or(20).clamp(1, 120) as u64;
    let o = match exec(command(&argv[0], &argv[1..]), secs, OUT_MAX) {
        Ok(o) => o,
        Err(e) => return (500, json!({ "error": e.to_string() })),
    };
    devsvc::audit(&ctx.data, &format!("run exit={:?} {}ms: {line}", o.status, o.ms));
    (
        200,
        json!({
            "exit": o.status, "timed_out": o.timed_out, "ms": o.ms, "cut": o.cut,
            "stdout": String::from_utf8_lossy(&o.stdout), "stderr": String::from_utf8_lossy(&o.stderr),
        }),
    )
}

#[cfg(test)]
pub(crate) static TEST_BUSY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use super::*;

    fn ck(s: &str) -> Result<(), String> {
        check(&split(s).unwrap())
    }

    #[test]
    fn allows_the_useful_things() {
        for s in [
            "jq -n 1+1", "df -h /sdcard", "ls -l /sdcard/Music", "cat /proc/meminfo", "curl -s https://example.com", "sqlite3 /sdcard/a.db 'select 1'",
            "sox in.wav out.mp3", "lame in.wav out.mp3", "free", "cp a.txt b.txt", "find /sdcard -name '*.wav'", "bc", "grep -r hi /sdcard/Notes",
        ] {
            assert!(ck(s).is_ok(), "{s}: {:?}", ck(s));
        }
    }

    #[test]
    fn refuses_flash_radio_and_power() {
        for s in [
            "cat /dev/mtd0", "dd if=/dev/mtd3 of=x", "cp x /dev/mtdblock1", "reboot", "poweroff -f", "halt", "busybox reboot", "strace reboot",
            "cat /dev/mem", "ls /dev/ttyGS0", "cp a /dev/ubi0", "kill mocord", "ps phoned", "cat /bin/mocord", "wota write x", "curl -o /dev/mtd0 http://x",
            "sqlite3 'attach /dev/mtd0 as x'", "rm -r /sdcard/.weaveros", "cp x /sdcard/.weaveros/bin/wtui", "rm /etc/profile", "touch /proc/x",
        ] {
            assert!(ck(s).is_err(), "{s} must be refused");
        }
    }

    #[test]
    fn refuses_what_could_run_anything() {
        for s in [
            "sh -c ls", "lua -e 1", "awk 1", "env reboot", "xargs ls", "/bin/ls", "find / -exec rm {} +", "socat EXEC:ls -", "rsync -e sh a b",
            "sqlite3 db .shell", "cat ../x", "tar --to-command=sh -xf a", "strace -p 1",
        ] {
            assert!(ck(s).is_err(), "{s} must be refused");
        }
    }

    #[test]
    fn refuses_the_hardening_cases() {
        for s in [
            "strace ls", "socat - TCP:1.2.3.4:5", "sqlite3 -init x.sql a.db", "sqlite3 --cmd '.shell' a.db", "sqlite3 -cmd 'select 1' a.db",
            "curl http://localhost/", "curl http://127.0.0.1:80/", "curl http://192.168.7.1:4750/x", "curl -s [::1]:80", "curl 0.0.0.0", "wget http://0/",
            "curl http://192.168.7.2/", "curl --connect-to a:1:b:2 x", "curl --resolve a:80:127.0.0.1 x", "curl --url=http://localhost/",
            "rm -r /sdcard", "rm -r .", "rm -r /sdcard/", "find /sdcard -delete", "tar -C /etc -xf a.tar", "tar -C/etc -xf a.tar",
            "tar --directory=/var -xf a", "tar -C /sdcard/.weaveros -xf a", "touch /sdcard/.weaveros/x", "touch .weaveros/x", "cp a /var/b",
        ] {
            assert!(ck(s).is_err(), "{s} must be refused");
        }
        for s in ["curl https://example.com:8443/x", "tar -C /sdcard/Music -xf a.tar", "rm -r /sdcard/tmp", "cp a /dev/null", "rm a.txt"] {
            assert!(ck(s).is_ok(), "{s}: {:?}", ck(s));
        }
    }

    #[test]
    fn relative_paths_are_under_sdcard() {
        assert_eq!(resolve("a/./b//c/"), "/sdcard/a/b/c");
        assert_eq!(resolve("/sdcard/"), "/sdcard");
        assert_eq!(resolve("."), "/sdcard");
        assert!(!sd_ok(&resolve("/sdcardx")) && sd_ok(&resolve("Music")));
    }

    #[test]
    fn sqlite3_gets_safe_first() {
        let a = prepared("sqlite3", &["a.db".into(), "select 1".into()]);
        assert_eq!(a, ["-safe", "a.db", "select 1"]);
        assert_eq!(prepared("jq", &[".".to_string()]).len(), 1);
    }

    #[test]
    fn child_limits_apply_and_one_run_at_a_time() {
        let _tl = TEST_BUSY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let mut c = Command::new("sh");
        c.args(["-c", "ulimit -v"]);
        limit(&mut c);
        let o = exec(c, 5, 100).unwrap();
        assert_eq!(String::from_utf8_lossy(&o.stdout).trim(), (AS_MAX / 1024).to_string());
        let g = Busy::take().expect("free");
        assert!(Busy::take().is_none());
        drop(g);
        assert!(Busy::take().is_some());
    }

    #[test]
    fn readers_may_look_at_proc_and_sys() {
        assert!(ck("cat /sys/class/power_supply/battery/capacity").is_ok());
        assert!(ck("ls /etc").is_ok());
        assert!(ck("cat /dev/null").is_ok());
    }

    #[test]
    fn split_follows_quotes_and_keeps_shell_chars_literal() {
        assert_eq!(split("echo 'a b' \"c d\" e\\ f").unwrap(), ["echo", "a b", "c d", "e f"]);
        assert_eq!(split("echo a|b ;x").unwrap(), ["echo", "a|b", ";x"]);
        assert!(split("echo 'x").is_err());
    }

    #[test]
    fn exec_times_out_and_caps_output() {
        let mut c = Command::new("sleep");
        c.arg("5");
        let o = exec(c, 1, 16).unwrap();
        assert!(o.timed_out && o.ms < 3000);
        let mut c = Command::new("sh");
        c.args(["-c", "head -c 100000 /dev/zero | tr '\\0' x"]);
        let o = exec(c, 10, 1000).unwrap();
        assert_eq!(o.stdout.len(), 1000);
        assert!(o.cut);
    }

    #[test]
    fn exec_does_not_hang_when_detached_grandchild_holds_fds() {
        let _tl = TEST_BUSY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Detached grandchild in a new session inherits stdout/stderr FDs and
        // survives SIGKILL of the child's process group. `exec` must still
        // return promptly on timeout and never wedge `Busy`.
        let g = Busy::take().expect("Busy free before test");
        let mut c = Command::new("sh");
        c.args(["-c", "setsid sleep 30 & echo $!; sleep 30"]);
        let o = exec(c, 1, 256).unwrap();
        drop(g);
        let out = String::from_utf8_lossy(&o.stdout);
        if let Ok(gpid) = out.trim().parse::<i32>() {
            unsafe { libc::kill(gpid, libc::SIGKILL) };
        }
        assert!(o.timed_out, "expected timeout, got exit={:?} ms={}", o.status, o.ms);
        assert!(o.ms < 3000, "exec hung waiting for detached grandchild FDs: {}ms", o.ms);
        // Busy is cleanly released and available again
        let g2 = Busy::take().expect("Busy must not remain wedged");
        drop(g2);
    }
}
