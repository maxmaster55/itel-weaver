//! Original WeaverOS earcons. No assets, allocation or floating point in
//! the renderer: platforms can stream mono PCM a small buffer at a time.

use crate::prefs::Prefs;

pub const SAMPLE_RATE: u32 = 22_050;
pub const RINGTONES: [&str; 5] = ["Ember", "Wire", "Strata", "Mote", "Classic"];
pub const MESSAGE_TONES: [&str; 5] = ["Spark", "Ping", "Orbit", "Pixel", "Chime"];
pub const RING_DESCRIPTIONS: [&str; 5] = [
    "warm rising arpeggio",
    "bright signal pulses",
    "layered falling chords",
    "light game-like steps",
    "a familiar two-part bell",
];
pub const MESSAGE_DESCRIPTIONS: [&str; 5] = [
    "a quick upward spark",
    "two clean sonar notes",
    "a small falling orbit",
    "a three-note game cue",
    "a soft resolving bell",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SoundKind {
    Ringtone,
    Message,
    /// Repeats until `Platform::stop_sound`, including in silent mode.
    Alarm,
    Keypad,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sound {
    pub kind: SoundKind,
    pub tone: u8,
    /// 0..=7, bounded again by the renderer.
    pub volume: u8,
}

// Frequencies C4..B6, rounded to Hz. Scores index this table; no pow/sin
// or large sampled waveform is needed on the Cortex-A7.
const HZ: [u32; 36] = [
    262, 277, 294, 311, 330, 349, 370, 392, 415, 440, 466, 494, 523, 554, 587, 622, 659, 698, 740, 784, 831, 880, 932,
    988, 1047, 1109, 1175, 1245, 1319, 1397, 1480, 1568, 1661, 1760, 1865, 1976,
];
const RING_NOTES: [[usize; 8]; 5] = [
    [0, 7, 12, 16, 14, 7, 12, 19],
    [16, 23, 16, 23, 14, 21, 14, 26],
    [19, 14, 10, 7, 17, 12, 9, 5],
    [12, 16, 19, 24, 19, 16, 14, 19],
    [7, 16, 19, 16, 7, 16, 19, 23],
];
const MESSAGE_NOTES: [[usize; 3]; 5] = [[19, 24, 28], [24, 31, 31], [28, 23, 19], [24, 28, 31], [16, 23, 24]];
const STEPS_MS: [u32; 5] = [240, 180, 320, 160, 280];

impl Sound {
    /// Apply mute/volume policy before asking the platform to play.
    pub fn for_prefs(kind: SoundKind, tone: u8, p: &Prefs) -> Option<Self> {
        let volume = match kind {
            SoundKind::Alarm => p.alarm_volume.clamp(1, 7),
            SoundKind::Keypad if !p.keypad_tones => return None,
            SoundKind::Keypad => p.ring_volume.min(3),
            _ => p.ring_volume.min(7),
        };
        if kind != SoundKind::Alarm && (p.silent || volume == 0) {
            return None;
        }
        Some(Self { kind, tone, volume })
    }

    pub fn duration_ms(self) -> u32 {
        match self.kind {
            SoundKind::Keypad => 42,
            SoundKind::Message => 3 * 110 + 220,
            _ => 8 * STEPS_MS[self.tone as usize % 5] + 360,
        }
    }

    pub fn samples(self) -> u32 {
        ms(self.duration_ms())
    }

    /// One phrase, followed by silence. The caller loops alarms at this
    /// boundary; envelopes and the echo have already decayed to zero.
    pub fn sample(self, at: u32) -> i16 {
        if at >= self.samples() || self.volume == 0 {
            return 0;
        }
        let tone = self.tone as usize % 5;
        let v = if self.kind == SoundKind::Keypad {
            note(at, ms(42), HZ[12 + self.tone as usize % 12], 0)
        } else {
            let dry = self.phrase(at, tone);
            let echo = at.checked_sub(ms(105)).map_or(0, |t| self.phrase(t, tone)) / 4;
            dry + echo
        };
        // Enough headroom for the echo and a simultaneous keypad voice.
        (v * self.volume.min(7) as i32 / 28) as i16
    }

    /// The lead note sounding `at_ms` into the phrase: (Hz, ms left of it).
    /// For platforms that can only play one plain tone at a time. None once
    /// the notes are over.
    pub fn lead_note(self, at_ms: u32) -> Option<(u32, u32)> {
        if self.kind == SoundKind::Keypad {
            return (at_ms < 42).then(|| (HZ[12 + self.tone as usize % 12], 42 - at_ms));
        }
        let tone = self.tone as usize % 5;
        let message = self.kind == SoundKind::Message;
        let step = if message { 110 } else { STEPS_MS[tone] };
        let idx = (at_ms / step) as usize;
        if idx >= if message { 3 } else { 8 } {
            return None;
        }
        let pitch = if message { MESSAGE_NOTES[tone][idx] } else { RING_NOTES[tone][idx] };
        Some((HZ[pitch], step - at_ms % step))
    }

    fn phrase(self, at: u32, tone: usize) -> i32 {
        let message = self.kind == SoundKind::Message;
        let step = ms(if message { 110 } else { STEPS_MS[tone] });
        let idx = (at / step) as usize;
        if idx >= if message { 3 } else { 8 } {
            return 0;
        }
        let pitch = if message { MESSAGE_NOTES[tone][idx] } else { RING_NOTES[tone][idx] };
        let t = at % step;
        let lead = note(t, step, HZ[pitch], tone);
        // Quiet lower fifth on the slower, layered sound.
        if tone == 2 {
            (lead * 3 + note(t, step, HZ[pitch.saturating_sub(7)], 0)) / 4
        } else {
            lead
        }
    }
}

fn ms(t: u32) -> u32 {
    t * SAMPLE_RATE / 1000
}

// Parabolic sine approximation, phase in turns (wrapping u32), output
// +/-32768. Fixed-point arithmetic makes exports identical on all hosts.
fn wave(phase: u32) -> i32 {
    let x = (phase >> 16) as i32 - 32768;
    (4 * x as i64 * (32768 - x.abs()) as i64 / 32768) as i32
}

fn note(t: u32, len: u32, hz: u32, timbre: usize) -> i32 {
    if t >= len {
        return 0;
    }
    let phase = (t as u64 * hz as u64 * (1u64 << 32) / SAMPLE_RATE as u64) as u32;
    let base = wave(phase);
    let overtone = wave(phase.wrapping_mul(if timbre == 4 { 3 } else { 2 }));
    let voice = match timbre {
        1 => (base * 3 + overtone) / 4,
        3 => (base * 2 + overtone) / 3,
        4 => (base * 4 + overtone) / 5,
        _ => (base * 7 + overtone) / 8,
    };
    let attack = ms(6).min(len / 4).max(1);
    let release = ms(100).min(len / 2).max(1);
    let envelope = (t * 1024 / attack).min(1024).min((len - 1 - t) * 1024 / release);
    let decay = 1024 - t * 650 / len;
    (voice as i64 * envelope as i64 * decay as i64 / (1024 * 1024)) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_notes_cover_the_phrase_and_then_end() {
        for kind in [SoundKind::Ringtone, SoundKind::Message, SoundKind::Alarm, SoundKind::Keypad] {
            for tone in 0..5 {
                let s = Sound { kind, tone, volume: 7 };
                let mut t = 0;
                let mut notes = 0;
                while let Some((hz, left)) = s.lead_note(t) {
                    assert!((262..=1976).contains(&hz) && left > 0);
                    t += left;
                    notes += 1;
                }
                assert_eq!(notes, match kind { SoundKind::Keypad => 1, SoundKind::Message => 3, _ => 8 });
                assert!(t <= s.duration_ms());
            }
        }
    }

    #[test]
    fn silent_and_zero_volume_mute_everything_except_alarms() {
        let p = Prefs { silent: true, ring_volume: 0, alarm_volume: 0, ..Prefs::default() };
        for kind in [SoundKind::Ringtone, SoundKind::Message, SoundKind::Keypad] {
            assert!(Sound::for_prefs(kind, 0, &p).is_none());
        }
        assert_eq!(Sound::for_prefs(SoundKind::Alarm, 0, &p).unwrap().volume, 1);
        let p = Prefs { keypad_tones: false, ..Prefs::default() };
        assert!(Sound::for_prefs(SoundKind::Keypad, 0, &p).is_none());
    }

    #[test]
    fn every_phrase_is_audible_bounded_and_has_silent_edges() {
        for kind in [SoundKind::Ringtone, SoundKind::Message, SoundKind::Alarm, SoundKind::Keypad] {
            let mut previous = None;
            for tone in 0..5 {
                let s = Sound { kind, tone, volume: 7 };
                assert_eq!(s.sample(0), 0);
                assert_eq!(s.sample(s.samples() - 1), 0);
                assert_eq!(s.sample(s.samples()), 0);
                let mut energy = 0u64;
                let mut fingerprint = 0i64;
                let mut last = 0i32;
                for t in 0..s.samples() {
                    let v = s.sample(t) as i32;
                    assert!(v.abs() < 12_000, "headroom: {kind:?}/{tone}");
                    assert!((v - last).abs() < 8000, "click: {kind:?}/{tone}");
                    energy += v.unsigned_abs() as u64;
                    fingerprint += v as i64 * (t % 7919) as i64;
                    last = v;
                }
                assert!(energy > 100_000);
                assert_ne!(previous, Some(fingerprint), "duplicate tone");
                previous = Some(fingerprint);
            }
        }
    }
}
