//! SMS PDUs (3GPP TS 23.040 / 23.038). The modem only takes SMS in PDU mode
//! (text-mode AT+CMGS answers +CMS ERROR: 303, and text-mode AT+CMGL 302),
//! so wtui encodes SMS-SUBMIT and decodes SMS-DELIVER / stored PDUs itself.
//! GSM 7-bit when every character is in the default alphabet, UCS-2 (Arabic
//! and everything else) otherwise; long texts are split with a concatenation
//! header and joined again when read.

const GSM: &str = "@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞ\u{1b}ÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà";
const EXT: [(char, u8); 10] = [('^', 0x14), ('{', 0x28), ('}', 0x29), ('\\', 0x2F), ('[', 0x3C), ('~', 0x3D), (']', 0x3E), ('|', 0x40), ('€', 0x65), ('\u{c}', 0x0A)];

fn gsm_code(c: char) -> Option<Vec<u8>> {
    if let Some(i) = GSM.chars().position(|g| g == c) {
        return Some(vec![i as u8]);
    }
    EXT.iter().find(|e| e.0 == c).map(|e| vec![0x1B, e.1])
}

fn semi_octets(num: &str) -> (u8, String) {
    let intl = num.starts_with('+');
    let d: String = num.chars().filter(|c| c.is_ascii_digit()).collect();
    let mut s = d.clone();
    if s.len() % 2 == 1 {
        s.push('F');
    }
    let b: Vec<char> = s.chars().collect();
    let sw: String = b.chunks(2).map(|p| format!("{}{}", p[1], p[0])).collect();
    (if intl { 0x91 } else { 0x81 }, format!("{:02X}{:02X}{sw}", d.len(), if intl { 0x91 } else { 0x81 }))
}

/// septets packed after `fill` padding bits (fill > 0 after a UDH)
fn pack7(sept: &[u8], fill: u32) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut n) = (0u32, fill);
    for &s in sept {
        acc |= (s as u32 & 0x7f) << n;
        n += 7;
        while n >= 8 {
            out.push(acc as u8);
            acc >>= 8;
            n -= 8;
        }
    }
    if n > 0 {
        out.push(acc as u8);
    }
    out
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect()
}

/// The compose counter: (units used, units that fit in the parts so far,
/// parts, unicode). GSM 7-bit: 160 in one part, 153 per part after;
/// UCS-2 (Arabic): 70, then 67 per part.
pub fn count(text: &str) -> (usize, usize, usize, bool) {
    let sept: Option<usize> = text.chars().map(|c| gsm_code(c).map(|v| v.len())).sum();
    let (n, one, per, uni) = match sept {
        Some(n) => (n, 160, 153, false),
        None => (text.encode_utf16().count(), 70, 67, true),
    };
    let parts = if n <= one { 1 } else { n.div_ceil(per) };
    (n, if parts == 1 { one } else { parts * per }, parts, uni)
}

/// SMS-SUBMIT PDUs for AT+CMGS in PDU mode: (TPDU length, hex with an
/// empty SMSC field so the SIM's centre is used).
pub fn encode(num: &str, text: &str, mref: u8) -> Vec<(usize, String)> {
    let sept: Option<Vec<u8>> = text.chars().map(gsm_code).collect::<Option<Vec<_>>>().map(|v| v.concat());
    let (_, da) = semi_octets(num);
    // parts: (user data bytes, udl, dcs)
    let mut parts: Vec<(Vec<u8>, usize, u8)> = Vec::new();
    match sept {
        Some(s) if s.len() <= 160 => parts.push((pack7(&s, 0), s.len(), 0x00)),
        Some(s) => {
            // 153 septets per part, never splitting an escape pair
            let mut chunks = Vec::new();
            let mut i = 0;
            while i < s.len() {
                let mut e = (i + 153).min(s.len());
                if e < s.len() && s[e - 1] == 0x1B {
                    e -= 1;
                }
                chunks.push(&s[i..e]);
                i = e;
            }
            let n = chunks.len() as u8;
            for (k, c) in chunks.iter().enumerate() {
                let udh = [5u8, 0, 3, mref, n, k as u8 + 1];
                let mut ud = udh.to_vec();
                ud.extend(pack7(c, 1)); // 6 header bytes = 48 bits: 1 fill bit
                parts.push((ud, 7 + c.len(), 0x00));
            }
        }
        None => {
            let u: Vec<u8> = text.encode_utf16().flat_map(|c| c.to_be_bytes()).collect();
            if u.len() <= 140 {
                parts.push((u.clone(), u.len(), 0x08));
            } else {
                let chunks: Vec<&[u8]> = u.chunks(134).collect();
                let n = chunks.len() as u8;
                for (k, c) in chunks.iter().enumerate() {
                    let mut ud = vec![5u8, 0, 3, mref, n, k as u8 + 1];
                    ud.extend_from_slice(c);
                    let l = ud.len();
                    parts.push((ud, l, 0x08));
                }
            }
        }
    }
    let multi = parts.len() > 1;
    parts
        .into_iter()
        .map(|(ud, udl, dcs)| {
            // first octet: SMS-SUBMIT, relative validity, UDHI when split
            let fo = 0x11 | if multi { 0x40 } else { 0 };
            let tp = format!("{fo:02X}00{da}00{dcs:02X}AA{udl:02X}{}", hex(&ud));
            (tp.len() / 2, format!("00{tp}"))
        })
        .collect()
}

// ---------------------------------------------------------------- reading

pub struct Got {
    pub num: String,
    pub date: String,
    pub text: String,
    /// (reference, total, this part) for split messages
    pub part: Option<(u16, u8, u8)>,
    pub sent: bool,
}

fn unhex(s: &str) -> Option<Vec<u8>> {
    let s = s.trim();
    (0..s.len() / 2).map(|i| u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()).collect()
}

fn unpack7(b: &[u8], fill: u32, n: usize) -> Vec<u8> {
    let mut out = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    let mut it = b.iter();
    let mut skip = fill;
    while out.len() < n {
        if bits < 7 + skip {
            match it.next() {
                Some(&x) => {
                    acc |= (x as u32) << bits;
                    bits += 8;
                    continue;
                }
                None => break,
            }
        }
        if skip > 0 {
            acc >>= skip;
            bits -= skip;
            skip = 0;
            continue;
        }
        out.push((acc & 0x7f) as u8);
        acc >>= 7;
        bits -= 7;
    }
    out
}

fn gsm_text(s: &[u8]) -> String {
    let tab: Vec<char> = GSM.chars().collect();
    let mut out = String::new();
    let mut esc = false;
    for &c in s {
        if esc {
            out.push(EXT.iter().find(|e| e.1 == c).map_or(' ', |e| e.0));
            esc = false;
        } else if c == 0x1B {
            esc = true;
        } else {
            out.push(*tab.get(c as usize).unwrap_or(&'?'));
        }
    }
    out
}

fn bcd_num(b: &[u8], digits: usize, toa: u8) -> String {
    if toa & 0x70 == 0x50 {
        // alphanumeric sender (e.g. "Vodafone")
        return gsm_text(&unpack7(b, 0, digits * 4 / 7));
    }
    let mut s = String::new();
    if toa & 0x70 == 0x10 {
        s.push('+');
    }
    for x in b {
        for d in [x & 15, x >> 4] {
            if s.trim_start_matches('+').len() < digits && d < 10 {
                s.push((b'0' + d) as char);
            }
        }
    }
    s
}

/// A PDU from AT+CMGL / AT+CMGR / +CMT (with its SMSC field).
pub fn decode(h: &str) -> Option<Got> {
    let b = unhex(h)?;
    let mut i = 1 + *b.first()? as usize; // skip the SMSC
    let fo = *b.get(i)?;
    i += 1;
    let mti = fo & 3;
    let sent = mti == 1;
    if sent {
        i += 1; // message reference
    }
    let digits = *b.get(i)? as usize;
    let toa = *b.get(i + 1)?;
    let nb = digits.div_ceil(2);
    let num = bcd_num(b.get(i + 2..i + 2 + nb)?, digits, toa);
    i += 2 + nb;
    i += 1; // PID
    let dcs = *b.get(i)?;
    i += 1;
    let mut date = String::new();
    if sent {
        // validity period (relative, one octet) when present
        match (fo >> 3) & 3 {
            2 => i += 1,
            1 | 3 => i += 7,
            _ => {}
        }
    } else {
        let ts = b.get(i..i + 7)?;
        let d = |x: u8| (x & 15) * 10 + (x >> 4);
        date = format!("{:02}/{:02}/{:02},{:02}:{:02}:{:02}", d(ts[0]), d(ts[1]), d(ts[2]), d(ts[3]), d(ts[4]), d(ts[5]));
        i += 7;
    }
    let udl = *b.get(i)? as usize;
    i += 1;
    let ud = b.get(i..)?;
    let mut part = None;
    let mut hdr = 0usize;
    if fo & 0x40 != 0 {
        let l = *ud.first()? as usize;
        hdr = l + 1;
        if hdr > ud.len() {
            return None;
        }
        let mut k = 1;
        while k + 1 < hdr {
            let (id, il) = (ud[k], ud[k + 1] as usize);
            if k + 2 + il > hdr {
                return None;
            }
            let v = ud.get(k + 2..k + 2 + il)?;
            if id == 0 && il == 3 {
                part = Some((v[0] as u16, v[1], v[2]));
            } else if id == 8 && il == 4 {
                part = Some((u16::from_be_bytes([v[0], v[1]]), v[2], v[3]));
            }
            k += 2 + il;
        }
    }
    let alpha = if dcs & 0xC0 == 0 { (dcs >> 2) & 3 } else if dcs & 0xF0 == 0xF0 { (dcs >> 2) & 1 } else { 0 };
    let text = match alpha {
        2 => {
            let u: Vec<u16> = ud.get(hdr..udl.min(ud.len()))?.chunks(2).filter(|c| c.len() == 2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
            String::from_utf16_lossy(&u)
        }
        1 => String::from_utf8_lossy(ud.get(hdr..udl.min(ud.len()))?).into_owned(),
        _ => {
            let fill = if hdr > 0 { ((7 - (hdr * 8) % 7) % 7) as u32 } else { 0 };
            let skip_sept = if hdr > 0 { (hdr * 8).div_ceil(7) } else { 0 };
            gsm_text(&unpack7(ud.get(hdr..)?, fill, udl.saturating_sub(skip_sept)))
        }
    };
    Some(Got { num, date, text, part, sent })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn plain_matches_the_tested_pdu() {
        // the PDU that reached the owner's phone on 2026-11-14
        let p = encode("+201029914996", "WeaverOS test SMS: sending works.", 0);
        assert_eq!(p, vec![(43, "0011000C910201921994690000AA21D772D85E963FA7207A794E074D9B531D685E7693D3EE33E8FE96AFE72E".to_string())]);
    }
    #[test]
    fn round_trips() {
        for t in ["hello [world] €5", "مرحبا بك", &"long message ".repeat(30), &"عربي ".repeat(40)] {
            let parts = encode("+201000000000", t, 7);
            let mut s = String::new();
            for (_, h) in &parts {
                let g = decode(h).unwrap();
                assert!(g.sent);
                assert_eq!(g.num, "+201000000000");
                s.push_str(&g.text);
            }
            assert_eq!(s, t);
        }
    }
    #[test]
    fn malformed_udh_returns_none_without_panicking() {
        // SMS-DELIVER with UDHI (0x44), UDL=0x20, UDHL=0x50 > remaining ud bytes
        assert!(decode("00440481214300002611420100000020500003").is_none());
        // SMS-DELIVER with UDHI, UDHL=0x03, IE length 0x10 exceeding UDHL
        assert!(decode("00440481214300002611420100000006030010AABBCC").is_none());
    }
}
