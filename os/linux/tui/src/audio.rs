//! Sound for the Linux build: the shell's synthesized sounds (os/shell
//! sound.rs, 22050 Hz mono) mixed like the simulator does and written to the
//! phone's ALSA PCM (ums9117-audio.c, /dev/snd/pcmC0D0p) with plain ioctls
//! and write(2): the program is static, so there is no alsa-lib.
//!
//! A thread owns the device. `Player::play` only sends it a message, so the
//! interface never waits for the codec (its power-up sleeps about 50 ms) or
//! for the device's buffer. The device is opened for the first sound and
//! closed again after `LINGER_MS` of silence, which powers the codec and
//! the speaker amplifier down (the driver does that on close).
//!
//! In a call stock's audio stack (in mocord) owns the codec and the VBC
//! (docs/42 "Calls"). The driver only guards capture against that: opening
//! the playback PCM resets the VBC and the codec, and closing it resets the
//! VBC again, powers the codec off and writes back the ADI registers it saw
//! before. So nothing may hold or open the playback PCM from the moment a
//! call is answered or dialled until every call has ended: [`call_audio`].

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::pcm::{PcmSource, StreamState};
use crate::sound::{Sound, SoundKind, SAMPLE_RATE};

/// Frames per period: 960 bytes, a whole number of the driver's 320-byte
/// DMA blocks, about 22 ms.
pub const PERIOD_FRAMES: usize = 480;
const PERIODS: u32 = 4;
/// Keep the device open (playing silence) this long after the last sound,
/// so key tones in a row do not power the amplifier up and down each time.
const LINGER_MS: u32 = 2000;
/// The shell leaves headroom for an echo and a second voice (a full-volume
/// phrase peaks near a quarter of full scale); the phone's speaker is small.
const GAIN: i32 = 2;

// ------------------------------------------------------------ mixing

#[derive(Clone, Copy)]
struct Voice {
    sound: Sound,
    at: u32,
}

impl Voice {
    fn next(&mut self) -> Option<i16> {
        if self.at >= self.sound.samples() {
            if self.sound.kind == SoundKind::Alarm {
                self.at = 0; // alarms repeat until stop_sound
            } else {
                return None;
            }
        }
        let v = self.sound.sample(self.at);
        self.at += 1;
        Some(v)
    }
}

/// One alert (ringtone, message tone, alarm) and one keypad tone at a time,
/// as in os/sim/src/audio.rs.
#[derive(Default)]
pub struct Mixer {
    alert: Option<Voice>,
    key: Option<Voice>,
    /// a decoded file being played (the Files audio viewer)
    stream: Option<Stream>,
    /// vibration: this phone has no separate motor driver in use; its
    /// speaker is a multi-function device that shakes on a low tone (stock
    /// MMISRVAUD_StartVibrate plays it as audio)
    buzz: Option<Buzz>,
}

struct Buzz {
    /// phase step per sample, 2^32 = one cycle
    step: u32,
    phase: u32,
    /// samples left
    left: u32,
    at: u32,
}

/// Fade in and out over 5 ms so the buzz starts and stops without a click.
const BUZZ_FADE: u32 = SAMPLE_RATE / 200;
/// Buzz amplitude (full scale 32767). 30000 shook far too hard (owner,
/// 2026-11-15); a quarter of it is a normal phone buzz.
const BUZZ_LEVEL: f32 = 7500.0;

impl Buzz {
    fn next(&mut self) -> Option<i32> {
        if self.left == 0 {
            return None;
        }
        let x = (self.phase as f32 / 4294967296.0) * std::f32::consts::TAU;
        self.phase = self.phase.wrapping_add(self.step);
        let env = (self.at.min(self.left).min(BUZZ_FADE) as f32) / BUZZ_FADE as f32;
        self.at += 1;
        self.left -= 1;
        Some((x.sin() * env * BUZZ_LEVEL) as i32)
    }
}

struct Stream {
    src: Box<dyn PcmSource>,
    st: Arc<StreamState>,
    buf: Vec<i16>,
    at: usize,
}

impl Stream {
    fn next(&mut self) -> i32 {
        use std::sync::atomic::Ordering::Relaxed;
        let jump = self.st.seek_to.swap(0, Relaxed);
        if jump > 0 {
            if self.src.seek(jump - 1) {
                self.st.frames.store((jump as u64 - 1) * SAMPLE_RATE as u64, Relaxed);
            }
            self.buf.clear();
            self.at = 0;
        }
        if self.st.paused.load(Relaxed) {
            return 0;
        }
        if self.at >= self.buf.len() {
            self.buf.resize(1024, 0);
            let n = self.src.read(&mut self.buf);
            self.buf.truncate(n);
            self.at = 0;
            if n == 0 {
                self.st.done.store(true, Relaxed);
                return i32::MIN;
            }
        }
        let v = self.buf[self.at] as i32;
        self.at += 1;
        self.st.frames.fetch_add(1, Relaxed);
        v * self.st.vol.load(Relaxed).min(8) as i32 / 8
    }
}

impl Mixer {
    pub fn play(&mut self, sound: Sound) {
        let slot = if sound.kind == SoundKind::Keypad { &mut self.key } else { &mut self.alert };
        *slot = Some(Voice { sound, at: 0 });
    }

    /// `Platform::stop_sound`: the alert stops, a key tone plays out.
    pub fn stop(&mut self) {
        self.alert = None;
    }

    pub fn idle(&self) -> bool {
        let stream_active = self.stream.as_ref().is_some_and(|s| !s.st.paused.load(std::sync::atomic::Ordering::Relaxed) && !s.st.stop.load(std::sync::atomic::Ordering::Relaxed));
        self.alert.is_none() && self.key.is_none() && !stream_active && self.buzz.is_none()
    }

    /// Shake at `hz` for `ms` (0 = stop).
    pub fn buzz(&mut self, hz: u32, ms: u32) {
        let step = ((hz as u64) << 32) / SAMPLE_RATE as u64;
        let left = (ms as u64 * SAMPLE_RATE as u64 / 1000) as u32;
        match self.buzz.as_mut() {
            // already shaking at this pitch: just run longer (no new fade-in)
            Some(b) if ms > 0 && b.step == step as u32 => b.left = b.left.max(left),
            // stop with a fade-out instead of a click
            Some(b) if ms == 0 => b.left = b.left.min(BUZZ_FADE),
            _ => self.buzz = (ms > 0 && hz > 0).then_some(Buzz { step: step as u32, phase: 0, left, at: 0 }),
        }
    }

    pub fn stream(&mut self, src: Box<dyn PcmSource>, st: Arc<StreamState>) {
        self.stream = Some(Stream { src, st, buf: Vec::new(), at: 0 });
    }

    /// The device failed: tell the screen the sound is over.
    fn end_stream(&mut self) {
        if let Some(s) = self.stream.take() {
            s.st.done.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }


    fn next(&mut self) -> i16 {
        let mut sample = 0i32;
        for slot in [&mut self.alert, &mut self.key] {
            match slot.as_mut().and_then(Voice::next) {
                Some(v) => sample += v as i32,
                None => *slot = None,
            }
        }
        let mut sample = sample * GAIN;
        if let Some(b) = self.buzz.as_mut() {
            match b.next() {
                Some(v) => sample += v,
                None => self.buzz = None,
            }
        }
        if let Some(s) = self.stream.as_mut() {
            if s.st.stop.load(std::sync::atomic::Ordering::Relaxed) {
                self.stream = None;
            } else {
                let v = s.next();
                if v == i32::MIN {
                    self.stream = None; // the file ended
                } else {
                    sample += v;
                }
            }
        }
        sample.clamp(i16::MIN as i32, i16::MAX as i32) as i16
    }

    /// Fill `out` (S16_LE mono) with the next samples; silence once idle.
    pub fn render(&mut self, out: &mut [u8]) {
        for frame in out.chunks_exact_mut(2) {
            frame.copy_from_slice(&self.next().to_le_bytes());
        }
    }
}

// ------------------------------------------------------------ the PCM device

/// `struct snd_interval` (sound/asound.h).
#[repr(C)]
#[derive(Clone, Copy)]
struct Interval {
    min: u32,
    max: u32,
    /// bit 0 openmin, 1 openmax, 2 integer, 3 empty
    flags: u32,
}

/// `struct snd_pcm_hw_params` (sound/asound.h): 604 bytes on 32-bit ARM.
#[repr(C)]
pub(crate) struct HwParams {
    flags: u32,
    /// access, format, subformat
    masks: [[u32; 8]; 3],
    mres: [[u32; 8]; 5],
    /// sample bits, frame bits, channels, rate, period time, period size,
    /// period bytes, periods, buffer time, buffer size, buffer bytes, tick
    intervals: [Interval; 12],
    ires: [Interval; 9],
    rmask: u32,
    cmask: u32,
    info: u32,
    msbits: u32,
    rate_num: u32,
    rate_den: u32,
    fifo_size: std::ffi::c_ulong,
    reserved: [u8; 64],
}

const MASK_ACCESS: usize = 0;
const MASK_FORMAT: usize = 1;
const ACCESS_RW_INTERLEAVED: u32 = 3;
const FORMAT_S16_LE: u32 = 2;
const IV_CHANNELS: usize = 2;
const IV_RATE: usize = 3;
const IV_PERIOD_SIZE: usize = 5;
const IV_PERIODS: usize = 7;

/// _IOWR('A', 0x11, struct snd_pcm_hw_params)
pub(crate) const fn ioctl_hw_params() -> std::ffi::c_ulong {
    ((3u32 << 30) | ((std::mem::size_of::<HwParams>() as u32) << 16) | (0x41 << 8) | 0x11) as std::ffi::c_ulong
}
pub(crate) const IOCTL_PREPARE: std::ffi::c_ulong = 0x4140; // _IO('A', 0x40)
const IOCTL_DRAIN: std::ffi::c_ulong = 0x4144; // _IO('A', 0x44)
const EPIPE: i32 = 32;

/// What `weaveros` asks the device for: S16_LE, mono, the shell's rate.
pub(crate) fn hw_params(rate: u32, period_frames: u32, periods: u32) -> HwParams {
    let any = Interval { min: 0, max: u32::MAX, flags: 0 };
    let exact = |v: u32| Interval { min: v, max: v, flags: 4 };
    let mut p = HwParams {
        flags: 0,
        masks: [[u32::MAX; 8]; 3],
        mres: [[u32::MAX; 8]; 5],
        intervals: [any; 12],
        ires: [any; 9],
        rmask: u32::MAX,
        cmask: 0,
        info: u32::MAX,
        msbits: 0,
        rate_num: 0,
        rate_den: 0,
        fifo_size: 0,
        reserved: [0; 64],
    };
    p.masks[MASK_ACCESS] = [0; 8];
    p.masks[MASK_ACCESS][0] = 1 << ACCESS_RW_INTERLEAVED;
    p.masks[MASK_FORMAT] = [0; 8];
    p.masks[MASK_FORMAT][0] = 1 << FORMAT_S16_LE;
    p.intervals[IV_CHANNELS] = exact(1);
    p.intervals[IV_RATE] = exact(rate);
    p.intervals[IV_PERIOD_SIZE] = exact(period_frames);
    p.intervals[IV_PERIODS] = exact(periods);
    p
}

/// The opened PCM. Dropping it lets the buffer play out and closes the
/// device.
struct Pcm {
    file: File,
}

impl Pcm {
    /// Open the device and set the format. This does not power the codec
    /// (the driver does that in PREPARE), so it also serves as the check
    /// that the node really is the phone's PCM.
    fn configure(path: &Path) -> io::Result<File> {
        let file = OpenOptions::new().write(true).open(path)?;
        let mut p = hw_params(SAMPLE_RATE, PERIOD_FRAMES as u32, PERIODS);
        // SAFETY: `p` is a live, correctly sized snd_pcm_hw_params.
        if unsafe { libc::ioctl(file.as_raw_fd(), ioctl_hw_params() as _, &mut p as *mut HwParams) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(file)
    }

    fn open(path: &Path) -> io::Result<Self> {
        let file = Self::configure(path)?;
        // SAFETY: PREPARE takes no argument.
        if unsafe { libc::ioctl(file.as_raw_fd(), IOCTL_PREPARE as _) } < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { file })
    }
}

impl Write for Pcm {
    /// Whole frames only. After an underrun (EPIPE) the stream is prepared
    /// again and the write repeated once.
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match self.file.write(buf) {
            Err(e) if e.raw_os_error() == Some(EPIPE) => {
                // SAFETY: PREPARE takes no argument.
                if unsafe { libc::ioctl(self.file.as_raw_fd(), IOCTL_PREPARE as _) } < 0 {
                    return Err(io::Error::last_os_error());
                }
                self.file.write(buf)
            }
            r => r,
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Pcm {
    fn drop(&mut self) {
        // SAFETY: DRAIN takes no argument; an error only means nothing was queued.
        unsafe { libc::ioctl(self.file.as_raw_fd(), IOCTL_DRAIN as _) };
    }
}

// ------------------------------------------------------------ calls

/// "A call owns the codec", and how many players hold the PCM open now.
pub struct CallGate {
    on: AtomicBool,
    open: AtomicUsize,
}

impl CallGate {
    pub const fn new() -> Self {
        Self { on: AtomicBool::new(false), open: AtomicUsize::new(0) }
    }
    pub fn on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }
    /// Some player holds the PCM open now.
    pub fn held(&self) -> bool {
        self.open.load(Ordering::SeqCst) > 0
    }
    /// Count a holder outside this process (a card app asked to let go of
    /// the PCM, launcher.rs): a call's `call_audio(true)` waits for it too.
    /// Every `hold` is matched by one `release`.
    pub fn hold(&self) {
        self.open.fetch_add(1, Ordering::SeqCst);
    }
    pub fn release(&self) {
        self.open.fetch_sub(1, Ordering::SeqCst);
    }
    /// On: every player closes the PCM at its next period and opens it no
    /// more; this waits up to `wait` for that. Off: sounds play again.
    fn set(&self, on: bool, wait: Duration) {
        self.on.store(on, Ordering::SeqCst);
        let end = Instant::now() + wait;
        while on && self.open.load(Ordering::SeqCst) > 0 && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// The gate of this process (one interface, one sound thread).
pub static CALL_GATE: CallGate = CallGate::new();

/// How long a call waits for the sound thread to let go of the PCM: one
/// period it may be writing plus the drain of its 4-period buffer (~110 ms).
const CALL_WAIT_MS: u64 = 300;

/// A call is answered, dialled or up (`true`), or every call has ended.
/// `true` returns once no player holds the playback PCM (or after 300 ms),
/// so call it before the ATA / ATD that makes stock open its voice path.
pub fn call_audio(on: bool) {
    CALL_GATE.set(on, Duration::from_millis(CALL_WAIT_MS));
}

/// The PCM a player holds, counted in its gate while it is open.
struct Held<'a> {
    sink: Sink,
    gate: &'a CallGate,
}

impl<'a> Held<'a> {
    /// None while a call has the codec. Counted before the device opens, so
    /// a call that starts meanwhile waits for it (or this sees the call).
    fn open(open: &mut Opener, gate: &'a CallGate) -> Option<io::Result<Self>> {
        gate.open.fetch_add(1, Ordering::SeqCst);
        if gate.on() {
            gate.open.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        Some(match open() {
            Ok(sink) => Ok(Self { sink, gate }),
            Err(e) => {
                gate.open.fetch_sub(1, Ordering::SeqCst);
                Err(e)
            }
        })
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // close the device first (Pcm::drop drains it), then count it closed
        drop(std::mem::replace(&mut self.sink, Box::new(io::sink())));
        self.gate.open.fetch_sub(1, Ordering::SeqCst);
    }
}

// ------------------------------------------------------------ the player

enum Cmd {
    Play(Sound),
    Stop,
    Buzz(u32, u32),
    Stream(Box<dyn PcmSource>, Arc<StreamState>),
}

type Sink = Box<dyn Write + Send>;
type Opener = Box<dyn FnMut() -> io::Result<Sink> + Send>;

/// Handle held by the interface; the thread ends when it is dropped.
pub struct Player {
    tx: Sender<Cmd>,
    /// Set by the thread when the device could not be opened or written.
    failed: Arc<AtomicBool>,
    device: Option<PathBuf>,
}

impl Player {
    /// The phone's PCM device. It is opened once here to see that it takes
    /// the format (the codec stays off), then again for the first sound.
    pub fn new(device: &Path) -> Self {
        let path = device.to_path_buf();
        let mut p = Self::with_opener(Box::new(move || Pcm::open(&path).map(|p| Box::new(p) as Sink)), LINGER_MS, &CALL_GATE);
        p.device = Some(device.to_path_buf());
        if device.exists() {
            if let Err(e) = Pcm::configure(device) {
                eprintln!("weaveros: sound device {}: {e}", device.display());
                p.failed.store(true, Ordering::Relaxed);
            }
        }
        p
    }

    /// No sound device: the PC in `--host` mode, whose sound card is not the
    /// phone's (opening a busy ALSA device there blocks until it is free).
    pub fn none() -> Self {
        let p = Self::with_opener(Box::new(|| Err(io::Error::new(io::ErrorKind::NotFound, "no sound device"))), LINGER_MS, &CALL_GATE);
        p.failed.store(true, Ordering::Relaxed);
        p
    }

    fn with_opener(open: Opener, linger_ms: u32, gate: &'static CallGate) -> Self {
        let (tx, rx) = mpsc::channel();
        let failed = Arc::new(AtomicBool::new(false));
        let flag = failed.clone();
        let spawned = std::thread::Builder::new().name("sound".into()).spawn(move || run(rx, open, linger_ms, &flag, gate));
        if spawned.is_err() {
            failed.store(true, Ordering::Relaxed);
        }
        Self { tx, failed, device: None }
    }

    /// Start a sound. False when this build has no working sound device:
    /// no PCM node (older kernel, PC), or the last attempt to use it failed
    /// (the sound is still tried, so a device that recovers plays again).
    pub fn play(&self, sound: Sound) -> bool {
        if self.device.as_ref().is_some_and(|d| !d.exists()) {
            return false;
        }
        let was_ok = !self.failed.load(Ordering::Relaxed);
        self.tx.send(Cmd::Play(sound)).is_ok() && was_ok
    }

    pub fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }

    /// Vibrate: a `hz` tone for `ms` (0 stops it). False without a device.
    pub fn buzz(&self, hz: u32, ms: u32) -> bool {
        if self.device.as_ref().is_some_and(|d| !d.exists()) {
            return false;
        }
        self.tx.send(Cmd::Buzz(hz, ms)).is_ok()
    }

    /// Play a decoded file (22050 Hz mono). False when this build has no
    /// sound device (the stream is dropped); the screen says so.
    pub fn stream(&self, src: Box<dyn PcmSource>, st: Arc<StreamState>) -> bool {
        if self.device.as_ref().is_some_and(|d| !d.exists()) || self.failed.load(Ordering::Relaxed) {
            return false;
        }
        self.tx.send(Cmd::Stream(src, st)).is_ok()
    }
}

fn apply(mixer: &mut Mixer, cmd: Cmd) {
    match cmd {
        Cmd::Play(s) => mixer.play(s),
        Cmd::Stop => mixer.stop(),
        Cmd::Buzz(hz, ms) => mixer.buzz(hz, ms),
        Cmd::Stream(src, st) => mixer.stream(src, st),
    }
}

/// The sound thread: sleep until a sound is asked for, open the device,
/// write period after period (the device's buffer paces the loop), and
/// close after `linger_ms` of silence. While `gate` is on (a call) every
/// sound is dropped and the device is closed at the next period.
fn run(rx: Receiver<Cmd>, mut open: Opener, linger_ms: u32, failed: &AtomicBool, gate: &CallGate) {
    let mut mixer = Mixer::default();
    let linger_frames = (linger_ms as u64 * SAMPLE_RATE as u64 / 1000) as usize;
    let mut buf = [0u8; PERIOD_FRAMES * 2];
    loop {
        if let Some(s) = &mixer.stream {
            if s.st.stop.load(Ordering::Relaxed) {
                mixer.stream = None;
            }
        }
        if mixer.idle() {
            if mixer.stream.is_some() {
                // Paused stream: PCM is closed (power saved); poll briefly for unpause/stop or a new command.
                match rx.recv_timeout(Duration::from_millis(80)) {
                    Ok(cmd) => apply(&mut mixer, cmd),
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(cmd) => apply(&mut mixer, cmd),
                    Err(_) => return,
                }
            }
        }
        if mixer.idle() {
            continue;
        }
        let Some(opened) = Held::open(&mut open, gate) else {
            // a call: what was asked for is dropped
            mixer.end_stream();
            mixer = Mixer::default();
            continue;
        };
        let mut sink = match opened {
            Ok(s) => s,
            Err(e) => {
                if !failed.swap(true, Ordering::Relaxed) {
                    eprintln!("weaveros: sound device: {e}");
                }
                mixer.end_stream();
                mixer = Mixer::default();
                continue;
            }
        };
        let mut silent = 0usize;
        while silent < linger_frames || !mixer.idle() {
            loop {
                match rx.try_recv() {
                    Ok(cmd) => apply(&mut mixer, cmd),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            }
            if gate.on() {
                // a call: no linger, the device closes now (sink dropped)
                mixer.end_stream();
                mixer = Mixer::default();
                break;
            }
            silent = if mixer.idle() { silent + PERIOD_FRAMES } else { 0 };
            mixer.render(&mut buf);
            if let Err(e) = sink.sink.write_all(&buf) {
                if !failed.swap(true, Ordering::Relaxed) {
                    eprintln!("weaveros: sound write: {e}");
                }
                mixer.end_stream();
                mixer = Mixer::default();
                break;
            }
            failed.store(false, Ordering::Relaxed);
            #[cfg(feature = "apps")]
            crate::devapi::dsp::tap_play_bytes(&buf); // app audio analysis (off unless an app asks)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    fn sound(kind: SoundKind, tone: u8) -> Sound {
        Sound { kind, tone, volume: 7 }
    }

    fn expect(s: Sound, at: u32) -> i16 {
        (s.sample(at) as i32 * GAIN).clamp(i16::MIN as i32, i16::MAX as i32) as i16
    }

    fn samples(bytes: &[u8]) -> Vec<i16> {
        bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
    }

    struct Ramp(i16, usize);
    impl PcmSource for Ramp {
        fn read(&mut self, out: &mut [i16]) -> usize {
            let n = out.len().min(self.1);
            out[..n].fill(self.0);
            self.1 -= n;
            n
        }
    }

    #[test]
    fn stream_plays_pauses_and_ends() {
        use std::sync::atomic::Ordering::Relaxed;
        let st = StreamState::new();
        st.vol.store(8, Relaxed);
        let mut m = Mixer::default();
        m.stream(Box::new(Ramp(1000, 100)), st.clone());
        assert!(!m.idle());
        let mut out = vec![0u8; 40 * 2];
        m.render(&mut out);
        assert_eq!(samples(&out)[0], 1000);
        assert_eq!(st.frames.load(Relaxed), 40);
        st.paused.store(true, Relaxed);
        m.render(&mut out);
        assert_eq!(samples(&out)[0], 0);
        assert_eq!(st.frames.load(Relaxed), 40);
        st.paused.store(false, Relaxed);
        let mut rest = vec![0u8; 100 * 2];
        m.render(&mut rest);
        assert!(m.idle());
        assert!(st.done.load(Relaxed));
        assert_eq!(st.frames.load(Relaxed), 100);
    }

    #[test]
    fn hw_params_matches_the_kernel_struct() {
        // sound/asound.h: 604 bytes with a 32-bit unsigned long, 608 with 64-bit
        let want = if std::mem::size_of::<std::ffi::c_ulong>() == 4 { 604 } else { 608 };
        assert_eq!(std::mem::size_of::<HwParams>(), want);
        assert_eq!(ioctl_hw_params() & 0xffff, 0x4111);
        assert_eq!((ioctl_hw_params() >> 16) & 0x3fff, want as std::ffi::c_ulong);
        let p = hw_params(22_050, 480, 4);
        assert_eq!(p.masks[MASK_FORMAT][0], 4); // S16_LE only
        assert_eq!(p.masks[MASK_ACCESS][0], 8); // RW_INTERLEAVED only
        assert_eq!((p.intervals[IV_CHANNELS].min, p.intervals[IV_CHANNELS].max), (1, 1));
        assert_eq!((p.intervals[IV_RATE].min, p.intervals[IV_RATE].max), (22_050, 22_050));
        assert_eq!(p.intervals[IV_PERIOD_SIZE].min, 480);
        assert_eq!(p.intervals[0].max, u32::MAX);
        // the driver moves 320-byte DMA blocks: a period must be whole blocks
        assert_eq!(PERIOD_FRAMES * 2 % 320, 0);
    }

    #[test]
    fn mixer_renders_the_shell_sound_then_silence() {
        let s = sound(SoundKind::Message, 1);
        let mut m = Mixer::default();
        m.play(s);
        let n = s.samples() as usize;
        let mut out = vec![0u8; (n + 100) * 2];
        m.render(&mut out);
        let got = samples(&out);
        assert!(got[..n].iter().any(|&v| v != 0));
        for at in [0usize, 1, 500, n / 2, n - 1] {
            assert_eq!(got[at], expect(s, at as u32), "sample {at}");
        }
        assert!(got[n..].iter().all(|&v| v == 0));
        assert!(m.idle());
    }

    #[test]
    fn key_tone_mixes_with_the_alert_and_stop_keeps_it() {
        let ring = sound(SoundKind::Ringtone, 0);
        let key = sound(SoundKind::Keypad, 3);
        let mut m = Mixer::default();
        m.play(ring);
        m.play(key);
        let mut out = [0u8; 200];
        m.render(&mut out);
        let got = samples(&out);
        for at in [1u32, 50, 99] {
            let both = (ring.sample(at) as i32 + key.sample(at) as i32) * GAIN;
            assert_eq!(got[at as usize] as i32, both.clamp(i16::MIN as i32, i16::MAX as i32));
        }
        m.stop();
        assert!(!m.idle()); // the key tone plays out
        let mut rest = vec![0u8; key.samples() as usize * 2];
        m.render(&mut rest);
        assert!(m.idle());
    }

    #[test]
    fn alarm_repeats_until_stopped() {
        let alarm = sound(SoundKind::Alarm, 2);
        let mut m = Mixer::default();
        m.play(alarm);
        let n = alarm.samples() as usize;
        let mut out = vec![0u8; (2 * n + 10) * 2];
        m.render(&mut out);
        let got = samples(&out);
        assert!(!m.idle());
        assert_eq!(got[n + 5], got[5]);
        assert_eq!(got[n + 700], expect(alarm, 700));
        m.stop();
        assert!(m.idle());
    }

    struct Shared(Arc<Mutex<Vec<u8>>>, Arc<AtomicBool>);
    impl Write for Shared {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Drop for Shared {
        fn drop(&mut self) {
            self.1.store(true, Ordering::SeqCst);
        }
    }

    fn wait(what: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(10);
        while !what() {
            assert!(Instant::now() < end, "sound thread did not finish");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn player_writes_whole_periods_and_closes_when_done() {
        let data = Arc::new(Mutex::new(Vec::new()));
        let closed = Arc::new(AtomicBool::new(false));
        let (d, c) = (data.clone(), closed.clone());
        let player = Player::with_opener(Box::new(move || Ok(Box::new(Shared(d.clone(), c.clone())) as Sink)), 0, Box::leak(Box::new(CallGate::new())));
        let s = sound(SoundKind::Message, 0);
        assert!(player.play(s));
        wait(|| closed.load(Ordering::SeqCst));
        let bytes = data.lock().unwrap().clone();
        assert_eq!(bytes.len() % (PERIOD_FRAMES * 2), 0);
        let got = samples(&bytes);
        let n = s.samples() as usize;
        assert!(got.len() >= n && got.len() < n + 2 * PERIOD_FRAMES);
        for at in [0usize, 333, n - 1] {
            assert_eq!(got[at], expect(s, at as u32));
        }
        // a second sound opens the device again
        closed.store(false, Ordering::SeqCst);
        assert!(player.play(sound(SoundKind::Keypad, 1)));
        wait(|| closed.load(Ordering::SeqCst));
        assert!(data.lock().unwrap().len() > bytes.len());
    }

    /// A sink paced like the device (one period takes its real time), so
    /// the player is still writing when the call comes.
    struct Paced(Arc<AtomicBool>);
    impl Write for Paced {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            std::thread::sleep(Duration::from_micros((buf.len() / 2) as u64 * 1_000_000 / SAMPLE_RATE as u64));
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Drop for Paced {
        fn drop(&mut self) {
            self.0.store(true, Ordering::SeqCst);
        }
    }

    #[test]
    fn a_call_closes_the_device_at_once_and_keeps_it_closed() {
        let gate: &'static CallGate = Box::leak(Box::new(CallGate::new()));
        let opens = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicBool::new(false));
        let (o, c) = (opens.clone(), closed.clone());
        let player = Player::with_opener(
            Box::new(move || {
                o.fetch_add(1, Ordering::SeqCst);
                c.store(false, Ordering::SeqCst);
                Ok(Box::new(Paced(c.clone())) as Sink)
            }),
            LINGER_MS,
            gate,
        );
        // ringing: the ringtone and the ring buzz hold the device
        assert!(player.play(sound(SoundKind::Ringtone, 0)));
        player.buzz(crate::app::VIB_HZ, 250);
        wait(|| gate.open.load(Ordering::SeqCst) == 1);
        // answer: the ring stops; without the gate the device would stay
        // open for LINGER_MS (2 s), past the moment stock opens the voice path
        player.stop();
        player.buzz(crate::app::VIB_HZ, 0);
        let t = Instant::now();
        gate.set(true, Duration::from_millis(CALL_WAIT_MS));
        assert!(closed.load(Ordering::SeqCst), "device still open after {:?}", t.elapsed());
        assert_eq!(gate.open.load(Ordering::SeqCst), 0);
        assert!(t.elapsed() < Duration::from_millis(CALL_WAIT_MS));
        // in the call: key buzz, a knock, a tone open nothing
        player.buzz(crate::app::VIB_HZ, 40);
        player.play(sound(SoundKind::Message, 0));
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(opens.load(Ordering::SeqCst), 1);
        assert_eq!(gate.open.load(Ordering::SeqCst), 0);
        // the call ended: sounds play again
        gate.set(false, Duration::ZERO);
        assert!(player.play(sound(SoundKind::Message, 0)));
        wait(|| opens.load(Ordering::SeqCst) == 2);
    }

    #[test]
    fn no_device_is_reported_not_faked() {
        // no PCM node at all: false at once
        let missing = std::env::temp_dir().join(format!("wos-no-pcm-{}", std::process::id()));
        assert!(!Player::new(&missing).play(sound(SoundKind::Keypad, 0)));
        // a node that is not a sound device (the ioctl fails): false too
        let fake = std::env::temp_dir().join(format!("wos-fake-pcm-{}", std::process::id()));
        std::fs::write(&fake, b"").unwrap();
        let player = Player::new(&fake);
        assert!(!player.play(sound(SoundKind::Keypad, 0)));
        assert!(!player.play(sound(SoundKind::Message, 0)));
        let _ = std::fs::remove_file(&fake);
    }
}
