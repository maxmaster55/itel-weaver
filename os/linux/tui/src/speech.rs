//! Speech into a call (docs/calls-and-sms.md): a message call (devlink `/notify`) says its
//! text to the person who answers.
//!
//! - `wsay` (eSpeak NG, on the card) renders the text to 8 kHz mono S16 PCM
//!   in `/tmp/say.pcm` while the phone rings. A computer can send its own
//!   rendering first (devlink `PUT /say`, kept in `/tmp/say-pc.pcm`); a fresh
//!   one is used instead of `wsay`.
//! - mocord plays the file to the far end through stock's layer-1 uplink
//!   player: `!say:FILE:REPEAT:GAPMS` on its AT socket, `!say:stop`.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const PCM: &str = "/tmp/say.pcm";
pub const PC_PCM: &str = "/tmp/say-pc.pcm";
const WSAY: &str = "/sdcard/.weaveros/mocord/wsay";

/// A text being rendered to speech in the background.
pub struct Speech {
    /// None while rendering; then Some(length in ms) or Some(None) on failure
    done: Arc<Mutex<Option<Option<u64>>>>,
}

impl Speech {
    pub fn render(text: String) -> Self {
        let done = Arc::new(Mutex::new(None));
        let d = done.clone();
        let _ = std::thread::Builder::new().name("speech".into()).spawn(move || {
            let r = render(&text);
            if r.is_none() {
                eprintln!("speech: no speech for the message call");
            }
            *d.lock().unwrap() = Some(r);
        });
        Speech { done }
    }
    /// None: still rendering. Some(None): failed. Some(Some(ms)): ready.
    pub fn ready(&self) -> Option<Option<u64>> {
        *self.done.lock().unwrap()
    }
}

fn render(text: &str) -> Option<u64> {
    // a computer's rendering from the last 5 minutes wins (used once)
    let fresh = std::fs::metadata(PC_PCM)
        .and_then(|m| m.modified())
        .is_ok_and(|t| t.elapsed().map_or(false, |e| e < Duration::from_secs(300)));
    if fresh && std::fs::rename(PC_PCM, PCM).is_ok() {
        return std::fs::metadata(PCM).ok().map(|m| m.len() / 16);
    }
    let out = std::process::Command::new(WSAY).args(["-o", PCM, text]).output().ok()?;
    if !out.status.success() {
        eprintln!("speech: wsay: {}", String::from_utf8_lossy(&out.stderr).trim());
        return None;
    }
    String::from_utf8_lossy(&out.stdout).trim().parse().ok().filter(|&ms| ms > 0)
}

/// Play the rendered speech into the call: `repeat` times, `gap_ms` apart.
pub fn play(repeat: u32, gap_ms: u32) -> Result<String, String> {
    mocord(&format!("!say:{PCM}:{repeat}:{gap_ms}"))
}

pub fn stop() {
    let _ = mocord("!say:stop");
}

/// One live command on mocord's AT socket; the answer is its "! ..." line.
fn mocord(cmd: &str) -> Result<String, String> {
    let addr = ([127, 0, 0, 1], 4750).into();
    let mut s = TcpStream::connect_timeout(&addr, Duration::from_secs(1)).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(3))).map_err(|e| e.to_string())?;
    s.write_all(format!("{cmd}\n").as_bytes()).map_err(|e| e.to_string())?;
    let mut r = BufReader::new(s);
    let mut line = String::new();
    loop {
        line.clear();
        if r.read_line(&mut line).map_err(|e| e.to_string())? == 0 {
            return Err("mocord closed the connection".into());
        }
        if let Some(a) = line.trim().strip_prefix("! ") {
            eprintln!("speech: {cmd} -> {a}");
            return if a.starts_with("say: playing") || a.starts_with("say: stopped") { Ok(a.into()) } else { Err(a.into()) };
        }
    }
}
