//! Minimal animated GIF writer with a fixed 6x7x6 colour cube and LZW.
//! Identical consecutive frames are merged into one longer frame.

use std::collections::HashMap;

pub struct Gif {
    w: u16,
    h: u16,
    out: Vec<u8>,
    last: Option<Vec<u8>>,
    last_delay: u16,
}

fn index(p: u16) -> u8 {
    let [r, g, b] = wp_living::fb::rgb888(p);
    let r = (r as u32 * 5 + 127) / 255;
    let g = (g as u32 * 6 + 127) / 255;
    let b = (b as u32 * 5 + 127) / 255;
    (r * 42 + g * 6 + b) as u8
}

impl Gif {
    pub fn new(w: u16, h: u16) -> Self {
        let mut out = b"GIF89a".to_vec();
        out.extend_from_slice(&w.to_le_bytes());
        out.extend_from_slice(&h.to_le_bytes());
        out.extend_from_slice(&[0xF7, 0, 0]); // global table, 256 entries
        for i in 0..256u32 {
            let (r, g, b) = if i < 252 { (i / 42, i / 6 % 7, i % 6) } else { (0, 0, 0) };
            out.extend_from_slice(&[(r * 255 / 5) as u8, (g * 255 / 6) as u8, (b * 255 / 5) as u8]);
        }
        // Loop forever.
        out.extend_from_slice(&[0x21, 0xFF, 0x0B]);
        out.extend_from_slice(b"NETSCAPE2.0");
        out.extend_from_slice(&[3, 1, 0, 0, 0]);
        Gif { w, h, out, last: None, last_delay: 0 }
    }

    /// Add a frame shown for `cs` hundredths of a second.
    pub fn frame(&mut self, px: &[u16], cs: u16) {
        let idx: Vec<u8> = px.iter().map(|&p| index(p)).collect();
        if self.last.as_ref() == Some(&idx) {
            self.last_delay = self.last_delay.saturating_add(cs); // >10 min static screen
            return;
        }
        self.flush();
        self.last = Some(idx);
        self.last_delay = cs;
    }

    fn flush(&mut self) {
        let Some(idx) = self.last.take() else { return };
        let d = self.last_delay.max(2);
        self.out.extend_from_slice(&[0x21, 0xF9, 4, 0, (d & 0xff) as u8, (d >> 8) as u8, 0, 0]);
        self.out.push(0x2C);
        self.out.extend_from_slice(&[0, 0, 0, 0]);
        self.out.extend_from_slice(&self.w.to_le_bytes());
        self.out.extend_from_slice(&self.h.to_le_bytes());
        self.out.push(0);
        self.out.push(8);
        let data = lzw(&idx);
        for c in data.chunks(255) {
            self.out.push(c.len() as u8);
            self.out.extend_from_slice(c);
        }
        self.out.push(0);
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.flush();
        self.out.push(0x3B);
        self.out
    }
}

fn lzw(data: &[u8]) -> Vec<u8> {
    let clear = 256u32;
    let eoi = 257u32;
    let mut out = Vec::new();
    let (mut acc, mut nbits) = (0u32, 0u32);
    let mut size = 9u32;
    let mut emit = |code: u32, size: u32, out: &mut Vec<u8>| {
        acc |= code << nbits;
        nbits += size;
        while nbits >= 8 {
            out.push(acc as u8);
            acc >>= 8;
            nbits -= 8;
        }
    };
    let mut dict: HashMap<(u32, u8), u32> = HashMap::new();
    let mut next = 258u32;
    emit(clear, size, &mut out);
    let mut cur = data[0] as u32;
    for &b in &data[1..] {
        if let Some(&c) = dict.get(&(cur, b)) {
            cur = c;
            continue;
        }
        emit(cur, size, &mut out);
        if next < 4096 {
            dict.insert((cur, b), next);
            next += 1;
            if next > (1 << size) && size < 12 {
                size += 1;
            }
        } else {
            emit(clear, size, &mut out);
            dict.clear();
            next = 258;
            size = 9;
        }
        cur = b as u32;
    }
    emit(cur, size, &mut out);
    emit(eoi, size, &mut out);
    if nbits > 0 {
        out.push(acc as u8);
    }
    out
}
