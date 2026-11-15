//! Arabic for apps. Every text call (`text`, `px_text`, `px_text_w`)
//! already shapes Arabic and puts mixed lines in visual order; these add
//! the keypad language of the shared text field and two layout helpers.
//! No permission: they only touch the app's own field and strings.
//!
//! - `dev_text_lang(mode) -> mode`: the field's keypad, 0 Latin (abc),
//!   1 Arabic, -1 only asks; returns the mode now (0 abc, 1 ABC, 2 Arabic,
//!   as `text_i32(3)`).
//! - `dev_text_rtl(ptr, len) -> 0/1`: the text reads right to left (its
//!   first strong letter is Arabic): align it to the right.
//! - `dev_text_fit(ptr, len, size, max_w, out, cap) -> bytes`: the text cut
//!   with "…" to `max_w` (480 space) at its logical end, for one-line labels.

use super::ERR;
use crate::wasm::{read_str, text_w, write_bytes, HostState};
use wasmi::{Caller, Linker};

pub fn link(l: &mut Linker<HostState>) -> Result<(), String> {
    macro_rules! def {
        ($n:literal, $f:expr) => {
            l.func_wrap("loom", $n, $f).map_err(|e| format!("link {}: {e}", $n))?;
        };
    }
    def!("dev_text_lang", |mut c: Caller<HostState>, mode: i32| -> i32 {
        let t = &mut c.data_mut().text;
        match mode {
            0 => t.arabic = false,
            1 => t.arabic = true,
            _ => {}
        }
        t.mode()
    });
    def!("dev_text_rtl", |mut c: Caller<HostState>, p: i32, n: i32| -> i32 {
        let Some(s) = read_str(&mut c, p, n) else { return ERR };
        i32::from(crate::gfx::rtl(&s))
    });
    def!("dev_text_fit", |mut c: Caller<HostState>, p: i32, n: i32, size: i32, max_w: i32, out: i32, cap: i32| -> i32 {
        let Some(s) = read_str(&mut c, p, n) else { return ERR };
        let r = if text_w(&s, size) <= max_w {
            s
        } else {
            let f = if size >= 2 { &crate::gfx::assets::SB16 } else { &crate::gfx::assets::R11 };
            crate::gfx::fit(f, &s, max_w / 2)
        };
        write_bytes(&mut c, out, cap, r.as_bytes())
    });
    Ok(())
}
