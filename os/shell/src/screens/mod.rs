//! Every screen, and the app table the launcher shows.

use alloc::boxed::Box;

use wp_living::palette as P;

use crate::ui::icon;
use crate::Screen;

pub mod agent;
pub mod boot;
pub mod calls;
pub mod clock;
pub mod contacts;
pub mod dialer;
pub mod files;
pub mod fm;
pub mod home;
pub mod incall;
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
    pub accent: [u8; 3],
}

pub const GREEN: [u8; 3] = [120, 210, 140];
pub const RED: [u8; 3] = [235, 96, 96];
pub const PAPER: [u8; 3] = [226, 184, 130];

pub const APPS: [AppInfo; 12] = [
    AppInfo { app: App::Phone, name: "Phone", icon: &icon::PHONE, accent: GREEN },
    AppInfo { app: App::Calls, name: "Calls", icon: &icon::CALLS, accent: P::COLD },
    AppInfo { app: App::Contacts, name: "Contacts", icon: &icon::CONTACTS, accent: P::INK },
    AppInfo { app: App::Messages, name: "Messages", icon: &icon::MESSAGES, accent: P::COLD },
    AppInfo { app: App::Agent, name: "Agent", icon: &icon::AGENT, accent: P::VIOLET },
    AppInfo { app: App::Files, name: "Files", icon: &icon::FILES, accent: P::EMBER },
    AppInfo { app: App::Reader, name: "Reader", icon: &icon::READER, accent: PAPER },
    AppInfo { app: App::Clock, name: "Clock", icon: &icon::CLOCK, accent: P::INK },
    AppInfo { app: App::Battery, name: "Battery", icon: &icon::BATTERY, accent: GREEN },
    AppInfo { app: App::Settings, name: "Settings", icon: &icon::SETTINGS, accent: P::DIM },
    AppInfo { app: App::Radio, name: "Radio", icon: &icon::RADIO, accent: P::COLD },
    AppInfo { app: App::Sim, name: "SIM", icon: &icon::SIM, accent: [214, 186, 92] },
];

pub fn open(app: App) -> Box<dyn Screen> {
    match app {
        App::Phone => Box::new(dialer::Dialer::new()),
        App::Calls => Box::new(calls::Calls::new()),
        App::Contacts => Box::new(contacts::Contacts::new()),
        App::Messages => Box::new(messages::Inbox::new()),
        App::Agent => Box::new(agent::Agent::new()),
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
