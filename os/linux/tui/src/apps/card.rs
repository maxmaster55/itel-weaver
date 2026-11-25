//! Card apps: the apps that run in their own `wtui-apps <id> [arg]` process
//! (launcher.rs, apphost.rs). The core knows them by `AppInfo` only; their
//! code is behind the `apps` feature, so the core build cannot reach it.
//! To move an app here, see the checklist in docs/design-rune-drawer-claude.md
//! (phase 1, as built).

use crate::gfx::assets::*;
use crate::launcher::AppInfo;

macro_rules! card {
    ($($c:ident $id:literal $name:literal $icon:ident;)*) => {
        $(pub static $c: AppInfo = AppInfo { id: $id, name: $name, icon: &$icon, multi: false };)*
        /// Every card app (wtui-apps prints this list for an unknown id).
        pub static ALL: &[&AppInfo] = &[$(&$c,)* &WASM];
    };
}

card! {
    CALC "calc" "Calculator" ICON_CALC;
    CALENDAR "calendar" "Calendar" ICON_CALENDAR;
    NOTES "notes" "Notes" ICON_NOTES;
    UNITS "units" "Converter" ICON_RULER;
    WEATHER "weather" "Weather" ICON_SUN;
    WORLDCLOCK "worldclock" "World clock" ICON_WORLD;
    GAMES "games" "Games" ICON_GAME;
    TORCH "torch" "Torch" ICON_TORCH;
    CLOCK "clock" "Clock" ICON_ALARM;
    READER "reader" "Reader" ICON_BOOK;
    SETTINGS "settings" "Settings" ICON_SETTINGS;
    SIMTOOLS "simtools" "SIM tools" ICON_SIMCARD;
    NETWORK "network" "Network" ICON_SIGNAL;
    MUSIC "music" "Music" ICON_MUSIC;
    AUDIOBOOKS "audiobooks" "Audiobooks" ICON_HEADPHONES;
    RADIO "radio" "FM radio" ICON_RADIO;
    RECORDER "recorder" "Recorder" ICON_MIC;
    FILES "files" "Files" ICON_FOLDER;
    BROWSER "browser" "Browser" ICON_GLOBE;
    YOUTUBE "youtube" "YouTube" ICON_PLAY;
    AGENT "agent" "Agent" ICON_AGENT;
    TERMINAL "terminal" "Terminal" ICON_TERMINAL;
    CLAUDE "claude" "Claude" ICON_SPARKLES;
    WAPPS "wapps" "Apps" ICON_APPS;
}

/// One wasm app (`wtui-apps wasm FILE`): a process per file.
pub static WASM: AppInfo = AppInfo { id: "wasm", name: "App", icon: &ICON_APPS, multi: true };

/// The card app with this id.
pub fn info(id: &str) -> Option<&'static AppInfo> {
    ALL.iter().copied().find(|a| a.id == id)
}

/// Work a card app still has with its screen closed (ipc `Background`):
/// the label the core shows, and for a player whether it is playing.
#[derive(Clone, Debug, PartialEq)]
pub struct Bg {
    pub label: String,
    pub playing: Option<bool>,
}

/// A card app's background work, polled by apphost every turn (and twice a
/// second while it has some): Some while there is work, which keeps the
/// process alive without its screen. It may post notifications (`cx.notifs`)
/// when the work ends. `shown`: the app is on screen.
#[cfg(feature = "apps")]
pub type Background = fn(&mut crate::app::Cx, shown: bool) -> Option<Bg>;

/// The root screen of card app `id` with its argument (wtui-apps' argv),
/// and its background work if it has any. None for an unknown id, or an
/// argument it cannot open (said with `cx.say`).
#[cfg(feature = "apps")]
pub fn make(id: &str, arg: &str, cx: &mut crate::app::Cx) -> Option<(Box<dyn crate::app::Screen>, Option<Background>)> {
    use super::*;
    Some(match id {
        // `wtui-apps wasm FILE`: one wasm app (devlink, Files)
        "wasm" => match wapps::open_file(std::path::Path::new(arg), cx) {
            Ok(s) => (s, None),
            Err(e) => {
                cx.say(e);
                return None;
            }
        },
        "wapps" => (Box::new(wapps::Wapps::new()), None),
        "calc" => (Box::new(calc::Calc::new()), None),
        "calendar" => (Box::new(calendar::Calendar::new()), None),
        "notes" => (Box::new(notes::Notes::new()), None),
        "units" => (Box::new(units::Units::new()), None),
        "weather" => (Box::new(weather::Weather::new()), None),
        "worldclock" => (Box::new(worldclock::WorldClock::new()), None),
        "games" => (Box::new(games::Games::new()), None),
        "torch" => (Box::new(torch::Torch::new()), None),
        "clock" => (Box::new(clock::Clock::new()), None),
        "reader" => (Box::new(reader::Reader::new()), None),
        "settings" => (Box::new(settings::main_page()), None),
        "simtools" => (Box::new(simtools::SimTools::new()), None),
        "network" => (Box::new(data::Data::new()), None),
        "music" => (Box::new(music::Music::new()), Some(crate::media::background)),
        "audiobooks" => (Box::new(audiobooks::Library::new()), Some(crate::media::background)),
        "radio" => (Box::new(radio::Radio::new()), Some(radio::background)),
        "recorder" => (Box::new(recorder::Recorder::new()), None),
        // Files plays songs in place (fview): the same work as Music
        "files" => (Box::new(files::Files::new()), Some(crate::media::background)),
        "browser" => (Box::new(browser::Browser::with_url((!arg.is_empty()).then(|| arg.to_string()))), None),
        "youtube" => (Box::new(youtube::YouTube::new(arg)), Some(youtube::background)),
        "agent" => (Box::new(agent::Agent::new()), Some(agent::background)),
        "terminal" => (Box::new(term::Term::new()), Some(agent::terminal)),
        // `wtui-apps claude <conversation id>`: that chat (from a notification)
        "claude" if !arg.is_empty() => (Box::new(claude::chat::screen(arg)), Some(claude::background)),
        "claude" => (Box::new(claude::screen()), Some(claude::background)),
        _ => return None,
    })
}
