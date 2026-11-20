//! Card apps: the apps that run in their own `wtui-apps <id>` process
//! (launcher.rs, apphost.rs). The core knows them by `AppInfo` only; their
//! code is behind the `apps` feature, so the core build cannot reach it.
//! To move an app here, see the checklist in docs/design-rune-drawer-claude.md
//! (phase 1, as built).

use crate::launcher::AppInfo;
use crate::gfx::assets::*;

pub static CALC: AppInfo = AppInfo { id: "calc", name: "Calculator", icon: &ICON_CALC };

/// Every card app (wtui-apps prints this list for an unknown id).
pub static ALL: &[&AppInfo] = &[&CALC];

/// The root screen of card app `id` (wtui-apps' argv[1]).
#[cfg(feature = "apps")]
pub fn make(id: &str) -> Option<Box<dyn crate::app::Screen>> {
    Some(match id {
        "calc" => Box::new(super::calc::Calc::new()),
        _ => return None,
    })
}
