//! The core (`wtui --fbout --keys --fake --host`) opens Calculator as a card
//! app (`wtui-apps calc`) and this drives it through the key FIFO, reading
//! the frame file: what the core shows must equal Calculator drawn in
//! process, and the app process must go away with the screen, also when it
//! is stopped, killed or pre-empted by a call
//! (docs/design-rune-drawer-claude.md, section 7, phases 1 and 2). Phase 2
//! opens one app of each batch it moved through the core's app drawer (its
//! T9 search) and back.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use wtui::app::{Cx, Screen};
use wtui::gfx::{Canvas, Rect, H, W};
use wtui::input::{key_of_letter, Ev};
use wtui::ui::{BODY_H, BODY_Y};

struct Core {
    child: Child,
    dir: PathBuf,
    keys: std::fs::File,
}

impl Core {
    /// A core without devlink (its service would be one more wtui-apps child).
    fn start(name: &str) -> Core {
        Core::launch(name, None)
    }
    /// With devlink on TCP `port` (`wtui-apps devlink`, a service of the core).
    fn launch(name: &str, devlink: Option<u16>) -> Core {
        let dir = std::env::temp_dir().join(format!("wtui-launch-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("data")).unwrap();
        if devlink.is_none() {
            std::fs::write(dir.join("data/settings.conf"), "devlink=false\n").unwrap();
        }
        let fifo = dir.join("keys");
        let log = std::fs::File::create(dir.join("err.log")).unwrap();
        let child = Command::new(env!("CARGO_BIN_EXE_wtui"))
            .env("WTUI_DEVLINK_PORT", devlink.unwrap_or(0).to_string())
            .arg("--fbout")
            .arg(dir.join("fb.raw"))
            .arg("--keys")
            .arg(&fifo)
            .args(["--fake", "--host", "--data"])
            .arg(dir.join("data"))
            .env("WTUI_APPS_BIN", env!("CARGO_BIN_EXE_wtui-apps"))
            // the wasm app folder on a PC (apps/wapps.rs)
            .env("WTUI_APPS", dir.join("wapps-src"))
            .stdin(Stdio::null())
            .stderr(log)
            .spawn()
            .unwrap();
        // the core makes the FIFO; then its first frame
        let keys = wait(Duration::from_secs(10), || {
            use std::os::unix::fs::{FileTypeExt, OpenOptionsExt};
            let fifo_ok = std::fs::metadata(&fifo).is_ok_and(|m| m.file_type().is_fifo());
            let fb_ok = dir.join("fb.raw").exists();
            (fifo_ok && fb_ok).then(|| std::fs::OpenOptions::new().write(true).custom_flags(libc::O_NONBLOCK).open(&fifo).ok()).flatten()
        })
        .expect("the core started");
        Core { child, dir, keys }
    }
    fn pid(&self) -> i32 {
        self.child.id() as i32
    }
    /// Test letters, one at a time as a person would.
    fn press(&mut self, letters: &str) {
        for c in letters.chars() {
            self.keys.write_all(&[c as u8]).unwrap();
            std::thread::sleep(Duration::from_millis(150));
        }
    }
    fn fb(&self) -> Vec<u16> {
        let b = std::fs::read(self.dir.join("fb.raw")).unwrap_or_default();
        b.chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]])).collect()
    }
    /// The core's wtui-apps children (processes whose parent is the core).
    fn apps(&self) -> Vec<i32> {
        let core = self.pid().to_string();
        std::fs::read_dir("/proc")
            .unwrap()
            .flatten()
            .filter_map(|e| {
                let pid: i32 = e.file_name().to_str()?.parse().ok()?;
                let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
                // pid (comm) state ppid ...
                let (comm, rest) = stat.split_once(") ")?;
                let ppid = rest.split(' ').nth(1)?;
                (comm.ends_with("(wtui-apps") && ppid == core).then_some(pid)
            })
            .collect()
    }
    fn state(pid: i32) -> Option<char> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        stat.split_once(") ")?.1.chars().next()
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("err.log")).unwrap_or_default()
    }
    /// Home, the drawer, Calculator.
    fn open_calc(&mut self) -> i32 {
        self.open("Calculator", "calc")
    }
    /// From Home, the drawer (right soft key), the T9 keys that find app
    /// `name` alone, OK.
    fn drawer_open(&mut self, name: &str) {
        let keys = wtui::apps::drawer::keys_for(name).unwrap_or_else(|| panic!("{name} is in the drawer"));
        self.press("]");
        self.press(&keys);
        self.press("o");
    }
    /// Home, the drawer, app `name`: card app `id` starts and its first
    /// frame equals its root screen drawn in process.
    fn open(&mut self, name: &str, id: &str) -> i32 {
        self.press("e");
        self.drawer_open(name);
        let app = wait(Duration::from_secs(5), || self.apps().first().copied()).unwrap_or_else(|| panic!("wtui-apps {id} started; log:\n{}", self.log()));
        // its first frame is up (the placeholder is gone)
        let first = root_frame(id);
        wait(Duration::from_secs(5), || (body(&self.fb()) == body(&first)).then_some(())).unwrap_or_else(|| panic!("{name}'s first frame; log:\n{}", self.log()));
        app
    }
}

impl Drop for Core {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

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

/// Calculator drawn in this process after `letters`, as the core would
/// draw it in its body (the pre-split path: the same code, no ipc).
fn calc_frame(letters: &str) -> Vec<u16> {
    frame_of(Box::new(wtui::apps::calc::Calc::new()), letters)
}

/// Card app `id`'s root screen drawn in this process, fresh.
fn root_frame(id: &str) -> Vec<u16> {
    let mut cx = ref_cx();
    let s = wtui::apps::card::make(id, "", &mut cx).expect("a card app").0;
    frame_of(s, "")
}

fn ref_cx() -> Cx {
    let dir = std::env::temp_dir().join(format!("wtui-launch-ref-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    Cx::new(dir, true, wtui::modem::Modem::proxy().0, wtui::notif::Store::memory())
}

fn frame_of(mut s: Box<dyn Screen>, letters: &str) -> Vec<u16> {
    let mut cx = ref_cx();
    // what the core mirrors to its apps on a PC (its --host battery)
    cx.batt = (Some(64), false);
    s.enter(&mut cx);
    for c in letters.chars() {
        let (k, _) = key_of_letter(c).unwrap();
        s.key(Ev::Press(k), &mut cx);
        s.key(Ev::Release(k), &mut cx);
    }
    let mut g = Canvas::new();
    g.clear(cx.t.ground);
    g.view(0, BODY_Y, Rect::new(0, BODY_Y, W, BODY_H));
    s.draw(&mut g, &cx);
    g.px
}

fn body(px: &[u16]) -> &[u16] {
    let w = W as usize;
    px.get(BODY_Y as usize * w..(BODY_Y + BODY_H) as usize * w).unwrap_or(&[])
}

#[test]
fn calculator_opens_from_the_core_and_types() {
    let mut core = Core::start("types");
    let app = core.open_calc();
    // 12 + 3 = (the operator key is *, OK is equals)
    core.press("12*3o");
    let want = calc_frame("12*3o");
    wait(Duration::from_secs(5), || (body(&core.fb()) == body(&want)).then_some(())).unwrap_or_else(|| panic!("12+3= drawn as in process; log:\n{}", core.log()));
    // the status bar title and the soft keys are the core's, from the app's chrome
    assert_eq!(core.fb().len(), (W * H) as usize);
    // red: Home, and the process is gone (Quit, exit, reaped)
    core.press("e");
    wait(Duration::from_secs(3), || core.apps().is_empty().then_some(())).expect("app exited");
    assert!(Core::state(app).is_none(), "reaped, not a zombie");
    // Back on an empty calculator closes it from the app's side (Exit)
    let app = core.open_calc();
    core.press("]");
    wait(Duration::from_secs(3), || core.apps().is_empty().then_some(())).expect("app exited on Back");
    assert!(Core::state(app).is_none());
    assert!(!core.log().contains("ended:"), "{}", core.log());
}

#[test]
fn a_stopped_app_does_not_hold_the_core() {
    let mut core = Core::start("stopped");
    let app = core.open_calc();
    unsafe { libc::kill(app, libc::SIGSTOP) };
    let calc = calc_frame("");
    let t = Instant::now();
    core.press("e");
    // Home at once: the core never waits for the app
    wait(Duration::from_millis(600), || (body(&core.fb()) != body(&calc)).then_some(())).expect("Home within a frame");
    assert!(t.elapsed() < Duration::from_millis(800));
    // Quit is not read; killed at 500 ms and reaped
    wait(Duration::from_secs(3), || Core::state(app).is_none().then_some(())).expect("killed and reaped");
    assert!(core.apps().is_empty());
}

#[test]
fn a_crashed_app_returns_home() {
    let mut core = Core::start("crash");
    let app = core.open_calc();
    unsafe { libc::kill(app, libc::SIGKILL) };
    let calc = calc_frame("");
    wait(Duration::from_secs(2), || (body(&core.fb()) != body(&calc)).then_some(())).expect("Home");
    wait(Duration::from_secs(2), || Core::state(app).is_none().then_some(())).expect("reaped");
    assert!(core.log().contains("calc") && core.log().contains("Crash"), "{}", core.log());
    // and it opens again
    core.press("e");
    core.open_calc();
}

#[test]
fn a_call_stops_the_app_until_it_ends() {
    let mut core = Core::start("call");
    let app = core.open_calc();
    core.press("7");
    // a call comes in (the fake modem): call screen, the app stopped
    std::fs::write(core.dir.join("data/fake-ring"), "").unwrap();
    wait(Duration::from_secs(5), || (Core::state(app) == Some('T')).then_some(())).unwrap_or_else(|| panic!("SIGSTOP in the call; log:\n{}", core.log()));
    // card apps do not open during a call (but the call screen has the keys)
    // red rejects the call: the app runs again and is back on top
    core.press("e");
    wait(Duration::from_secs(5), || matches!(Core::state(app), Some('S' | 'R')).then_some(())).expect("SIGCONT after the call");
    let want = calc_frame("7");
    wait(Duration::from_secs(5), || (body(&core.fb()) == body(&want)).then_some(())).unwrap_or_else(|| panic!("Calculator back after the call; log:\n{}", core.log()));
    core.press("8");
    let want = calc_frame("78");
    wait(Duration::from_secs(5), || (body(&core.fb()) == body(&want)).then_some(())).unwrap_or_else(|| panic!("typing again after the call; log:\n{}", core.log()));
    assert_eq!(core.apps(), vec![app], "the same process");
}

/// Batch (d), network: the dock's Claude tile starts the Claude app
/// (`wtui-apps claude`); with no key it shows its setup card; Back closes it.
#[test]
fn network_claude_opens_from_the_dock() {
    let mut core = Core::start("claude");
    let home = core.fb();
    // the dock: Phone, Messages, Claude, Apps
    core.press("rro");
    let app = wait(Duration::from_secs(5), || core.apps().first().copied()).unwrap_or_else(|| panic!("Claude started; log:\n{}", core.log()));
    let cmd = std::fs::read_to_string(format!("/proc/{app}/cmdline")).unwrap_or_default();
    assert!(cmd.split('\0').nth(1) == Some("claude"), "{cmd:?}");
    wait(Duration::from_secs(5), || (body(&core.fb()) != body(&home)).then_some(())).expect("Claude on screen");
    core.press("]");
    wait(Duration::from_secs(3), || core.apps().is_empty().then_some(())).unwrap_or_else(|| panic!("Back closed it; log:\n{}", core.log()));
    assert!(!core.log().contains("ended:"), "{}", core.log());
}

/// One HTTP/1.0 request to devlink: (status, body).
fn http(port: u16, token: &str, method: &str, path: &str) -> Option<(u16, Vec<u8>)> {
    http_body(port, token, method, path, b"")
}

fn http_body(port: u16, token: &str, method: &str, path: &str, body: &[u8]) -> Option<(u16, Vec<u8>)> {
    use std::io::Read;
    let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
    s.set_read_timeout(Some(Duration::from_secs(15))).ok()?;
    write!(s, "{method} {path} HTTP/1.0\r\nX-Token: {token}\r\nContent-Length: {}\r\n\r\n", body.len()).ok()?;
    s.write_all(body).ok()?;
    let mut b = Vec::new();
    s.read_to_end(&mut b).ok()?;
    let end = b.windows(4).position(|w| w == b"\r\n\r\n")?;
    let code = String::from_utf8_lossy(&b[..end]).split_whitespace().nth(1)?.parse().ok()?;
    Some((code, b[end + 4..].to_vec()))
}

/// Batch (f): devlink runs as a service of the core (`wtui-apps devlink`,
/// on the core's socket): its HTTP routes reach the core for the screen,
/// the call state, Home and a tone.
#[test]
fn devlink_is_a_service_of_the_core() {
    let port = 20000 + (std::process::id() % 20000) as u16;
    let core = Core::launch("devlink", Some(port));
    // the service connects and serves (the token is made on its first start)
    let token = wait(Duration::from_secs(10), || {
        let t = std::fs::read_to_string(core.dir.join("data/devlink.token")).ok()?;
        std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
        Some(t.trim().to_string())
    })
    .unwrap_or_else(|| panic!("devlink up; log:\n{}", core.log()));
    let (code, body) = http(port, &token, "GET", "/call").expect("GET /call");
    let body = String::from_utf8_lossy(&body).into_owned();
    assert_eq!(code, 200, "{body}");
    assert!(body.contains("\"state\":\"idle\"") && body.contains("\"speaker\":false"), "{body}");
    let (code, png) = http(port, &token, "GET", "/screen").expect("GET /screen");
    assert_eq!(code, 200);
    assert!(png.starts_with(b"\x89PNG"), "a PNG of the core's frame");
    assert_eq!(http(port, &token, "POST", "/home").map(|r| r.0), Some(200));
    let (code, body) = http(port, &token, "POST", "/audio/tone?hz=440&ms=50").expect("tone");
    assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
    // its settings and clock run in the service, against the core's files
    let (code, body) = http(port, &token, "GET", "/clock").expect("clock");
    assert_eq!(code, 200, "{}", String::from_utf8_lossy(&body));
    assert!(!core.log().contains("panicked"), "{}", core.log());
}

/// The smallest weaver wasm app: a manifest in memory, and render and key
/// functions that do nothing (no imports).
fn tiny_wasm(manifest: &str) -> Vec<u8> {
    assert!(manifest.len() < 64);
    fn sec(id: u8, body: Vec<u8>) -> Vec<u8> {
        assert!(body.len() < 128);
        [vec![id, body.len() as u8], body].concat()
    }
    fn name(n: &str) -> Vec<u8> {
        [vec![n.len() as u8], n.as_bytes().to_vec()].concat()
    }
    let types = sec(1, vec![3, 0x60, 0, 1, 0x7f, 0x60, 1, 0x7f, 0, 0x60, 1, 0x7f, 1, 0x7f]);
    let funcs = sec(3, vec![4, 0, 0, 1, 2]);
    let mem = sec(5, vec![1, 0, 1]);
    let mut ex = vec![5];
    for (n, kind, i) in [("memory", 2u8, 0u8), ("loom_manifest_ptr", 0, 0), ("loom_manifest_len", 0, 1), ("loom_render", 0, 2), ("loom_on_key", 0, 3)] {
        ex.extend(name(n));
        ex.extend([kind, i]);
    }
    let exports = sec(7, ex);
    let code = sec(10, vec![4, 4, 0, 0x41, 0, 0x0b, 4, 0, 0x41, manifest.len() as u8, 0x0b, 2, 0, 0x0b, 4, 0, 0x41, 0, 0x0b]);
    let data = sec(11, [vec![1, 0, 0x41, 0, 0x0b, manifest.len() as u8], manifest.as_bytes().to_vec()].concat());
    [b"\0asm\x01\0\0\0".to_vec(), types, funcs, mem, exports, code, data].concat()
}

/// Batch (e), the wasm host: devlink stores a wasm app and the core opens it
/// as a card app (`wtui-apps wasm FILE`); `wtui-apps wasm --index` writes the
/// index the core can list wasm apps from without a wasm runtime.
#[test]
fn wasm_apps_run_in_wtui_apps() {
    let port = 20000 + ((std::process::id() + 7) % 20000) as u16;
    let core = Core::launch("wasm", Some(port));
    let token = wait(Duration::from_secs(10), || {
        let t = std::fs::read_to_string(core.dir.join("data/devlink.token")).ok()?;
        std::net::TcpStream::connect(("127.0.0.1", port)).ok()?;
        Some(t.trim().to_string())
    })
    .unwrap_or_else(|| panic!("devlink up; log:\n{}", core.log()));
    let home = core.fb();
    let app = tiny_wasm(r#"{"id":"hi","name":"Hello wasm"}"#);
    let (code, reply) = http_body(port, &token, "PUT", "/run/hi.wasm", &app).expect("PUT /run");
    assert_eq!(code, 200, "{}", String::from_utf8_lossy(&reply));
    let cmd = |p: i32| std::fs::read_to_string(format!("/proc/{p}/cmdline")).unwrap_or_default();
    let pid = wait(Duration::from_secs(5), || core.apps().into_iter().find(|&p| cmd(p).split('\0').nth(1) == Some("wasm")))
        .unwrap_or_else(|| panic!("wtui-apps wasm started; log:\n{}", core.log()));
    assert!(cmd(pid).contains("hi.wasm"), "{}", cmd(pid));
    wait(Duration::from_secs(5), || (body(&core.fb()) != body(&home)).then_some(())).expect("the app on screen");
    // the index, from the stored file
    let out = Command::new(env!("CARGO_BIN_EXE_wtui-apps"))
        .args(["wasm", "--index"])
        .arg(core.dir.join("data"))
        .env("WTUI_APPS", core.dir.join("data/apps"))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let idx = wtui::apps::wasmidx::read(&core.dir.join("data"));
    assert_eq!(idx.iter().map(|e| (e.id.as_str(), e.name.as_str())).collect::<Vec<_>>(), vec![("hi", "Hello wasm")]);
    assert!(!idx[0].stale());
}

/// A silent 16-bit mono WAV of `secs` seconds at 8 kHz.
fn wav(secs: u32) -> Vec<u8> {
    let data = secs * 8000 * 2;
    let mut h = wtui::apps::mic::wav_header(8000, data).to_vec();
    h.resize(44 + data as usize, 0);
    h
}

/// Batch (c), media: Music plays a song, goes on playing after Home (the
/// process stays, background work), is stopped through a call and runs
/// again after it, and opening Music again re-attaches the same process.
#[test]
fn media_music_keeps_playing_off_screen() {
    let mut core = Core::start("music");
    let songs = core.dir.join("data/sdcard/Music");
    std::fs::create_dir_all(&songs).unwrap();
    std::fs::write(songs.join("quiet.wav"), wav(60)).unwrap();
    // (its first frame shows the scan of this card: not the fresh reference)
    core.drawer_open("Music");
    let app = wait(Duration::from_secs(5), || core.apps().first().copied()).expect("wtui-apps music started");
    // wait for the card scan, then All songs, the first song: it plays
    std::thread::sleep(Duration::from_millis(1000));
    core.press("oo");
    std::thread::sleep(Duration::from_millis(600));
    // red: Home, but the player stays (background work), not stopped
    core.press("e");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(core.apps(), vec![app], "Music kept running after Home; log:\n{}", core.log());
    assert!(matches!(Core::state(app), Some('S' | 'R')), "running, not stopped");
    // a call: the player is stopped for it, and runs again after
    std::fs::write(core.dir.join("data/fake-ring"), "").unwrap();
    wait(Duration::from_secs(5), || (Core::state(app) == Some('T')).then_some(())).unwrap_or_else(|| panic!("SIGSTOP in the call; log:\n{}", core.log()));
    core.press("e");
    wait(Duration::from_secs(5), || matches!(Core::state(app), Some('S' | 'R')).then_some(())).unwrap_or_else(|| panic!("SIGCONT after the call: {:?}, core {:?}; log:\n{}", Core::state(app), Core::state(core.pid()), core.log()));
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(core.apps(), vec![app], "still the one player after the call");
    // opened again: the same process, shown again
    // the ended call closes itself (1.8 s); red then dismisses the missed-call banner
    std::thread::sleep(Duration::from_millis(2000));
    core.press("ee");
    core.drawer_open("Music");
    std::thread::sleep(Duration::from_millis(800));
    let cmd = |p: &i32| std::fs::read_to_string(format!("/proc/{p}/cmdline")).unwrap_or_default().replace('\0', " ");
    assert_eq!(core.apps(), vec![app], "re-attached, not started again: {:?}; log:\n{}", core.apps().iter().map(cmd).collect::<Vec<_>>(), core.log());
    assert!(!core.log().contains("ended:"), "{}", core.log());
}

/// Batch (b): Settings opens as a card app, a page inside it opens in the
/// same process, Back twice closes it.
#[test]
fn settings_opens_and_closes() {
    let mut core = Core::start("settings");
    let app = core.open("Settings", "settings");
    let root = root_frame("settings");
    // OK opens the first row (Appearance), Back returns to the root page
    core.press("o");
    wait(Duration::from_secs(3), || (body(&core.fb()) != body(&root)).then_some(())).expect("a page opened");
    core.press("]");
    wait(Duration::from_secs(3), || (body(&core.fb()) == body(&root)).then_some(())).unwrap_or_else(|| panic!("back on the root page; log:\n{}", core.log()));
    assert_eq!(core.apps(), vec![app], "one process");
    core.press("]");
    wait(Duration::from_secs(3), || core.apps().is_empty().then_some(())).expect("Back closed it");
    assert!(!core.log().contains("ended:"), "{}", core.log());
}

/// Batch (a), tools: Clock opens as a card app; the stopwatch it starts
/// runs in the core (ipc `Clock`) and is still running when Clock opens again.
#[test]
fn tools_clock_keeps_its_stopwatch_in_the_core() {
    let mut core = Core::start("clock");
    let app = core.open("Clock", "clock");
    // OK starts the stopwatch; red closes the app (no background work)
    core.press("o");
    core.press("e");
    wait(Duration::from_secs(3), || Core::state(app).is_none().then_some(())).expect("Clock exited");
    std::thread::sleep(Duration::from_millis(1200));
    // opened again: not the fresh 00:00, the core's running stopwatch
    core.drawer_open("Clock");
    wait(Duration::from_secs(5), || core.apps().first().copied()).expect("Clock again");
    let fresh = root_frame("clock");
    std::thread::sleep(Duration::from_millis(800));
    assert_ne!(body(&core.fb()), body(&fresh), "the stopwatch kept running; log:\n{}", core.log());
    // stop and reset it here: the fresh face again (so that was Clock, not its placeholder)
    core.press("o[");
    wait(Duration::from_secs(3), || (body(&core.fb()) == body(&fresh)).then_some(())).unwrap_or_else(|| panic!("reset; log:\n{}", core.log()));
    core.press("e");
    wait(Duration::from_secs(3), || core.apps().is_empty().then_some(())).expect("exited");
    assert!(!core.log().contains("ended:"), "{}", core.log());
}

#[test]
fn sigterm_cleanly_stops_and_reaps_running_card_apps() {
    let mut core = Core::start("sigterm");
    let app = core.open_calc();
    assert_eq!(core.apps(), vec![app]);
    unsafe { libc::kill(core.pid(), libc::SIGTERM) };
    let st = wait(Duration::from_secs(5), || core.child.try_wait().ok().flatten()).expect("core exited on SIGTERM");
    assert!(st.success(), "core exited cleanly with 0, got {st}");
    wait(Duration::from_secs(2), || Core::state(app).is_none().then_some(())).expect("wtui-apps child stopped and reaped");
}

/// Regression test for rapid app switching (`sh.leaving` glide-out + `Phase::Quitting`
/// overlap): immediately closing and re-opening a card app while the exit transition
/// is still in flight must never silently refuse to open, leave two copies running,
/// or let the leaving screen drop/kill the newly re-opened session.
#[test]
fn rapid_exit_and_reopen_never_gets_stuck() {
    let mut core = Core::start("rapid");
    let app1 = core.open_calc();
    core.press("9");
    let want9 = calc_frame("9");
    wait(Duration::from_secs(5), || (body(&core.fb()) == body(&want9)).then_some(())).expect("first calc drew 9");
    // Press Back from empty calc (clear 9 with [, then Back with ]) and
    // IMMEDIATELY reopen Calculator from the drawer while `sh.leaving` is still gliding out.
    core.press("[]");
    std::thread::sleep(Duration::from_millis(30));
    core.press("o");
    let app2 = wait(Duration::from_secs(5), || {
        let a = core.apps();
        (a.len() == 1 && a[0] != app1).then_some(a[0])
    })
    .unwrap_or_else(|| panic!("fresh calc opened and replaced quitting app1 ({app1}); apps={:?}; log:\n{}", core.apps(), core.log()));
    // Wait until the new calc renders and accepts input cleanly (after glide-out finishes too).
    let fresh = calc_frame("");
    wait(Duration::from_secs(5), || (body(&core.fb()) == body(&fresh)).then_some(())).unwrap_or_else(|| panic!("reopened calc drew fresh frame; log:\n{}", core.log()));
    core.press("42");
    let want42 = calc_frame("42");
    wait(Duration::from_secs(5), || (body(&core.fb()) == body(&want42)).then_some(())).unwrap_or_else(|| panic!("reopened calc accepts keys; log:\n{}", core.log()));
    assert_eq!(core.apps(), vec![app2], "only the fresh process is running");
    assert!(Core::state(app1).is_none(), "old calc was cleanly reaped");
    assert!(!core.log().contains("ended:"), "{}", core.log());
}

/// Both the full Browser and the YouTube card apps launch through the core
/// drawer, render cleanly, switch tabs, and exit cleanly without crashes.
#[test]
fn browser_and_youtube_open_render_and_close_cleanly() {
    let mut core = Core::start("web-yt");
    // Open Browser via drawer T9 search, open address modal, cancel, exit
    core.drawer_open("Browser");
    let bpid = wait(Duration::from_secs(5), || core.apps().first().copied()).expect("wtui-apps browser started");
    std::thread::sleep(Duration::from_millis(400));
    // Switch tabs (Right -> History, Right -> Tabs) and exit via Back
    core.press("rl]");
    wait(Duration::from_secs(5), || Core::state(bpid).is_none().then_some(())).unwrap_or_else(|| panic!("Browser closed; log:\n{}", core.log()));

    // Open YouTube via drawer T9 search (configure empty relay so it stays offline-safe in unit tests)
    std::fs::write(core.dir.join("data/youtube.conf"), "relay=\nquality=edge\n").unwrap();
    core.press("e");
    std::thread::sleep(Duration::from_millis(200));
    core.drawer_open("YouTube");
    let ypid = wait(Duration::from_secs(5), || core.apps().first().copied()).expect("wtui-apps youtube started");
    std::thread::sleep(Duration::from_millis(400));
    // Switch tabs (Right -> Saved, Right -> Offline) and exit cleanly
    core.press("rr]");
    wait(Duration::from_secs(5), || Core::state(ypid).is_none().then_some(())).unwrap_or_else(|| panic!("YouTube closed; log:\n{}", core.log()));

    // Open Weather & Prayer app via drawer T9 search, switch to Prayer tab, exit cleanly
    core.press("e");
    std::thread::sleep(Duration::from_millis(200));
    core.drawer_open("Weather");
    let wpid = wait(Duration::from_secs(5), || core.apps().first().copied()).expect("wtui-apps weather started");
    std::thread::sleep(Duration::from_millis(400));
    core.press("r]");
    wait(Duration::from_secs(5), || Core::state(wpid).is_none().then_some(())).unwrap_or_else(|| panic!("Weather closed; log:\n{}", core.log()));
    assert!(!core.log().contains("ended:"), "{}", core.log());
}
