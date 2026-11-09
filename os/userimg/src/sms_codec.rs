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

/// Decode unpacked GSM7 septets (one per byte), as the stock decoder hands
/// them over, with the same extension rules as [`gsm7_decode`].
pub fn gsm7_decode_septets(septets: &[u8]) -> String {
    let n = septets.len();
    gsm7_decode(&gsm7_pack(septets), n)
}

/// One SMS-SUBMIT TPDU per part (3GPP TS 23.040 §9.2.2.2): no validity
/// period, MR 0 (the modem assigns it), PID 0. Text that fits one SMS
/// (160 GSM septets or 70 UTF-16 units) is one part; longer text is split
/// into concatenated parts with an 8-bit reference (153 septets / 67 units
/// each, at most 9 parts). Returns `None` for an empty or bad number, or text
/// too long for 9 parts.
pub fn sms_submit_pdus(number: &str, text: &str, reference: u8) -> Option<Vec<Vec<u8>>> {
    let intl = number.starts_with('+');
    let digits: Vec<u8> = number
        .chars()
        .filter(|c| *c != '+' && *c != ' ' && *c != '-')
        .map(|c| c.to_digit(10).map(|d| d as u8))
        .collect::<Option<Vec<u8>>>()?;
    if digits.is_empty() || digits.len() > 20 || text.is_empty() {
        return None;
    }
    let mut da = alloc::vec![digits.len() as u8, if intl { 0x91 } else { 0x81 }];
    for pair in digits.chunks(2) {
        da.push(pair[0] | if pair.len() == 2 { pair[1] << 4 } else { 0xf0 });
    }
    let head = |udhi: bool, dcs: u8| {
        let mut p = alloc::vec![if udhi { 0x41 } else { 0x01 }, 0x00];
        p.extend_from_slice(&da);
        p.push(0x00);
        p.push(dcs);
        p
    };
    let udh = |total: usize, seq: usize| [0x05u8, 0x00, 0x03, reference, total as u8, seq as u8];
    let mut out = Vec::new();
    if let Some(septets) = gsm7_encode_septets(text) {
        if septets.len() <= 160 {
            let mut p = head(false, 0x00);
            p.push(septets.len() as u8);
            p.extend_from_slice(&gsm7_pack(&septets));
            out.push(p);
            return Some(out);
        }
        // Split at 153 septets, never between ESC and its code.
        let mut parts: Vec<&[u8]> = Vec::new();
        let mut rest = &septets[..];
        while !rest.is_empty() {
            let mut n = rest.len().min(153);
            if n < rest.len() && rest[n - 1] == 0x1b {
                n -= 1;
            }
            parts.push(&rest[..n]);
            rest = &rest[n..];
        }
        if parts.len() > 9 {
            return None;
        }
        for (i, part) in parts.iter().enumerate() {
            // 6 header octets + 1 fill bit = 7 septets ahead of the text.
            let mut s = alloc::vec![0u8; 7];
            s.extend_from_slice(part);
            let mut ud = gsm7_pack(&s);
            ud[..6].copy_from_slice(&udh(parts.len(), i + 1));
            let mut p = head(true, 0x00);
            p.push(s.len() as u8);
            p.extend_from_slice(&ud);
            out.push(p);
        }
        return Some(out);
    }
    let bytes = utf16be_encode(text);
    if bytes.len() <= 140 {
        let mut p = head(false, 0x08);
        p.push(bytes.len() as u8);
        p.extend_from_slice(&bytes);
        out.push(p);
        return Some(out);
    }
    let mut parts: Vec<&[u8]> = Vec::new();
    let mut rest = &bytes[..];
    while !rest.is_empty() {
        let mut n = rest.len().min(134);
        // never split a surrogate pair
        if n < rest.len() && (0xd8..=0xdb).contains(&rest[n - 2]) {
            n -= 2;
        }
        parts.push(&rest[..n]);
        rest = &rest[n..];
    }
    if parts.len() > 9 {
        return None;
    }
    for (i, part) in parts.iter().enumerate() {
        let mut p = head(true, 0x08);
        p.push((6 + part.len()) as u8);
        p.extend_from_slice(&udh(parts.len(), i + 1));
        p.extend_from_slice(part);
        out.push(p);
    }
    Some(out)
}

#[cfg(test)]
mod submit_tests {
    use super::*;

    #[test]
    fn single_gsm7() {
        let p = sms_submit_pdus("+201029914996", "hi", 1).unwrap();
        assert_eq!(p.len(), 1);
        // 01 00 | 0c 91 02 01 92 19 94 69 | 00 00 | 02 e8 34
        assert_eq!(
            p[0],
            alloc::vec![0x01, 0x00, 0x0c, 0x91, 0x02, 0x01, 0x92, 0x19, 0x94, 0x69, 0x00, 0x00, 0x02, 0xe8, 0x34]
        );
    }

    #[test]
    fn odd_digits_padded() {
        let p = sms_submit_pdus("123", "a", 0).unwrap();
        assert_eq!(&p[0][2..6], &[0x03, 0x81, 0x21, 0xf3]);
    }

    #[test]
    fn long_gsm7_concatenated() {
        let text: String = core::iter::repeat('x').take(200).collect();
        let p = sms_submit_pdus("123", &text, 7).unwrap();
        assert_eq!(p.len(), 2);
        let ud_at = 2 + 4 + 2 + 1;
        assert_eq!(p[0][0], 0x41);
        assert_eq!(p[0][ud_at - 1], 7 + 153);
        assert_eq!(&p[0][ud_at..ud_at + 6], &[5, 0, 3, 7, 2, 1]);
        // text after the fill bit decodes back
        let n = p[0][ud_at - 1] as usize;
        let sept = gsm7_unpack(&p[0][ud_at..], n);
        assert!(sept[7..].iter().all(|&s| s == b'x'));
        assert!(p.iter().all(|x| x.len() - 2 <= 251));
    }

    #[test]
    fn ucs2_single() {
        let p = sms_submit_pdus("123", "مرحبا", 0).unwrap();
        assert_eq!(p[0][7], 0x08);
        assert_eq!(p[0][8], 10);
    }

    #[test]
    fn rejects_bad_number() {
        assert!(sms_submit_pdus("12a", "x", 0).is_none());
        assert!(sms_submit_pdus("", "x", 0).is_none());
    }
}
