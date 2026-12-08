//! Wi-Fi and Bluetooth for wasm apps (module "loom"), on top of wcnd
//! (crate::wifi, docs/connectivity.md). Both permissions, "wifi" and "bluetooth", are
//! sensitive: the owner answers a prompt once per app.
//!
//! dev_wifi_state() -> 0 off, 1 not connected, 2 scanning, 3 joining
//!   (association, key exchange, DHCP), 4 connected
//! dev_wifi_rssi() -> dBm of the joined network (NONE when not connected)
//! dev_wifi_info(out, cap) -> bytes: "ssid\nip\nbssid\nchannel\nrssi\n"
//! dev_wifi_scan() -> 0 started (results a few seconds later), BUSY, NONE
//! dev_wifi_results(out, cap) -> bytes: "rssi\tsec\tssid\n" per network,
//!   strongest first (sec: open wpa2 wpa wep other); BUSY while scanning
//! dev_wifi_connect(ssid, n, pass, m) -> 0 asked wcnd to join (watch
//!   dev_wifi_state), ERR with no such network / bad password length,
//!   LIMIT more than 3 a minute. An empty password joins an open or a
//!   saved network. The password is never stored, only the key.
//! dev_bt_state() -> NONE: no Bluetooth stack yet (docs/connectivity.md section 6)
//! dev_bt_scan(), dev_bt_results(out, cap), dev_bt_paired(out, cap) -> NONE

use super::{code, rate_ok, write_str, BUSY, ERR, LIMIT, NONE};
use crate::wasm::{read_str, HostState};
use crate::wifi;
use std::time::Duration;
use wasmi::{Caller, Linker};

fn ready(c: &mut Caller<HostState>, perm: &str) -> Result<(), i32> {
    let d = &mut c.data_mut().dev;
    d.gate(perm)?;
    if d.host {
        return Err(NONE);
    }
    Ok(())
}

pub fn state_code(s: &wifi::Status) -> i32 {
    if !s.running {
        return 0;
    }
    match s.state.as_str() {
        "connected" => 4,
        "connecting" | "handshake" | "dhcp" => 3,
        "scanning" => 2,
        _ => 1,
    }
}

pub fn link(l: &mut Linker<HostState>) -> Result<(), String> {
    macro_rules! def {
        ($n:literal, $f:expr) => {
            l.func_wrap("loom", $n, $f).map_err(|e| format!("link {}: {e}", $n))?;
        };
    }
    def!("dev_wifi_state", |mut c: Caller<HostState>| -> i32 {
        code(ready(&mut c, "wifi").map(|_| state_code(&wifi::bar_status())))
    });
    def!("dev_wifi_rssi", |mut c: Caller<HostState>| -> i32 {
        code(ready(&mut c, "wifi").map(|_| {
            let s = wifi::bar_status();
            if s.connected() { s.rssi } else { NONE }
        }))
    });
    def!("dev_wifi_info", |mut c: Caller<HostState>, out: i32, cap: i32| -> i32 {
        if let Err(e) = ready(&mut c, "wifi") {
            return e;
        }
        let s = wifi::bar_status();
        if !s.running {
            return NONE;
        }
        let t = format!("{}\n{}\n{}\n{}\n{}\n", s.ssid, s.ip, s.bssid, s.channel, s.rssi);
        write_str(&mut c, out, cap, &t)
    });
    def!("dev_wifi_scan", |mut c: Caller<HostState>| -> i32 {
        if let Err(e) = ready(&mut c, "wifi") {
            return e;
        }
        if !wifi::bar_status().running {
            return NONE;
        }
        let app = c.data().dev.app_id.clone();
        if !rate_ok(&format!("{app}/wifiscan"), 6, Duration::from_secs(60), Duration::from_secs(4)) {
            return LIMIT;
        }
        std::thread::spawn(wifi::scan);
        0
    });
    def!("dev_wifi_results", |mut c: Caller<HostState>, out: i32, cap: i32| -> i32 {
        if let Err(e) = ready(&mut c, "wifi") {
            return e;
        }
        match wifi::request("results", 400) {
            Ok(t) => {
                if t.starts_with("done 0") {
                    return BUSY;
                }
                let mut s = String::new();
                for l in t.lines() {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    if f.len() >= 6 && f[0] == "bss" {
                        let name = String::from_utf8_lossy(&wifi::unhex(f[5])).replace(['\n', '\t'], " ");
                        let line = format!("{}\t{}\t{}\n", f[3], f[4], name);
                        if !s.contains(&format!("\t{name}\n")) {
                            s.push_str(&line);
                        }
                    }
                }
                write_str(&mut c, out, cap, &s)
            }
            Err(_) => NONE,
        }
    });
    def!("dev_wifi_connect", |mut c: Caller<HostState>, sp: i32, sn: i32, pp: i32, pn: i32| -> i32 {
        if let Err(e) = ready(&mut c, "wifi") {
            return e;
        }
        let Some(ssid) = read_str(&mut c, sp, sn) else { return ERR };
        let pass = if pn > 0 { read_str(&mut c, pp, pn) } else { Some(String::new()) };
        let Some(pass) = pass else { return ERR };
        if ssid.is_empty() || ssid.len() > 32 || !(pass.is_empty() || (8..=63).contains(&pass.len())) {
            return ERR;
        }
        let app = c.data().dev.app_id.clone();
        if !rate_ok(&format!("{app}/wifijoin"), 3, Duration::from_secs(60), Duration::from_secs(5)) {
            return LIMIT;
        }
        if !wifi::bar_status().running {
            return NONE;
        }
        std::thread::spawn(move || wifi::connect(&ssid, if pass.is_empty() { None } else { Some(&pass) }));
        0
    });
    // Bluetooth: permission checked so apps can ask early; no stack yet
    def!("dev_bt_state", |mut c: Caller<HostState>| -> i32 { code(ready(&mut c, "bluetooth").map(|_| NONE)) });
    def!("dev_bt_scan", |mut c: Caller<HostState>| -> i32 { code(ready(&mut c, "bluetooth").map(|_| NONE)) });
    def!("dev_bt_results", |mut c: Caller<HostState>, _o: i32, _n: i32| -> i32 { code(ready(&mut c, "bluetooth").map(|_| NONE)) });
    def!("dev_bt_paired", |mut c: Caller<HostState>, _o: i32, _n: i32| -> i32 { code(ready(&mut c, "bluetooth").map(|_| NONE)) });
    Ok(())
}
