//! Run the real shell on the desktop with a fake phone, play a key script,
//! and write what the panel would show.
//!
//!   cargo run -p wp-sim --release -- [script] [out-dir]
//!
//! A script is whitespace-separated steps: a key name (`ok up down left
//! right l r call end star hash 0-9`), `wait:MS`, `snap:NAME` (PNG), or
//! `charge:on|off`, `battery:N`. The GIF records every frame at 30 fps.

mod gif;
mod png;

use std::path::{Path, PathBuf};

use wp_living::Framebuffer;
use wp_shell::{
    epoch_min, Battery, CallEntry, CallKind, Contact, DirEntry, Key, Platform, Shell, UsbMode, WallTime,
};

struct SimPhone {
    t_ms: u32,
    battery: Battery,
    usb: UsbMode,
    contacts: Vec<Contact>,
    root: PathBuf,
}

impl SimPhone {
    fn wall_at(&self) -> WallTime {
        // 2026-11-06 (Friday is 4 with Monday = 0) 21:47:30 + elapsed.
        let s = 21 * 3600 + 47 * 60 + 30 + self.t_ms / 1000;
        WallTime {
            year: 2026,
            month: 11,
            day: 6,
            weekday: 4,
            hour: (s / 3600 % 24) as u8,
            minute: (s / 60 % 60) as u8,
            second: (s % 60) as u8,
        }
    }
}

impl Platform for SimPhone {
    fn wall(&self) -> WallTime {
        self.wall_at()
    }
    fn battery(&self) -> Battery {
        self.battery
    }
    fn signal(&self) -> Option<u8> {
        Some(3)
    }
    fn operator(&self) -> Option<String> {
        Some("Sim".into())
    }
    fn usb_mode(&self) -> UsbMode {
        self.usb
    }
    fn set_usb_mode(&mut self, m: UsbMode) -> bool {
        self.usb = m;
        true
    }
    fn set_brightness(&mut self, _pct: u8) {}
    fn dial(&mut self, number: &str) -> bool {
        eprintln!("sim: dial {number}");
        true
    }
    fn send_sms(&mut self, number: &str, text: &str) -> bool {
        eprintln!("sim: sms {number}: {text}");
        true
    }
    fn call_log(&self) -> Vec<CallEntry> {
        let now = epoch_min(&self.wall_at());
        vec![
            CallEntry { number: "+201029914996".into(), kind: CallKind::Outgoing, when_min: now - 3, secs: 125 },
            CallEntry { number: "+201000000001".into(), kind: CallKind::Missed, when_min: now - 50, secs: 0 },
            CallEntry { number: "+201000000002".into(), kind: CallKind::Incoming, when_min: now - 300, secs: 3920 },
            CallEntry { number: "+201029914996".into(), kind: CallKind::Incoming, when_min: now - 2000, secs: 42 },
        ]
    }
    fn contacts(&self) -> Vec<Contact> {
        self.contacts.clone()
    }
    fn save_contact(&mut self, c: &Contact) -> bool {
        self.contacts.push(c.clone());
        true
    }
    fn list_dir(&self, path: &str) -> Vec<DirEntry> {
        let p = self.root.join(path.trim_start_matches('/'));
        let Ok(rd) = std::fs::read_dir(p) else { return Vec::new() };
        rd.flatten()
            .map(|e| {
                let md = e.metadata().ok();
                DirEntry {
                    name: e.file_name().to_string_lossy().into_owned(),
                    dir: md.as_ref().is_some_and(|m| m.is_dir()),
                    size: md.map_or(0, |m| m.len() as u32),
                }
            })
            .collect()
    }
    fn read_file(&self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(self.root.join(path.trim_start_matches('/'))).ok()
    }
    fn log(&mut self, msg: &str) {
        eprintln!("shell: {msg}");
    }
}

fn key_of(s: &str) -> Option<Key> {
    Some(match s {
        "ok" => Key::Ok,
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "l" => Key::SoftL,
        "r" => Key::SoftR,
        "call" => Key::Call,
        "end" => Key::End,
        "star" => Key::Star,
        "hash" => Key::Hash,
        d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => Key::Digit(d.as_bytes()[0] - b'0'),
        _ => return None,
    })
}

const DEFAULT: &str = "wait:3600 snap:home ok wait:700 snap:apps right wait:200 right wait:600 snap:apps-focus \
    ok wait:800 snap:contacts down wait:300 ok wait:700 snap:contact r wait:500 r wait:600 \
    2 wait:900 snap:calls r wait:600 \
    7 wait:800 ok wait:900 snap:reader right wait:700 snap:reader-page r wait:400 r wait:600 \
    5 wait:800 4 wait:150 4 wait:1100 3 wait:1100 l wait:900 snap:agent r r r wait:600 \
    down down wait:600 ok wait:800 snap:usb down down wait:300 ok wait:800 snap:usb-confirm r wait:500 r wait:500 \
    end wait:900 charge:on battery:64 wait:2500 snap:charging";

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let script = args.get(1).cloned().unwrap_or_else(|| DEFAULT.to_string());
    let out = PathBuf::from(args.get(2).cloned().unwrap_or_else(|| "target/sim".into()));
    std::fs::create_dir_all(&out).unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("sdcard");

    let mut phone = SimPhone {
        t_ms: 0,
        battery: Battery { pct: Some(82), charging: false },
        usb: UsbMode::Charge,
        contacts: vec![
            Contact { name: "Youssef".into(), number: "+201029914996".into() },
            Contact { name: "Agent relay".into(), number: "+201000000009".into() },
            Contact { name: "Mona".into(), number: "+201000000001".into() },
            Contact { name: "Karim".into(), number: "+201000000002".into() },
        ],
        root,
    };
    let mut shell = Shell::new();
    let mut fb = Framebuffer::new();
    let mut g = gif::Gif::new(wp_living::W as u16, wp_living::H as u16);
    let frame_ms = 33u32;
    let (mut frames, mut lcd_updates, mut busy) = (0u32, 0u32, 0u32);

    let mut run = |phone: &mut SimPhone, shell: &mut Shell, fb: &mut Framebuffer, g: &mut gif::Gif, ms: u32| {
        let end = phone.t_ms + ms;
        while phone.t_ms < end {
            let f = shell.frame(phone.t_ms, fb, phone);
            frames += 1;
            if f.changed {
                lcd_updates += 1;
            }
            if f.animating {
                busy += 1;
            }
            g.frame(&fb.px, 3);
            phone.t_ms += frame_ms;
        }
    };

    for step in script.split_whitespace() {
        if let Some(ms) = step.strip_prefix("wait:") {
            run(&mut phone, &mut shell, &mut fb, &mut g, ms.parse().unwrap());
        } else if let Some(name) = step.strip_prefix("snap:") {
            let p = out.join(format!("{name}.png"));
            png::write(&p, &fb.px, wp_living::W, wp_living::H);
        } else if let Some(v) = step.strip_prefix("charge:") {
            phone.battery.charging = v == "on";
        } else if let Some(v) = step.strip_prefix("battery:") {
            phone.battery.pct = Some(v.parse().unwrap());
        } else if let Some(k) = key_of(step) {
            let now = phone.t_ms;
            shell.key(k, &mut phone, now);
            run(&mut phone, &mut shell, &mut fb, &mut g, frame_ms);
        } else {
            eprintln!("unknown step {step}");
        }
    }
    let gif_path = out.join("session.gif");
    std::fs::write(&gif_path, g.finish()).unwrap();
    println!(
        "{} frames, {} LCD updates ({}%), animating {}% -> {}",
        frames,
        lcd_updates,
        lcd_updates * 100 / frames.max(1),
        busy * 100 / frames.max(1),
        gif_path.display()
    );
}
