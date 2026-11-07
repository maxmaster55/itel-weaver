//! Pure SMS text codecs; no firmware calls or native ABI assumptions.
use alloc::{string::String, vec::Vec};

const GSM7_BASIC: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞ\u{1b}ÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";

fn gsm7_char_to_septet(c: char) -> Option<u8> {
    if c == '\u{1b}' {
        return None;
    }
    GSM7_BASIC.chars().position(|g| g == c).map(|i| i as u8)
}

fn gsm7_septet_to_char(s: u8) -> char {
    if s == 0x1b {
        return '?';
    }
    GSM7_BASIC.chars().nth(s as usize).unwrap_or('?')
}

// 3GPP TS 23.038 v18.0.0 §6.2.1.1, default extension table:
// https://www.etsi.org/deliver/etsi_ts/123000_123099/123038/18.00.00_60/ts_123038v180000p.pdf
const GSM7_EXTENSION: &[(char, u8)] = &[
    ('\u{c}', 0x0a),
    ('^', 0x14),
    ('{', 0x28),
    ('}', 0x29),
    ('\\', 0x2f),
    ('[', 0x3c),
    ('~', 0x3d),
    (']', 0x3e),
    ('|', 0x40),
    ('€', 0x65),
];

fn extension_code(c: char) -> Option<u8> {
    GSM7_EXTENSION
        .iter()
        .find(|&&(ch, _)| ch == c)
        .map(|&(_, code)| code)
}

/// True when text fits the GSM default alphabet plus its extension table.
pub fn gsm7_representable(text: &str) -> bool {
    text.chars()
        .all(|c| gsm7_char_to_septet(c).is_some() || extension_code(c).is_some())
}

/// Encode text to a vector of 7-bit septet values (one per byte, unpacked).
/// Extension characters consume ESC plus one septet; literal ESC is rejected.
/// Returns `None` if any character is outside both default tables.
pub fn gsm7_encode_septets(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    for c in text.chars() {
        if let Some(basic) = gsm7_char_to_septet(c) {
            out.push(basic);
        } else {
            out.push(0x1b);
            out.push(extension_code(c)?);
        }
    }
    Some(out)
}

/// Pack a septet vector into the 8-bit on-air representation (7 bits each).
pub fn gsm7_pack(septets: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    for &s in septets {
        acc |= ((s & 0x7f) as u32) << bits;
        bits += 7;
        while bits >= 8 {
            out.push((acc & 0xff) as u8);
            acc >>= 8;
            bits -= 8;
        }
    }
    if bits > 0 {
        out.push((acc & 0xff) as u8);
    }
    out
}

/// Unpack at most `n_septets`; truncated input returns only complete septets.
pub fn gsm7_unpack(packed: &[u8], n_septets: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits = 0u32;
    let mut it = packed.iter();
    while out.len() < n_septets {
        while bits < 7 {
            match it.next() {
                Some(&b) => {
                    acc |= (b as u32) << bits;
                    bits += 8;
                }
                None => return out,
            }
        }
        out.push((acc & 0x7f) as u8);
        acc >>= 7;
        bits -= 7;
    }
    out
}

/// Decode packed GSM7 user data; `n_septets` includes extension ESC bytes.
/// Unknown extension codes fall back to the default alphabet per §6.2.1.1;
/// ESC ESC displays a space. A dangling ESC displays a replacement character.
/// Truncated data yields only complete septets. No UDH fill bits or national
/// language shift tables are handled here.
pub fn gsm7_decode(packed: &[u8], n_septets: usize) -> String {
    let mut text = String::new();
    let mut septets = gsm7_unpack(packed, n_septets).into_iter();
    while let Some(s) = septets.next() {
        if s != 0x1b {
            text.push(gsm7_septet_to_char(s));
            continue;
        }
        text.push(match septets.next() {
            Some(0x1b) => ' ',
            Some(code) => GSM7_EXTENSION
                .iter()
                .find(|&&(_, value)| value == code)
                .map_or_else(|| gsm7_septet_to_char(code), |&(c, _)| c),
            None => '\u{fffd}',
        });
    }
    text
}

/// Encode UTF-16 big-endian. Supplementary characters use surrogate pairs;
/// this is not strict UCS2, and stock SMS support for those pairs is unproven.
pub fn utf16be_encode(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for u in text.encode_utf16() {
        out.push((u >> 8) as u8);
        out.push((u & 0xff) as u8);
    }
    out
}

/// Decode UTF-16 big-endian. Invalid surrogates become U+FFFD; an odd trailing
/// byte is ignored. Supplementary-character support does not imply UCS2 support.
pub fn utf16be_decode(bytes: &[u8]) -> String {
    let units: Vec<u16> = bytes
        .chunks_exact(2)
        .map(|c| ((c[0] as u16) << 8) | c[1] as u16)
        .collect();
    char::decode_utf16(units)
        .map(|r| r.unwrap_or('\u{fffd}'))
        .collect()
}

/// An encoded SMS wire payload. This does not establish any stock MMI ABI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmsBody {
    pub bytes: Vec<u8>,
    /// GSM septets (including ESC), or UTF-16 code units; not Unicode characters.
    pub num_chars: usize,
    pub is_utf16be: bool,
}

/// Choose a wire encoding that preserves `text`: GSM 7-bit (packed) when
/// every character fits either default GSM table, otherwise UTF-16BE.
/// No segmentation or SMS length limit is imposed. For native UCS2 SMS callers
/// must reject supplementary characters until stock surrogate support is proven.
pub fn encode_sms_body(text: &str) -> SmsBody {
    if let Some(septets) = gsm7_encode_septets(text) {
        SmsBody {
            bytes: gsm7_pack(&septets),
            num_chars: septets.len(),
            is_utf16be: false,
        }
    } else {
        let bytes = utf16be_encode(text);
        SmsBody {
            num_chars: bytes.len() / 2,
            bytes,
            is_utf16be: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn test_gsm7_pack_unpack_roundtrip() {
        for text in ["hello", "", "A", "1234567", "Test message 123!", "@$ ok?"] {
            let septets = gsm7_encode_septets(text).expect("ascii is representable");
            let packed = gsm7_pack(&septets);
            let decoded = gsm7_decode(&packed, septets.len());
            assert_eq!(decoded, text, "roundtrip for {:?}", text);
        }
    }
    #[test]
    fn test_gsm7_pack_known_vector() {
        // "hello" packs to the canonical 3GPP example E8 32 9B FD 06.
        let septets = gsm7_encode_septets("hello").unwrap();
        assert_eq!(gsm7_pack(&septets), [0xe8, 0x32, 0x9b, 0xfd, 0x06]);
    }
    #[test]
    fn test_gsm7_non_representable() {
        assert!(gsm7_representable("Hello"));
        assert!(!gsm7_representable("café ☕"));
        assert!(gsm7_encode_septets("☕").is_none());
    }
    #[test]
    fn test_ucs2_roundtrip() {
        for text in ["مرحبا", "café", "☕ x", "A"] {
            assert_eq!(utf16be_decode(&utf16be_encode(text)), text);
        }
        // Big-endian wire order for 'A' (U+0041).
        assert_eq!(utf16be_encode("A"), [0x00, 0x41]);
    }
    #[test]
    fn test_encode_sms_body_picks_encoding() {
        let ascii = encode_sms_body("hi");
        assert!(!ascii.is_utf16be);
        assert_eq!(ascii.num_chars, 2);
        let unicode = encode_sms_body("مرحبا");
        assert!(unicode.is_utf16be);
        assert_eq!(unicode.num_chars, 5);
        assert_eq!(unicode.bytes.len(), 10);
    }
    #[test]
    fn extension_table_and_lengths() {
        let text = String::from("\u{c}^{") + "}\\[~]|€";
        let expected = [
            0x1b, 0x0a, 0x1b, 0x14, 0x1b, 0x28, 0x1b, 0x29, 0x1b, 0x2f, 0x1b, 0x3c, 0x1b, 0x3d,
            0x1b, 0x3e, 0x1b, 0x40, 0x1b, 0x65,
        ];
        assert!(gsm7_representable(&text));
        assert_eq!(gsm7_encode_septets(&text).unwrap(), expected);
        let body = encode_sms_body(&text);
        assert!(!body.is_utf16be);
        assert_eq!(body.num_chars, 20);
        assert_eq!(body.bytes.len(), 18);
        assert_eq!(gsm7_decode(&body.bytes, 20), text);
        let eighty = encode_sms_body(&"^".repeat(80));
        assert_eq!(eighty.num_chars, 160);
        assert_eq!(eighty.bytes.len(), 140);
    }

    #[test]
    fn malformed_escape_and_truncation() {
        assert_eq!(gsm7_decode(&gsm7_pack(&[0x1b, 0x41]), 2), "A");
        assert_eq!(gsm7_decode(&gsm7_pack(&[0x1b, 0x1b]), 2), " ");
        assert_eq!(gsm7_unpack(&[], usize::MAX), []);
        assert_eq!(gsm7_unpack(&[0x41], usize::MAX), [0x41]);
        assert_eq!(gsm7_decode(&[0x1b], 2), "\u{fffd}");
        assert_eq!(gsm7_decode(&gsm7_pack(&[0x41, 0x42]), 1), "A");
    }

    #[test]
    fn utf16_surrogates_and_invalid_input() {
        assert_eq!(utf16be_encode("😀"), [0xd8, 0x3d, 0xde, 0x00]);
        assert_eq!(utf16be_decode(&[0xd8, 0x3d, 0xde, 0x00]), "😀");
        assert_eq!(encode_sms_body("😀").num_chars, 2);
        assert_eq!(utf16be_decode(&[0xd8, 0x00, 0x00, 0x41, 0xff]), "\u{fffd}A");
    }

    #[test]
    fn test_gsm7_escape_is_not_a_basic_character() {
        assert!(!gsm7_representable("\u{1b}"));
        assert_eq!(gsm7_decode(&gsm7_pack(&[0x1b]), 1), "\u{fffd}");
    }
}
