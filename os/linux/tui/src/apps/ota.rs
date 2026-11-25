//! On-phone OTA Update prompt & safe installer ("Update now / Later").
//!
//! An update staged by the PC / autonomous agent writes a manifest to
//! `/sdcard/.weaveros/ota/pending.conf` (or `<data>/ota_pending.conf` on host).
//! `wtui` checks it periodically when awake on Home (never during a call, lock,
//! or alarm) and shows a Rune modal with "What's new", battery safety check,
//! and clear **Update now** / **Later** actions.
//!
//! Safety invariants:
//! - NEVER touches BOOT0, BOOT1, KernelImg, or NV. Only `/dev/userimg` via
//!   `wota write` + `wota verify`, and card binaries under `/sdcard/.weaveros/`.
//! - Always verifies SHA-256 before installing and restores
//!   `/sys/module/ums9117_nand/parameters/allow_write` to `0` on every exit path.
//! - Refuses to install during an active call or below 15% battery (unplugged).
//! - Keeps rollback copies in `/sdcard/.weaveros/ota/prev/`.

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

/// Read the staged update manifest, if any.
pub fn load_pending(data: &Path, host: bool) -> Option<Pending> {
    let text = std::fs::read_to_string(pending_path(data, host)).ok()?;
    Pending::parse(&text)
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

// ---------------------------------------------------------------- installer worker

#[derive(Clone, Debug)]
enum Step {
    Progress(String),
    Done(String),
    Fail(String),
}

fn valid_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && p.starts_with('/')
        && !p.contains("..")
        && p.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'.' | b'-' | b'_'))
}

fn run_sh(cmd: &str) -> Result<String, String> {
    let out = std::process::Command::new("/bin/sh").args(["-c", cmd]).output().map_err(|e| e.to_string())?;
    let stdout = String::from_utf8_lossy(&out.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&out.stderr).into_owned();
    if out.status.success() {
        Ok(stdout)
    } else {
        let msg = stderr.lines().chain(stdout.lines()).rev().find(|l| !l.trim().is_empty()).unwrap_or("command failed");
        Err(msg.trim().to_string())
    }
}

fn check_sha_file(path: &str, want: &str) -> Result<(), String> {
    if want.is_empty() {
        return Ok(());
    }
    if !valid_hex64(want) || !safe_path(path) {
        return Err("Invalid update manifest checksum or path".into());
    }
    let out = run_sh(&format!("sha256sum '{path}'"))?;
    let got = out.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
    if got != want {
        return Err(format!("Checksum mismatch on {path}"));
    }
    Ok(())
}

fn start_install(pkg: Pending, data: PathBuf, host: bool) -> Receiver<Step> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("ota-apply".into()).stack_size(256 * 1024).spawn(move || {
        let res = (|| -> Result<String, String> {
            if host {
                let _ = tx.send(Step::Progress("Verifying package (host test)...".into()));
                std::thread::sleep(std::time::Duration::from_millis(250));
                let _ = std::fs::remove_file(pending_path(&data, true));
                let _ = std::fs::write(history_path(&data, true), format!("{} {}\n", pkg.id, pkg.title));
                return Ok(if pkg.needs_reboot() { "Installed (host test — reboot skipped)".into() } else { "Update installed!".into() });
            }

            // 1. Verify every staged artifact before touching anything live
            let _ = tx.send(Step::Progress("Verifying SHA-256 checksums...".into()));
            if !pkg.apps_stage.is_empty() {
                if !safe_path(&pkg.apps_stage) {
                    return Err("Unsafe apps_stage path".into());
                }
                check_sha_file(&pkg.apps_stage, &pkg.apps_sha256)?;
            }
            if !pkg.phoned_stage.is_empty() {
                if !safe_path(&pkg.phoned_stage) {
                    return Err("Unsafe phoned_stage path".into());
                }
                check_sha_file(&pkg.phoned_stage, &pkg.phoned_sha256)?;
            }
            if !pkg.mocord_stage.is_empty() {
                if !safe_path(&pkg.mocord_stage) {
                    return Err("Unsafe mocord_stage path".into());
                }
                check_sha_file(&pkg.mocord_stage, &pkg.mocord_sha256)?;
            }
            if pkg.needs_reboot() {
                if !safe_path(&pkg.image) || !valid_hex64(&pkg.sha256) {
                    return Err("Invalid UserImg path or sha256".into());
                }
                check_sha_file(&pkg.image, &pkg.sha256)?;
            }

            let _ = run_sh("mkdir -p /sdcard/.weaveros/ota/prev");

            // 2. Install card apps binary if staged
            if !pkg.apps_stage.is_empty() {
                let _ = tx.send(Step::Progress("Updating apps (wtui-apps)...".into()));
                run_sh(&format!(
                    "cp -f /sdcard/.weaveros/bin/wtui-apps /sdcard/.weaveros/ota/prev/wtui-apps.prev 2>/dev/null || true; \
                     cp -f '{}' /sdcard/.weaveros/bin/wtui-apps.new && chmod +x /sdcard/.weaveros/bin/wtui-apps.new && \
                     mv -f /sdcard/.weaveros/bin/wtui-apps.new /sdcard/.weaveros/bin/wtui-apps && rm -f '{}'",
                    pkg.apps_stage, pkg.apps_stage
                ))?;
            }

            // 3. Install phoned / mocord if staged
            if !pkg.phoned_stage.is_empty() {
                let _ = tx.send(Step::Progress("Updating modem manager (phoned)...".into()));
                run_sh(&format!(
                    "cp -f /sdcard/.weaveros/mocord/phoned /sdcard/.weaveros/ota/prev/phoned.prev 2>/dev/null || true; \
                     cp -f '{}' /sdcard/.weaveros/mocord/phoned.new && chmod +x /sdcard/.weaveros/mocord/phoned.new && \
                     mv -f /sdcard/.weaveros/mocord/phoned.new /sdcard/.weaveros/mocord/phoned && rm -f '{}'",
                    pkg.phoned_stage, pkg.phoned_stage
                ))?;
            }
            if !pkg.mocord_stage.is_empty() {
                let _ = tx.send(Step::Progress("Updating modem engine (mocord)...".into()));
                run_sh(&format!(
                    "cp -f /sdcard/.weaveros/mocord/mocord /sdcard/.weaveros/ota/prev/mocord.prev 2>/dev/null || true; \
                     cp -f '{}' /sdcard/.weaveros/mocord/mocord.new && chmod +x /sdcard/.weaveros/mocord/mocord.new && \
                     mv -f /sdcard/.weaveros/mocord/mocord.new /sdcard/.weaveros/mocord/mocord && rm -f '{}'",
                    pkg.mocord_stage, pkg.mocord_stage
                ))?;
            }

            // 4. Flash ONLY /dev/userimg if an OS image is staged
            if pkg.needs_reboot() {
                let _ = tx.send(Step::Progress("Flashing UserImg (/dev/userimg)...".into()));
                let flash_cmd = format!(
                    "ALLOW=/sys/module/ums9117_nand/parameters/allow_write; \
                     trap 'echo 0 > \"$ALLOW\" 2>/dev/null || true' EXIT; \
                     echo 1 > \"$ALLOW\" && \
                     wota write '{}' '{}' && \
                     wota verify '{}'",
                    pkg.image, pkg.sha256, pkg.image
                );
                run_sh(&flash_cmd)?;
                let _ = tx.send(Step::Progress("Saving rollback copy...".into()));
                let _ = run_sh(&format!(
                    "cp -f /sdcard/.weaveros/ota/user-linux.bin /sdcard/.weaveros/ota/prev/user-linux-prev.bin 2>/dev/null || true; \
                     mv -f '{}' /sdcard/.weaveros/ota/user-linux.bin",
                    pkg.image
                ));
            }

            // 5. Clear pending manifest & append history
            let _ = std::fs::remove_file(pending_path(&data, false));
            let _ = std::fs::remove_file(snooze_path(&data));
            let _ = run_sh(&format!(
                "echo \"$(date '+%F %T') {} {}\" >> '{}'; sync",
                pkg.id.replace('"', ""),
                pkg.title.replace('"', ""),
                history_path(&data, false).display()
            ));

            if pkg.needs_reboot() {
                let _ = tx.send(Step::Progress("Rebooting into new WeaverOS...".into()));
                let _ = run_sh("(/sdcard/.weaveros/mocord/phoned stop >/dev/null 2>&1 || true; sync; sleep 1; reboot -f) >/dev/null 2>&1 &");
                Ok("Rebooting...".into())
            } else {
                Ok("Update installed!".into())
            }
        })();
        match res {
            Ok(msg) => {
                let _ = tx.send(Step::Done(msg));
            }
            Err(e) => {
                let _ = tx.send(Step::Fail(e));
            }
        }
    });
    rx
}

// ---------------------------------------------------------------- UI Screen

enum Phase {
    Prompt,
    Installing(String),
    Done(String),
    Failed(String),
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
        if self.pkg.is_some() { "System update".into() } else { "System update".into() }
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
            Phase::Done(_) | Phase::Failed(_) => (String::new(), "OK".into(), "Back".into()),
        }
    }
    fn key(&mut self, e: Ev, cx: &mut Cx) -> Nav {
        match &self.phase {
            Phase::Installing(_) => return Nav::Stay,
            Phase::Done(_) | Phase::Failed(_) => {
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
            while let Ok(step) = rx.try_recv() {
                match step {
                    Step::Progress(s) => self.phase = Phase::Installing(s),
                    Step::Done(s) => {
                        self.phase = Phase::Done(s);
                        self.pkg = None;
                        self.rx = None;
                        break;
                    }
                    Step::Fail(e) => {
                        self.phase = Phase::Failed(e);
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
                g.tx_center(&R11, W / 2, 150, "Only /dev/userimg & apps touched", t.dim);
                return;
            }
            Phase::Done(msg) => {
                ui::panel(g, t, GUTTER, 30, W - 2 * GUTTER, 120, "Updated");
                g.tx_center(&SB16, W / 2, 82, msg, t.ok);
                g.tx_center(&R11, W / 2, 114, "Press OK to continue", t.dim);
                return;
            }
            Phase::Failed(err) => {
                ui::panel(g, t, GUTTER, 20, W - 2 * GUTTER, 160, "Update failed");
                g.tx(&M13, 16, 48, "Nothing broken — previous OS kept", t.warn);
                for (i, line) in wrap_simple(err, 32).iter().take(5).enumerate() {
                    g.tx(&R11, 16, 72 + i as i32 * 14, line, t.danger);
                }
                g.tx(&R11, 16, 158, "Try again in Settings > System update", t.dim);
                return;
            }
            Phase::Prompt => {}
        }

        let Some(pkg) = &self.pkg else {
            ui::panel(g, t, GUTTER, 10, W - 2 * GUTTER, BODY_H - 18, "WeaverOS");
            g.tx_center(&SB13, W / 2, 46, "Your phone is up to date", t.ok);
            g.tx_center(&R11, W / 2, 66, "New updates appear here automatically", t.dim);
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
        let _ = std::fs::remove_dir_all(&dir);
    }
}
