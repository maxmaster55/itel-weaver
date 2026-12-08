//! Bluetooth (perm `bluetooth`, the owner is asked): reserved. Every call
//! returns `NONE` until the phone has a Bluetooth stack; the permission
//! prompt already works.

#[link(wasm_import_module = "loom")]
extern "C" {
    fn dev_bt_state() -> i32;
    fn dev_bt_scan() -> i32;
    fn dev_bt_results(out: *mut u8, cap: i32) -> i32;
    fn dev_bt_paired(out: *mut u8, cap: i32) -> i32;
}

pub fn state() -> i32 {
    unsafe { dev_bt_state() }
}
pub fn scan() -> i32 {
    unsafe { dev_bt_scan() }
}
pub fn results(out: &mut [u8]) -> i32 {
    unsafe { dev_bt_results(out.as_mut_ptr(), out.len() as i32) }
}
pub fn paired(out: &mut [u8]) -> i32 {
    unsafe { dev_bt_paired(out.as_mut_ptr(), out.len() as i32) }
}
