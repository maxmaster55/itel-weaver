//! File actions: images, media, contact cards and information/hex views.

use super::reader::Reader;
use crate::file::{self, FileKind};
use crate::platform::{Contact, DirEntry, Key, MediaInfo, Picture, Platform};
use crate::ui::{self, Ctx, List, Row};
use crate::{Nav, Screen, Sys};
use alloc::{boxed::Box, format, string::String, vec::Vec};
use wp_living::{palette as P, text, Framebuffer, W};

pub fn open(path: &str, entry: &DirEntry, p: &mut dyn Platform) -> Nav {
    if entry.name.ends_with(".radio") || entry.name.ends_with(".fm") {
        return Nav::Push(Box::new(crate::screens::fm::FmRadio::new()));
    }
    let Some(header) = p.read_file_prefix(path, 1024) else {
        return information(path, entry, FileKind::Binary, "Could not read this file.");
    };
    let kind = file::identify(&entry.name, &header);
    let result: Result<Box<dyn Screen>, &'static str> = match kind {
        FileKind::Image => {
            p.load_image(path).map(|picture| Box::new(ImageView::new(&entry.name, picture)) as Box<dyn Screen>)
        }
        FileKind::Audio | FileKind::Video => Ok(Box::new(Player::new(path, &entry.name, kind == FileKind::Video))),
        FileKind::Pdf => p.pdf_text(path).map(|t| Box::new(Reader::new(&entry.name, t.as_bytes())) as Box<dyn Screen>),
        FileKind::Document => {
            p.document_text(path).map(|t| Box::new(Reader::new(&entry.name, t.as_bytes())) as Box<dyn Screen>)
        }
        FileKind::Text | FileKind::Html | FileKind::Contact | FileKind::Calendar => p
            .read_file_prefix(path, file::TEXT_LIMIT)
            .ok_or("Could not read this file.")
            .and_then(|b| file::decode_text(&b).ok_or("This file is not readable text."))
            .map(|mut t| {
                if kind == FileKind::Contact {
                    let cards = file::contacts(&t);
                    if !cards.is_empty() {
                        return Box::new(ContactCards::new(cards)) as Box<dyn Screen>;
                    }
                }
                if kind == FileKind::Html {
                    t = file::html_text(&t);
                }
                if kind == FileKind::Calendar {
                    t = file::calendar_text(&t);
                }
                if entry.size as usize > file::TEXT_LIMIT {
                    t = format!("Preview: first {} KiB of this file.\n\n{t}", file::TEXT_LIMIT / 1024);
                }
                Box::new(Reader::new(&entry.name, t.as_bytes())) as Box<dyn Screen>
            }),
        FileKind::Zip | FileKind::Tar => {
            if entry.size as usize > file::ARCHIVE_LIMIT {
                Err("Archive is too large for the 4 MiB listing limit.")
            } else {
                p.read_file_prefix(path, file::ARCHIVE_LIMIT)
                    .ok_or("Could not read this archive.")
                    .and_then(|b| file::archive_listing(&b, kind == FileKind::Zip))
                    .map(|t| Box::new(Reader::new(&entry.name, t.as_bytes())) as Box<dyn Screen>)
            }
        }
        _ => Err("No viewer for this format in this build. You can inspect its bytes or try it as text."),
    };
    match result {
        Ok(s) => Nav::Push(s),
        Err(why) => information(path, entry, kind, why),
    }
}

pub fn information(path: &str, entry: &DirEntry, kind: FileKind, why: &str) -> Nav {
    Nav::Push(Box::new(FileInfo {
        path: String::from(path),
        name: entry.name.clone(),
        reader: Reader::new("File information", file::info(&entry.name, entry.size, kind, why).as_bytes()),
    }))
}

struct FileInfo {
    path: String,
    name: String,
    reader: Reader,
}
impl Screen for FileInfo {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, now: u32) -> Nav {
        if k == Key::Ok || k == Key::SoftL {
            let limit = if k == Key::Ok { 4096 } else { file::TEXT_LIMIT };
            let Some(b) = p.read_file_prefix(&self.path, limit) else {
                sys.say("Could not read this file.");
                return Nav::Stay;
            };
            let t = if k == Key::Ok {
                format!("Hex preview: first {} bytes\n\n{}", b.len(), file::hex_preview(&b))
            } else {
                match file::decode_text(&b) {
                    Some(t) => t,
                    None => {
                        sys.say("This file contains binary data.");
                        return Nav::Stay;
                    }
                }
            };
            return Nav::Push(Box::new(Reader::new(&self.name, t.as_bytes())));
        }
        self.reader.key(k, sys, p, now)
    }
    fn softkeys(&self) -> (&str, &str, &str) {
        ("Text", "Hex", "Back")
    }
    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, sys: &Sys) -> bool {
        self.reader.draw(fb, cx, sys)
    }
}

struct ContactCards {
    cards: Vec<Contact>,
    list: List,
}
impl ContactCards {
    fn new(cards: Vec<Contact>) -> Self {
        Self { cards, list: List::new(34) }
    }
}
impl Screen for ContactCards {
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if self.list.key(k, self.cards.len()) {
            return Nav::Stay;
        }
        match k {
            Key::SoftL | Key::Ok => {
                let c = &self.cards[self.list.sel];
                if p.contacts().iter().any(|old| old.name == c.name && old.number == c.number) {
                    sys.say("Already in Contacts.");
                } else if p.save_contact(c) {
                    sys.say("Added to Contacts.");
                } else {
                    sys.say("Contact storage is not available in this build.");
                }
            }
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn softkeys(&self) -> (&str, &str, &str) {
        ("Import", "", "Back")
    }
    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Contact cards", P::COLD);
        let rows: Vec<Row> =
            self.cards.iter().map(|c| Row { title: &c.name, sub: &c.number, right: "", accent: P::COLD }).collect();
        self.list.draw(fb, cx, ui::BODY_Y + 30, ui::BODY_H - 34, &rows)
    }
}

struct ImageView {
    name: String,
    picture: Picture,
    zoom: u32,
    x: i32,
    y: i32,
}
impl ImageView {
    fn new(name: &str, picture: Picture) -> Self {
        Self { name: String::from(name), picture, zoom: 1, x: 0, y: 0 }
    }
}
impl Screen for ImageView {
    fn key(&mut self, k: Key, _sys: &mut Sys, _p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::Digit(2) | Key::SoftL => self.zoom = (self.zoom * 2).min(8),
            Key::Digit(8) => self.zoom = (self.zoom / 2).max(1),
            Key::Ok => {
                self.zoom = 1;
                self.x = 0;
                self.y = 0;
            }
            Key::Left => self.x -= 24,
            Key::Right => self.x += 24,
            Key::Up => self.y -= 24,
            Key::Down => self.y += 24,
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }
    fn softkeys(&self) -> (&str, &str, &str) {
        ("Zoom +", "Fit", "Back")
    }
    fn draw(&mut self, fb: &mut Framebuffer, _cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, &self.name, P::DIM);
        let p = &self.picture;
        if p.width == 0 || p.height == 0 {
            return false;
        }
        let fit = (240 * 1024 / p.width).min(224 * 1024 / p.height).max(1);
        let scale = fit * self.zoom;
        let (w, h) = (p.width * scale / 1024, p.height * scale / 1024);
        let (max_x, max_y) = ((w as i32 - 240).max(0) / 2, (h as i32 - 224).max(0) / 2);
        self.x = self.x.clamp(-max_x, max_x);
        self.y = self.y.clamp(-max_y, max_y);
        let (left, top) = ((240 - w as i32) / 2 - self.x, 50 + (224 - h as i32) / 2 - self.y);
        for y in 50..274i32 {
            for x in 0..W as i32 {
                let (sx, sy) = ((x - left) * 1024 / scale as i32, (y - top) * 1024 / scale as i32);
                if x >= left && y >= top && sx >= 0 && sy >= 0 && sx < p.width as i32 && sy < p.height as i32 {
                    if let Some(&v) = p.pixels.get(sy as usize * p.width as usize + sx as usize) {
                        fb.set565(x, y, v);
                    }
                }
            }
        }
        text::small(|| {
            text::draw(fb, 8, 283, &format!("{}x{}  {}x  2/8 zoom, arrows pan", p.width, p.height, self.zoom), P::DIM)
        });
        false
    }
}

struct Player {
    path: String,
    name: String,
    video: bool,
    opened: bool,
    info: Option<MediaInfo>,
    error: Option<&'static str>,
    picture: Option<Picture>,
    paused: bool,
    position: u32,
    ended: bool,
}
impl Player {
    fn new(path: &str, name: &str, video: bool) -> Self {
        Self {
            path: String::from(path),
            name: String::from(name),
            video,
            opened: false,
            info: None,
            error: None,
            picture: None,
            paused: true,
            position: 0,
            ended: false,
        }
    }
}
impl Screen for Player {
    fn keeps_awake(&self) -> bool {
        self.info.is_some() && !self.paused && !self.ended
    }
    fn tick(&mut self, sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if self.opened && self.info.is_some() && !p.media_state().active {
            // A system navigation (for example Call from a paused player)
            // closed the platform stream. Reopen paused when returning.
            self.opened = false;
            self.info = None;
        }
        if !self.opened {
            self.opened = true;
            match p.open_media(&self.path, self.video) {
                Ok(info) => {
                    self.info = Some(info);
                    p.media_volume(if sys.prefs.silent { 0 } else { sys.prefs.media_volume });
                }
                Err(e) => self.error = Some(e),
            }
        }
        if self.info.is_some() {
            let state = p.media_state();
            self.position = state.position_ms;
            self.paused = state.paused;
            self.ended = state.ended;
            if let Some(picture) = p.media_frame() {
                self.picture = Some(picture);
            }
        }
    }
    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        match k {
            Key::SoftR | Key::End => return Nav::Pop,
            Key::Ok | Key::SoftL if self.info.is_some() => {
                if self.ended && !p.seek_media(0) {
                    sys.say("Could not restart this file.");
                    return Nav::Stay;
                }
                p.pause_media(if self.ended { false } else { !self.paused });
            }
            Key::Left | Key::Right if self.info.is_some() => {
                let to = if k == Key::Left {
                    self.position.saturating_sub(5000)
                } else {
                    self.position.saturating_add(5000)
                };
                if !p.seek_media(to) {
                    sys.say("Could not seek in this file.");
                }
            }
            Key::Up | Key::Down if self.info.is_some() => {
                let v = sys.prefs.media_volume;
                sys.prefs.media_volume = if k == Key::Up { (v + 1).min(7) } else { v.saturating_sub(1) };
                sys.changed();
                p.media_volume(if sys.prefs.silent { 0 } else { sys.prefs.media_volume });
            }
            _ => {}
        }
        Nav::Stay
    }
    fn softkeys(&self) -> (&str, &str, &str) {
        (
            "",
            if self.info.is_none() {
                ""
            } else if self.ended {
                "Replay"
            } else if self.paused {
                "Play"
            } else {
                "Pause"
            },
            "Back",
        )
    }
    fn draw(&mut self, fb: &mut Framebuffer, _cx: &Ctx, sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, &self.name, P::DIM);
        if let Some(error) = self.error {
            text::wrap(Some(fb), 12, 90, ((W as i32 - 24) / text::adv()) as usize, error, 0, 8, P::INK);
            return false;
        }
        if let Some(picture) = self.picture.as_ref().filter(|p| p.width > 0) {
            let x0 = (240 - picture.width as i32) / 2;
            let y0 = 46 + (200 - picture.height as i32) / 2;
            for (y, row) in picture.pixels.chunks(picture.width as usize).enumerate() {
                for (x, &pixel) in row.iter().enumerate() {
                    fb.set565(x0 + x as i32, y0 + y as i32, pixel);
                }
            }
        } else {
            text::centred(fb, 120, 132, if self.video { "VIDEO" } else { "MUSIC" }, P::COLD);
            text::centred(
                fb,
                120,
                160,
                if self.ended {
                    "Finished"
                } else if self.paused {
                    "Press OK to play"
                } else {
                    "Playing"
                },
                P::INK,
            );
        }
        let duration = self.info.map_or(0, |i| i.duration_ms);
        let stamp = |t: u32| format!("{}:{:02}", t / 60000, t / 1000 % 60);
        text::draw(fb, 12, 250, &format!("{} / {}", stamp(self.position), stamp(duration)), P::INK);
        fb.rect(12, 273, 216, 3, ui::SEAM);
        fb.rect(12, 273, (216u64 * self.position.min(duration) as u64 / duration.max(1) as u64) as i32, 3, P::COLD);
        text::small(|| {
            text::draw(
                fb,
                12,
                285,
                &format!(
                    "L/R seek  U/D volume {}/7{}",
                    sys.prefs.media_volume,
                    if sys.prefs.silent { " muted" } else { "" }
                ),
                P::DIM,
            )
        });
        !self.paused && !self.ended
    }
}
