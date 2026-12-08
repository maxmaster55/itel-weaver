//! System updates on the phone: the "Update now / Later" prompt, the Settings
//! page, and updates that install by themselves at night.
//!
//! `scripts/ota-relay.py` stages an update on the card and writes its manifest
//! to `/sdcard/.weaveros/ota/pending.conf` (`<data>/ota_pending.conf` on a PC).
//! The core looks for it: awake on Home it shows the prompt; asleep on the
//! charger at night it installs without asking when Settings > Auto update is
//! on ([`auto_ok`]).
//!
//! The install itself is `/bin/otactl install` (os/linux/rootfs/otactl): it
//! checks every sha256, writes only UserImg (finishing a half-written flash by
//! itself), swaps the card programs and starts a trial. A new system that does
//! not stay up is rolled back by `otactl` at boot; such an update is listed in
//! `bad-ids` and never offered again.

use crate::app::{Cx, Kind, Nav, Screen};
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, BODY_H, GUTTER};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver};

pub const OTA_DIR: &str = "/sdcard/.weaveros/ota";
const MIN_BATT_PCT: u8 = 15;

#[derive(Clone, Debug, PartialEq)]
pub struct Pending {
    pub id: String,
    pub title: String,
    pub notes: Vec<String>,
    pub image: String,
    pub sha256: String,
    pub apps_stage: String,
    pub apps_sha256: String,
    pub phoned_stage: String,
    pub phoned_sha256: String,
    pub mocord_stage: String,
    pub mocord_sha256: String,
}

impl Pending {
    pub fn needs_reboot(&self) -> bool {
        !self.image.is_empty() && !self.sha256.is_empty()
    }
    pub fn kind_label(&self) -> &'static str {
        if self.needs_reboot() {
            if !self.apps_stage.is_empty() { "OS + Apps · reboots" } else { "OS update · reboots" }
        } else {
            "Apps / services · no reboot"
        }
    }
    pub fn parse(text: &str) -> Option<Pending> {
        let mut p = Pending {
            id: String::new(),
            title: String::new(),
            notes: Vec::new(),
            image: String::new(),
            sha256: String::new(),
            apps_stage: String::new(),
            apps_sha256: String::new(),
            phoned_stage: String::new(),
            phoned_sha256: String::new(),
            mocord_stage: String::new(),
            mocord_sha256: String::new(),
        };
        for (k, v) in crate::conf::pairs(text) {
            let v = v.trim();
            match k {
                "id" => p.id = v.into(),
                "title" => p.title = v.into(),
                "notes" => {
                    p.notes = v.split(';').map(str::trim).filter(|s| !s.is_empty()).map(String::from).collect();
                }
                "image" => p.image = v.into(),
                "sha256" => p.sha256 = v.to_ascii_lowercase(),
                "apps_stage" => p.apps_stage = v.into(),
                "apps_sha256" => p.apps_sha256 = v.to_ascii_lowercase(),
                "phoned_stage" => p.phoned_stage = v.into(),
                "phoned_sha256" => p.phoned_sha256 = v.to_ascii_lowercase(),
                "mocord_stage" => p.mocord_stage = v.into(),
                "mocord_sha256" => p.mocord_sha256 = v.to_ascii_lowercase(),
                _ => {}
            }
        }
        if p.id.is_empty() {
            return None;
        }
        if p.title.is_empty() {
            p.title = format!("WeaverOS {}", p.id);
        }
        if p.image.is_empty() && p.apps_stage.is_empty() && p.phoned_stage.is_empty() && p.mocord_stage.is_empty() {
            return None;
        }
        Some(p)
    }
}

pub fn pending_path(data: &Path, host: bool) -> PathBuf {
    if host {
        data.join("ota_pending.conf")
    } else {
        PathBuf::from(OTA_DIR).join("pending.conf")
    }
}

pub fn history_path(data: &Path, host: bool) -> PathBuf {
    if host {
        data.join("ota_history.log")
    } else {
        PathBuf::from(OTA_DIR).join("history.log")
    }
}

fn snooze_path(data: &Path) -> PathBuf {
    data.join("ota_snoozed.txt")
}

fn bad_ids_path(data: &Path, host: bool) -> PathBuf {
    if host {
        data.join("ota_bad_ids")
    } else {
        PathBuf::from(OTA_DIR).join("bad-ids")
    }
}

/// The staged update, if any. One that was rolled back on this phone
/// (`bad-ids`, written by otactl) is not an update any more.
pub fn load_pending(data: &Path, host: bool) -> Option<Pending> {
    let text = std::fs::read_to_string(pending_path(data, host)).ok()?;
    let pkg = Pending::parse(&text)?;
    let bad = std::fs::read_to_string(bad_ids_path(data, host)).unwrap_or_default();
    (!bad.lines().any(|l| l.trim() == pkg.id)).then_some(pkg)
}

/// The update otactl rolled back since the last look, once: its id. The
/// marker is removed, so the owner is told one time.
pub fn take_rolled_back() -> Option<String> {
    let marker = Path::new(OTA_DIR).join("trial.rolledback");
    let text = std::fs::read_to_string(&marker).ok()?;
    let _ = std::fs::remove_file(&marker);
    let id = crate::conf::pairs(&text).find(|(k, _)| *k == "id").map(|(_, v)| v.trim().to_string());
    Some(id.unwrap_or_default())
}

/// Whether a staged update may install by itself now: Auto update is on, the
/// phone is asleep and has not been touched for ten minutes, nothing is
/// ringing, it is night (01:00 to 05:00), and the battery is on the charger
/// with 30% or holds 60%.
pub fn auto_ok(cx: &Cx, idle_s: u64) -> bool {
    let (hour, _, _) = crate::local_hm();
    cx.prefs.auto_update
        && cx.asleep
        && idle_s >= 600
        && cx.calls.is_empty()
        && cx.clock.ringing == 0
        && (1..5).contains(&hour)
        && match cx.batt {
            (Some(p), true) => p >= 30,
            (Some(p), false) => p >= 60,
            (None, _) => false,
        }
}

/// Returns `Some(pkg)` only if there is a staged update whose `id` has not been
/// snoozed ("Later") by the owner.
pub fn pending_unseen(data: &Path, host: bool) -> Option<Pending> {
    let pkg = load_pending(data, host)?;
    let snoozed = std::fs::read_to_string(snooze_path(data)).unwrap_or_default();
    if snoozed.trim() == pkg.id {
        return None;
    }
    Some(pkg)
}

/// Mark `id` as snoozed ("Later") so the popup won't reappear until a newer update arrives.
pub fn snooze(data: &Path, id: &str) {
    let _ = crate::cardq::put(snooze_path(data), format!("{id}\n"), crate::cardq::When::Now);
}

/// Short summary for Settings > System update row.
pub fn summary(cx: &Cx) -> String {
    if load_pending(&cx.data, cx.host).is_some() {
        "Update ready".into()
    } else {
        "Up to date".into()
    }
}

/// Last few installed updates from `history.log`.
pub fn recent_history(data: &Path, host: bool) -> Vec<String> {
    std::fs::read_to_string(history_path(data, host))
        .unwrap_or_default()
        .lines()
        .rev()
        .take(5)
        .map(String::from)
        .collect()
}

// ---------------------------------------------------------------- installer

/// The installer in the image (os/linux/rootfs/otactl).
const OTACTL: &str = "/bin/otactl";

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Progress(String),
    Done(String),
    /// What went wrong, and whether the system image is half written (the
    /// phone must stay on until a retry finishes it).
    Fail(String, bool),
}

/// One line of otactl's output.
fn step_of(line: &str) -> Option<Step> {
    let (kind, rest) = line.split_once(' ').unwrap_or((line, ""));
    match kind {
        "STEP" => Some(Step::Progress(format!("{rest}..."))),
        "DONE" => Some(Step::Done(
            match rest {
                "reboot" => "Restarting...",
                "modem" => "Installed. Modem restarting",
                _ => "Update installed",
            }
            .into(),
        )),
        "FAIL" => Some(Step::Fail(rest.into(), false)),
        _ => None,
    }
}

fn install(pkg: &Pending, data: &Path, host: bool, tx: &std::sync::mpsc::Sender<Step>) -> Step {
    use std::io::BufRead;
    use std::process::{Command, Stdio};
    if host {
        let _ = tx.send(Step::Progress("Checking the files (PC test)...".into()));
        std::thread::sleep(std::time::Duration::from_millis(250));
        let _ = std::fs::remove_file(pending_path(data, true));
        let _ = std::fs::write(history_path(data, true), format!("{} {}\n", pkg.id, pkg.title));
        return Step::Done(if pkg.needs_reboot() { "Installed (PC test: no restart)" } else { "Update installed" }.into());
    }
    use std::os::unix::process::CommandExt;
    let mut cmd = Command::new(OTACTL);
    cmd.arg("install").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
    // niced: the sha256 and the flash are minutes of CPU the modem must not
    // wait for (busybox here has no `nice` applet)
    unsafe {
        cmd.pre_exec(|| {
            libc::nice(10);
            Ok(())
        });
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return Step::Fail(format!("cannot start the installer: {e}"), false),
    };
    let (mut done, mut why) = (None, None);
    if let Some(out) = child.stdout.take() {
        for line in std::io::BufReader::new(out).lines().map_while(Result::ok) {
            match step_of(&line) {
                Some(Step::Fail(m, _)) => why = Some(m),
                Some(d @ Step::Done(_)) => done = Some(d),
                Some(p) => {
                    let _ = tx.send(p);
                }
                None => {}
            }
        }
    }
    let code = child.wait().ok().and_then(|s| s.code());
    match (code, done) {
        (Some(0), Some(d)) => d,
        _ => Step::Fail(why.unwrap_or_else(|| "the installer stopped".into()), code == Some(3)),
    }
}

/// Install the staged update on its own thread; the steps come back on the
/// channel, ending with `Done` or `Fail`.
pub fn start_install(pkg: Pending, data: PathBuf, host: bool) -> Receiver<Step> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("ota-apply".into()).stack_size(256 * 1024).spawn(move || {
        let end = install(&pkg, &data, host, &tx);
        if matches!(end, Step::Done(_)) {
            let _ = std::fs::remove_file(snooze_path(&data));
        }
        let _ = tx.send(end);
    });
    rx
}

// ---------------------------------------------------------------- UI Screen

enum Phase {
    Prompt,
    Installing(String),
    Done(String),
    /// the message, and whether the system image is half written
    Failed(String, bool),
}

pub struct OtaScreen {
    pkg: Option<Pending>,
    history: Vec<String>,
    sel: usize, // 0 = Update now, 1 = Later
    phase: Phase,
    rx: Option<Receiver<Step>>,
    from_settings: bool,
    started: std::time::Instant,
}

impl OtaScreen {
    pub fn prompt(pkg: Pending) -> Self {
        OtaScreen { pkg: Some(pkg), history: Vec::new(), sel: 0, phase: Phase::Prompt, rx: None, from_settings: false, started: std::time::Instant::now() }
    }
    /// An install the core started by itself (automatic update), shown when
    /// the owner wakes the phone while it runs.
    pub fn running(rx: Receiver<Step>) -> Self {
        OtaScreen { pkg: None, history: Vec::new(), sel: 0, phase: Phase::Installing("Installing update...".into()), rx: Some(rx), from_settings: true, started: std::time::Instant::now() }
    }
    pub fn settings(cx: &Cx) -> Self {
        let pkg = load_pending(&cx.data, cx.host);
        let history = recent_history(&cx.data, cx.host);
        OtaScreen { pkg, history, sel: 0, phase: Phase::Prompt, rx: None, from_settings: true, started: std::time::Instant::now() }
    }

    fn begin_update(&mut self, cx: &mut Cx) {
        let Some(pkg) = self.pkg.clone() else { return };
        if !cx.calls.is_empty() {
            cx.say("End active call first");
            return;
        }
        if pkg.needs_reboot() && !cx.batt.1 && cx.batt.0.is_some_and(|p| p < MIN_BATT_PCT) {
            cx.say(format!("Battery too low (< {MIN_BATT_PCT}%): plug in charger"));
            return;
        }
        self.started = std::time::Instant::now();
        self.phase = Phase::Installing("Starting update...".into());
        self.rx = Some(start_install(pkg, cx.data.clone(), cx.host));
    }

    fn defer_later(&mut self, cx: &mut Cx) -> Nav {
        if let Some(pkg) = &self.pkg {
            snooze(&cx.data, &pkg.id);
            cx.say("Saved in Settings > System update");
        }
        Nav::Pop
    }
}

impl Screen for OtaScreen {
    fn title(&self) -> String {
        "System update".into()
    }
    fn kind(&self) -> Kind {
        Kind::Normal
    }
    fn keeps_awake(&self) -> bool {
        matches!(self.phase, Phase::Installing(_))
    }
    fn advance(&mut self, _dt: f64) -> bool {
        matches!(self.phase, Phase::Installing(_))
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        match &self.phase {
            Phase::Prompt => {
                if self.pkg.is_some() {
                    ("Update now".into(), if self.sel == 0 { "Update".into() } else { "Later".into() }, if self.from_settings { "Back".into() } else { "Later".into() })
                } else {
                    (String::new(), String::new(), "Back".into())
                }
            }
            Phase::Installing(_) => (String::new(), String::new(), String::new()),
            Phase::Failed(_, true) => (String::new(), "Retry".into(), String::new()),
            Phase::Done(_) | Phase::Failed(..) => (String::new(), "OK".into(), "Back".into()),
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match &self.phase {
            Phase::Installing(_) => return Nav::Stay,
            // half written: the only way on is to finish the write
            Phase::Failed(_, true) => {
                if matches!(e, Ev::Press(Key::Ok)) {
                    self.begin_update(cx);
                }
                return Nav::Stay;
            }
            Phase::Done(_) | Phase::Failed(..) => {
                if matches!(e, Ev::Press(Key::Ok | Key::SoftR)) {
                    return Nav::Pop;
                }
                return Nav::Stay;
            }
            Phase::Prompt => {}
        }
        if self.pkg.is_none() {
            return if matches!(e, Ev::Press(Key::SoftR)) { Nav::Pop } else { Nav::Stay };
        }
        match e {
            Ev::Press(Key::Left | Key::Up) => self.sel = 0,
            Ev::Press(Key::Right | Key::Down) => self.sel = 1,
            Ev::Press(Key::SoftL) => self.begin_update(cx),
            Ev::Press(Key::Ok) => {
                if self.sel == 0 {
                    self.begin_update(cx);
                } else {
                    return self.defer_later(cx);
                }
            }
            Ev::Press(Key::SoftR) => {
                if self.from_settings {
                    return Nav::Pop;
                }
                return self.defer_later(cx);
            }
            _ => {}
        }
        Nav::Stay
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if matches!(self.phase, Phase::Installing(_)) {
            cx.last_key = std::time::Instant::now();
        }
        if let Some(rx) = &self.rx {
            use std::sync::mpsc::TryRecvError;
            loop {
                match rx.try_recv() {
                    Ok(Step::Progress(s)) => self.phase = Phase::Installing(s),
                    Ok(Step::Done(s)) => {
                        self.phase = Phase::Done(s);
                        self.pkg = None;
                        self.rx = None;
                        break;
                    }
                    Ok(Step::Fail(e, half)) => {
                        self.phase = Phase::Failed(e, half);
                        self.rx = None;
                        break;
                    }
                    Err(TryRecvError::Empty) => break,
                    // the install thread could not start or died: never leave
                    // the screen in "Installing" with its keys off
                    Err(TryRecvError::Disconnected) => {
                        self.phase = Phase::Failed("the installer stopped".into(), false);
                        self.rx = None;
                        break;
                    }
                }
            }
        }
        Nav::Stay
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        match &self.phase {
            Phase::Installing(msg) => {
                ui::panel(g, t, GUTTER, 20, W - 2 * GUTTER, 156, "Installing update");
                g.icon((W - 20) / 2, 46, &ICON20_BOLT, t.accent);
                g.tx_center(&M13, W / 2, 90, msg, t.ink);
                // Animated indeterminate progress bar
                let bx = 24;
                let bw = W - 48;
                let by = 104;
                g.rr(bx, by, bw, 6, 3, t.ground, 255);
                let pill_w = 54;
                let ms = self.started.elapsed().as_millis() as i32;
                let span = (bw - pill_w).max(1);
                let cycle = span * 2;
                let pos = (ms / 9) % cycle;
                let ox = if pos <= span { pos } else { cycle - pos };
                g.rr(bx + ox, by, pill_w, 6, 3, t.accent, 255);
                g.tx_center(&R11, W / 2, 132, "Do not remove the battery", t.warn);
                g.tx_center(&R11, W / 2, 150, "Keep the phone on", t.dim);
                return;
            }
            Phase::Done(msg) => {
                ui::panel(g, t, GUTTER, 30, W - 2 * GUTTER, 120, "Updated");
                g.tx_center(&SB16, W / 2, 82, msg, t.ok);
                g.tx_center(&R11, W / 2, 114, "Press OK to continue", t.dim);
                return;
            }
            Phase::Failed(err, half) => {
                ui::panel(g, t, GUTTER, 20, W - 2 * GUTTER, 160, "Update failed");
                let (head, foot) = if *half {
                    ("Do NOT power off the phone", "Press OK to finish the write")
                } else {
                    ("Nothing was changed", "Try again in Settings > System update")
                };
                g.tx(&M13, 16, 48, head, t.warn);
                for (i, line) in wrap_simple(err, 32).iter().take(5).enumerate() {
                    g.tx(&R11, 16, 72 + i as i32 * 14, line, t.danger);
                }
                g.tx(&R11, 16, 158, foot, t.dim);
                return;
            }
            Phase::Prompt => {}
        }

        let Some(pkg) = &self.pkg else {
            ui::panel(g, t, GUTTER, 10, W - 2 * GUTTER, BODY_H - 18, "WeaverOS");
            g.tx_center(&SB13, W / 2, 46, "Your phone is up to date", t.ok);
            let auto = if cx.prefs.auto_update { "Updates install at night on the charger" } else { "New updates appear here" };
            g.tx_center(&R11, W / 2, 66, auto, t.dim);
            if !self.history.is_empty() {
                g.tx(&M11, 16, 98, "Recent updates", t.dim);
                for (i, h) in self.history.iter().take(5).enumerate() {
                    g.tx_fit(&R11, 16, 116 + i as i32 * 16, h, W - 32, t.ink);
                }
            }
            return;
        };

        // Update ready card
        ui::panel(g, t, GUTTER, 8, W - 2 * GUTTER, BODY_H - 50, "Update ready");
        g.tx_fit(&SB16, 16, 36, &pkg.title, W - 32, t.ink);
        g.tx_fit(&R11, 16, 52, &format!("{}  ·  {}", pkg.kind_label(), pkg.id), W - 32, t.accent);
        g.hline(16, 60, W - 32, t.edge);

        let mut y = 76;
        if pkg.notes.is_empty() {
            g.tx(&R11, 16, y, "• Stability improvements & new features", t.ink);
        } else {
            for note in pkg.notes.iter().take(6) {
                g.tx_fit(&R11, 16, y, &format!("• {note}"), W - 32, t.ink);
                y += 16;
            }
        }

        if let Some(pct) = cx.batt.0 {
            let col = if cx.batt.1 || pct >= 25 { t.ok } else if pct >= MIN_BATT_PCT { t.warn } else { t.danger };
            let chg = if cx.batt.1 { " (charging)" } else { "" };
            g.tx(&R11, 16, BODY_H - 54, &format!("Battery: {pct}%{chg}"), col);
        }

        // Two big tactile choice buttons: Update now | Later
        let bw = (W - 2 * GUTTER - 8) / 2;
        let by = BODY_H - 34;
        let (bg0, fg0) = if self.sel == 0 { (t.accent, t.on_accent) } else { (t.panel, t.ink) };
        let (bg1, fg1) = if self.sel == 1 { (t.accent, t.on_accent) } else { (t.panel, t.ink) };
        ui::button(g, GUTTER, by, bw, 28, 9, bg0, "Update now", fg0);
        if self.sel != 0 {
            g.rr_ring(GUTTER, by, bw, 28, 9, 1.0, t.edge);
        }
        ui::button(g, GUTTER + bw + 8, by, bw, 28, 9, bg1, "Later", fg1);
        if self.sel != 1 {
            g.rr_ring(GUTTER + bw + 8, by, bw, 28, 9, 1.0, t.edge);
        }
    }
}

fn wrap_simple(s: &str, cols: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for w in s.split_whitespace() {
        if !cur.is_empty() && cur.len() + 1 + w.len() > cols {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(w);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_manifest_and_snoozes_by_id() {
        let dir = std::env::temp_dir().join(format!("wtui-ota-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = "id=20261124-v2\ntitle=Browser + YouTube\nnotes=Full browser;YouTube app;4G fixes\napps_stage=/sdcard/.weaveros/ota/pending-wtui-apps\n";
        std::fs::write(pending_path(&dir, true), manifest).unwrap();
        let pkg = pending_unseen(&dir, true).expect("unseen update");
        assert_eq!(pkg.id, "20261124-v2");
        assert_eq!(pkg.notes.len(), 3);
        assert!(!pkg.needs_reboot());

        // Snooze ("Later") hides auto-popup, while load_pending still sees it for Settings
        snooze(&dir, &pkg.id);
        crate::cardq::flush();
        assert!(pending_unseen(&dir, true).is_none());
        assert!(load_pending(&dir, true).is_some());

        // A newer update ID shows the prompt again automatically
        std::fs::write(pending_path(&dir, true), manifest.replace("20261124-v2", "20261125-v3")).unwrap();
        assert_eq!(pending_unseen(&dir, true).unwrap().id, "20261125-v3");

        // An update that was rolled back on this phone is never offered again
        std::fs::write(bad_ids_path(&dir, true), "20261101-old\n20261125-v3\n").unwrap();
        assert!(load_pending(&dir, true).is_none());
        assert!(pending_unseen(&dir, true).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_installer_lines() {
        assert_eq!(step_of("STEP Writing the system"), Some(Step::Progress("Writing the system...".into())));
        assert_eq!(step_of("DONE reboot"), Some(Step::Done("Restarting...".into())));
        assert_eq!(step_of("DONE apps"), Some(Step::Done("Update installed".into())));
        assert_eq!(step_of("FAIL the system image is damaged"), Some(Step::Fail("the system image is damaged".into(), false)));
        assert_eq!(step_of("  [1/20] block 5: erase"), None);
        assert_eq!(step_of(""), None);
    }
}
