//! The core's side of card apps (docs/design-rune-drawer-claude.md 1.4,
//! 1.5): start `wtui-apps <app>`, show it as an ordinary entry of the screen
//! stack (`RemoteScreen`), and keep it from ever holding up the core.
//!
//! - **Never blocking.** Every socket read and write is non-blocking; an app's
//!   socket is one more descriptor in the core's `poll`. A late frame only
//!   means the last one stays up.
//! - **Frames are lock-step, the core is the clock.** The core sends
//!   `Draw{dt}` while the app is on screen and wants one (a key went to it,
//!   it is animating, or a quarter second passed: the 4 Hz that core screens
//!   get as `tick`); it sends no other until `Frame` answers. On `Frame` the
//!   new rows are copied out of the shared memfd into the screen's own copy:
//!   the app writes the memfd only between `Draw` and `Frame`, so the copy
//!   is never torn and the core never reads while the app writes.
//! - **Time limits.** No `Ready` 5 s after start, or no `Frame` 5 s after a
//!   `Draw`: the app is killed and the core goes Home with a toast. Socket
//!   closed without `Exit`: it crashed; same. `Quit` gets 500 ms, then
//!   `SIGKILL`.
//! - **Calls pre-empt.** While any call exists every app gets `Pause` and is
//!   `SIGSTOP`ped. An app holding the playback PCM first gets
//!   `CallAudio{on}` and has 250 ms to answer `AudioReleased`, else it is
//!   killed; meanwhile it counts as a holder of `audio::CALL_GATE`, so the
//!   modem's `call_audio(true)` before ATA/ATD waits for it. When the last
//!   call ends: `SIGCONT`, `CallAudio{off}` (if sent on), `Resume`. Card
//!   apps do not open during a call (the owner's choice, 1.5).
//! - **Background work.** An app that says `Background{on}` (music playing,
//!   a reply streaming) is not closed with its screen: the core says
//!   `Shown(false)` and keeps the process (also when the app itself closed
//!   its last screen, `Exit`). Opening the app again re-attaches the same
//!   process (`Shown(true)`). Its label shows in the status bar and on Home;
//!   it ends by itself when the work does. One process per app id.
//!
//! - **Services.** A program without a screen (devlink, `wtui-apps devlink`)
//!   connects to the core's socket (`ipc::SOCK`, /run/wtui.sock) and speaks
//!   the same messages: it gets `Hello`, the status, every modem event and
//!   the answers to its requests, and asks for core things with `Dev`
//!   (answered by the core's loop, `devs`/`answer`). It is not stopped in a
//!   call: it has no screen and plays no sound of its own.
//!
//! The rules live in `Machine`, which does no I/O (unit-tested with made-up
//! times); `Proc` carries them out on a real process.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{Canvas, W};
use crate::input::{Ev, Key};
use crate::ipc::{self, Chrome, DevReq, FromApp, Recv, Snapshot, ToApp};
use crate::modem::{Event, Req};
use crate::ui::{BODY_H, BODY_Y};
use std::cell::RefCell;
use std::os::fd::{AsRawFd, OwnedFd, RawFd};
use std::path::PathBuf;
use std::rc::{Rc, Weak};
use std::time::{Duration, Instant};

/// A card app the core can start (the registry of phase 5 takes this over).
pub struct AppInfo {
    /// argv[1] of wtui-apps (`apps::card::make`)
    pub id: &'static str,
    pub name: &'static str,
    pub icon: &'static [u8],
    /// one process per argument rather than per app (a wasm file each)
    pub multi: bool,
}

pub const START_MS: u64 = 5000;
pub const HANG_MS: u64 = 5000;
pub const AUDIO_MS: u64 = 500;
pub const QUIT_MS: u64 = 500;
/// The 4 Hz an idle core screen is drawn and ticked at.
pub const TICK_MS: u64 = 250;
const FRAME_MS: u64 = 33;

// ------------------------------------------------------------ the rules

/// Why an app is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// It closed its last screen (`home`: with Home rather than Back).
    Exit { home: bool },
    /// The core closed it (`Quit`, or killed at the deadline).
    Quit,
    Crash,
    Hang,
    NoStart,
    /// It kept the PCM 250 ms into a call.
    HeldAudio,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Phase {
    /// Running (`ready` says whether `Ready` came).
    Live,
    /// Asked to let go of the PCM for a call, by this time.
    Releasing { by: Instant },
    /// `SIGSTOP`ped for a call.
    Stopped,
    /// Asked to quit, killed at this time.
    Quitting { by: Instant },
    Gone(End),
}

/// What the rules ask of the process.
#[derive(Debug, PartialEq)]
pub enum Act {
    Send(ToApp),
    Stop,
    Cont,
    Kill,
}

pub struct Machine {
    pub phase: Phase,
    pub ready: bool,
    started: Instant,
    /// a `Draw` is out, sent at this time
    draw_at: Option<Instant>,
    last_draw: Option<Instant>,
    /// a frame is wanted (a key, a resume, a look change)
    want: bool,
    /// the app said it is animating
    more: bool,
    /// `CallAudio{on}` was sent
    gated: bool,
    /// a terminal (`Kind::Term` in `Ready`): red goes to it too (Ctrl-C)
    pub term: bool,
}

impl Machine {
    pub fn new(now: Instant) -> Machine {
        Machine { phase: Phase::Live, ready: false, started: now, draw_at: None, last_draw: None, want: true, more: false, gated: false, term: false }
    }
    pub fn alive(&self) -> bool {
        !matches!(self.phase, Phase::Gone(_))
    }
    /// The core's loop should keep its frame rate (a frame is coming).
    pub fn busy(&self) -> bool {
        self.phase == Phase::Live && (!self.ready || self.want || self.more || self.draw_at.is_some())
    }
    /// Draw again (the look changed, it is shown again).
    pub fn refresh(&mut self) {
        self.want = true;
    }
    /// Screen left the stack while the process stays (or is quitting): drop
    /// any pending draw deadline so background work cannot trip `HANG_MS`.
    pub fn detach(&mut self) {
        self.draw_at = None;
        self.want = false;
        self.more = false;
    }
    /// A key for the app. Keys sent before `Ready` wait in the socket, in
    /// order. Red is the core's, but for a terminal's (not its long press:
    /// the power menu).
    pub fn key(&mut self, e: Ev) -> Vec<Act> {
        let end = match e {
            Ev::Long(Key::End) => true,
            Ev::Press(Key::End) | Ev::Repeat(Key::End) | Ev::Release(Key::End) => !self.term,
            _ => false,
        };
        if self.phase != Phase::Live || end {
            return vec![];
        }
        self.want = true;
        vec![Act::Send(ToApp::Key(e))]
    }
    /// The app is on screen: a `Draw` if one is due and none is out.
    pub fn frame(&mut self, now: Instant) -> Vec<Act> {
        if self.phase != Phase::Live || !self.ready || self.draw_at.is_some() {
            return vec![];
        }
        let since = self.last_draw.map(|t| now.saturating_duration_since(t));
        if !(self.want || self.more || since.map_or(true, |d| d >= Duration::from_millis(TICK_MS))) {
            return vec![];
        }
        // as the core's own loop: after a pause the first step is one frame
        let dt = match since {
            Some(d) if self.more => (d.as_millis() as u64).clamp(1, 2 * FRAME_MS),
            _ => FRAME_MS,
        };
        self.want = false;
        self.draw_at = Some(now);
        self.last_draw = Some(now);
        vec![Act::Send(ToApp::Draw { dt_ms: dt as u16 })]
    }
    /// A message from the app (its effects on the core are `Proc`'s).
    pub fn got(&mut self, m: &FromApp) -> Vec<Act> {
        match m {
            FromApp::Ready { kind, .. } => {
                self.ready = true;
                self.want = true;
                self.term = ipc::kind_of(*kind) == Kind::Term;
            }
            FromApp::Frame { more, .. } => {
                self.draw_at = None;
                self.more = *more;
            }
            FromApp::AudioReleased => {
                if let Phase::Releasing { .. } = self.phase {
                    self.phase = Phase::Stopped;
                    return vec![Act::Stop];
                }
            }
            FromApp::Exit { home } => {
                if self.alive() {
                    self.phase = Phase::Gone(if matches!(self.phase, Phase::Quitting { .. }) { End::Quit } else { End::Exit { home: *home } });
                }
            }
            _ => {}
        }
        vec![]
    }
    /// A call began (`on`) or the last one ended. `pcm`: the app holds the
    /// playback PCM (only asked when `on`).
    pub fn call(&mut self, on: bool, pcm: bool, now: Instant) -> Vec<Act> {
        match (on, self.phase) {
            (true, Phase::Live) => {
                if pcm {
                    self.gated = true;
                    self.phase = Phase::Releasing { by: now + Duration::from_millis(AUDIO_MS) };
                    vec![Act::Send(ToApp::Pause), Act::Send(ToApp::CallAudio { on: true })]
                } else {
                    self.phase = Phase::Stopped;
                    vec![Act::Send(ToApp::Pause), Act::Stop]
                }
            }
            (false, Phase::Stopped | Phase::Releasing { .. }) => {
                let mut acts = if self.phase == Phase::Stopped { vec![Act::Cont] } else { vec![] };
                if std::mem::take(&mut self.gated) {
                    acts.push(Act::Send(ToApp::CallAudio { on: false }));
                }
                acts.push(Act::Send(ToApp::Resume));
                self.phase = Phase::Live;
                // the clocks stood still while it was stopped
                self.started = now;
                self.draw_at = self.draw_at.map(|_| now);
                self.want = true;
                acts
            }
            _ => vec![],
        }
    }
    /// The core closes it (its screen left the stack).
    pub fn quit(&mut self, now: Instant) -> Vec<Act> {
        match self.phase {
            Phase::Live | Phase::Releasing { .. } => {
                self.phase = Phase::Quitting { by: now + Duration::from_millis(QUIT_MS) };
                vec![Act::Send(ToApp::Quit)]
            }
            // stopped in a call: it may not run (and read the card) now
            Phase::Stopped => {
                self.phase = Phase::Gone(End::Quit);
                vec![Act::Kill]
            }
            _ => vec![],
        }
    }
    /// The socket closed.
    pub fn eof(&mut self) -> Vec<Act> {
        match self.phase {
            Phase::Gone(_) => vec![],
            Phase::Quitting { .. } => {
                self.phase = Phase::Gone(End::Quit);
                vec![Act::Kill]
            }
            _ => {
                self.phase = Phase::Gone(End::Crash);
                vec![Act::Kill]
            }
        }
    }
    /// Deadlines that passed by `now`.
    pub fn timers(&mut self, now: Instant) -> Vec<Act> {
        let over = |t: Instant, ms: u64| now.saturating_duration_since(t) >= Duration::from_millis(ms);
        let end = match self.phase {
            Phase::Live if !self.ready && over(self.started, START_MS) => End::NoStart,
            Phase::Live if self.draw_at.is_some_and(|t| over(t, HANG_MS)) => End::Hang,
            Phase::Releasing { by } if now >= by => End::HeldAudio,
            Phase::Quitting { by } if now >= by => End::Quit,
            _ => return vec![],
        };
        self.phase = Phase::Gone(end);
        vec![Act::Kill]
    }
    /// The next deadline, for the core's poll timeout.
    pub fn deadline(&self) -> Option<Instant> {
        match self.phase {
            Phase::Live if !self.ready => Some(self.started + Duration::from_millis(START_MS)),
            Phase::Live => self.draw_at.map(|t| t + Duration::from_millis(HANG_MS)),
            Phase::Releasing { by } | Phase::Quitting { by } => Some(by),
            _ => None,
        }
    }
}

// ------------------------------------------------------------ a process

/// Where `wtui-apps` is: `$WTUI_APPS_BIN`, else beside this binary (the
/// cargo target dir on a PC), else on the card. None without the card: the
/// core still runs calls and SMS, card apps say they need it.
pub fn apps_bin() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WTUI_APPS_BIN") {
        // a path that is not there is a phone without its card (PC tests)
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let beside = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.join("wtui-apps")));
    beside.into_iter().chain([PathBuf::from("/sdcard/.weaveros/bin/wtui-apps")]).find(|p| p.is_file())
}

/// The process holds a PCM open, playback or capture (its /proc fd links):
/// either one must be let go before stock's voice path takes the codec.
fn holds_pcm(pid: i32) -> bool {
    let Ok(rd) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { return false };
    rd.flatten().any(|e| std::fs::read_link(e.path()).is_ok_and(|l| {
        let l = l.to_string_lossy();
        l.starts_with("/dev/snd/pcm") && (l.ends_with('p') || l.ends_with('c'))
    }))
}

/// The memfd, mapped read-only.
struct Fb {
    ptr: *const u16,
}
impl Fb {
    fn rows(&self, y0: usize, y1: usize) -> &[u16] {
        let w = W as usize;
        // SAFETY: the mapping is FB_BYTES = W * H u16s and y1 <= H (checked
        // by the caller); the app writes it only between Draw and Frame.
        unsafe { std::slice::from_raw_parts(self.ptr.add(y0 * w), (y1 - y0) * w) }
    }
}
impl Drop for Fb {
    fn drop(&mut self) {
        unsafe { libc::munmap(self.ptr as *mut _, ipc::FB_BYTES) };
    }
}

pub struct Proc {
    pub info: &'static AppInfo,
    /// its argument (`wtui-apps <id> <arg>`)
    pub arg: String,
    pub pid: i32,
    sock: OwnedFd,
    fb: Fb,
    pub m: Machine,
    chrome: Chrome,
    /// the app's body as last framed: screen rows BODY_Y..H
    body: Vec<u16>,
    framed: bool,
    reaped: bool,
    /// counted as a holder of audio::CALL_GATE
    gate: bool,
    /// the snapshot last sent
    status: Option<Snapshot>,
    /// background work the app reported: (label, playing)
    pub bg: Option<(String, Option<bool>)>,
    /// its screen is on the core's stack
    shown: bool,
    /// generation counter for the active `RemoteScreen` owning this process
    session: u64,
    /// it closed its last screen while keeping background work: Some(home)
    screen_exit: Option<bool>,
}

impl Proc {
    fn spawn(info: &'static AppInfo, arg: &str, data: &std::path::Path, host: bool) -> std::io::Result<Proc> {
        use std::os::fd::FromRawFd;
        use std::os::unix::process::CommandExt;
        let bin = apps_bin().ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "needs the memory card"))?;
        let (mine, theirs) = ipc::pair()?;
        let mfd = unsafe { libc::memfd_create(c"wtui-app-fb".as_ptr(), libc::MFD_CLOEXEC) };
        if mfd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let mfd = unsafe { OwnedFd::from_raw_fd(mfd) };
        if unsafe { libc::ftruncate(mfd.as_raw_fd(), ipc::FB_BYTES as _) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        let ptr = unsafe { libc::mmap(std::ptr::null_mut(), ipc::FB_BYTES, libc::PROT_READ, libc::MAP_SHARED, mfd.as_raw_fd(), 0) };
        if ptr == libc::MAP_FAILED {
            return Err(std::io::Error::last_os_error());
        }
        let fb = Fb { ptr: ptr as *const u16 };
        // above 3 and 4 first, so the child's dup2 cannot overwrite one with the other
        let hi = |fd: RawFd| -> std::io::Result<OwnedFd> {
            let n = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
            if n < 0 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(unsafe { OwnedFd::from_raw_fd(n) })
        };
        let (s_hi, m_hi) = (hi(theirs.as_raw_fd())?, hi(mfd.as_raw_fd())?);
        let (s, m) = (s_hi.as_raw_fd(), m_hi.as_raw_fd());
        let mut cmd = std::process::Command::new(&bin);
        cmd.arg(info.id).stdin(std::process::Stdio::null());
        if !arg.is_empty() {
            cmd.arg(arg);
        }
        // SAFETY: only async-signal-safe calls between fork and exec
        unsafe {
            cmd.pre_exec(move || {
                // dup2 leaves the new descriptor without close-on-exec
                if libc::dup2(s, ipc::FD_SOCK) < 0 || libc::dup2(m, ipc::FD_FB) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                // gone with the core; below it for the CPU, the card and the OOM killer
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                libc::setpriority(libc::PRIO_PROCESS, 0, 5);
                const IOPRIO_WHO_PROCESS: libc::c_long = 1;
                const IOPRIO_CLASS_IDLE: libc::c_long = 3;
                libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0 as libc::c_long, IOPRIO_CLASS_IDLE << 13);
                let f = libc::open(c"/proc/self/oom_score_adj".as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC);
                if f >= 0 {
                    libc::write(f, b"500".as_ptr() as *const _, 3);
                    libc::close(f);
                }
                Ok(())
            });
        }
        let child = cmd.spawn().map_err(|e| std::io::Error::new(e.kind(), format!("{}: {e}", bin.display())))?;
        // reaped with waitpid by `reap`, not through Child
        let pid = child.id() as i32;
        drop((theirs, mfd, s_hi, m_hi));
        let mut p = Proc {
            info,
            arg: arg.into(),
            pid,
            sock: mine,
            fb,
            m: Machine::new(Instant::now()),
            chrome: Chrome { title: info.name.into(), keys: Default::default(), bare: false, keep_awake: false },
            body: Vec::new(),
            framed: false,
            reaped: false,
            gate: false,
            status: None,
            bg: None,
            shown: true,
            session: 1,
            screen_exit: None,
        };
        let hello = ToApp::Hello { proto: ipc::PROTO, body_y: BODY_Y as i16, body_h: BODY_H as i16, host, data: data.to_string_lossy().into_owned() };
        p.run(vec![Act::Send(hello)]);
        Ok(p)
    }
    fn send(&mut self, m: &ToApp) {
        if let Err(e) = ipc::send(self.sock.as_raw_fd(), &m.encode(), false) {
            // a full socket means the app stopped reading: the hang timer
            // catches it; a closed one is a crash (the next recv sees EOF)
            eprintln!("wtui: {} ({}): send: {e}", self.info.id, self.pid);
        }
    }
    /// Carry out what the rules asked, and keep the call-gate count right.
    fn run(&mut self, acts: Vec<Act>) {
        for a in acts {
            match a {
                Act::Send(m) => self.send(&m),
                Act::Stop => unsafe {
                    libc::kill(self.pid, libc::SIGSTOP);
                },
                Act::Cont => unsafe {
                    libc::kill(self.pid, libc::SIGCONT);
                },
                Act::Kill => unsafe {
                    libc::kill(self.pid, libc::SIGKILL);
                },
            }
        }
        // a holder from CallAudio{on} until it let go, or (killed for not
        // letting go) until the process is reaped and its descriptors closed
        let hold = match self.m.phase {
            Phase::Releasing { .. } => true,
            Phase::Gone(End::HeldAudio) => self.gate && !self.reaped,
            _ => false,
        };
        if hold != self.gate {
            self.gate = hold;
            if hold {
                crate::audio::CALL_GATE.hold()
            } else {
                crate::audio::CALL_GATE.release()
            }
        }
    }
    /// Collect the exit status once the process has ended: Some(status) the
    /// first time.
    fn reap(&mut self) -> Option<i32> {
        if self.reaped {
            return None;
        }
        let mut st = 0;
        if unsafe { libc::waitpid(self.pid, &mut st, libc::WNOHANG) } != self.pid {
            return None;
        }
        self.reaped = true;
        Some(st)
    }
    /// The new rows of a `Frame`.
    fn take_rows(&mut self, y0: u16, y1: u16) {
        let (h, w) = (crate::gfx::H as usize, W as usize);
        let top = BODY_Y as usize;
        let (y0, y1) = ((y0 as usize).max(top), (y1 as usize).min(h));
        if self.body.is_empty() {
            self.body = vec![0; (h - top) * w];
        }
        if y0 < y1 {
            self.body[(y0 - top) * w..(y1 - top) * w].copy_from_slice(self.fb.rows(y0, y1));
        }
        self.framed = true;
    }
}

impl Drop for Proc {
    fn drop(&mut self) {
        if !self.reaped {
            unsafe { libc::kill(self.pid, libc::SIGKILL) };
            let mut st = 0;
            unsafe { libc::waitpid(self.pid, &mut st, 0) };
            self.reaped = true;
        }
        if self.gate {
            crate::audio::CALL_GATE.release();
        }
    }
}

// ------------------------------------------------------------ the set

/// Who asked for a modem request: an app, or a service (by its key).
enum Asker {
    App(Weak<RefCell<Proc>>),
    Svc(u32),
}

/// A service on the core's socket (devlink).
struct Svc {
    key: u32,
    sock: OwnedFd,
    status: Option<Snapshot>,
    gone: bool,
}

impl Svc {
    fn send(&mut self, m: &ToApp) {
        if let Err(e) = ipc::send(self.sock.as_raw_fd(), &m.encode(), false) {
            eprintln!("wtui: service {}: send: {e}", self.key);
        }
    }
}

#[derive(Default)]
pub struct Launcher {
    procs: Vec<Rc<RefCell<Proc>>>,
    /// modem requests in flight: (the core's id, who asked, their id)
    ids: Vec<(u32, Asker, u32)>,
    /// the services' socket (`listen`), its connections, the next key
    listener: Option<OwnedFd>,
    svcs: Vec<Svc>,
    next_svc: u32,
    /// what services asked of the core's loop: (service, request id, request)
    devs: Vec<(u32, u32, DevReq)>,
    /// data dir and host flag for a service's Hello
    hello: Option<(String, bool)>,
    /// the devlink service's process, and when it was last started
    devlink: Option<std::process::Child>,
    devlink_at: Option<Instant>,
    in_call: bool,
    buf: Vec<u8>,
    /// core screens apps asked for (ipc Open), for the core's loop: `opens`
    pending: Vec<(String, String)>,
}

impl Launcher {
    /// Apps with background work: (app, label, playing for a player).
    pub fn background(&self) -> Vec<(&'static AppInfo, String, Option<bool>)> {
        self.procs
            .iter()
            .filter_map(|p| {
                let p = p.borrow();
                let (label, playing) = p.bg.clone().filter(|_| p.m.alive())?;
                Some((p.info, label, playing))
            })
            .collect()
    }
    /// The music note of the status bar: Some(playing) while a player runs.
    pub fn media(&self) -> Option<bool> {
        self.background().iter().filter_map(|b| b.2).reduce(|a, b| a || b)
    }
    /// The headset button (`pause_only`: the plug came out): to every player.
    pub fn media_key(&self, pause_only: bool) -> bool {
        let mut any = false;
        for p in &self.procs {
            let mut p = p.borrow_mut();
            if p.m.phase == Phase::Live && p.bg.as_ref().is_some_and(|b| b.1.is_some()) {
                p.send(&ToApp::Media { pause_only });
                any = true;
            }
        }
        any
    }
    /// Every app saves and exits (power off).
    pub fn quit_all(&self) {
        for p in &self.procs {
            let mut p = p.borrow_mut();
            let acts = p.m.quit(Instant::now());
            p.run(acts);
        }
    }
    /// Pre-empt running card apps immediately when an outgoing dial begins
    /// (before ATD runs and before `cx.calls` lists the call) so any app
    /// holding capture or playback PCM releases it before the voice codec opens.
    pub fn call_start(&mut self) {
        if self.in_call {
            return;
        }
        self.in_call = true;
        let now = Instant::now();
        for p in &self.procs {
            let mut p = p.borrow_mut();
            let pcm = holds_pcm(p.pid) || (p.info.id == "radio" && p.bg.is_some());
            let acts = p.m.call(true, pcm, now);
            p.run(acts);
        }
    }
    /// Stop and reap all running card apps and services (clean exit / Drop).
    pub fn shutdown(&mut self) {
        for s in &mut self.svcs {
            s.send(&ToApp::Quit);
        }
        self.svcs.clear();
        self.listener = None;
        self.quit_all();
        if !self.procs.is_empty() || self.devlink.is_some() {
            let end = Instant::now() + Duration::from_millis(QUIT_MS);
            loop {
                for p in &self.procs {
                    let _ = p.borrow_mut().reap();
                }
                if let Some(c) = &mut self.devlink {
                    if matches!(c.try_wait(), Ok(Some(_))) {
                        self.devlink = None;
                    }
                }
                let all_done = self.procs.iter().all(|p| p.borrow().reaped) && self.devlink.is_none();
                if all_done || Instant::now() >= end {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        // Remaining procs are SIGKILLed and reaped by Proc::drop.
        self.procs.clear();
        if let Some(mut c) = self.devlink.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
    /// Sockets for the core's poll.
    pub fn fds(&self) -> Vec<RawFd> {
        let procs = self.procs.iter().map(|p| p.borrow().sock.as_raw_fd());
        procs.chain(self.listener.as_ref().map(|l| l.as_raw_fd())).chain(self.svcs.iter().map(|s| s.sock.as_raw_fd())).collect()
    }
    /// Take connections from services on `path` (ipc::SOCK; a PC passes its
    /// own). The socket is the core's: an old one is replaced, mode 0600.
    pub fn listen(&mut self, path: &std::path::Path, data: &std::path::Path, host: bool) -> std::io::Result<()> {
        use std::os::fd::FromRawFd;
        use std::os::unix::ffi::OsStrExt;
        let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0) };
        if fd < 0 {
            return Err(std::io::Error::last_os_error());
        }
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };
        let mut sa: libc::sockaddr_un = unsafe { std::mem::zeroed() };
        sa.sun_family = libc::AF_UNIX as _;
        let b = path.as_os_str().as_bytes();
        if b.len() >= sa.sun_path.len() {
            return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, "socket path too long"));
        }
        for (d, s) in sa.sun_path.iter_mut().zip(b) {
            *d = *s as _;
        }
        let _ = std::fs::remove_file(path);
        let old = unsafe { libc::umask(0o077) };
        let r = unsafe { libc::bind(fd.as_raw_fd(), &sa as *const _ as *const libc::sockaddr, std::mem::size_of::<libc::sockaddr_un>() as u32) };
        unsafe { libc::umask(old) };
        if r != 0 || unsafe { libc::listen(fd.as_raw_fd(), 4) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        self.listener = Some(fd);
        self.hello = Some((data.to_string_lossy().into_owned(), host));
        Ok(())
    }
    /// A modem event no app asked for, to every service (devlink keeps the
    /// SMS list and the send results).
    pub fn to_services(&mut self, e: &Event) {
        for s in &mut self.svcs {
            s.send(&ToApp::ModemEvent(e.clone()));
        }
    }
    /// devlink (`wtui-apps devlink KEYS`, a service on `sock`) runs while
    /// `on` (Settings > Developer) and wtui-apps is there (the card); if it
    /// ends it is started again, at most every 30 s. Every turn: cheap.
    pub fn devlink(&mut self, on: bool, keys: &str, sock: &std::path::Path) {
        if let Some(c) = &mut self.devlink {
            if let Ok(Some(st)) = c.try_wait() {
                eprintln!("wtui: devlink ended: {st}");
                self.devlink = None;
            }
        }
        if !on {
            if let Some(mut c) = self.devlink.take() {
                let _ = c.kill();
                let _ = c.wait();
            }
            return;
        }
        if self.devlink.is_some() || self.devlink_at.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return;
        }
        self.devlink_at = Some(Instant::now());
        let Some(bin) = apps_bin() else { return };
        use std::os::unix::process::CommandExt;
        let mut cmd = std::process::Command::new(&bin);
        cmd.args(["devlink", keys]).env("WTUI_SOCK", sock).stdin(std::process::Stdio::null());
        // SAFETY: only async-signal-safe calls between fork and exec
        unsafe {
            cmd.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                libc::setpriority(libc::PRIO_PROCESS, 0, 5);
                Ok(())
            });
        }
        match cmd.spawn() {
            Ok(c) => self.devlink = Some(c),
            Err(e) => eprintln!("wtui: devlink: {}: {e}", bin.display()),
        }
    }
    /// What services asked of the core's loop since the last turn.
    pub fn devs(&mut self) -> Vec<(u32, u32, DevReq)> {
        std::mem::take(&mut self.devs)
    }
    /// The answer to a service's request (`devs`).
    pub fn answer(&mut self, svc: u32, id: u32, body: Vec<u8>) {
        if let Some(s) = self.svcs.iter_mut().find(|s| s.key == svc) {
            s.send(&ToApp::DevAnswer { id, body });
        }
    }
    /// Milliseconds to the next deadline (for the poll timeout).
    pub fn timeout_ms(&self) -> Option<i32> {
        let now = Instant::now();
        // a process killed but not yet reaped: look again soon
        let reap = self.procs.iter().any(|p| !p.borrow().m.alive()).then(|| now + Duration::from_millis(20));
        let t = self.procs.iter().filter_map(|p| p.borrow().m.deadline()).chain(reap).min()?;
        Some(t.saturating_duration_since(now).as_millis().min(i32::MAX as u128) as i32)
    }
    /// A modem event: an answer to an app's request goes to that app, with
    /// its own id; anything else comes back for the core's screens.
    pub fn route(&mut self, e: Event) -> Option<Event> {
        let Event::Done(id, ok, text) = e else { return Some(e) };
        let Some(i) = self.ids.iter().position(|(core, _, _)| *core == id) else { return Some(Event::Done(id, ok, text)) };
        let (_, who, their) = self.ids.swap_remove(i);
        let m = ToApp::ModemEvent(Event::Done(their, ok, text));
        match who {
            Asker::App(p) => {
                if let Some(p) = p.upgrade() {
                    let mut p = p.borrow_mut();
                    if p.m.alive() {
                        p.send(&m);
                    }
                }
            }
            Asker::Svc(k) => {
                if let Some(s) = self.svcs.iter_mut().find(|s| s.key == k) {
                    s.send(&m);
                }
            }
        }
        None
    }
    fn broadcast(&mut self, m: ToApp, except: Option<&Rc<RefCell<Proc>>>) {
        for p in &self.procs {
            if except.is_some_and(|e| Rc::ptr_eq(e, p)) {
                continue;
            }
            let mut p = p.borrow_mut();
            if matches!(p.m.phase, Phase::Live) {
                if matches!(m, ToApp::LookChanged) {
                    p.m.refresh();
                }
                p.send(&m);
            }
        }
    }
}

impl Drop for Launcher {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Open a card app: a `RemoteScreen` to push, or Stay with a toast.
pub fn open(cx: &mut Cx, info: &'static AppInfo) -> Nav {
    open_with(cx, info, "")
}

/// Open a card app with an argument (`wtui-apps <id> <arg>`). An instance
/// already running in the background (or buried on the stack) is shown again
/// instead; a quitting instance of the same app is waited out first so two
/// copies never race on files or audio.
pub fn open_with(cx: &mut Cx, info: &'static AppInfo, arg: &str) -> Nav {
    if !cx.calls.is_empty() {
        cx.say(format!("{} opens after the call", info.name));
        return Nav::Stay;
    }
    let same = |p: &Proc| p.info.id == info.id && (!info.multi || p.arg == arg);
    // If an older copy of this app is still quitting, let it finish cleanly
    // (up to 250 ms) or force-kill it before spawning a new copy.
    let quitting: Vec<Rc<RefCell<Proc>>> = cx
        .apps
        .procs
        .iter()
        .filter(|p| {
            let p = p.borrow();
            same(&p) && matches!(p.m.phase, Phase::Quitting { .. })
        })
        .cloned()
        .collect();
    if !quitting.is_empty() {
        let deadline = Instant::now() + Duration::from_millis(250);
        for rc in &quitting {
            loop {
                if rc.borrow_mut().reap().is_some() || rc.borrow().reaped {
                    break;
                }
                if Instant::now() >= deadline {
                    let mut p = rc.borrow_mut();
                    unsafe { libc::kill(p.pid, libc::SIGKILL) };
                    let mut st = 0;
                    unsafe { libc::waitpid(p.pid, &mut st, 0) };
                    p.reaped = true;
                    p.m.phase = Phase::Gone(End::Quit);
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let mut p = rc.borrow_mut();
            if p.reaped && p.m.alive() {
                p.m.phase = Phase::Gone(End::Quit);
            }
        }
        cx.apps.procs.retain(|p| {
            let p = p.borrow();
            p.m.alive() || !p.reaped
        });
    }
    let running = cx.apps.procs.iter().find(|p| {
        let p = p.borrow();
        same(&p) && p.m.phase == Phase::Live
    });
    if let Some(p) = running.cloned() {
        let mut q = p.borrow_mut();
        q.session = q.session.wrapping_add(1);
        let session = q.session;
        q.shown = true;
        q.screen_exit = None;
        q.m.refresh();
        if q.arg != arg {
            q.arg = arg.into();
            q.send(&ToApp::Reopen { arg: arg.into() });
        } else {
            q.send(&ToApp::Shown(true));
        }
        drop(q);
        return Nav::Push(Box::new(RemoteScreen { p, session, done: false, left: false }));
    }
    match Proc::spawn(info, arg, &cx.data, cx.host) {
        Ok(p) => {
            let session = p.session;
            let p = Rc::new(RefCell::new(p));
            cx.apps.procs.push(p.clone());
            Nav::Push(Box::new(RemoteScreen { p, session, done: false, left: false }))
        }
        Err(e) => {
            eprintln!("wtui: {}: {e}", info.id);
            cx.say(format!("{}: {e}", info.name));
            Nav::Stay
        }
    }
}

/// Open a card app afresh: an instance with the same argument (an older
/// copy of a wasm app devlink just stored) is closed first.
pub fn open_fresh(cx: &mut Cx, info: &'static AppInfo, arg: &str) -> Nav {
    for p in &cx.apps.procs {
        let mut p = p.borrow_mut();
        if p.info.id == info.id && p.arg == arg && p.m.alive() {
            let acts = p.m.quit(Instant::now());
            p.run(acts);
        }
    }
    open_with(cx, info, arg)
}

/// Once a turn of the core's loop: messages from the apps, call pre-emption,
/// time limits, the status mirror, reaping.
pub fn pump(cx: &mut Cx) {
    let mut l = std::mem::take(&mut cx.apps);
    step(&mut l, cx);
    cx.apps = l;
}

/// What apps asked the core to open since the last turn (`apps::route`),
/// as screens for the core's stack.
pub fn opens(cx: &mut Cx) -> Vec<Nav> {
    let asked = std::mem::take(&mut cx.apps.pending);
    asked.into_iter().map(|(t, a)| cx.open(&t, &a)).filter(|n| !matches!(n, Nav::Stay)).collect()
}

fn step(l: &mut Launcher, cx: &mut Cx) {
    let (prefs, look) = (std::mem::take(&mut cx.outbox.prefs), std::mem::take(&mut cx.outbox.look));
    services(l, cx, prefs, look);
    if l.procs.is_empty() {
        l.in_call = !cx.calls.is_empty() || cx.dialling;
        return;
    }
    let now = Instant::now();
    let in_call = !cx.calls.is_empty() || cx.dialling;
    if in_call != l.in_call {
        l.in_call = in_call;
        for p in &l.procs {
            let mut p = p.borrow_mut();
            let pcm = in_call && (holds_pcm(p.pid) || (p.info.id == "radio" && p.bg.is_some()));
            let acts = p.m.call(in_call, pcm, now);
            p.run(acts);
        }
    }
    if prefs {
        l.broadcast(ToApp::PrefsChanged, None);
    }
    if look {
        l.broadcast(ToApp::LookChanged, None);
    }
    let snap = Snapshot { st: cx.st.clone(), st2: cx.st2.clone(), calls: cx.calls.clone(), batt: cx.batt, clock: cx.clock.snap() };
    for rc in l.procs.clone() {
        drain(l, cx, &rc);
        let mut p = rc.borrow_mut();
        let acts = p.m.timers(now);
        p.run(acts);
        // a stopped app gets the latest snapshot when it runs again
        if p.m.phase == Phase::Live && p.status.as_ref() != Some(&snap) {
            p.send(&ToApp::Status(snap.clone()));
            p.status = Some(snap.clone());
        }
        if let Some(st) = p.reap() {
            drop(p);
            // what it sent before it ended (an Exit) is all in the socket now:
            // read it before calling the end a crash (a child of the app may
            // still hold the socket, so EOF may never come)
            drain(l, cx, &rc);
            let mut p = rc.borrow_mut();
            let acts = p.m.eof();
            p.run(acts);
            if let Phase::Gone(end @ (End::Crash | End::Hang | End::NoStart | End::HeldAudio)) = p.m.phase {
                eprintln!("wtui: {} ({}) ended: {end:?}, status {st:#x}", p.info.id, p.pid);
            }
        }
    }
    l.procs.retain(|p| {
        let p = p.borrow();
        p.m.alive() || !p.reaped
    });
    l.ids.retain(|(_, p, _)| !matches!(p, Asker::App(p) if p.strong_count() == 0));
}

/// The services: new connections, their messages, the status mirror.
fn services(l: &mut Launcher, cx: &mut Cx, prefs: bool, look: bool) {
    use std::os::fd::FromRawFd;
    if let (Some(lfd), Some((data, host))) = (&l.listener, &l.hello) {
        loop {
            let fd = unsafe { libc::accept4(lfd.as_raw_fd(), std::ptr::null_mut(), std::ptr::null_mut(), libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC) };
            if fd < 0 {
                break;
            }
            l.next_svc += 1;
            let mut s = Svc { key: l.next_svc, sock: unsafe { OwnedFd::from_raw_fd(fd) }, status: None, gone: false };
            s.send(&ToApp::Hello { proto: ipc::PROTO, body_y: BODY_Y as i16, body_h: BODY_H as i16, host: *host, data: data.clone() });
            l.svcs.push(s);
        }
    }
    if l.svcs.is_empty() {
        return;
    }
    let snap = Snapshot { st: cx.st.clone(), st2: cx.st2.clone(), calls: cx.calls.clone(), batt: cx.batt, clock: cx.clock.snap() };
    let mut buf = std::mem::take(&mut l.buf);
    for i in 0..l.svcs.len() {
        if prefs {
            l.svcs[i].send(&ToApp::PrefsChanged);
        }
        if look {
            l.svcs[i].send(&ToApp::LookChanged);
        }
        loop {
            let (key, fd) = (l.svcs[i].key, l.svcs[i].sock.as_raw_fd());
            let m = match ipc::recv(fd, &mut buf, false) {
                Ok(Recv::Msg) => FromApp::decode(&buf),
                Ok(Recv::Empty) => break,
                Ok(Recv::Eof) | Err(_) => {
                    l.svcs[i].gone = true;
                    break;
                }
            };
            let Ok(m) = m else {
                eprintln!("wtui: service {key}: a message that makes no sense; closed");
                l.svcs[i].gone = true;
                break;
            };
            match m {
                FromApp::Modem(mut r) => {
                    if let Req::Raw(id, ..) | Req::RawOn(_, id, ..) = &mut r {
                        if *id != 0 {
                            let core = cx.next_id();
                            l.ids.push((core, Asker::Svc(key), *id));
                            *id = core;
                        }
                    }
                    cx.modem.send(r);
                }
                FromApp::Toast(t) => cx.say(t),
                FromApp::Notify { kind, title, body, arg } => cx.notifs.post(kind, title, body, arg),
                FromApp::PrefsChanged => {
                    cx.reload_prefs();
                    l.broadcast(ToApp::PrefsChanged, None);
                }
                FromApp::LookChanged => {
                    cx.reload_look();
                    l.broadcast(ToApp::LookChanged, None);
                }
                FromApp::Mascot(e) => cx.mascot.react(e),
                FromApp::Open { target, arg } => l.pending.push((target, arg)),
                FromApp::Clock(c) => cx.clock.apply(&c, false),
                FromApp::Dev { id, req } => l.devs.push((key, id, req)),
                _ => {}
            }
        }
        let s = &mut l.svcs[i];
        if !s.gone && s.status.as_ref() != Some(&snap) {
            s.send(&ToApp::Status(snap.clone()));
            s.status = Some(snap.clone());
        }
    }
    l.buf = buf;
    l.svcs.retain(|s| !s.gone);
}

/// Read and act on everything an app sent.
fn drain(l: &mut Launcher, cx: &mut Cx, rc: &Rc<RefCell<Proc>>) {
    let mut buf = std::mem::take(&mut l.buf);
    loop {
        let fd = rc.borrow().sock.as_raw_fd();
        let m = match ipc::recv(fd, &mut buf, false) {
            Ok(Recv::Msg) => FromApp::decode(&buf).map_err(|e| e.to_string()),
            Ok(Recv::Empty) => break,
            Ok(Recv::Eof) => Err(String::new()),
            Err(e) => Err(e.to_string()),
        };
        let m = match m {
            Ok(m) => m,
            Err(e) => {
                // closed, or a message that makes no sense: a crash
                let mut p = rc.borrow_mut();
                if !e.is_empty() {
                    eprintln!("wtui: {} ({}): {e}", p.info.id, p.pid);
                }
                let acts = p.m.eof();
                p.run(acts);
                break;
            }
        };
        handle(l, cx, rc, &m);
        let mut p = rc.borrow_mut();
        // the last screen closed but the work goes on: the screen leaves,
        // the process stays (no screen, `shown` false)
        if let (FromApp::Exit { home }, Some(_), Phase::Live) = (&m, &p.bg, p.m.phase) {
            p.screen_exit = Some(*home);
            p.shown = false;
            p.m.detach();
            continue;
        }
        let acts = p.m.got(&m);
        p.run(acts);
    }
    l.buf = buf;
}

/// What a message from an app does in the core.
fn handle(l: &mut Launcher, cx: &mut Cx, rc: &Rc<RefCell<Proc>>, m: &FromApp) {
    match m {
        FromApp::Ready { chrome, .. } | FromApp::Chrome(chrome) => rc.borrow_mut().chrome = chrome.clone(),
        FromApp::Frame { y0, y1, .. } => rc.borrow_mut().take_rows(*y0, *y1),
        FromApp::Modem(r) => {
            // the app's request ids are its own: give the request one of
            // the core's and remember whose it is (0 = no answer wanted)
            let mut r = r.clone();
            if let Req::Raw(id, ..) | Req::RawOn(_, id, ..) = &mut r {
                if *id != 0 {
                    let core = cx.next_id();
                    l.ids.push((core, Asker::App(Rc::downgrade(rc)), *id));
                    *id = core;
                }
            }
            cx.modem.send(r);
        }
        FromApp::Toast(t) => cx.say(t.clone()),
        FromApp::Notify { kind, title, body, arg } => cx.notifs.post(*kind, title.clone(), body.clone(), arg.clone()),
        FromApp::PrefsChanged => {
            cx.reload_prefs();
            l.broadcast(ToApp::PrefsChanged, Some(rc));
        }
        FromApp::LookChanged => {
            cx.reload_look();
            l.broadcast(ToApp::LookChanged, Some(rc));
        }
        FromApp::Mascot(e) => cx.mascot.react(e.clone()),
        FromApp::Open { target, arg } => l.pending.push((target.clone(), arg.clone())),
        FromApp::Background { on, label, playing } => rc.borrow_mut().bg = on.then(|| (label.clone(), *playing)),
        FromApp::Clock(c) => cx.clock.apply(c, false),
        // a card app is not a service: it has no Dev requests
        FromApp::AudioReleased | FromApp::Exit { .. } | FromApp::Dev { .. } => {}
    }
}

// ------------------------------------------------------------ on the stack

/// A card app as an entry of the core's screen stack: keys go to it, its
/// frames are drawn in the body, the core draws the bars and transitions.
pub struct RemoteScreen {
    p: Rc<RefCell<Proc>>,
    /// session token matching `Proc::session` when this screen is the active owner
    session: u64,
    /// the end was acted on
    done: bool,
    /// `leave()` already detached/quit this session (glide-out only blits cached body)
    left: bool,
}

impl RemoteScreen {
    fn blit_body(p: &Proc, g: &mut Canvas, cx: &Cx) {
        let h = if p.chrome.bare { crate::gfx::H - BODY_Y } else { BODY_H };
        if p.framed {
            g.blit(0, 0, W, h, &p.body, W as usize);
        } else {
            // until the first frame: the app's icon and name
            let t = &cx.t;
            g.icon(W / 2 - 7, h / 2 - 22, p.info.icon, t.dim);
            g.tx_center(&crate::gfx::assets::M11, W / 2, h / 2 + 6, p.info.name, t.dim);
        }
    }
    fn detach_or_quit(&mut self) {
        if self.left {
            return;
        }
        self.left = true;
        let mut p = self.p.borrow_mut();
        // If a newer RemoteScreen already re-attached this process, never
        // touch its live session.
        if p.session != self.session {
            return;
        }
        // background work: the process stays without its screen
        if p.bg.is_some() && p.m.phase == Phase::Live {
            p.m.detach();
            if std::mem::replace(&mut p.shown, false) {
                p.send(&ToApp::Shown(false));
            }
            return;
        }
        p.shown = false;
        p.m.detach();
        let acts = p.m.quit(Instant::now());
        p.run(acts);
    }
}

impl Screen for RemoteScreen {
    fn title(&self) -> String {
        self.p.borrow().chrome.title.clone()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        self.p.borrow().chrome.keys.clone()
    }
    fn bare(&self) -> bool {
        self.p.borrow().chrome.bare
    }
    fn keeps_awake(&self) -> bool {
        self.p.borrow().chrome.keep_awake
    }
    fn proc_id(&self) -> Option<i32> {
        Some(self.p.borrow().pid)
    }
    fn kind(&self) -> Kind {
        // a terminal keeps red (the core does not go Home on it)
        if self.p.borrow().m.term {
            Kind::Term
        } else {
            Kind::Normal
        }
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        let mut p = self.p.borrow_mut();
        if self.left || p.session != self.session {
            return Nav::Stay;
        }
        let acts = p.m.key(e);
        p.run(acts);
        Nav::Stay
    }
    fn advance(&mut self, _dt: f64) -> bool {
        if self.left {
            return false;
        }
        let p = self.p.borrow();
        p.session == self.session && p.m.busy()
    }
    fn enter(&mut self, _cx: &mut Cx) {
        let mut p = self.p.borrow_mut();
        if !self.left && p.session == self.session {
            p.m.refresh();
        }
    }
    fn leave(&mut self, _cx: &mut Cx) {
        self.detach_or_quit();
    }
    fn event(&mut self, e: &Event, _cx: &mut Cx) {
        let mut p = self.p.borrow_mut();
        if !self.left && p.session == self.session && p.m.phase == Phase::Live {
            p.send(&ToApp::ModemEvent(e.clone()));
        }
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let mut p = self.p.borrow_mut();
        Self::blit_body(&p, g, cx);
        if !self.left && p.session == self.session {
            let acts = p.m.frame(Instant::now());
            p.run(acts);
        }
    }
    fn draw_under(&mut self, g: &mut Canvas, cx: &Cx) {
        Self::blit_body(&self.p.borrow(), g, cx);
    }
    fn poll(&mut self, cx: &mut Cx) -> Nav {
        if self.p.borrow().session != self.session {
            if std::mem::replace(&mut self.done, true) {
                return Nav::Stay;
            }
            return Nav::Pop;
        }
        let exit = self.p.borrow().screen_exit;
        if let Some(home) = exit {
            if std::mem::replace(&mut self.done, true) {
                return Nav::Stay;
            }
            return if home { Nav::Home } else { Nav::Pop };
        }
        let Phase::Gone(end) = self.p.borrow().m.phase else { return Nav::Stay };
        if std::mem::replace(&mut self.done, true) {
            return Nav::Stay;
        }
        let name = self.p.borrow().info.name;
        let why = match end {
            End::Exit { home: false } => return Nav::Pop,
            End::Exit { home: true } => return Nav::Home,
            // closed by the core while still on the stack (a fresh copy
            // replaced it, power off): its screen goes too
            End::Quit => return Nav::Pop,
            End::Crash => "stopped",
            End::Hang => "was not responding and was closed",
            End::NoStart => "did not start",
            End::HeldAudio => "was closed for the call",
        };
        cx.say(format!("{name} {why}"));
        Nav::Home
    }
}

impl Drop for RemoteScreen {
    fn drop(&mut self) {
        self.detach_or_quit();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(t: Instant, n: u64) -> Instant {
        t + Duration::from_millis(n)
    }
    fn draws(acts: &[Act]) -> usize {
        acts.iter().filter(|a| matches!(a, Act::Send(ToApp::Draw { .. }))).count()
    }
    fn ready(t: Instant) -> Machine {
        let mut m = Machine::new(t);
        m.got(&FromApp::Ready { chrome: Chrome::default(), kind: 0 });
        m
    }

    #[test]
    fn spawn_then_ready_then_frames_are_lock_step() {
        let t = Instant::now();
        let mut m = Machine::new(t);
        assert!(m.busy());
        // no Draw before Ready, but keys go (they wait in the socket)
        assert!(m.frame(t).is_empty());
        assert_eq!(m.key(Ev::Press(Key::Digit(1))), vec![Act::Send(ToApp::Key(Ev::Press(Key::Digit(1))))]);
        m.got(&FromApp::Ready { chrome: Chrome::default(), kind: 0 });
        assert_eq!(m.frame(ms(t, 1)), vec![Act::Send(ToApp::Draw { dt_ms: 33 })]);
        // one Draw out at a time, whatever happens meanwhile
        m.key(Ev::Press(Key::Digit(2)));
        assert!(m.frame(ms(t, 2)).is_empty());
        assert!(m.frame(ms(t, 400)).is_empty());
        m.got(&FromApp::Frame { y0: 20, y1: 40, more: false });
        // the key since: one more
        assert_eq!(draws(&m.frame(ms(t, 401))), 1);
        m.got(&FromApp::Frame { y0: 0, y1: 0, more: false });
        // idle: nothing until the quarter-second tick
        assert!(!m.busy());
        assert!(m.frame(ms(t, 500)).is_empty());
        assert_eq!(draws(&m.frame(ms(t, 401 + TICK_MS))), 1);
    }

    #[test]
    fn animating_app_gets_real_dt_capped_at_two_frames() {
        let t = Instant::now();
        let mut m = ready(t);
        m.frame(t);
        m.got(&FromApp::Frame { y0: 0, y1: 0, more: true });
        assert!(m.busy());
        assert_eq!(m.frame(ms(t, 20)), vec![Act::Send(ToApp::Draw { dt_ms: 20 })]);
        m.got(&FromApp::Frame { y0: 0, y1: 0, more: true });
        assert_eq!(m.frame(ms(t, 520)), vec![Act::Send(ToApp::Draw { dt_ms: 66 })]);
    }

    #[test]
    fn a_terminal_gets_red_but_not_its_long_press() {
        let mut m = Machine::new(Instant::now());
        m.got(&FromApp::Ready { chrome: Chrome::default(), kind: ipc::kind_code(Kind::Term) });
        assert_eq!(m.key(Ev::Press(Key::End)), vec![Act::Send(ToApp::Key(Ev::Press(Key::End)))]);
        assert!(m.key(Ev::Long(Key::End)).is_empty());
    }

    #[test]
    fn end_key_never_goes_to_the_app() {
        let mut m = ready(Instant::now());
        for e in [Ev::Press(Key::End), Ev::Long(Key::End), Ev::Release(Key::End), Ev::Repeat(Key::End)] {
            assert!(m.key(e).is_empty());
        }
    }

    #[test]
    fn exit_back_or_home() {
        let mut m = ready(Instant::now());
        m.got(&FromApp::Exit { home: false });
        assert_eq!(m.phase, Phase::Gone(End::Exit { home: false }));
        // the socket closing afterwards changes nothing
        assert!(m.eof().is_empty());
        assert_eq!(m.phase, Phase::Gone(End::Exit { home: false }));
        let mut m = ready(Instant::now());
        m.got(&FromApp::Exit { home: true });
        assert_eq!(m.phase, Phase::Gone(End::Exit { home: true }));
    }

    #[test]
    fn crash_is_eof_without_exit() {
        let mut m = ready(Instant::now());
        assert_eq!(m.eof(), vec![Act::Kill]);
        assert_eq!(m.phase, Phase::Gone(End::Crash));
        assert!(m.key(Ev::Press(Key::Ok)).is_empty());
        assert!(m.frame(Instant::now()).is_empty());
        assert!(!m.busy());
    }

    #[test]
    fn no_ready_in_time_is_killed() {
        let t = Instant::now();
        let mut m = Machine::new(t);
        assert_eq!(m.deadline(), Some(ms(t, START_MS)));
        assert!(m.timers(ms(t, START_MS - 1)).is_empty());
        assert_eq!(m.timers(ms(t, START_MS)), vec![Act::Kill]);
        assert_eq!(m.phase, Phase::Gone(End::NoStart));
    }

    #[test]
    fn hang_timeout_kills_a_silent_app() {
        let t = Instant::now();
        let mut m = ready(t);
        assert_eq!(m.deadline(), None);
        m.frame(t);
        assert_eq!(m.deadline(), Some(ms(t, HANG_MS)));
        // keys keep coming, no Frame: still killed at the limit
        m.key(Ev::Press(Key::Ok));
        assert!(m.timers(ms(t, HANG_MS - 1)).is_empty());
        assert_eq!(m.timers(ms(t, HANG_MS)), vec![Act::Kill]);
        assert_eq!(m.phase, Phase::Gone(End::Hang));
        assert_eq!(m.deadline(), None);
    }

    #[test]
    fn a_call_stops_an_app_without_audio_and_resumes_it() {
        let t = Instant::now();
        let mut m = ready(t);
        m.frame(t); // a Draw is out when the call comes
        assert_eq!(m.call(true, false, ms(t, 10)), vec![Act::Send(ToApp::Pause), Act::Stop]);
        assert_eq!(m.phase, Phase::Stopped);
        assert!(!m.busy());
        assert!(m.key(Ev::Press(Key::Ok)).is_empty());
        // a long call: no hang, no draw
        assert!(m.timers(ms(t, 60_000)).is_empty());
        assert!(m.frame(ms(t, 60_000)).is_empty());
        assert_eq!(m.call(true, false, ms(t, 60_000)), vec![]);
        assert_eq!(m.call(false, false, ms(t, 60_000)), vec![Act::Cont, Act::Send(ToApp::Resume)]);
        assert_eq!(m.phase, Phase::Live);
        // the Draw that was out gets a fresh 5 s from the resume
        assert!(m.timers(ms(t, 60_000 + HANG_MS - 1)).is_empty());
        m.got(&FromApp::Frame { y0: 0, y1: 0, more: false });
        assert_eq!(draws(&m.frame(ms(t, 60_001))), 1);
    }

    #[test]
    fn a_call_asks_an_audio_app_to_let_go_within_250ms() {
        let t = Instant::now();
        let mut m = ready(t);
        assert_eq!(m.call(true, true, t), vec![Act::Send(ToApp::Pause), Act::Send(ToApp::CallAudio { on: true })]);
        assert_eq!(m.deadline(), Some(ms(t, AUDIO_MS)));
        assert!(m.timers(ms(t, AUDIO_MS - 1)).is_empty());
        assert_eq!(m.got(&FromApp::AudioReleased), vec![Act::Stop]);
        assert_eq!(m.phase, Phase::Stopped);
        assert!(m.timers(ms(t, 10 * AUDIO_MS)).is_empty());
        assert_eq!(m.call(false, false, ms(t, 9000)), vec![Act::Cont, Act::Send(ToApp::CallAudio { on: false }), Act::Send(ToApp::Resume)]);
    }

    #[test]
    fn an_app_that_keeps_the_pcm_is_killed() {
        let t = Instant::now();
        let mut m = ready(t);
        m.call(true, true, t);
        assert_eq!(m.timers(ms(t, AUDIO_MS)), vec![Act::Kill]);
        assert_eq!(m.phase, Phase::Gone(End::HeldAudio));
        // a late answer changes nothing
        assert!(m.got(&FromApp::AudioReleased).is_empty());
        assert_eq!(m.phase, Phase::Gone(End::HeldAudio));
    }

    #[test]
    fn call_ends_before_the_app_let_go() {
        let t = Instant::now();
        let mut m = ready(t);
        m.call(true, true, t);
        // never stopped, so no SIGCONT
        assert_eq!(m.call(false, false, ms(t, 100)), vec![Act::Send(ToApp::CallAudio { on: false }), Act::Send(ToApp::Resume)]);
        assert_eq!(m.phase, Phase::Live);
    }

    #[test]
    fn quit_then_kill_at_500ms_unless_it_exits() {
        let t = Instant::now();
        let mut m = ready(t);
        assert_eq!(m.quit(t), vec![Act::Send(ToApp::Quit)]);
        assert!(m.quit(t).is_empty());
        assert!(m.key(Ev::Press(Key::Ok)).is_empty());
        assert!(m.timers(ms(t, QUIT_MS - 1)).is_empty());
        assert_eq!(m.timers(ms(t, QUIT_MS)), vec![Act::Kill]);
        assert_eq!(m.phase, Phase::Gone(End::Quit));
        // it answered in time: Exit after Quit is still the core's Quit
        let mut m = ready(t);
        m.quit(t);
        m.got(&FromApp::Exit { home: false });
        assert_eq!(m.phase, Phase::Gone(End::Quit));
        let mut m = ready(t);
        m.quit(t);
        assert_eq!(m.eof(), vec![Act::Kill]);
        assert_eq!(m.phase, Phase::Gone(End::Quit));
    }

    #[test]
    fn quit_while_stopped_kills_at_once() {
        let t = Instant::now();
        let mut m = ready(t);
        m.call(true, false, t);
        assert_eq!(m.quit(t), vec![Act::Kill]);
        assert_eq!(m.phase, Phase::Gone(End::Quit));
    }

    #[test]
    fn detach_clears_hang_deadline_and_busy() {
        let t = Instant::now();
        let mut m = ready(t);
        m.frame(t); // Draw is in flight
        assert_eq!(m.deadline(), Some(ms(t, HANG_MS)));
        assert!(m.busy());
        m.detach();
        assert_eq!(m.deadline(), None);
        assert!(!m.busy());
        // Long time off-screen must not trigger a false Hang kill.
        assert!(m.timers(ms(t, HANG_MS * 10)).is_empty());
        assert_eq!(m.phase, Phase::Live);
    }

    #[test]
    fn modem_answers_go_back_to_the_app_that_asked() {
        let mut l = Launcher::default();
        // no app owns id 7: the core's screens get it
        assert_eq!(l.route(Event::Done(7, true, "OK".into())), Some(Event::Done(7, true, "OK".into())));
        assert_eq!(l.route(Event::NewSms), Some(Event::NewSms));
        // an app that is gone: its answer is dropped, not given to the core
        l.ids.push((8, Asker::App(Weak::new()), 1));
        assert_eq!(l.route(Event::Done(8, true, "OK".into())), None);
        assert!(l.ids.is_empty());
    }
}
