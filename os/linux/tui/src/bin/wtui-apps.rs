//! wtui-apps: the card apps of WeaverOS, one per process.
//!
//!   wtui-apps <app-id> [arg]
//!   wtui-apps devlink KEYS          (a service of the core, devlink.rs)
//!   wtui-apps wasm --index [DATA]   (the wasm app index, apps/wasmidx.rs)
//!   wtui-apps play FILE.wav|.mp3 [VOL 0..8]
//!
//! Started by the core (`wtui`, launcher.rs) with the ipc socket on fd 3 and
//! the shared frame buffer on fd 4 (docs/design-rune-drawer-claude.md 1.4);
//! not useful from a shell. The ids are in `apps::card`.
//!
//! `play` plays one file and exits (scripts, hardware tests); the device must
//! be free (the core closes it 2 s after its last sound).

use wtui::apps::card;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let id = args.get(1).map(String::as_str).unwrap_or("");
    let arg = args.get(2).map(String::as_str).unwrap_or("");
    // the card's tools on PATH for what apps start (Terminal, /shell)
    wtui::devrun::tools_env();
    if id == "play" {
        std::process::exit(play(&args[2..]));
    }
    if id == "wasm" && arg == "--index" {
        std::process::exit(wtui::apps::wapps::index_cli(args.get(3).map(String::as_str)));
    }
    if id == "devlink" {
        std::process::exit(wtui::devlink::service(arg));
    }
    if card::info(id).is_none() {
        let ids: Vec<&str> = card::ALL.iter().map(|a| a.id).collect();
        eprintln!("wtui-apps: no app {id:?} (apps: {}, devlink, play)", ids.join(" "));
        std::process::exit(2);
    }
    std::process::exit(wtui::apphost::run(id, arg));
}

/// `play FILE [VOL]`
fn play(args: &[String]) -> i32 {
    use std::sync::atomic::Ordering;
    let Some(f) = args.first() else {
        eprintln!("wtui-apps play FILE [VOL]");
        return 2;
    };
    let p = std::path::Path::new(f);
    let src = match wtui::pcm::open(p, f.to_ascii_lowercase().ends_with(".mp3")) {
        Ok((src, _)) => src,
        Err(e) => {
            eprintln!("wtui-apps play: {e}");
            return 1;
        }
    };
    let st = wtui::pcm::StreamState::new();
    if let Some(v) = args.get(1).and_then(|v| v.parse().ok()) {
        st.vol.store(v, Ordering::Relaxed);
    }
    let snd = wtui::audio::Player::new(std::path::Path::new("/dev/snd/pcmC0D0p"));
    if !snd.stream(src, st.clone()) {
        eprintln!("wtui-apps play: no sound device");
        return 1;
    }
    while !st.done.load(Ordering::Relaxed) {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    std::thread::sleep(std::time::Duration::from_millis(300));
    0
}
