//! Voice requests for the Agent screen: record the owner's request from the
//! microphone, pack it small (IMA ADPCM WAV, 16 kHz mono, about 8 KB/s, which
//! ffmpeg, PyAV and so faster-whisper decode), and put it in the repo as a
//! one-file orphan branch `claude/phone-voice-<id>` (git data API: blob,
//! tree, commit, ref) for the cloud agent to fetch and transcribe.
//!
//! The reply branch `claude/phone-agent-<id>` is left to the agent: the voice
//! branch has no history in common with it, so the agent's deliver script
//! (which switches to the reply branch) never sees the audio.

use super::super::recorder::{AlsaMic, MicBackend, MIC_DEVICE};
use super::fail::{self, Fail};
use super::Conf;
use crate::net::{json_q, json_str};
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Longest take; recording stops by itself here.
pub const MAX_S: u64 = 45;
pub const RATE: u32 = 16_000;
/// The file name on the voice branch.
pub const FILE: &str = "voice.wav";

pub fn branch(id: &str) -> String {
    format!("claude/phone-voice-{id}")
}

// ---------------------------------------------------------------- recording

/// A take being recorded: 16-bit PCM WAV in `path`, levels for the meter.
pub struct Rec {
    mic: AlsaMic,
    pub path: PathBuf,
    pub t0: Instant,
    /// recent peak levels 0..=100, newest last
    pub levels: Vec<u8>,
}

impl Rec {
    pub fn start(path: PathBuf) -> Result<Rec, String> {
        if !Path::new(MIC_DEVICE).exists() {
            return Err("No microphone on this build".into());
        }
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let mut mic = AlsaMic::new();
        mic.start(&path, RATE)?;
        Ok(Rec { mic, path, t0: Instant::now(), levels: Vec::new() })
    }
    pub fn secs(&self) -> u64 {
        self.t0.elapsed().as_secs()
    }
    /// Take a level sample for the meter (once a frame); Err when the
    /// capture stopped by itself.
    pub fn sample(&mut self) -> Result<(), String> {
        if let Some(e) = self.mic.failed() {
            return Err(e);
        }
        self.levels.push(self.mic.level());
        let n = self.levels.len();
        if n > 64 {
            self.levels.drain(..n - 64);
        }
        Ok(())
    }
    /// Why the capture stopped by itself, if it did (a call came, busy mic).
    pub fn failed(&mut self) -> Option<String> {
        self.mic.failed()
    }
    /// Stop and return the take's length in seconds (0.0 when empty).
    pub fn stop(mut self) -> f64 {
        self.mic.stop();
        std::fs::metadata(&self.path).map_or(0.0, |m| m.len().saturating_sub(44) as f64 / (RATE as f64 * 2.0))
    }
}

impl Drop for Rec {
    /// Leaving the screen mid-take stops the capture thread.
    fn drop(&mut self) {
        self.mic.stop();
    }
}

/// Read a 16-bit mono PCM WAV written by `AlsaMic` (44-byte header).
pub fn read_pcm(path: &Path) -> Result<Vec<i16>, String> {
    let b = std::fs::read(path).map_err(|e| format!("take: {e}"))?;
    if b.len() < 44 || &b[0..4] != b"RIFF" {
        return Err("take: not a WAV".into());
    }
    Ok(b[44..].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect())
}

/// Bring the take to a healthy level (peak about -3 dBFS, at most 8x gain)
/// after taking out DC; quiet phone-mic takes lose less to ADPCM and
/// transcribe better.
pub fn normalize(s: &mut [i16]) {
    if s.is_empty() {
        return;
    }
    let dc = (s.iter().map(|&v| v as i64).sum::<i64>() / s.len() as i64) as i32;
    let peak = s.iter().map(|&v| (v as i32 - dc).unsigned_abs()).max().unwrap_or(0).max(1);
    // gain in 1/256
    let g = (23_170u32 * 256 / peak).clamp(256, 8 * 256) as i32;
    for v in s.iter_mut() {
        *v = (((*v as i32 - dc) * g) >> 8).clamp(-32768, 32767) as i16;
    }
}

// ---------------------------------------------------------------- IMA ADPCM

/// An already packed take (an IMA ADPCM WAV), to send again as it is.
pub fn packed(path: &Path) -> Option<Vec<u8>> {
    let b = std::fs::read(path).ok()?;
    (b.len() > 60 && &b[0..4] == b"RIFF" && b[20..22] == [0x11, 0]).then_some(b)
}

/// The length of a packed take in seconds, from its fact chunk.
pub fn packed_secs(path: &Path) -> Option<f64> {
    use std::io::Read;
    let mut h = [0u8; 52];
    std::fs::File::open(path).ok()?.read_exact(&mut h).ok()?;
    (&h[0..4] == b"RIFF" && h[20..22] == [0x11, 0] && &h[40..44] == b"fact").then(|| u32::from_le_bytes([h[48], h[49], h[50], h[51]]) as f64 / RATE as f64)
}

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371,
    408, 449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845,
    8630, 9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];
/// Bytes per block and samples per block (the header sample + 2 per byte).
const BLOCK: usize = 512;
const SPB: usize = (BLOCK - 4) * 2 + 1;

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

/// A complete IMA ADPCM WAV (format 0x11, Microsoft/DVI layout) of mono
/// `pcm` at `rate`. The last block is padded with silence; the fact chunk
/// carries the true length.
pub fn adpcm_wav(pcm: &[i16], rate: u32) -> Vec<u8> {
    let blocks = pcm.len().div_ceil(SPB).max(1);
    let data_len = blocks * BLOCK;
    let mut o = Vec::with_capacity(60 + data_len);
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&((4 + 28 + 12 + 8 + data_len) as u32).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&20u32.to_le_bytes());
    o.extend_from_slice(&0x11u16.to_le_bytes());
    o.extend_from_slice(&1u16.to_le_bytes());
    o.extend_from_slice(&rate.to_le_bytes());
    o.extend_from_slice(&((rate as u64 * BLOCK as u64 / SPB as u64) as u32).to_le_bytes());
    o.extend_from_slice(&(BLOCK as u16).to_le_bytes());
    o.extend_from_slice(&4u16.to_le_bytes());
    o.extend_from_slice(&2u16.to_le_bytes());
    o.extend_from_slice(&(SPB as u16).to_le_bytes());
    o.extend_from_slice(b"fact");
    o.extend_from_slice(&4u32.to_le_bytes());
    o.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    o.extend_from_slice(b"data");
    o.extend_from_slice(&(data_len as u32).to_le_bytes());
    let mut st = Ima { pred: 0, idx: 0 };
    let at = |i: usize| pcm.get(i).copied().unwrap_or(0);
    for b in 0..blocks {
        let base = b * SPB;
        // the header sample is the predictor itself
        st.pred = at(base) as i32;
        o.extend_from_slice(&(st.pred as i16).to_le_bytes());
        o.push(st.idx as u8);
        o.push(0);
        for k in 0..(BLOCK - 4) {
            let lo = st.nibble(at(base + 1 + 2 * k));
            let hi = st.nibble(at(base + 2 + 2 * k));
            o.push(lo | (hi << 4));
        }
    }
    o
}

// ---------------------------------------------------------------- upload

fn b64(d: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut o = String::with_capacity(d.len().div_ceil(3) * 4);
    for c in d.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        o.push(A[(n >> 18) as usize & 63] as char);
        o.push(A[(n >> 12) as usize & 63] as char);
        o.push(if c.len() > 1 { A[(n >> 6) as usize & 63] as char } else { '=' });
        o.push(if c.len() > 2 { A[n as usize & 63] as char } else { '=' });
    }
    o
}

fn post(c: &Conf, what: &str, path: &str, body: &str) -> Result<String, Fail> {
    let r = super::remote::call("POST", &c.api(path), &c.gh_json(), body.as_bytes())?;
    if r.code == 422 && path == "git/refs" && r.text().contains("already exists") {
        // a previous try made the branch: same id, same take
        return Ok(String::new());
    }
    if r.code != 201 {
        let mut f = fail::http(what, r.code, &r.text());
        if r.code == 403 || r.code == 404 {
            f.why = "The token can't upload voice (Contents: write)".into();
        }
        return Err(f);
    }
    json_str(&r.text(), "sha").ok_or_else(|| Fail::local("GitHub answered without a sha"))
}

/// Put `wav` on the orphan branch `claude/phone-voice-<id>` as `voice.wav`.
pub fn upload(c: &Conf, id: &str, wav: &[u8]) -> Result<String, Fail> {
    let blob = post(c, "voice blob", "git/blobs", &format!("{{\"content\":\"{}\",\"encoding\":\"base64\"}}", b64(wav)))?;
    let tree = post(c, "voice tree", "git/trees", &format!("{{\"tree\":[{{\"path\":\"{FILE}\",\"mode\":\"100644\",\"type\":\"blob\",\"sha\":\"{blob}\"}}]}}"))?;
    let msg = format!("phone voice request {id}");
    let commit = post(c, "voice commit", "git/commits", &format!("{{\"message\":{},\"tree\":\"{tree}\",\"parents\":[]}}", json_q(&msg)))?;
    let b = branch(id);
    post(c, "voice branch", "git/refs", &format!("{{\"ref\":\"refs/heads/{b}\",\"sha\":\"{commit}\"}}"))?;
    Ok(b)
}

/// Decode an IMA ADPCM WAV made by [`adpcm_wav`] back to 16-bit samples
/// (the music engine plays PCM WAV only), trimmed to the fact chunk's length.
pub fn decode(wav: &[u8]) -> Vec<i16> {
    let Some(data) = wav.windows(4).position(|w| w == b"data").map(|p| p + 8) else { return Vec::new() };
    let fact = wav.windows(4).position(|w| w == b"fact").and_then(|p| wav.get(p + 8..p + 12)).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize);
    let mut out = Vec::new();
    for blk in wav.get(data..).unwrap_or(&[]).chunks(BLOCK).filter(|b| b.len() > 4) {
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
    if let Some(n) = fact {
        out.truncate(n);
    }
    out
}

/// A 16-bit mono PCM WAV of `pcm`.
fn pcm_wav(pcm: &[i16], rate: u32) -> Vec<u8> {
    let n = pcm.len() as u32 * 2;
    let mut o = Vec::with_capacity(44 + n as usize);
    o.extend_from_slice(b"RIFF");
    o.extend_from_slice(&(36 + n).to_le_bytes());
    o.extend_from_slice(b"WAVEfmt ");
    o.extend_from_slice(&16u32.to_le_bytes());
    o.extend_from_slice(&[1, 0, 1, 0]);
    o.extend_from_slice(&rate.to_le_bytes());
    o.extend_from_slice(&(rate * 2).to_le_bytes());
    o.extend_from_slice(&[2, 0, 16, 0]);
    o.extend_from_slice(b"data");
    o.extend_from_slice(&n.to_le_bytes());
    for s in pcm {
        o.extend_from_slice(&s.to_le_bytes());
    }
    o
}

/// A packed take as a PCM WAV at `out`, to play it.
pub fn playable(packed: &Path, out: &Path) -> Result<(), String> {
    let b = std::fs::read(packed).map_err(|e| format!("recording: {e}"))?;
    let pcm = decode(&b);
    if pcm.is_empty() {
        return Err("the recording is empty".into());
    }
    std::fs::write(out, pcm_wav(&pcm, RATE)).map_err(|e| format!("recording: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pcm_wav_reads_back() {
        let s: Vec<i16> = (0..100).map(|i| i * 3 - 150).collect();
        let d = std::env::temp_dir().join("wtui-pcm-test.wav");
        std::fs::write(&d, pcm_wav(&s, RATE)).unwrap();
        assert_eq!(read_pcm(&d).unwrap(), s);
        // the packed take decodes to its own length
        assert_eq!(decode(&adpcm_wav(&s, RATE)).len(), s.len());
    }

    #[test]
    fn adpcm_round_trip() {
        let pcm: Vec<i16> = (0..40_000).map(|i| ((i as f32 * 0.07).sin() * 9000.0 + (i as f32 * 0.31).sin() * 3000.0) as i16).collect();
        let wav = adpcm_wav(&pcm, RATE);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(wav.len(), 60 + pcm.len().div_ceil(SPB) * BLOCK);
        let back = decode(&wav);
        let err: f64 = pcm.iter().zip(&back).map(|(a, b)| ((*a as f64) - (*b as f64)).powi(2)).sum::<f64>() / pcm.len() as f64;
        let sig: f64 = pcm.iter().map(|a| (*a as f64).powi(2)).sum::<f64>() / pcm.len() as f64;
        let snr = 10.0 * (sig / err).log10();
        assert!(snr > 20.0, "snr {snr}");
    }

    #[test]
    fn packed_header() {
        let d = std::env::temp_dir().join("wtui-voice-test.wav");
        std::fs::write(&d, adpcm_wav(&vec![0i16; 32_000], RATE)).unwrap();
        assert_eq!(packed_secs(&d), Some(2.0));
        assert!(packed(&d).is_some());
        let _ = std::fs::remove_file(d);
    }

    #[test]
    fn base64() {
        assert_eq!(b64(b"Man"), "TWFu");
        assert_eq!(b64(b"Ma"), "TWE=");
        assert_eq!(b64(b"M"), "TQ==");
    }

    /// The real upload, from the PC (creates claude/phone-voice-<VOICE_ID>;
    /// delete it afterwards): VOICE_FILE=x.wav VOICE_ID=pc-test GH_REPO=o/r
    /// GH_TOKEN=... cargo test --release voice::tests::upload_live -- --ignored
    #[test]
    #[ignore]
    fn upload_live() {
        let e = |k: &str| std::env::var(k).unwrap();
        let c = Conf { repo: e("GH_REPO"), github_token: e("GH_TOKEN"), github_api: "https://api.github.com".into(), ..Default::default() };
        let wav = std::fs::read(e("VOICE_FILE")).unwrap();
        let t = Instant::now();
        let b = upload(&c, &e("VOICE_ID"), &wav).unwrap();
        eprintln!("{b}: {} bytes in {:.1} s", wav.len(), t.elapsed().as_secs_f32());
    }

    /// Encode a 16-bit PCM WAV the way the phone does:
    /// VOICE_IN=in.wav VOICE_OUT=out.wav cargo test voice::tests::encode_file -- --ignored
    #[test]
    #[ignore]
    fn encode_file() {
        let i = std::env::var("VOICE_IN").unwrap();
        let mut s = read_pcm(Path::new(&i)).unwrap();
        normalize(&mut s);
        std::fs::write(std::env::var("VOICE_OUT").unwrap(), adpcm_wav(&s, RATE)).unwrap();
    }
}
