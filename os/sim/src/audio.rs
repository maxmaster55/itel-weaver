//! Stream simulator audio to WAV, independently of LCD frame cadence.

use crate::media::Decoder;
use std::fs::File;
use std::io::{self, BufWriter, Seek, SeekFrom, Write};
use std::path::Path;
use wp_shell::sound::{Sound, SoundKind, MESSAGE_TONES, RINGTONES, SAMPLE_RATE};

struct PcmVoice {
    decoder: Decoder,
    buffer: Vec<u8>,
    cursor: usize,
    paused: bool,
    volume: u8,
    ended: bool,
}

impl PcmVoice {
    fn next(&mut self) -> i16 {
        if self.paused || self.ended {
            return 0;
        }
        if self.cursor + 2 > self.buffer.len() {
            match self.decoder.block() {
                Some(b) if b.len() >= 2 => {
                    self.buffer = b;
                    self.cursor = 0;
                }
                _ => {
                    self.ended = true;
                    return 0;
                }
            }
        }
        let sample = i16::from_le_bytes([self.buffer[self.cursor], self.buffer[self.cursor + 1]]);
        self.cursor += 2;
        (sample as i32 * self.volume.min(7) as i32 / 7) as i16
    }
}

#[derive(Clone, Copy)]
struct Voice {
    sound: Sound,
    at: u32,
}

impl Voice {
    fn next(&mut self) -> Option<i16> {
        if self.at == self.sound.samples() {
            if self.sound.kind == SoundKind::Alarm {
                self.at = 0;
            } else {
                return None;
            }
        }
        let v = self.sound.sample(self.at);
        self.at += 1;
        Some(v)
    }
}

#[derive(Default)]
struct Mixer {
    alert: Option<Voice>,
    key: Option<Voice>,
    media: Option<PcmVoice>,
}

impl Mixer {
    fn play(&mut self, sound: Sound) {
        let slot = if sound.kind == SoundKind::Keypad { &mut self.key } else { &mut self.alert };
        *slot = Some(Voice { sound, at: 0 });
    }

    fn next(&mut self) -> i16 {
        let mut sample = self.media.as_mut().map_or(0, |m| m.next() as i32);
        for slot in [&mut self.alert, &mut self.key] {
            match slot.as_mut().and_then(Voice::next) {
                Some(v) => sample += v as i32,
                None => *slot = None,
            }
        }
        sample.clamp(i16::MIN as i32, i16::MAX as i32) as i16
    }
}

pub struct Audio {
    mixer: Mixer,
    file: BufWriter<File>,
    samples: u32,
}

impl Audio {
    pub fn new(path: &Path) -> io::Result<Self> {
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(&header(0))?;
        Ok(Self { mixer: Mixer::default(), file, samples: 0 })
    }

    pub fn advance_to(&mut self, time_ms: u32) -> io::Result<()> {
        let target = (time_ms as u64 * SAMPLE_RATE as u64 / 1000) as u32;
        while self.samples < target {
            self.file.write_all(&self.mixer.next().to_le_bytes())?;
            self.samples += 1;
        }
        Ok(())
    }

    pub fn play(&mut self, sound: Sound) {
        self.mixer.play(sound);
    }
    pub fn stop(&mut self) {
        self.mixer.alert = None;
    }

    pub fn open_media(&mut self, decoder: Decoder, paused: bool, volume: u8) {
        self.mixer.media = Some(PcmVoice { decoder, buffer: Vec::new(), cursor: 0, paused, volume, ended: false });
    }
    pub fn close_media(&mut self) {
        self.mixer.media = None;
    }
    pub fn pause_media(&mut self, paused: bool) {
        if let Some(m) = &mut self.mixer.media {
            m.paused = paused;
        }
    }
    pub fn media_volume(&mut self, volume: u8) {
        if let Some(m) = &mut self.mixer.media {
            m.volume = volume;
        }
    }

    pub fn finish(mut self) -> io::Result<()> {
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(self.samples * 2))?;
        self.file.flush()
    }
}

fn header(bytes: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(44);
    h.extend_from_slice(b"RIFF");
    h.extend_from_slice(&(36 + bytes).to_le_bytes());
    h.extend_from_slice(b"WAVEfmt ");
    h.extend_from_slice(&16u32.to_le_bytes());
    h.extend_from_slice(&1u16.to_le_bytes()); // PCM
    h.extend_from_slice(&1u16.to_le_bytes()); // mono
    h.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    h.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    h.extend_from_slice(&2u16.to_le_bytes());
    h.extend_from_slice(&16u16.to_le_bytes());
    h.extend_from_slice(b"data");
    h.extend_from_slice(&bytes.to_le_bytes());
    h
}

pub fn export_bank(dir: &Path) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    for (kind, names, prefix) in
        [(SoundKind::Ringtone, RINGTONES, "ring"), (SoundKind::Message, MESSAGE_TONES, "message")]
    {
        for (tone, name) in names.iter().enumerate() {
            let path = dir.join(format!("{prefix}-{}.wav", name.to_lowercase()));
            let mut audio = Audio::new(&path)?;
            let sound = Sound { kind, tone: tone as u8, volume: 7 };
            audio.play(sound);
            audio.advance_to(sound.duration_ms())?;
            audio.finish()?;
            println!("{}", path.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_ends_alarm_loops_and_stop_cancels_it() {
        let s = Sound { kind: SoundKind::Message, tone: 0, volume: 7 };
        let mut m = Mixer::default();
        m.play(s);
        for _ in 0..s.samples() {
            m.next();
        }
        assert_eq!(m.next(), 0);
        assert!(m.alert.is_none());

        let s = Sound { kind: SoundKind::Alarm, ..s };
        m.play(s);
        let first: Vec<i16> = (0..s.samples()).map(|_| m.next()).collect();
        let second: Vec<i16> = (0..s.samples()).map(|_| m.next()).collect();
        assert_eq!(first, second);
        m.play(Sound { kind: SoundKind::Keypad, ..s });
        assert_eq!(m.alert.unwrap().sound.kind, SoundKind::Alarm);
        m.alert = None;
        m.key = None;
        assert!((0..100).all(|_| m.next() == 0));
    }
}
