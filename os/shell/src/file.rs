//! File recognition and small, bounded viewers shared by all builds.

use crate::platform::Contact;
use alloc::{format, string::String, vec::Vec};
use core::fmt::Write;

pub const TEXT_LIMIT: usize = 512 * 1024;
pub const ARCHIVE_LIMIT: usize = 4 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Text,
    Html,
    Contact,
    Calendar,
    Image,
    Audio,
    Video,
    Pdf,
    Document,
    Zip,
    Tar,
    Binary,
}

impl FileKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Text => "Text",
            Self::Html => "Web document",
            Self::Contact => "Contact card",
            Self::Calendar => "Calendar",
            Self::Image => "Image",
            Self::Audio => "Audio",
            Self::Video => "Video",
            Self::Pdf => "PDF document",
            Self::Zip => "ZIP archive",
            Self::Document => "Document / e-book",
            Self::Tar => "TAR archive",
            Self::Binary => "Binary file",
        }
    }
}

/// Content signatures take priority over a misleading extension. Text
/// extensions still require a text encoding before opening the reader.
pub fn identify(name: &str, b: &[u8]) -> FileKind {
    let ext = name.rsplit_once('.').map_or("", |(_, e)| e);
    let ext = ext.to_ascii_lowercase();
    if b.starts_with(b"%PDF-") {
        return FileKind::Pdf;
    }
    if b.starts_with(b"PK\x03\x04") || b.starts_with(b"PK\x05\x06") {
        return if matches!(ext.as_str(), "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" | "epub") {
            FileKind::Document
        } else {
            FileKind::Zip
        };
    }
    if b.get(257..262) == Some(b"ustar") {
        return FileKind::Tar;
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n")
        || b.starts_with(b"\xff\xd8\xff")
        || b.starts_with(b"GIF87a")
        || b.starts_with(b"GIF89a")
        || b.starts_with(b"BM")
        || (b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP"))
    {
        return FileKind::Image;
    }
    if (b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WAVE")) || b.starts_with(b"fLaC") || b.starts_with(b"ID3") {
        return FileKind::Audio;
    }
    if b.starts_with(b"RIFF") && b.get(8..12) == Some(b"AVI ") {
        return FileKind::Video;
    }
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "bmp" | "gif" | "webp" | "ico" | "ppm" | "pgm" | "pbm" | "pnm" | "tga" | "tif"
        | "tiff" | "qoi" => FileKind::Image,
        "wav" | "mp3" | "aac" | "m4a" | "flac" | "ogg" | "oga" | "opus" | "amr" | "aif" | "aiff" | "wma" | "mid"
        | "midi" => FileKind::Audio,
        "mp4" | "3gp" | "3g2" | "avi" | "mjpeg" | "mjpg" | "mov" | "mkv" | "webm" | "mpg" | "mpeg" | "wmv" | "flv" => {
            FileKind::Video
        }
        "pdf" => FileKind::Pdf,
        "zip" | "jar" => FileKind::Zip,
        "epub" | "docx" | "xlsx" | "pptx" | "odt" | "ods" | "odp" => FileKind::Document,
        "tar" => FileKind::Tar,
        _ => {
            let Some(t) = decode_text(b) else { return FileKind::Binary };
            let t = t.trim_start();
            if t.get(..11).is_some_and(|s| s.eq_ignore_ascii_case("BEGIN:VCARD")) {
                FileKind::Contact
            } else if t.starts_with("BEGIN:VCALENDAR") {
                FileKind::Calendar
            } else if matches!(ext.as_str(), "html" | "htm" | "xhtml")
                || t.starts_with("<!DOCTYPE html")
                || t.starts_with("<html")
            {
                FileKind::Html
            } else {
                FileKind::Text
            }
        }
    }
}

/// UTF-8 (including BOM), UTF-16 LE/BE with BOM, or legacy 8-bit text.
/// Reject binary controls rather than displaying a screen of junk.
pub fn decode_text(b: &[u8]) -> Option<String> {
    if b.starts_with(b"\xff\xfe") || b.starts_with(b"\xfe\xff") {
        let le = b[0] == 0xff;
        let words = b[2..].chunks_exact(2).map(|c| {
            if le {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        });
        return Some(core::char::decode_utf16(words).map(|c| c.unwrap_or('\u{fffd}')).collect());
    }
    if b.iter().any(|&c| c < 32 && !matches!(c, b'\n' | b'\r' | b'\t' | 12)) {
        return None;
    }
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
    match core::str::from_utf8(b) {
        Ok(t) => return Some(String::from(t)),
        // Only the end is cut (files are read up to a size limit, which can
        // split the last character): keep the valid UTF-8 before it.
        // The valid part must itself contain UTF-8 multibyte text: an ASCII
        // file ending in one Latin-1 byte ("caf\xe9") looks the same.
        Err(e) if e.error_len().is_none() && b[..e.valid_up_to()].iter().any(|&c| c >= 0x80) => {
            return core::str::from_utf8(&b[..e.valid_up_to()]).ok().map(String::from);
        }
        Err(_) => {}
    }
    // Latin-1 fallback preserves old phone text files; the font decides
    // which characters it can display.
    Some(b.iter().map(|&c| c as char).collect())
}

/// Readable HTML text. Scripts/styles are omitted, never executed.
pub fn html_text(t: &str) -> String {
    let mut out = String::new();
    let mut rest = t;
    let mut skip: Option<&str> = None;
    while !rest.is_empty() {
        if rest.starts_with('<') {
            let Some(end) = rest.find('>') else { break };
            let tag = rest[1..end].trim().to_ascii_lowercase();
            let raw_name = tag.split_whitespace().next().unwrap_or("");
            let local = raw_name.rsplit(':').next().unwrap_or("");
            let qualified_close = format!("/{}", local);
            let name =
                if raw_name.starts_with('/') && !local.starts_with('/') { qualified_close.as_str() } else { local };
            if matches!(name, "script" | "style") {
                skip = Some(if name == "script" { "/script" } else { "/style" });
            } else if skip == Some(name) {
                skip = None;
            } else if skip.is_none()
                && matches!(
                    name,
                    "br" | "br/"
                        | "p"
                        | "/p"
                        | "div"
                        | "/div"
                        | "li"
                        | "/li"
                        | "h1"
                        | "/h1"
                        | "h2"
                        | "/h2"
                        | "tr"
                        | "/tr"
                )
            {
                out.push('\n');
            }
            rest = &rest[end + 1..];
        } else if rest.starts_with('&') && skip.is_none() {
            // Look only as far as the longest entity: a full-text search per '&'
            // made large pages with many '&' quadratic.
            if let Some(end) = rest.as_bytes().iter().take(13).position(|&b| b == b';') {
                let entity = &rest[1..end];
                let c = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    e if e.starts_with("#x") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
                    e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
                    _ => None,
                };
                if let Some(c) = c {
                    out.push(c);
                    rest = &rest[end + 1..];
                    continue;
                }
            }
            out.push('&');
            rest = &rest[1..];
        } else {
            let c = rest.chars().next().unwrap();
            if skip.is_none() {
                if c.is_whitespace() {
                    if !out.ends_with([' ', '\n']) {
                        out.push(' ');
                    }
                } else {
                    out.push(c);
                }
            }
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

/// vCard line folding and escapes, shared with iCalendar.
pub fn unfold(t: &str) -> String {
    t.replace("\r\n", "\n").replace("\n ", "").replace("\n\t", "")
}

pub fn unescape(t: &str) -> String {
    let mut out = String::new();
    let mut chars = t.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('n' | 'N') => out.push('\n'),
                Some(c) => out.push(c),
                None => {}
            }
        } else {
            out.push(c);
        }
    }
    out
}

pub fn contacts(t: &str) -> Vec<Contact> {
    let mut out = Vec::new();
    let (mut name, mut fallback, mut numbers) = (String::new(), String::new(), Vec::<String>::new());
    let mut inside = false;
    for line in unfold(t).lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let key = key.split(';').next().unwrap_or("").rsplit('.').next().unwrap_or("").to_ascii_uppercase();
        match (key.as_str(), value.trim()) {
            ("BEGIN", "VCARD") => {
                inside = true;
                name.clear();
                fallback.clear();
                numbers.clear();
            }
            ("END", "VCARD") if inside => {
                let display = if name.is_empty() { &fallback } else { &name };
                for number in &numbers {
                    out.push(Contact {
                        name: if display.is_empty() { String::from(number) } else { display.clone() },
                        number: number.clone(),
                        is_sim: false,
                    });
                    if out.len() >= 256 {
                        return out;
                    }
                }
                inside = false;
            }
            ("FN", _) if inside => name = unescape(value),
            ("N", _) if inside => fallback = value.split(';').filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" "),
            ("TEL", _) if inside => {
                let number = value.strip_prefix("tel:").unwrap_or(value);
                let number: String =
                    number.chars().filter(|c| c.is_ascii_digit() || matches!(c, '+' | '*' | '#')).collect();
                if !number.is_empty() && number.len() <= 40 && numbers.len() < 16 {
                    numbers.push(number);
                }
            }
            _ => {}
        }
    }
    out
}

pub fn calendar_text(t: &str) -> String {
    let mut out = String::from("Calendar preview\n\n");
    for line in unfold(t).lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let key = key.split(';').next().unwrap_or("");
        match key {
            "SUMMARY" | "DTSTART" | "DTEND" | "LOCATION" | "DESCRIPTION" | "ORGANIZER" => {
                let _ = writeln!(out, "{key}: {}", unescape(value));
            }
            "END" if value == "VEVENT" => out.push('\n'),
            _ => {}
        }
    }
    out.push_str("Events are not added to the clock.");
    out
}

fn le16(b: &[u8], i: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(i..i.checked_add(2)?)?.try_into().ok()?))
}
fn le32(b: &[u8], i: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(i..i.checked_add(4)?)?.try_into().ok()?))
}

/// Small native image decoder for the real phone. Supports ordinary
/// uncompressed 24/32-bit BMP, including top-down rows and row padding.
pub fn decode_bmp(b: &[u8]) -> Result<crate::platform::Picture, &'static str> {
    let bad = "Unsupported or damaged image. This decoder reads uncompressed 24/32-bit BMP (the phone also reads baseline JPEG).";
    if !b.starts_with(b"BM") || le32(b, 14).ok_or(bad)? < 40 { return Err(bad); }
    let start = le32(b, 10).ok_or(bad)? as usize;
    let width = le32(b, 18).ok_or(bad)? as i32;
    let height = le32(b, 22).ok_or(bad)? as i32;
    let bits = le16(b, 28).ok_or(bad)? as usize;
    if le16(b, 26) != Some(1) || le32(b, 30) != Some(0) || !matches!(bits, 24 | 32) ||
        width <= 0 || width > 1024 || height == 0 || height.unsigned_abs() > 1024 || start < 54 { return Err(bad); }
    let (w, h) = (width as usize, height.unsigned_abs() as usize);
    let stride = (w * (bits / 8) + 3) & !3;
    let end = start.checked_add(stride * h).ok_or(bad)?;
    if end > b.len() { return Err("Image is truncated or exceeds the 4 MiB read limit."); }
    let mut pixels = Vec::with_capacity(w * h);
    for y in 0..h {
        let row = if height > 0 { h - y - 1 } else { y };
        let offset = start + row * stride;
        for x in 0..w {
            let i = offset + x * (bits / 8);
            pixels.push(wp_living::fb::rgb565([b[i+2], b[i+1], b[i]]));
        }
    }
    Ok(crate::platform::Picture { width: w as u32, height: h as u32, pixels })
}

pub fn archive_listing(b: &[u8], zip: bool) -> Result<String, &'static str> {
    let mut out = String::from("Archive contents (read only)\n\n");
    if zip {
        let start = b.len().saturating_sub(65557);
        let end = (start..b.len().saturating_sub(21))
            .rev()
            .find(|&i| {
                b.get(i..i + 4) == Some(b"PK\x05\x06")
                    && le16(b, i + 20).is_some_and(|n| i + 22 + n as usize == b.len())
            })
            .ok_or("Incomplete or unsupported ZIP directory.")?;
        if le16(b, end + 4) != Some(0) || le16(b, end + 6) != Some(0) {
            return Err("Multi-part ZIP is not supported.");
        }
        let count = le16(b, end + 10).ok_or("Broken ZIP directory.")? as usize;
        let mut i = le32(b, end + 16).ok_or("Broken ZIP directory.")? as usize;
        if count == 65535 || i == u32::MAX as usize {
            return Err("ZIP64 is not supported.");
        }
        for _ in 0..count.min(512) {
            if b.get(i..i.saturating_add(4)) != Some(b"PK\x01\x02") {
                return Err("Broken ZIP directory.");
            }
            let size = le32(b, i + 24).ok_or("Truncated ZIP entry.")?;
            let n = le16(b, i + 28).ok_or("Truncated ZIP entry.")? as usize;
            let extra = le16(b, i + 30).ok_or("Truncated ZIP entry.")? as usize;
            let comment = le16(b, i + 32).ok_or("Truncated ZIP entry.")? as usize;
            let name = b.get(i + 46..i + 46 + n).ok_or("Truncated ZIP name.")?;
            let _ = writeln!(out, "{}  ({} bytes)", String::from_utf8_lossy(name), size);
            i = i.checked_add(46 + n + extra + comment).ok_or("ZIP entry is too large.")?;
        }
        if count > 512 {
            out.push_str("\nFirst 512 entries shown.\n");
        }
    } else {
        let mut i = 0usize;
        let mut count = 0;
        while let Some(h) = b.get(i..i.saturating_add(512)) {
            if h.iter().all(|&c| c == 0) {
                break;
            }
            let octal = |v: &[u8]| {
                core::str::from_utf8(v).ok().and_then(|s| usize::from_str_radix(s.trim_matches(['\0', ' ']), 8).ok())
            };
            let size = octal(&h[124..136]).ok_or("Unsupported TAR size.")?;
            let checksum = octal(&h[148..156]).ok_or("Broken TAR checksum.")?;
            let sum: usize =
                h.iter().enumerate().map(|(j, &v)| if (148..156).contains(&j) { 32 } else { v as usize }).sum();
            if sum != checksum {
                return Err("Broken TAR checksum.");
            }
            let end = h[..100].iter().position(|&c| c == 0).unwrap_or(100);
            let _ = writeln!(out, "{}  ({} bytes)", String::from_utf8_lossy(&h[..end]), size);
            count += 1;
            if count >= 512 {
                out.push_str("\nFirst 512 entries shown.\n");
                break;
            }
            i = i
                .checked_add(512)
                .and_then(|v| size.checked_add(511).and_then(|s| v.checked_add(s / 512 * 512)))
                .ok_or("TAR entry is too large.")?;
            if i > b.len() {
                return Err("Truncated TAR entry.");
            }
        }
    }
    out.push_str("\nExtraction is not in this build.");
    Ok(out)
}

pub fn hex_preview(b: &[u8]) -> String {
    let mut out = String::new();
    for (row, chunk) in b.chunks(4).enumerate() {
        let _ = write!(out, "{:06x}  ", row * 4);
        for j in 0..4 {
            if let Some(v) = chunk.get(j) {
                let _ = write!(out, "{v:02x} ");
            } else {
                out.push_str("   ");
            }
        }
        out.push(' ');
        for &v in chunk {
            out.push(if v.is_ascii_graphic() || v == b' ' { v as char } else { '.' });
        }
        out.push('\n');
    }
    out
}

pub fn info(name: &str, size: u32, kind: FileKind, why: &str) -> String {
    format!("{name}\n\n{}\n{size} bytes\n\n{why}\n\nOK: hex preview\nLeft softkey: try as text", kind.label())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_bmp_decodes_stride_orientation_and_rejects_truncation() {
        let mut b = alloc::vec![0; 62];
        b[..2].copy_from_slice(b"BM");
        for (at, value) in [(10, 54u32), (14, 40), (18, 1), (22, 2)] {
            b[at..at+4].copy_from_slice(&value.to_le_bytes());
        }
        b[26] = 1; b[28] = 24;
        b[54..58].copy_from_slice(&[255, 0, 0, 0]);
        b[58..62].copy_from_slice(&[0, 0, 255, 0]);
        let p = decode_bmp(&b).unwrap();
        assert_eq!((p.width, p.height), (1, 2));
        assert_eq!(p.pixels, alloc::vec![0xf800, 0x001f]);
        b[22..26].copy_from_slice(&(-2i32).to_le_bytes());
        assert_eq!(decode_bmp(&b).unwrap().pixels, alloc::vec![0x001f, 0xf800]);
        assert!(decode_bmp(&b[..61]).is_err());
        b[18..22].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(decode_bmp(&b).is_err());
    }
    #[test]
    fn recognises_signatures_and_text_encodings() {
        assert_eq!(identify("wrong.txt", b"\x89PNG\r\n\x1a\n"), FileKind::Image);
        assert_eq!(identify("DATA.JSON", b"{\"ok\":true}"), FileKind::Text);
        assert_eq!(identify("raw", b"a\x00b"), FileKind::Binary);
        assert_eq!(decode_text(b"\xff\xfeH\0i\0").unwrap(), "Hi");
        assert_eq!(decode_text(b"\xfe\xff\0H\0i").unwrap(), "Hi");
        assert_eq!(decode_text(b"\xef\xbb\xbfHi").unwrap(), "Hi");
        assert_eq!(
            html_text("<h1>Hello &amp; welcome</h1><script>bad()</script><p>&#65;</p>"),
            "\nHello & welcome\n\nA\n"
        );
    }
    #[test]
    fn unfolds_vcards_and_keeps_multiple_numbers() {
        let c = contacts("BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Test\r\n Person\r\nTEL;TYPE=CELL:tel:+20 123-456\r\nTEL:555\r\nEND:VCARD\r\n");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].name, "TestPerson");
        assert_eq!(c[0].number, "+20123456");
        assert!(contacts("FN:Missing boundary\nTEL:123").is_empty());
    }
    #[test]
    fn corrupt_archives_do_not_panic() {
        for n in 0..600 {
            let b = alloc::vec![0xff; n];
            let _ = archive_listing(&b, true);
            let _ = archive_listing(&b, false);
        }
        let mut empty = alloc::vec![0; 22];
        empty[..4].copy_from_slice(b"PK\x05\x06");
        assert!(archive_listing(&empty, true).is_ok());
    }

    #[test]
    fn utf8_cut_at_the_size_limit_stays_utf8() {
        let b = "\u{e9}t\u{e9}".as_bytes();
        assert_eq!(decode_text(&b[..b.len() - 1]).unwrap(), "\u{e9}t");
        assert_eq!(decode_text(b"caf\xe9").unwrap(), "caf\u{e9}"); // Latin-1 kept
    }

    #[test]
    fn many_ampersands_stay_fast_and_entities_still_decode() {
        assert_eq!(html_text("a &amp; b &#65; &x"), "a & b A &x");
        let s: String = core::iter::repeat('&').take(50_000).collect();
        assert_eq!(html_text(&s).chars().count(), 50_000);
    }
}
