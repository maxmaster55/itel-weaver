//! What a file is, from its first bytes first and its name second.

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Text,
    Csv,
    Json,
    Vcf,
    Png,
    Jpeg,
    Gif,
    Bmp,
    Webp,
    Wav,
    Mp3,
    Ogg,
    Flac,
    Zip,
    Tar,
    Gzip,
    Wasm,
    Pdf,
    Elf,
    Other(&'static str),
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::Text => "Text",
            Kind::Csv => "CSV table",
            Kind::Json => "JSON",
            Kind::Vcf => "vCard contacts",
            Kind::Png => "PNG image",
            Kind::Jpeg => "JPEG image",
            Kind::Gif => "GIF image",
            Kind::Bmp => "BMP image",
            Kind::Webp => "WebP image",
            Kind::Wav => "WAV audio",
            Kind::Mp3 => "MP3 audio",
            Kind::Ogg => "Ogg audio",
            Kind::Flac => "FLAC audio",
            Kind::Zip => "ZIP archive",
            Kind::Tar => "TAR archive",
            Kind::Gzip => "gzip data",
            Kind::Wasm => "WeaverOS app (wasm)",
            Kind::Pdf => "PDF document",
            Kind::Elf => "ELF program",
            Kind::Other(s) => s,
        }
    }
}

pub fn ext(name: &str) -> String {
    name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// True when the bytes look like text: no NULs, mostly printable.
pub fn looks_text(b: &[u8]) -> bool {
    if b.is_empty() || b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return true;
    }
    let mut bad = 0;
    for &c in b {
        if c == 0 {
            return false;
        }
        if c < 9 || (c > 13 && c < 32) {
            bad += 1;
        }
    }
    bad * 50 < b.len()
}

/// `h` is the first few KB of the file (or all of it).
pub fn sniff(name: &str, h: &[u8]) -> Kind {
    let e = ext(name);
    if h.starts_with(b"\x89PNG") {
        return Kind::Png;
    }
    if h.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Kind::Jpeg;
    }
    if h.starts_with(b"GIF8") {
        return Kind::Gif;
    }
    if h.len() > 14 && h.starts_with(b"BM") && (e == "bmp" || e == "dib") {
        return Kind::Bmp;
    }
    if h.len() > 12 && &h[..4] == b"RIFF" && &h[8..12] == b"WEBP" {
        return Kind::Webp;
    }
    if h.len() > 12 && &h[..4] == b"RIFF" && &h[8..12] == b"WAVE" {
        return Kind::Wav;
    }
    if h.starts_with(b"OggS") {
        return Kind::Ogg;
    }
    if h.starts_with(b"fLaC") {
        return Kind::Flac;
    }
    if h.starts_with(b"ID3") || (h.len() > 2 && h[0] == 0xFF && h[1] & 0xE0 == 0xE0 && e == "mp3") {
        return Kind::Mp3;
    }
    if h.starts_with(b"\0asm") {
        return Kind::Wasm;
    }
    if h.starts_with(b"%PDF") {
        return Kind::Pdf;
    }
    if h.starts_with(b"PK\x03\x04") || h.starts_with(b"PK\x05\x06") {
        return Kind::Zip;
    }
    if h.starts_with(&[0x1F, 0x8B]) {
        return Kind::Gzip;
    }
    if h.len() > 262 && &h[257..262] == b"ustar" {
        return Kind::Tar;
    }
    if h.starts_with(b"\x7fELF") {
        return Kind::Elf;
    }
    if h.starts_with(b"SQLite format 3") {
        return Kind::Other("SQLite database");
    }
    if h.len() > 12 && &h[4..8] == b"ftyp" {
        return Kind::Other("MP4 / MOV video");
    }
    if h.starts_with(b"Rar!") {
        return Kind::Other("RAR archive");
    }
    if h.starts_with(b"7z\xBC\xAF") {
        return Kind::Other("7-Zip archive");
    }
    if looks_text(h) {
        let t = String::from_utf8_lossy(&h[..h.len().min(4096)]);
        if t.trim_start().starts_with("BEGIN:VCARD") || e == "vcf" {
            return Kind::Vcf;
        }
        return match e.as_str() {
            "csv" | "tsv" => Kind::Csv,
            "json" | "geojson" => Kind::Json,
            _ => Kind::Text,
        };
    }
    match e.as_str() {
        "mp3" => Kind::Mp3,
        "wav" => Kind::Wav,
        "wasm" => Kind::Wasm,
        _ => Kind::Other("Binary data"),
    }
}

pub fn human(n: u64) -> String {
    match n {
        0..=1023 => format!("{n} B"),
        1024..=1048575 => format!("{:.1} K", n as f64 / 1024.0),
        1048576..=1073741823 => format!("{:.1} M", n as f64 / 1048576.0),
        _ => format!("{:.2} G", n as f64 / 1073741824.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn magic_beats_extension() {
        assert_eq!(sniff("a.txt", b"\x89PNG\r\n\x1a\n...."), Kind::Png);
        assert_eq!(sniff("a.bin", b"hello world\n"), Kind::Text);
        assert_eq!(sniff("a.csv", b"a,b\n1,2\n"), Kind::Csv);
        assert_eq!(sniff("x", &[0, 1, 2, 3, 0, 0]), Kind::Other("Binary data"));
    }
}
