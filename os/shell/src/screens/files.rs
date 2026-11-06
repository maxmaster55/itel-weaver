//! File manager: browse folders and dispatch files to a suitable viewer.

use alloc::boxed::Box;
use alloc::string::String;
use alloc::vec::Vec;
use core::fmt::Write;

use wp_living::{palette as P, text, Framebuffer, W};

use crate::platform::{DirEntry, Key, Platform};
use crate::screens::viewer;
use crate::ui::{self, Ctx, List, Row};
use crate::{Nav, Screen, Sys};

pub struct Files {
    path: String,
    entries: Option<Vec<DirEntry>>,
    list: List,
}

fn join(dir: &str, name: &str) -> String {
    let mut s = String::from(dir.trim_end_matches('/'));
    s.push('/');
    s.push_str(name);
    s
}

fn human(n: u32) -> String {
    let mut s = String::new();
    let _ = if n >= 1 << 20 {
        write!(s, "{}.{}M", n >> 20, (n & 0xfffff) * 10 >> 20)
    } else if n >= 1 << 10 {
        write!(s, "{}K", n >> 10)
    } else {
        write!(s, "{}B", n)
    };
    s
}

impl Files {
    pub fn new(path: &str) -> Self {
        Files { path: String::from(path), entries: None, list: List::new(26) }
    }
}

impl Screen for Files {
    fn tick(&mut self, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        if self.entries.is_none() {
            let mut v = p.list_dir(&self.path);
            v.sort_by(|a, b| b.dir.cmp(&a.dir).then(a.name.to_ascii_lowercase().cmp(&b.name.to_ascii_lowercase())));
            self.entries = Some(v);
        }
    }

    fn key(&mut self, k: Key, _sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        let n = self.entries.as_ref().map_or(0, |v| v.len());
        if self.list.key(k, n) {
            return Nav::Stay;
        }
        match k {
            Key::Ok | Key::Right | Key::SoftL => {
                let Some(e) = self.entries.as_ref().and_then(|v| v.get(self.list.sel)).cloned() else {
                    return Nav::Stay;
                };
                let full = join(&self.path, &e.name);
                if e.dir {
                    return Nav::Push(Box::new(Files::new(&full)));
                }
                viewer::open(&full, &e, p)
            }
            Key::Star => {
                let Some(e) = self.entries.as_ref().and_then(|v| v.get(self.list.sel)) else { return Nav::Stay };
                let full = join(&self.path, &e.name);
                let header = p.read_file_prefix(&full, 1024).unwrap_or_default();
                viewer::information(
                    &full,
                    e,
                    crate::file::identify(&e.name, &header),
                    "File details. Back returns to the folder.",
                )
            }
            Key::SoftR | Key::Left | Key::End => Nav::Pop,
            _ => Nav::Stay,
        }
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        ("Open", "", "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        text::draw(fb, 8, ui::BODY_Y + 5, &self.path, P::EMBER);
        fb.rect(8, ui::BODY_Y + 19, W as i32 - 16, 1, ui::SEAM);
        let Some(v) = &self.entries else { return true };
        if v.is_empty() {
            text::centred(fb, W as i32 / 2, 140, "empty, or no storage", P::DIM);
            return false;
        }
        let sizes: Vec<String> = v.iter().map(|e| if e.dir { String::from(">") } else { human(e.size) }).collect();
        let rows: Vec<Row> = v
            .iter()
            .enumerate()
            .map(|(i, e)| Row {
                title: &e.name,
                sub: "",
                accent: if e.dir { P::EMBER } else { P::DIM },
                right: &sizes[i],
            })
            .collect();
        self.list.draw(fb, cx, ui::BODY_Y + 22, ui::BODY_H - 24, &rows)
    }
}
