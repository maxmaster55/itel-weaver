//! Viewers for what Files opens: text, tables, JSON, images, sound, vCards,
//! archives, apps, and a hex view for the rest. `open` sniffs the file's
//! first bytes (not only its name) and picks.

pub mod archive;
pub mod audio_view;
pub mod hex;
pub mod image;
pub mod sniff;
pub mod text;
pub mod vcf;

use crate::app::{Cx, Nav};
use sniff::{sniff, Kind};
use std::io::Read;
use std::path::Path;
use text::Src;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Force {
    Text,
    Hex,
}

pub fn head(path: &Path, n: usize) -> Vec<u8> {
    let mut b = Vec::new();
    if let Ok(f) = std::fs::File::open(path) {
        let _ = f.take(n as u64).read_to_end(&mut b);
    }
    b
}

pub fn kind_of(path: &Path) -> Kind {
    let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    sniff(&name, &head(path, 4096))
}

pub fn open(path: &Path, cx: &mut Cx, force: Option<Force>) -> Nav {
    let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let h = head(path, 4096);
    let size = std::fs::metadata(path).map_or(0, |m| m.len());
    let kind = sniff(&name, &h);
    let src = || Src::File(path.to_path_buf());
    match force {
        Some(Force::Text) => return Nav::Push(Box::new(text::TextView::new(&name, src(), false, false))),
        Some(Force::Hex) => return Nav::Push(Box::new(hex::Hex::new(&name, src(), kind))),
        None => {}
    }
    match kind {
        Kind::Text => Nav::Push(Box::new(text::TextView::new(&name, src(), false, false))),
        Kind::Csv => Nav::Push(Box::new(text::TextView::new(&name, src(), true, false))),
        Kind::Json => Nav::Push(Box::new(text::TextView::new(&name, src(), false, true))),
        Kind::Vcf if size <= 1 << 20 => {
            let t = String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned();
            Nav::Push(Box::new(vcf::VcfView::new(&name, &t)))
        }
        Kind::Vcf => Nav::Push(Box::new(text::TextView::new(&name, src(), false, false))),
        Kind::Png | Kind::Jpeg | Kind::Gif | Kind::Bmp => Nav::Push(Box::new(image::ImageView::new(&name, kind, size, Some(path.to_path_buf()), None))),
        Kind::Wav => Nav::Push(Box::new(audio_view::AudioView::new(path.to_path_buf(), false, cx))),
        Kind::Mp3 => Nav::Push(Box::new(audio_view::AudioView::new(path.to_path_buf(), true, cx))),
        Kind::Zip => Nav::Push(Box::new(archive::ArchiveView::new(path.to_path_buf(), archive::Fmt::Zip))),
        Kind::Tar => Nav::Push(Box::new(archive::ArchiveView::new(path.to_path_buf(), archive::Fmt::Tar))),
        Kind::Gzip => open_gzip(path, &name, cx),
        Kind::Wasm => match super::wapps::open_file(path, cx) {
            Ok(s) => Nav::Push(s),
            Err(e) => {
                cx.say(format!("App: {e}"));
                Nav::Push(Box::new(hex::Hex::new(&name, src(), kind)))
            }
        },
        Kind::Ogg | Kind::Flac => {
            cx.say(format!("{}: no decoder yet (WAV and MP3 play)", kind.label()));
            Nav::Push(Box::new(hex::Hex::new(&name, src(), kind)))
        }
        _ => Nav::Push(Box::new(hex::Hex::new(&name, src(), kind))),
    }
}

/// .gz: a tar inside is listed; a single file is unpacked in memory (2 MB).
fn open_gzip(path: &Path, name: &str, cx: &mut Cx) -> Nav {
    let Ok(f) = std::fs::File::open(path) else { return Nav::Stay };
    let mut d = flate2::read::GzDecoder::new(std::io::BufReader::new(f));
    let mut first = vec![0u8; 512];
    let n = d.read(&mut first).unwrap_or(0);
    first.truncate(n);
    if first.len() > 262 && &first[257..262] == b"ustar" {
        return Nav::Push(Box::new(archive::ArchiveView::new(path.to_path_buf(), archive::Fmt::TarGz)));
    }
    let mut data = first;
    let _ = d.take(archive::ENTRY_MAX + 1).read_to_end(&mut data);
    if data.len() as u64 > archive::ENTRY_MAX {
        cx.say("Too big to unpack here (over 2 MB)");
        return Nav::Stay;
    }
    let inner = name.strip_suffix(".gz").or_else(|| name.strip_suffix(".GZ")).unwrap_or(name);
    open_bytes(inner, data, cx)
}

/// An archive entry (or any bytes in memory).
pub fn open_bytes(name: &str, bytes: Vec<u8>, _cx: &mut Cx) -> Nav {
    let kind = sniff(name, &bytes[..bytes.len().min(4096)]);
    let size = bytes.len() as u64;
    match kind {
        Kind::Text => Nav::Push(Box::new(text::TextView::new(name, Src::Mem(bytes), false, false))),
        Kind::Csv => Nav::Push(Box::new(text::TextView::new(name, Src::Mem(bytes), true, false))),
        Kind::Json => Nav::Push(Box::new(text::TextView::new(name, Src::Mem(bytes), false, true))),
        Kind::Vcf => Nav::Push(Box::new(vcf::VcfView::new(name, &String::from_utf8_lossy(&bytes)))),
        Kind::Png | Kind::Jpeg | Kind::Gif | Kind::Bmp => Nav::Push(Box::new(image::ImageView::new(name, kind, size, None, Some(bytes)))),
        _ => Nav::Push(Box::new(hex::Hex::new(name, Src::Mem(bytes), kind))),
    }
}
