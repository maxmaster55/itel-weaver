//! wtui-apps: the card apps of WeaverOS, one per process.
//!
//!   wtui-apps <app-id>
//!
//! Started by the core (`wtui`, launcher.rs) with the ipc socket on fd 3 and
//! the shared frame buffer on fd 4 (docs/design-rune-drawer-claude.md 1.4);
//! not useful from a shell. The ids are in `apps::card`.

use wtui::apps::card;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let id = args.get(1).map(String::as_str).unwrap_or("");
    let Some(root) = card::make(id) else {
        let ids: Vec<&str> = card::ALL.iter().map(|a| a.id).collect();
        eprintln!("wtui-apps: no app {id:?} (apps: {})", ids.join(" "));
        std::process::exit(2);
    };
    std::process::exit(wtui::apphost::run(root));
}
