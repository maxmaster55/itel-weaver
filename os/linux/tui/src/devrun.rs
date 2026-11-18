//! devlink `POST /run`: run one allowed tool with a time limit (docs/57).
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
//! Time limit 20 s (1..=120 via `timeout`), output cap 64 KB per stream.
//! Nothing stays running: one child per request, its process group killed
//! on timeout.

use crate::devsvc::{self, Answer, Ctx};
use serde_json::{json, Map, Value};
use std::io::Read;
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
pub const TOOLS: &[&str] = &["jq", "sqlite3", "curl", "socat", "rsync", "strace", "file", "bc", "sox", "lame", "unzip", "xz"];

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
const SYSTEM: &[&str] = &["/proc", "/sys", "/etc", "/bin", "/sbin", "/lib", "/usr", "/sdcard/.weaveros", "/boot", "/root"];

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
    // the path appears anywhere in the argument (`-o/etc/x`, `--out=/etc/x`)
    arg.match_indices(dir).any(|(i, _)| {
        let rest = &arg[i + dir.len()..];
        rest.is_empty() || rest.starts_with('/')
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
        "find" => has(&["-exec", "-execdir", "-ok", "-okdir"]),
        "tar" => has(&["--to-command", "--use-compress-program", "--checkpoint-action", "--rsh-command", "-I"]),
        "rsync" => argv.iter().skip(1).any(|a| a.starts_with("-e") || a.contains("rsh") || a.contains("rsync-path") || a.contains("::") || a.contains('@')),
        "socat" => argv.iter().skip(1).any(|a| ["exec", "system", "pty", "shell"].iter().any(|w| a.to_lowercase().contains(w))),
        "sqlite3" => argv.iter().skip(1).any(|a| a.trim_start().starts_with('.') || a.to_lowercase().contains("load_extension")),
        "strace" => has(&["-p", "-P", "--attach", "--inject", "--fault", "-e"]) || argv.iter().skip(1).any(|a| a.starts_with("-e") || a.starts_with("-p")),
        "wget" | "curl" => has(&["-K", "--config", "--proxy-cmd", "-P"]),
        "sed" | "unzip" | "zip" | "xz" | "gzip" | "ls" | "top" => false,
        "ip" | "ifconfig" => argv.iter().skip(1).any(|a| ["add", "del", "set", "flush", "up", "down", "route", "link", "netns", "addr", "replace"].contains(&a.as_str())),
        _ => false,
    };
    if bad {
        return Err(format!("refused: that {prog} option can run other programs or change the system"));
    }
    Ok(())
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

/// Run `cmd` with no stdin, in its own process group, for at most `secs`
/// seconds, keeping `cap` bytes of each stream (the rest is drained).
/// Shared by `/run` and `/shell`.
pub fn exec(mut cmd: Command, secs: u64, cap: usize) -> std::io::Result<Out> {
    let t0 = Instant::now();
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).process_group(0).spawn()?;
    fn reader(s: Option<impl Read + Send + 'static>, cap: usize) -> std::thread::JoinHandle<Vec<u8>> {
        std::thread::spawn(move || {
            let mut b = Vec::new();
            if let Some(mut s) = s {
                let _ = (&mut s).take(cap as u64).read_to_end(&mut b);
                let _ = std::io::copy(&mut s, &mut std::io::sink());
            }
            b
        })
    }
    let (ro, re) = (reader(child.stdout.take(), cap), reader(child.stderr.take(), cap));
    let mut timed_out = false;
    let status = loop {
        match child.try_wait() {
            Ok(Some(s)) => break s.code(),
            Ok(None) if t0.elapsed() > Duration::from_secs(secs) => {
                // a timeout kills what the child started too
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                let _ = child.kill();
                timed_out = true;
                break child.wait().ok().and_then(|s| s.code());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(30)),
            Err(_) => break None,
        }
    };
    let (stdout, stderr) = (ro.join().unwrap_or_default(), re.join().unwrap_or_default());
    Ok(Out { status, timed_out, ms: t0.elapsed().as_millis() as u64, cut: stdout.len() >= cap || stderr.len() >= cap, stdout, stderr })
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
    c.args(args).current_dir("/sdcard");
    c.env("PATH", format!("/sbin:/bin:/usr/sbin:/usr/bin:{TOOLS_BIN}")).env("HOME", "/root").env("TERM", "dumb");
    c.envs(data_env());
    c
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
}
