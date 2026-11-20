//! IMA ADPCM (WAV format 0x11, Microsoft/DVI layout, mono, 512-byte blocks):
//! 4 bits a sample, 8 KB/s at 16 kHz. Voice takes and Recorder files are
//! encoded to this while they are recorded and kept in RAM, so the card gets
//! one write instead of a 32 KB/s stream (docs/design-rune-drawer-claude.md
//! 1.6); the Agent uploads the same bytes, and the media player decodes
//! them ([`decode_block`]).

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371,
    408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845,
    8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
/// Bytes per block.
pub const BLOCK: usize = 512;
/// Samples per block (the header sample + 2 per byte).
pub const SPB: usize = (BLOCK - 4) * 2 + 1;
/// Bytes before the first block.
pub const HEADER: usize = 60;
/// WAV format tag.
pub const FORMAT: u16 = 0x11;

struct Ima {
    pred: i32,
    idx: i32,
}

impl Ima {
    fn nibble(&mut self, s: i16) -> u8 {
        let step = STEPS[self.idx as usize];
        let mut diff = s as i32 - self.pred;
        let mut n = 0u8;
        if diff < 0 {
            n = 8;
            diff = -diff;
        }
        let mut vp = step >> 3;
        if diff >= step {
            n |= 4;
            diff -= step;
            vp += step;
        }
        if diff >= step >> 1 {
            n |= 2;
            diff -= step >> 1;
            vp += step >> 1;
        }
        if diff >= step >> 2 {
            n |= 1;
            vp += step >> 2;
        }
        self.pred = if n & 8 != 0 { self.pred - vp } else { self.pred + vp }.clamp(-32768, 32767);
        self.idx = (self.idx + INDEX[(n & 7) as usize]).clamp(0, 88);
        n
    }
}

/// The 60-byte WAV header of `samples` samples in `blocks` blocks (the fact
/// chunk carries the true length; the last block is padded with silence).
pub fn header(rate: u32, samples: usize, blocks: usize) -> [u8; HEADER] {
    let data_len = blocks * BLOCK;
    let mut o = Vec::with_capacity(HEADER);
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&((HEADER - 8 + data_len) as u32).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&20u32.to_le_bytes());
    o.extend_from_slice(&FORMAT.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&rate.to_le_bytes());
    o.extend_from_slice(&((rate as u64 * BLOCK as u64 / SPB as u64) as u32).to_le_bytes());
    o.extend_from_slice(&(BLOCK as u16).to_le_bytes());
    o.extend_from_slice(&4u16.to_le_bytes());
    o.extend_from_slice(&2u16.to_le_bytes());
    o.extend_from_slice(&(SPB as u16).to_le_bytes());
    o.extend_from_slice(b"fact");
    o.extend_from_slice(&4u32.to_le_bytes());
    o.extend_from_slice(&(samples as u32).to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&(data_len as u32).to_le_bytes());
    let mut h = [0u8; HEADER];
    h.copy_from_slice(&o);
    h
}

/// A streaming encoder: `push` samples as they come, `take` the finished
/// blocks, `finish` at the end. Its output after the header is byte for
/// byte what [`adpcm_wav`] makes of the same samples, however they are cut
/// into pushes.
pub struct Encoder {
    st: Ima,
    /// the block being filled
    pend: Vec<i16>,
    out: Vec<u8>,
    blocks: usize,
    samples: usize,
}

impl Default for Encoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Encoder {
    pub fn new() -> Encoder {
        Encoder { st: Ima { pred: 0, idx: 0 }, pend: Vec::with_capacity(SPB), out: Vec::new(), blocks: 0, samples: 0 }
    }
    pub fn push(&mut self, s: &[i16]) {
        self.samples += s.len();
        let mut s = s;
        while !s.is_empty() {
            let k = (SPB - self.pend.len()).min(s.len());
            self.pend.extend_from_slice(&s[..k]);
            s = &s[k..];
            if self.pend.len() == SPB {
                self.block();
            }
        }
    }
    fn block(&mut self) {
        // the header sample is the predictor itself
        self.st.pred = self.pend[0] as i32;
        self.out.extend_from_slice(&(self.st.pred as i16).to_le_bytes());
        self.out.push(self.st.idx as u8);
        self.out.push(0);
        for k in 0..(BLOCK - 4) {
            let lo = self.st.nibble(self.pend[1 + 2 * k]);
            let hi = self.st.nibble(self.pend[2 + 2 * k]);
            self.out.push(lo | (hi << 4));
        }
        self.pend.clear();
        self.blocks += 1;
    }
    /// Pad the last block with silence (or make the one block of an empty take).
    pub fn finish(&mut self) {
        if !self.pend.is_empty() || self.blocks == 0 {
            self.pend.resize(SPB, 0);
            self.block();
        }
    }
    /// The encoded blocks so far (the buffer is emptied).
    pub fn take(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.out)
    }
    /// Encoded bytes waiting in `take`.
    pub fn ready(&self) -> usize {
        self.out.len()
    }
    pub fn samples(&self) -> usize {
        self.samples
    }
    pub fn blocks(&self) -> usize {
        self.blocks
    }
}

/// A complete IMA ADPCM WAV of mono `pcm` at `rate`.
pub fn adpcm_wav(pcm: &[i16], rate: u32) -> Vec<u8> {
    let mut e = Encoder::new();
    e.push(pcm);
    e.finish();
    let mut o = Vec::with_capacity(HEADER + e.ready());
    o.extend_from_slice(&header(rate, e.samples(), e.blocks()));
    o.extend_from_slice(&e.take());
    o
}

/// The samples of one block (`BLOCK` bytes, or a shorter tail), appended to
/// `out`: the header sample, then two per byte.
pub fn decode_block(blk: &[u8], out: &mut Vec<i16>) {
    if blk.len() <= 4 {
        return;
    }
    let mut pred = i16::from_le_bytes([blk[0], blk[1]]) as i32;
    let mut idx = (blk[2] as i32).clamp(0, 88);
    out.push(pred as i16);
    for &byte in &blk[4..] {
        for n in [byte & 15, byte >> 4] {
            let step = STEPS[idx as usize];
            let mut vp = step >> 3;
            if n & 4 != 0 {
                vp += step;
            }
            if n & 2 != 0 {
                vp += step >> 1;
            }
            if n & 1 != 0 {
                vp += step >> 2;
            }
            pred = if n & 8 != 0 { pred - vp } else { pred + vp }.clamp(-32768, 32767);
            idx = (idx + INDEX[(n & 7) as usize]).clamp(0, 88);
            out.push(pred as i16);
        }
    }
}

/// Decode an IMA ADPCM WAV made by [`adpcm_wav`] back to 16-bit samples,
/// trimmed to the fact chunk's length.
pub fn decode(wav: &[u8]) -> Vec<i16> {
    let Some(data) = wav.windows(4).position(|w| w == b"data").map(|p| p + 8) else { return Vec::new() };
    let fact = wav.windows(4).position(|w| w == b"fact").and_then(|p| wav.get(p + 8..p + 12)).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let mut out = Vec::new();
    for blk in wav.get(data..).unwrap_or(&[]).chunks(BLOCK) {
        decode_block(blk, &mut out);
    }
    if let Some(n) = fact {
        out.truncate(n);
    }
    out
}

/// Bring the take to a healthy level (peak about -3 dBFS, at most 8x gain)
/// after taking out DC; quiet phone-mic takes lose less to ADPCM and
/// transcribe better. True when the gain was worth a new encode (over 1.2x).
pub fn normalize(s: &mut [i16]) -> bool {
    if s.is_empty() {
        return false;
    }
    let dc = (s.iter().map(|&v| v as i64).sum::<i64>() / s.len() as i64) as i32;
    let peak = s.iter().map(|&v| (v as i32 - dc).unsigned_abs()).max().unwrap_or(0).max(1);
    // gain in 1/256
    let g = (23_170u32 * 256 / peak).clamp(256, 8 * 256) as i32;
    for v in s.iter_mut() {
        *v = (((*v as i32 - dc) * g) >> 8).clamp(-32768, 32767) as i16;
    }
    g > 307
}

#[cfg(test)]
mod tests {
    use super::*;

    fn signal(n: usize) -> Vec<i16> {
        (0..n).map(|i| ((i as f32 * 0.07).sin() * 9000.0 + (i as f32 * 0.31).sin() * 3000.0) as i16).collect()
    }
    fn fnv(b: &[u8]) -> u64 {
        b.iter().fold(0xcbf29ce484222325u64, |h, &x| (h ^ x as u64).wrapping_mul(0x100000001b3))
    }
    fn snr_db(a: &[i16], b: &[i16]) -> f64 {
        let err: f64 = a.iter().zip(b).map(|(x, y)| ((*x as f64) - (*y as f64)).powi(2)).sum::<f64>() / a.len() as f64;
        let sig: f64 = a.iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / a.len() as f64;
        10.0 * (sig / err.max(1e-9)).log10()
    }

    /// Made by the batch encoder this one replaced (voice.rs, before the
    /// stream encoder): the bytes did not change.
    #[test]
    fn output_is_what_the_old_encoder_made() {
        let w = adpcm_wav(&signal(5000), 16000);
        assert_eq!((fnv(&w), w.len()), (0x49609611cdb1807d, 2620));
    }

    #[test]
    fn the_stream_encoder_equals_adpcm_wav_for_any_cut() {
        for n in [0usize, 1, 5, SPB - 1, SPB, SPB + 1, 3 * SPB, 3 * SPB + 17, 40_000] {
            let pcm = signal(n);
            let whole = adpcm_wav(&pcm, 16000);
            for cut in [1usize, 7, 320, 800, SPB, 5000] {
                let mut e = Encoder::new();
                let mut body = Vec::new();
                for c in pcm.chunks(cut) {
                    e.push(c);
                    body.extend(e.take()); // drained as it goes, as a recorder does
                }
                e.finish();
                body.extend(e.take());
                let mut w = header(16000, e.samples(), e.blocks()).to_vec();
                w.extend(body);
                assert_eq!(w, whole, "n {n} cut {cut}");
            }
        }
    }

    #[test]
    fn round_trip_keeps_length_and_quality() {
        let pcm = signal(40_000);
        let wav = adpcm_wav(&pcm, 16000);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(wav.len(), HEADER + pcm.len().div_ceil(SPB) * BLOCK);
        let back = decode(&wav);
        assert_eq!(back.len(), pcm.len());
        let snr = snr_db(&pcm, &back);
        assert!(snr > 20.0, "snr {snr}");
        // 4 bits a sample: a quarter of the PCM, 8 KB/s at 16 kHz
        assert!(wav.len() * 4 < pcm.len() * 2 + 4 * (HEADER + BLOCK));
    }

    #[test]
    fn speech_like_noise_and_silence_survive() {
        // a decaying chirp with a silent gap, like a word and a pause
        let pcm: Vec<i16> = (0..32_000)
            .map(|i| {
                let t = i as f32 / 16000.0;
                if (8000..16000).contains(&i) { 0 } else { ((t * (300.0 + 900.0 * t)).sin() * 12000.0 * (-(t % 0.5) * 3.0).exp()) as i16 }
            })
            .collect();
        let back = decode(&adpcm_wav(&pcm, 16000));
        assert_eq!(back.len(), pcm.len());
        assert!(snr_db(&pcm, &back) > 18.0);
        // the silence stays quiet
        assert!(back[8200..15800].iter().all(|v| v.abs() < 40));
    }

    #[test]
    fn a_quiet_take_is_levelled_and_a_loud_one_left_alone() {
        let mut quiet: Vec<i16> = signal(8000).iter().map(|v| v / 4).collect();
        assert!(normalize(&mut quiet));
        let peak = quiet.iter().map(|v| v.unsigned_abs()).max().unwrap();
        assert!((20_000..24_000).contains(&peak), "{peak}");
        let mut loud = signal(8000);
        loud[3] = 23_000;
        assert!(!normalize(&mut loud));
        assert!(!normalize(&mut []));
    }

    #[test]
    fn an_empty_take_is_one_silent_block() {
        let w = adpcm_wav(&[], 16000);
        assert_eq!(w.len(), HEADER + BLOCK);
        assert!(decode(&w).is_empty());
    }
}
