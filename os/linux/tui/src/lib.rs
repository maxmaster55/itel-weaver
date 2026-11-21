//! wtui: the WeaverOS phone interface for Linux (itel IT9220), as a library
//! shared by two programs (docs/design-rune-drawer-claude.md, section 1):
//!
//! - `wtui` (src/bin/wtui.rs), the small resident core: frame loop, LCD,
//!   keypad, modem, calls, the screen stack; it starts card apps through
//!   `launcher` and shows them through `launcher::RemoteScreen`.
//! - `wtui-apps <app>` (src/bin/wtui-apps.rs, cargo feature `apps`): one app
//!   per process, run by `apphost` against a `Cx` whose modem is a proxy
//!   over `ipc`.
//!
//! Modules only the app side may use are `#[cfg(feature = "apps")]`, so the
//! core, built with `--no-default-features`, fails to compile if it reaches
//! into one.

pub mod app;
pub mod conf;
pub mod cardq;
#[cfg(feature = "apps")]
pub mod adpcm;
pub mod arabic;
pub mod smspdu;
pub mod sort;
pub mod notif;
pub mod prefs;
#[cfg(feature = "apps")]
pub mod devlink;
#[cfg(feature = "apps")]
pub mod devsvc;
#[cfg(feature = "apps")]
pub mod devrun;
pub mod usbbanner;
pub mod audio;
pub mod pcm;
#[cfg(feature = "apps")]
pub mod pcmdec;
#[cfg(feature = "apps")]
pub mod media;
pub mod headset;
pub mod sound;
pub mod speech;
pub mod apps;
pub mod gfx;
pub mod mascot;
#[cfg(feature = "apps")]
pub mod wasm;
#[cfg(feature = "apps")]
pub mod devapi;
pub mod devreq;
pub mod input;
pub mod ipc;
pub mod launcher;
#[cfg(feature = "apps")]
pub mod apphost;
pub mod modem;
pub mod motion;
pub mod incall;
#[cfg(feature = "apps")]
pub mod net;
pub mod t9;
pub mod theme;
pub mod ui;
pub mod rtc;
pub mod rune;
pub mod wifi;

/// The local time formatted by strftime(3).
pub fn clock_str(f: &str) -> String {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    let mut b = [0u8; 64];
    let c = std::ffi::CString::new(f).unwrap();
    let n = unsafe { libc::strftime(b.as_mut_ptr() as _, b.len(), c.as_ptr(), &tm) };
    String::from_utf8_lossy(&b[..n]).into_owned()
}
/// (hour, minute, second) of the local time.
pub fn local_hm() -> (u8, u8, u8) {
    let t = unsafe { libc::time(std::ptr::null_mut()) };
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut tm) };
    (tm.tm_hour as u8, tm.tm_min as u8, tm.tm_sec as u8)
}
