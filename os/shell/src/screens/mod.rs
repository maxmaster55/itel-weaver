//! Every screen, and the app table the launcher shows.

use alloc::boxed::Box;

use wp_living::palette as P;

use crate::ui::icon;
use crate::Screen;

pub mod agent;
pub mod apps;
pub mod boot;
pub mod calls;
pub mod clock;
pub mod contacts;
pub mod dialer;
pub mod files;
pub mod fm;
pub mod home;
pub mod incall;
pub mod internet;
pub mod launcher;
pub mod lock;
pub mod messages;
pub mod reader;
pub mod settings;
pub mod simpin;
pub mod stk;
pub mod viewer;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum App {
    Phone,
    Calls,
    Contacts,
    Messages,
    Agent,
    Apps,
    Files,
    Reader,
    Clock,
    Battery,
    Settings,
    Usb,
    Sim,
    Radio,
}

pub struct AppInfo {
    pub app: App,
    pub name: &'static str,
    pub icon: &'static [u8; 7],
    /// The app's light, looked up at draw time (it follows the theme).
    pub accent: fn() -> [u8; 3],
}

/// SIM-card gold, so carrier screens never look like ours.
pub const SIM_GOLD: [u8; 3] = [214, 186, 92];

fn ink() -> [u8; 3] {
    P::INK
}
fn dim() -> [u8; 3] {
    P::DIM
}
fn sim_gold() -> [u8; 3] {
    SIM_GOLD
}

pub const APPS: [AppInfo; 12] = [
    AppInfo { app: App::Phone, name: "Phone", icon: &icon::PHONE, accent: P::ok },
    AppInfo { app: App::Calls, name: "Calls", icon: &icon::CALLS, accent: P::accent },
    AppInfo { app: App::Contacts, name: "Contacts", icon: &icon::CONTACTS, accent: ink },
    AppInfo { app: App::Messages, name: "Messages", icon: &icon::MESSAGES, accent: P::accent },
    AppInfo { app: App::Agent, name: "Agent", icon: &icon::AGENT, accent: P::agent },
    AppInfo { app: App::Files, name: "Files", icon: &icon::FILES, accent: P::accent_hot },
    AppInfo { app: App::Reader, name: "Reader", icon: &icon::READER, accent: P::accent_hot },
    AppInfo { app: App::Clock, name: "Clock", icon: &icon::CLOCK, accent: ink },
    AppInfo { app: App::Apps, name: "Apps", icon: &icon::APPS, accent: P::accent_hot },
    AppInfo { app: App::Settings, name: "Settings", icon: &icon::SETTINGS, accent: dim },
    AppInfo { app: App::Radio, name: "Radio", icon: &icon::RADIO, accent: P::accent },
    AppInfo { app: App::Sim, name: "SIM", icon: &icon::SIM, accent: sim_gold },
];

pub fn open(app: App) -> Box<dyn Screen> {
    match app {
        App::Phone => Box::new(dialer::Dialer::new()),
        App::Calls => Box::new(calls::Calls::new()),
        App::Contacts => Box::new(contacts::Contacts::new()),
        App::Messages => Box::new(messages::Inbox::new()),
        App::Agent => Box::new(agent::Agent::new()),
        App::Apps => Box::new(apps::AppList::new()),
        App::Files => Box::new(files::Files::new("/")),
        App::Reader => Box::new(files::Files::new("/books")),
        App::Clock => Box::new(clock::ClockApp::new()),
        App::Battery => Box::new(settings::BatteryScreen::new()),
        App::Settings => Box::new(settings::Settings::new()),
        App::Usb => Box::new(settings::UsbScreen::new()),
        App::Sim => Box::new(stk::Stk::new(0)),
        App::Radio => Box::new(fm::FmRadio::new()),
    }
}
