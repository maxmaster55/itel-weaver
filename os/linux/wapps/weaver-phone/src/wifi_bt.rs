//! Wi-Fi (perm `wifi`) and Bluetooth (perm `bluetooth`). Both are sensitive:
//! the first call returns `ASKING` while the owner is asked.

#[link(wasm_import_module = "loom")]
extern "C" {
    fn dev_wifi_state() -> i32;
    fn dev_wifi_rssi() -> i32;
    fn dev_wifi_info(out: *mut u8, cap: i32) -> i32;
    fn dev_wifi_scan() -> i32;
    fn dev_wifi_results(out: *mut u8, cap: i32) -> i32;
    fn dev_wifi_connect(s: *const u8, sn: i32, p: *const u8, pn: i32) -> i32;
    fn dev_bt_state() -> i32;
    fn dev_bt_scan() -> i32;
    fn dev_bt_results(out: *mut u8, cap: i32) -> i32;
    fn dev_bt_paired(out: *mut u8, cap: i32) -> i32;
}

/// Wi-Fi through the phone's own Wi-Fi service. The owner turns Wi-Fi on
/// and off in Settings; an app can look, scan and ask to join.
pub mod wifi {
    pub const OFF: i32 = 0;
    pub const NOT_CONNECTED: i32 = 1;
    pub const SCANNING: i32 = 2;
    /// associating, checking the password or getting an address
    pub const JOINING: i32 = 3;
    pub const CONNECTED: i32 = 4;

    /// OFF ..= CONNECTED, or a negative error.
    pub fn state() -> i32 {
        unsafe { super::dev_wifi_state() }
    }
    /// Signal of the joined network in dBm (about -30 strong .. -90 weak).
    pub fn rssi() -> i32 {
        unsafe { super::dev_wifi_rssi() }
    }
    /// "ssid\nip\nbssid\nchannel\nrssi\n" into `out`; returns the length.
    pub fn info(out: &mut [u8]) -> i32 {
        unsafe { super::dev_wifi_info(out.as_mut_ptr(), out.len() as i32) }
    }
    /// Start a scan (about 3 s). At most 6 a minute.
    pub fn scan() -> i32 {
        unsafe { super::dev_wifi_scan() }
    }
    /// The last scan, one "rssi\tsecurity\tssid\n" line per network,
    /// strongest first; security is open, wpa2, wpa, wep or other (only
    /// open and wpa2 can be joined). `BUSY` while the scan runs.
    pub fn results(out: &mut [u8]) -> i32 {
        unsafe { super::dev_wifi_results(out.as_mut_ptr(), out.len() as i32) }
    }
    /// Ask to join `ssid` (seen in the last scan). `password` is "" for an
    /// open or an already saved network, else 8..=63 characters. Returns 0
    /// when asked; follow [`state`]. At most 3 a minute.
    pub fn connect(ssid: &str, password: &str) -> i32 {
        unsafe { super::dev_wifi_connect(ssid.as_ptr(), ssid.len() as i32, password.as_ptr(), password.len() as i32) }
    }
}

/// Bluetooth: reserved. Every call returns `NONE` until the phone has a
/// Bluetooth stack; the permission prompt already works.
pub mod bt {
    pub fn state() -> i32 {
        unsafe { super::dev_bt_state() }
    }
    pub fn scan() -> i32 {
        unsafe { super::dev_bt_scan() }
    }
    pub fn results(out: &mut [u8]) -> i32 {
        unsafe { super::dev_bt_results(out.as_mut_ptr(), out.len() as i32) }
    }
    pub fn paired(out: &mut [u8]) -> i32 {
        unsafe { super::dev_bt_paired(out.as_mut_ptr(), out.len() as i32) }
    }
}
