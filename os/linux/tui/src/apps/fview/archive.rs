//! zip, tar and tar.gz: list the entries, open a small one (up to 2 MB, a
//! text, image or anything else the viewers take) straight from the archive.

use super::sniff::human;
use crate::app::{Cx, Nav, Screen};
use crate::apps::arrow;
use crate::gfx::{assets::*, Canvas, W};
use crate::input::{Ev, Key};
use crate::ui::{self, List, BODY_H, ROW};
use flate2::read::{DeflateDecoder, GzDecoder};
use std::fs::File;
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Biggest entry opened in memory.
pub const ENTRY_MAX: u64 = 2 << 20;
const MAX_ENTRIES: usize = 5000;
/// Stop listing a tar.gz after this many decompressed bytes.
const GZ_SCAN_MAX: u64 = 64 << 20;

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub dir: bool,
    /// zip: local header offset
    pub at: u64,
    pub csize: u64,
    pub method: u16,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Fmt {
    Zip,
    Tar,
    TarGz,
}

fn le16(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}
fn le32(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

pub fn zip_list(path: &Path) -> Result<Vec<Entry>, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let len = f.metadata().map_err(|e| e.to_string())?.len();
    let tail = len.min(66 * 1024);
    f.seek(SeekFrom::Start(len - tail)).map_err(|e| e.to_string())?;
    let mut b = vec![0u8; tail as usize];
    f.read_exact(&mut b).map_err(|e| e.to_string())?;
    let eocd = (0..b.len().saturating_sub(21)).rev().find(|&i| b[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]).ok_or("not a zip (no end record)")?;
    let n = le16(&b, eocd + 10) as usize;
    let cd_size = le32(&b, eocd + 12) as u64;
    let cd_off = le32(&b, eocd + 16) as u64;
    if cd_size > 8 << 20 || cd_off + cd_size > len {
        return Err("zip directory is damaged or too big".into());
    }
    f.seek(SeekFrom::Start(cd_off)).map_err(|e| e.to_string())?;
    let mut cd = vec![0u8; cd_size as usize];
    f.read_exact(&mut cd).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    let mut i = 0;
    while i + 46 <= cd.len() && out.len() < n.min(MAX_ENTRIES) {
        if cd[i..i + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let (nl, el, cl) = (le16(&cd, i + 28) as usize, le16(&cd, i + 30) as usize, le16(&cd, i + 32) as usize);
        let name = String::from_utf8_lossy(&cd[i + 46..(i + 46 + nl).min(cd.len())]).into_owned();
        out.push(Entry { dir: name.ends_with('/'), name, size: le32(&cd, i + 24) as u64, csize: le32(&cd, i + 20) as u64, at: le32(&cd, i + 42) as u64, method: le16(&cd, i + 10) });
        i += 46 + nl + el + cl;
    }
    Ok(out)
}

pub fn zip_read(path: &Path, e: &Entry) -> Result<Vec<u8>, String> {
    if e.size > ENTRY_MAX {
        return Err(format!("{} is too big to open here", human(e.size)));
    }
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(e.at)).map_err(|e| e.to_string())?;
    let mut h = [0u8; 30];
    f.read_exact(&mut h).map_err(|e| e.to_string())?;
    if h[..4] != [0x50, 0x4b, 0x03, 0x04] {
        return Err("bad entry header".into());
    }
    let skip = le16(&h, 26) as u64 + le16(&h, 28) as u64;
    f.seek(SeekFrom::Current(skip as i64)).map_err(|e| e.to_string())?;
    let src = BufReader::new(f).take(e.csize);
    let mut out = Vec::new();
    match e.method {
        0 => {
            src.take(ENTRY_MAX).read_to_end(&mut out).map_err(|e| e.to_string())?;
        }
        8 => {
            DeflateDecoder::new(src).take(ENTRY_MAX).read_to_end(&mut out).map_err(|e| e.to_string())?;
        }
        m => return Err(format!("compression method {m} is not supported")),
    }
    Ok(out)
}

// ---------------------------------------------------------------- tar

enum Rd {
    Plain(BufReader<File>),
    Gz(GzDecoder<BufReader<File>>, u64),
}

impl Rd {
    fn open(path: &Path, gz: bool) -> Result<Rd, String> {
        let f = BufReader::new(File::open(path).map_err(|e| e.to_string())?);
        Ok(if gz { Rd::Gz(GzDecoder::new(f), 0) } else { Rd::Plain(f) })
    }
    fn read_exact(&mut self, b: &mut [u8]) -> std::io::Result<()> {
        match self {
            Rd::Plain(r) => r.read_exact(b),
            Rd::Gz(r, n) => {
                *n += b.len() as u64;
                r.read_exact(b)
            }
        }
    }
    fn skip(&mut self, n: u64) -> std::io::Result<()> {
        match self {
            Rd::Plain(r) => r.seek_relative(n as i64),
            Rd::Gz(r, c) => {
                *c += n;
                std::io::copy(&mut r.by_ref().take(n), &mut std::io::sink()).map(|_| ())
            }
        }
    }
    fn scanned(&self) -> u64 {
        match self {
            Rd::Gz(_, n) => *n,
            _ => 0,
        }
    }
}

fn octal(b: &[u8]) -> u64 {
    let s: String = b.iter().take_while(|&&c| c != 0).map(|&c| c as char).collect();
    u64::from_str_radix(s.trim(), 8).unwrap_or(0)
}
fn cstr(b: &[u8]) -> String {
    String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into_owned()
}

/// Walk the headers. `want` = Some(i): read entry i's data into the result.
fn tar_walk(path: &Path, gz: bool, want: Option<usize>) -> Result<(Vec<Entry>, Vec<u8>, bool), String> {
    let mut rd = Rd::open(path, gz)?;
    let mut out: Vec<Entry> = Vec::new();
    let mut data = Vec::new();
    let mut long: Option<String> = None;
    let mut truncated = false;
    loop {
        let mut h = [0u8; 512];
        if rd.read_exact(&mut h).is_err() || h.iter().all(|&c| c == 0) {
            break;
        }
        let size = octal(&h[124..136]);
        let typ = h[156];
        let pad = (512 - size % 512) % 512;
        if typ == b'L' && size <= 4096 {
            let mut b = vec![0u8; size as usize];
            rd.read_exact(&mut b).map_err(|e| e.to_string())?;
            rd.skip(pad).map_err(|e| e.to_string())?;
            long = Some(cstr(&b));
            continue;
        }
        let mut name = long.take().unwrap_or_else(|| {
            let n = cstr(&h[0..100]);
            if &h[257..262] == b"ustar" && h[345] != 0 {
                format!("{}/{}", cstr(&h[345..500]), n)
            } else {
                n
            }
        });
        let dir = typ == b'5' || name.ends_with('/');
        if dir && !name.ends_with('/') {
            name.push('/');
        }
        let is_file = matches!(typ, 0 | b'0' | b'5');
        let idx = out.len();
        if is_file || dir {
            out.push(Entry { name, size, dir, at: 0, csize: size, method: 0 });
        }
        if want == Some(idx) && is_file && !dir {
            if size > ENTRY_MAX {
                return Err(format!("{} is too big to open here", human(size)));
            }
            data = vec![0u8; size as usize];
            rd.read_exact(&mut data).map_err(|e| e.to_string())?;
            rd.skip(pad).map_err(|e| e.to_string())?;
            return Ok((out, data, false));
        }
        rd.skip(size + pad).map_err(|e| e.to_string())?;
        if out.len() >= MAX_ENTRIES || rd.scanned() > GZ_SCAN_MAX {
            truncated = true;
            break;
        }
    }
    Ok((out, data, truncated))
}

pub struct ArchiveView {
    name: String,
    path: PathBuf,
    fmt: Fmt,
    entries: Vec<Entry>,
    list: List,
    err: Option<String>,
    loading: Option<std::sync::mpsc::Receiver<Result<(Vec<Entry>, bool), String>>>,
    extracting: Option<(String, std::sync::mpsc::Receiver<Result<Vec<u8>, String>>)>,
    truncated: bool,
    size: u64,
}

impl ArchiveView {
    pub fn new(path: PathBuf, fmt: Fmt) -> Self {
        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let size = std::fs::metadata(&path).map_or(0, |m| m.len());
        let p = path.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        // Walk/decompress archive index off the UI thread so large .tar.gz files never trip HANG_MS.
        let _ = std::thread::Builder::new().name("arch-list".into()).stack_size(512 * 1024).spawn(move || {
            let r = match fmt {
                Fmt::Zip => zip_list(&p).map(|e| (e, false)),
                Fmt::Tar => tar_walk(&p, false, None).map(|(e, _, t)| (e, t)),
                Fmt::TarGz => tar_walk(&p, true, None).map(|(e, _, t)| (e, t)),
            };
            let _ = tx.send(r);
        });
        ArchiveView { name, path, fmt, entries: Vec::new(), list: List::new(), err: None, loading: Some(rx), extracting: None, truncated: false, size }
    }
    fn start_read(&mut self, i: usize, name: String) {
        let e = self.entries[i].clone();
        let path = self.path.clone();
        let fmt = self.fmt;
        let (tx, rx) = std::sync::mpsc::channel();
        let _ = std::thread::Builder::new().name("arch-read".into()).stack_size(512 * 1024).spawn(move || {
            let r = match fmt {
                Fmt::Zip => zip_read(&path, &e),
                Fmt::Tar => tar_walk(&path, false, Some(i)).map(|r| r.1),
                Fmt::TarGz => tar_walk(&path, true, Some(i)).map(|r| r.1),
            };
            let _ = tx.send(r);
        });
        self.extracting = Some((name, rx));
    }
}

impl Screen for ArchiveView {
    fn title(&self) -> String {
        self.name.clone()
    }
    fn keys(&self, _cx: &Cx) -> (String, String, String) {
        if self.loading.is_some() || self.extracting.is_some() {
            return (String::new(), "Wait".into(), "Back".into());
        }
        (String::new(), if self.entries.is_empty() { String::new() } else { "Open".into() }, "Back".into())
    }
    fn tick(&mut self, cx: &mut Cx) -> Nav {
        if let Some(rx) = &self.loading {
            if let Ok(r) = rx.try_recv() {
                match r {
                    Ok((e, t)) => {
                        self.entries = e;
                        self.truncated = t;
                        self.list.n = self.entries.len();
                        self.list.set(self.list.sel);
                    }
                    Err(e) => self.err = Some(e),
                }
                self.loading = None;
            }
        }
        let got = self.extracting.as_ref().and_then(|(_, rx)| rx.try_recv().ok());
        if let Some(res) = got {
            let Some((name, _)) = self.extracting.take() else { return Nav::Stay };
            match res {
                Ok(b) => return super::open_bytes(&name, b, cx),
                Err(e) => cx.say(e),
            }
        }
        Nav::Stay
    }
    fn key(&mut self, e: Ev, _cx: &mut Cx) -> Nav {
        if let Ev::Press(Key::SoftR) = e {
            return Nav::Pop;
        }
        if self.loading.is_some() || self.extracting.is_some() {
            return Nav::Stay;
        }
        if let Some(k) = arrow(e) {
            self.list.key(k);
            return Nav::Stay;
        }
        match e {
            Ev::Press(Key::Ok) => {
                let Some(en) = self.entries.get(self.list.sel) else { return Nav::Stay };
                if en.dir {
                    return Nav::Stay;
                }
                let name = en.name.rsplit('/').next().unwrap_or(&en.name).to_string();
                self.start_read(self.list.sel, name);
                Nav::Stay
            }
            _ => Nav::Stay,
        }
    }
    fn advance(&mut self, dt: f64) -> bool {
        self.list.advance(dt)
    }
    fn draw(&mut self, g: &mut Canvas, cx: &Cx) {
        let t = &cx.t;
        let fmt = match self.fmt {
            Fmt::Zip => "zip",
            Fmt::Tar => "tar",
            Fmt::TarGz => "tar.gz",
        };
        ui::panel(g, t, 2, 6, W - 4, BODY_H - 8, &format!("{fmt} {} items, {}{}", self.entries.len(), human(self.size), if self.truncated { "+" } else { "" }));
        if self.loading.is_some() {
            g.text(12, 22, "opening archive...", t.dim);
            return;
        }
        if let Some((name, _)) = &self.extracting {
            g.text_fit(12, 22, &format!("extracting {name}..."), 35, t.accent);
            return;
        }
        if let Some(e) = &self.err {
            g.text_fit(12, 22, e, 35, t.danger);
            return;
        }
        if self.entries.is_empty() {
            g.text(12, 22, "empty archive", t.dim);
            return;
        }
        let ents = &self.entries;
        self.list.draw(g, t, 4, 12, W - 10, BODY_H - 20, ROW, |g, i, y, sel| {
            let e = &ents[i];
            g.icon(7, y + 1, if e.dir { &ICON_FOLDER } else { &ICON_FILE }, if e.dir { t.accent } else if sel { t.ink } else { t.dim });
            g.text_fit(26, y + 3, e.name.trim_end_matches('/'), 24, t.ink);
            if !e.dir {
                g.text_right(W - 12, y + 3, &human(e.size), t.dim);
            }
        });
    }
}
