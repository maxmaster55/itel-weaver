//! The messages between the core (`wtui`) and a card app (`wtui-apps`),
//! docs/design-rune-drawer-claude.md 1.4, and their framing.
//!
//! A frame is `u32 len (LE), u8 tag, payload` where `len` counts the tag and
//! the payload. Over the SOCK_SEQPACKET pair one packet carries one frame;
//! `split` also cuts frames out of a byte stream (the devlink socket of a
//! later phase). Payloads are hand-rolled: integers little-endian, `bool` one
//! byte, strings `u32 len` + UTF-8, `Option<T>` a presence byte then T, lists
//! `u32 count` then the items. No serde: the core carries no serde_json.
//!
//! The length is 32 bits, not the design's 16, so a long SMS list
//! (`ModemEvent(Sms)`) is never cut; `MAX_MSG` bounds it below the socket
//! buffer instead.
//!
//! Descriptors a card app is started with: `FD_SOCK` (the socket) and `FD_FB`
//! (a memfd of `FB_BYTES`: 240 x 320 RGB565, the layout of `gfx::Canvas`).
//!
//! A service without a screen (devlink, `wtui-apps devlink`) connects to the
//! core's socket `SOCK` instead and speaks the same messages, plus `Dev`
//! requests that the core answers with `DevAnswer`.

use crate::gfx::{H, W};
use crate::app::ClockSnap;
use crate::input::{Ev, Key};
use crate::mascot::Ev as Mood;
use crate::modem::{Call, Event, Req, Sms, Status};
use crate::notif::NKind;
use std::io;
use std::os::fd::RawFd;

/// Bumped when a message changes shape; the app refuses another.
pub const PROTO: u16 = 2;
pub const FD_SOCK: RawFd = 3;
pub const FD_FB: RawFd = 4;
pub const FB_BYTES: usize = (W * H) as usize * 2;
/// Largest frame accepted (fits the default unix socket buffer, ~208 KB).
pub const MAX_MSG: usize = 192 * 1024;
/// The core's socket for services (tmpfs); `$WTUI_SOCK` overrides it (a PC).
pub const SOCK: &str = "/run/wtui.sock";

/// The service socket's path: `$WTUI_SOCK`, else `SOCK`.
pub fn sock_path() -> std::path::PathBuf {
    std::env::var_os("WTUI_SOCK").map_or_else(|| SOCK.into(), Into::into)
}

/// What a service asks of the core (`FromApp::Dev`); answered with
/// `ToApp::DevAnswer` carrying JSON text (or the screen's pixels).
#[derive(Clone, Debug, PartialEq)]
pub enum DevReq {
    /// back to the home screen
    Home,
    /// call this number and show (and speak) the text on the call screen
    CallMe { num: String, text: String },
    /// the next frame, RGB565 little-endian W x H
    Shot,
    /// open the wasm app at this path
    Run(String),
    /// an in-call control (crate::incall): `what` is speaker, mute, volume,
    /// hold, merge, end, reject or answer
    CallCtl { what: String, on: Option<bool>, value: Option<i64>, step: Option<i64>, idx: Option<i64>, held: bool, reply: i64 },
    /// the calls with the in-call state (speaker, mute, volume)
    CallState,
    /// a tone or a buzz from the core's speaker (it knows about calls)
    Tone { hz: u32, ms: u32 },
    Vibrate { ms: u32 },
}

/// What the core shows around an app's body: the status-bar title, the
/// soft keys, whether the key bar is hidden (`Screen::bare`), and whether
/// the screen should stay awake (`Screen::keeps_awake`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chrome {
    pub title: String,
    pub keys: (String, String, String),
    pub bare: bool,
    pub keep_awake: bool,
}

/// The core's modem snapshot, battery and clock (alarm, timer, stopwatch),
/// mirrored into an app's `Cx`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Snapshot {
    pub st: Status,
    pub st2: Status,
    pub calls: Vec<Call>,
    pub batt: (Option<u8>, bool),
    pub clock: ClockSnap,
}

/// core -> app
#[derive(Clone, Debug, PartialEq)]
pub enum ToApp {
    /// First message. `data`: the data directory (`--data`).
    Hello { proto: u16, body_y: i16, body_h: i16, host: bool, data: String },
    /// A key (never `Key::End`: red is the core's).
    Key(Ev),
    /// Advance by `dt_ms`, draw, answer `Frame`.
    Draw { dt_ms: u16 },
    Status(Snapshot),
    /// A modem event for this app (answers to its requests carry its ids).
    ModemEvent(Event),
    PrefsChanged,
    LookChanged,
    /// A call took the screen; `SIGSTOP` follows.
    Pause,
    Resume,
    /// Let go of the playback PCM now (answer `AudioReleased` within 250 ms).
    CallAudio { on: bool },
    /// Save and exit within 500 ms.
    Quit,
    /// The app's screen left the stack while it keeps background work
    /// (false), or it is shown again (true): re-attached, same process.
    Shown(bool),
    /// The headset button: pause or play what it plays (`pause_only`: the
    /// headset was pulled out, pause only).
    Media { pause_only: bool },
    /// The answer to a service's `Dev` request with this id.
    DevAnswer { id: u32, body: Vec<u8> },
    /// Re-shown with a new argument (e.g. a notification for another chat):
    /// updates `arg` and rebuilds the root screen when `arg` changed.
    Reopen { arg: String },
}

/// app -> core
#[derive(Clone, Debug, PartialEq)]
pub enum FromApp {
    /// Started; `kind` is `app::Kind` as a number (`kind_code`).
    Ready { chrome: Chrome, kind: u8 },
    /// Rows `y0..y1` (screen rows) of the memfd are new; `more`: animating.
    Frame { y0: u16, y1: u16, more: bool },
    Chrome(Chrome),
    Modem(Req),
    Toast(String),
    Notify { kind: NKind, title: String, body: String, arg: String },
    PrefsChanged,
    LookChanged,
    AudioReleased,
    /// The app closed its last screen: Back (`home` false) or Home. With
    /// background work on, the process stays (the core keeps it, no screen).
    Exit { home: bool },
    /// A reaction for the core's mascot (the face in the status bar and Home).
    Mascot(Mood),
    /// Open a core screen or another app (apps::route).
    Open { target: String, arg: String },
    /// Work that goes on without the screen (music playing, a reply
    /// streaming): `on`, what the core shows for it, and for a player
    /// whether it is playing. Off when the work ends.
    Background { on: bool, label: String, playing: Option<bool> },
    /// The app changed the alarm, timer or stopwatch (the core keeps them).
    Clock(ClockSnap),
    /// A service's request (devlink); `id` comes back in `DevAnswer`.
    Dev { id: u32, req: DevReq },
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// The frame ends before its fields do.
    Short,
    /// Unknown tag or variant, bad UTF-8, length out of range.
    Bad(&'static str),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Error::Short => write!(f, "truncated message"),
            Error::Bad(w) => write!(f, "bad message: {w}"),
        }
    }
}

// ------------------------------------------------------------ encoding

struct Wr(Vec<u8>);

impl Wr {
    fn new(tag: u8) -> Wr {
        Wr(vec![0, 0, 0, 0, tag])
    }
    fn u8(&mut self, v: u8) -> &mut Self {
        self.0.push(v);
        self
    }
    fn bool(&mut self, v: bool) -> &mut Self {
        self.u8(v as u8)
    }
    fn u16(&mut self, v: u16) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u32(&mut self, v: u32) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn u64(&mut self, v: u64) -> &mut Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    fn str(&mut self, s: &str) -> &mut Self {
        self.u32(s.len() as u32);
        self.0.extend_from_slice(s.as_bytes());
        self
    }
    fn opt_u8(&mut self, v: Option<u8>) -> &mut Self {
        match v {
            Some(v) => self.u8(1).u8(v),
            None => self.u8(0),
        }
    }
    fn opt_bool(&mut self, v: Option<bool>) -> &mut Self {
        self.opt_u8(v.map(u8::from))
    }
    fn ev(&mut self, e: Ev) -> &mut Self {
        let (k, key) = match e {
            Ev::Press(k) => (0, k),
            Ev::Repeat(k) => (1, k),
            Ev::Long(k) => (2, k),
            Ev::Release(k) => (3, k),
        };
        self.u8(k).u8(key_code(key))
    }
    /// `keep_awake` came after PROTO 2 shipped and the core and wtui-apps
    /// are updated separately, so it is an optional trailing byte: written
    /// only when set, so a cleared one is the old wire format and an old
    /// core (strict decoder) still takes it. See `Rd::chrome`.
    fn chrome(&mut self, c: &Chrome) -> &mut Self {
        self.str(&c.title).str(&c.keys.0).str(&c.keys.1).str(&c.keys.2).bool(c.bare);
        if c.keep_awake {
            self.bool(true);
        }
        self
    }
    fn status(&mut self, s: &Status) -> &mut Self {
        self.bool(s.up).opt_u8(s.csq).str(&s.oper).opt_u8(s.act).opt_u8(s.creg).opt_u8(s.cgreg).opt_bool(s.cgatt).opt_bool(s.sim).str(&s.apn)
    }
    fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.u32(b.len() as u32);
        self.0.extend_from_slice(b);
        self
    }
    fn opt_i64(&mut self, v: Option<i64>) -> &mut Self {
        self.opt_u64(v.map(|v| v as u64))
    }
    fn dev(&mut self, r: &DevReq) -> &mut Self {
        match r {
            DevReq::Home => self.u8(0),
            DevReq::CallMe { num, text } => self.u8(1).str(num).str(text),
            DevReq::Shot => self.u8(2),
            DevReq::Run(p) => self.u8(3).str(p),
            DevReq::CallCtl { what, on, value, step, idx, held, reply } => self.u8(4).str(what).opt_bool(*on).opt_i64(*value).opt_i64(*step).opt_i64(*idx).bool(*held).u64(*reply as u64),
            DevReq::CallState => self.u8(5),
            DevReq::Tone { hz, ms } => self.u8(6).u32(*hz).u32(*ms),
            DevReq::Vibrate { ms } => self.u8(7).u32(*ms),
        }
    }
    fn opt_u64(&mut self, v: Option<u64>) -> &mut Self {
        match v {
            Some(v) => self.u8(1).u64(v),
            None => self.u8(0),
        }
    }
    fn clock(&mut self, c: &ClockSnap) -> &mut Self {
        self.bool(c.alarm_on).u8(c.alarm.0).u8(c.alarm.1).opt_u64(c.timer_end).u64(c.timer_left).u64(c.timer_set).opt_u64(c.sw_start).u64(c.sw_acc).u8(c.ringing)
    }
    fn mood(&mut self, e: &Mood) -> &mut Self {
        let (tag, b1, b2) = mood_code(e);
        self.u8(tag);
        match e {
            Mood::Open(s) => self.str(s),
            Mood::CallEnd { .. } | Mood::Charging { .. } => self.bool(b1),
            Mood::Sms { .. } => self.bool(b1).bool(b2),
            _ => self,
        }
    }
    fn call(&mut self, c: &Call) -> &mut Self {
        self.u8(c.sim).u8(c.idx).bool(c.incoming).u8(c.stat).str(&c.num)
    }
    fn req(&mut self, r: &Req) -> &mut Self {
        match r {
            Req::Raw(id, cmd, ms) => self.u8(0).u32(*id).str(cmd).u64(*ms),
            Req::RawOn(sim, id, cmd, ms) => self.u8(1).u8(*sim).u32(*id).str(cmd).u64(*ms),
            Req::SimBook => self.u8(2),
            Req::DialOn(sim, num) => self.u8(3).u8(*sim).str(num),
            Req::Answer => self.u8(4),
            Req::Hangup => self.u8(5),
            Req::SmsList => self.u8(6),
            Req::SmsSend(num, text) => self.u8(7).str(num).str(text),
            Req::SmsSendOn(sim, num, text) => self.u8(8).u8(*sim).str(num).str(text),
            Req::Fast(on) => self.u8(9).bool(*on),
        }
    }
    fn event(&mut self, e: &Event) -> &mut Self {
        match e {
            Event::Done(id, ok, text) => self.u8(0).u32(*id).bool(*ok).str(text),
            Event::Sms(list) => {
                self.u8(1).u32(list.len() as u32);
                for s in list {
                    self.u32(s.idx).bool(s.mine).str(&s.num).str(&s.date).str(&s.text);
                }
                self
            }
            Event::SmsSent(ok, text) => self.u8(2).bool(*ok).str(text),
            Event::SimBook(Ok(book)) => {
                self.u8(3).u32(book.len() as u32);
                for (name, num) in book {
                    self.str(name).str(num);
                }
                self
            }
            Event::SimBook(Err(e)) => self.u8(4).str(e),
            Event::NewSms => self.u8(5),
        }
    }
    /// The frame, length filled in.
    fn done(&mut self) -> Vec<u8> {
        let n = (self.0.len() - 4) as u32;
        self.0[..4].copy_from_slice(&n.to_le_bytes());
        std::mem::take(&mut self.0)
    }
}

/// Key codes on the wire: the digits as their ASCII characters.
fn key_code(k: Key) -> u8 {
    match k {
        Key::Up => 1,
        Key::Down => 2,
        Key::Left => 3,
        Key::Right => 4,
        Key::Ok => 5,
        Key::SoftL => 6,
        Key::SoftR => 7,
        Key::Call => 8,
        Key::End => 9,
        Key::Star => 10,
        Key::Hash => 11,
        Key::Digit(d) => b'0' + d.min(9),
    }
}
fn key_of(c: u8) -> Option<Key> {
    Some(match c {
        1 => Key::Up,
        2 => Key::Down,
        3 => Key::Left,
        4 => Key::Right,
        5 => Key::Ok,
        6 => Key::SoftL,
        7 => Key::SoftR,
        8 => Key::Call,
        9 => Key::End,
        10 => Key::Star,
        11 => Key::Hash,
        b'0'..=b'9' => Key::Digit(c - b'0'),
        _ => return None,
    })
}

/// A mascot event on the wire: its tag and its flags.
fn mood_code(e: &Mood) -> (u8, bool, bool) {
    use Mood::*;
    match e {
        Boot => (0, false, false),
        Key => (1, false, false),
        Open(_) => (2, false, false),
        Lock => (3, false, false),
        Unlock => (4, false, false),
        Incoming => (5, false, false),
        IncomingPrivate => (6, false, false),
        CallUp => (7, false, false),
        CallEnd { long } => (8, *long, false),
        Missed => (9, false, false),
        Sms { known, funny } => (10, *known, *funny),
        SmsSent => (11, false, false),
        Notice => (12, false, false),
        BattLow => (13, false, false),
        Charging { low } => (14, *low, false),
        Full => (15, false, false),
        NetLost => (16, false, false),
        NetBack => (17, false, false),
        DataUp => (18, false, false),
        DataDown => (19, false, false),
        CmdRun => (20, false, false),
        Saved => (21, false, false),
        Error => (22, false, false),
        Toast => (23, false, false),
        AgentSent => (24, false, false),
        AgentReady => (25, false, false),
        AgentFailed => (26, false, false),
        Listening => (27, false, false),
        Alarm => (28, false, false),
        WrongPin => (29, false, false),
        Loading => (30, false, false),
        LookChanged => (31, false, false),
        LookReset => (32, false, false),
    }
}

/// `app::Kind` as a number for `Ready`, and back.
pub fn kind_code(k: crate::app::Kind) -> u8 {
    use crate::app::Kind::*;
    match k {
        Normal => 0,
        Home => 1,
        Call => 2,
        Lock => 3,
        Term => 4,
        Clock => 5,
    }
}
pub fn kind_of(c: u8) -> crate::app::Kind {
    use crate::app::Kind::*;
    match c {
        1 => Home,
        2 => Call,
        3 => Lock,
        4 => Term,
        5 => Clock,
        _ => Normal,
    }
}

// ------------------------------------------------------------ decoding

struct Rd<'a> {
    b: &'a [u8],
    at: usize,
}

type R<T> = Result<T, Error>;

impl<'a> Rd<'a> {
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n).ok_or(Error::Short)?).ok_or(Error::Short)?;
        self.at += n;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn bool(&mut self) -> R<bool> {
        match self.u8()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Error::Bad("bool")),
        }
    }
    fn u16(&mut self) -> R<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn i16(&mut self) -> R<i16> {
        Ok(self.u16()? as i16)
    }
    fn u32(&mut self) -> R<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> R<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn str(&mut self) -> R<String> {
        let n = self.u32()? as usize;
        String::from_utf8(self.take(n)?.to_vec()).map_err(|_| Error::Bad("utf-8"))
    }
    fn opt_u8(&mut self) -> R<Option<u8>> {
        Ok(if self.bool()? { Some(self.u8()?) } else { None })
    }
    fn opt_bool(&mut self) -> R<Option<bool>> {
        match self.opt_u8()? {
            None => Ok(None),
            Some(0) => Ok(Some(false)),
            Some(1) => Ok(Some(true)),
            _ => Err(Error::Bad("bool")),
        }
    }
    /// A list count, checked against what is left (each item >= 1 byte),
    /// so a bad count cannot make a huge allocation.
    fn count(&mut self) -> R<usize> {
        let n = self.u32()? as usize;
        if n > self.b.len() - self.at {
            return Err(Error::Short);
        }
        Ok(n)
    }
    fn ev(&mut self) -> R<Ev> {
        let k = self.u8()?;
        let key = key_of(self.u8()?).ok_or(Error::Bad("key"))?;
        Ok(match k {
            0 => Ev::Press(key),
            1 => Ev::Repeat(key),
            2 => Ev::Long(key),
            3 => Ev::Release(key),
            _ => return Err(Error::Bad("key event")),
        })
    }
    /// A `Chrome` followed by `after` more bytes in the message. The
    /// `keep_awake` byte is there only if more than `after` bytes are left
    /// (an old wtui-apps, or the flag cleared: see `Wr::chrome`).
    fn chrome(&mut self, after: usize) -> R<Chrome> {
        let (title, keys, bare) = (self.str()?, (self.str()?, self.str()?, self.str()?), self.bool()?);
        let keep_awake = if self.b.len() - self.at > after { self.bool()? } else { false };
        Ok(Chrome { title, keys, bare, keep_awake })
    }
    fn status(&mut self) -> R<Status> {
        Ok(Status {
            up: self.bool()?,
            csq: self.opt_u8()?,
            oper: self.str()?,
            act: self.opt_u8()?,
            creg: self.opt_u8()?,
            cgreg: self.opt_u8()?,
            cgatt: self.opt_bool()?,
            sim: self.opt_bool()?,
            apn: self.str()?,
        })
    }
    fn bytes(&mut self) -> R<Vec<u8>> {
        let n = self.u32()? as usize;
        Ok(self.take(n)?.to_vec())
    }
    fn opt_i64(&mut self) -> R<Option<i64>> {
        Ok(self.opt_u64()?.map(|v| v as i64))
    }
    fn dev(&mut self) -> R<DevReq> {
        Ok(match self.u8()? {
            0 => DevReq::Home,
            1 => DevReq::CallMe { num: self.str()?, text: self.str()? },
            2 => DevReq::Shot,
            3 => DevReq::Run(self.str()?),
            4 => DevReq::CallCtl { what: self.str()?, on: self.opt_bool()?, value: self.opt_i64()?, step: self.opt_i64()?, idx: self.opt_i64()?, held: self.bool()?, reply: self.u64()? as i64 },
            5 => DevReq::CallState,
            6 => DevReq::Tone { hz: self.u32()?, ms: self.u32()? },
            7 => DevReq::Vibrate { ms: self.u32()? },
            _ => return Err(crate::ipc::Error::Bad("dev request")),
        })
    }
    fn opt_u64(&mut self) -> R<Option<u64>> {
        Ok(if self.bool()? { Some(self.u64()?) } else { None })
    }
    fn clock(&mut self) -> R<ClockSnap> {
        Ok(ClockSnap {
            alarm_on: self.bool()?,
            alarm: (self.u8()?, self.u8()?),
            timer_end: self.opt_u64()?,
            timer_left: self.u64()?,
            timer_set: self.u64()?,
            sw_start: self.opt_u64()?,
            sw_acc: self.u64()?,
            ringing: self.u8()?,
        })
    }
    fn mood(&mut self) -> R<Mood> {
        use Mood::*;
        Ok(match self.u8()? {
            0 => Boot,
            1 => Key,
            2 => Open(self.str()?),
            3 => Lock,
            4 => Unlock,
            5 => Incoming,
            6 => IncomingPrivate,
            7 => CallUp,
            8 => CallEnd { long: self.bool()? },
            9 => Missed,
            10 => Sms { known: self.bool()?, funny: self.bool()? },
            11 => SmsSent,
            12 => Notice,
            13 => BattLow,
            14 => Charging { low: self.bool()? },
            15 => Full,
            16 => NetLost,
            17 => NetBack,
            18 => DataUp,
            19 => DataDown,
            20 => CmdRun,
            21 => Saved,
            22 => Error,
            23 => Toast,
            24 => AgentSent,
            25 => AgentReady,
            26 => AgentFailed,
            27 => Listening,
            28 => Alarm,
            29 => WrongPin,
            30 => Loading,
            31 => LookChanged,
            32 => LookReset,
            _ => return Err(crate::ipc::Error::Bad("mascot event")),
        })
    }
    fn call(&mut self) -> R<Call> {
        Ok(Call { sim: self.u8()?, idx: self.u8()?, incoming: self.bool()?, stat: self.u8()?, num: self.str()? })
    }
    fn req(&mut self) -> R<Req> {
        Ok(match self.u8()? {
            0 => Req::Raw(self.u32()?, self.str()?, self.u64()?),
            1 => Req::RawOn(self.u8()?, self.u32()?, self.str()?, self.u64()?),
            2 => Req::SimBook,
            3 => Req::DialOn(self.u8()?, self.str()?),
            4 => Req::Answer,
            5 => Req::Hangup,
            6 => Req::SmsList,
            7 => Req::SmsSend(self.str()?, self.str()?),
            8 => Req::SmsSendOn(self.u8()?, self.str()?, self.str()?),
            9 => Req::Fast(self.bool()?),
            _ => return Err(Error::Bad("modem request")),
        })
    }
    fn event(&mut self) -> R<Event> {
        Ok(match self.u8()? {
            0 => Event::Done(self.u32()?, self.bool()?, self.str()?),
            1 => {
                let n = self.count()?;
                let mut v = Vec::with_capacity(n);
                for _ in 0..n {
                    v.push(Sms { idx: self.u32()?, mine: self.bool()?, num: self.str()?, date: self.str()?, text: self.str()? });
                }
                Event::Sms(v)
            }
            2 => Event::SmsSent(self.bool()?, self.str()?),
            3 => {
                let n = self.count()?;
                let mut v = Vec::with_capacity(n);
                for _ in 0..n {
                    v.push((self.str()?, self.str()?));
                }
                Event::SimBook(Ok(v))
            }
            4 => Event::SimBook(Err(self.str()?)),
            5 => Event::NewSms,
            _ => return Err(Error::Bad("modem event")),
        })
    }
    fn end(&self) -> R<()> {
        if self.at == self.b.len() {
            Ok(())
        } else {
            Err(Error::Bad("trailing bytes"))
        }
    }
}

/// The first whole frame in `buf`: (tag and payload, bytes it took), or
/// None while more bytes are needed. Err for a length out of range.
pub fn split(buf: &[u8]) -> Result<Option<(&[u8], usize)>, Error> {
    let Some(h) = buf.get(..4) else { return Ok(None) };
    let n = u32::from_le_bytes(h.try_into().unwrap()) as usize;
    if n == 0 || n > MAX_MSG {
        return Err(Error::Bad("length"));
    }
    Ok(buf.get(4..4 + n).map(|f| (f, 4 + n)))
}

/// One whole frame (a packet): its tag and payload.
fn body(frame: &[u8]) -> R<(u8, Rd<'_>)> {
    match split(frame)? {
        Some((b, used)) if used == frame.len() => Ok((b[0], Rd { b, at: 1 })),
        Some(_) => Err(Error::Bad("length")),
        None => Err(Error::Short),
    }
}

impl ToApp {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            ToApp::Hello { proto, body_y, body_h, host, data } => Wr::new(1).u16(*proto).u16(*body_y as u16).u16(*body_h as u16).bool(*host).str(data).done(),
            ToApp::Key(e) => Wr::new(2).ev(*e).done(),
            ToApp::Draw { dt_ms } => Wr::new(3).u16(*dt_ms).done(),
            ToApp::Status(s) => {
                let mut w = Wr::new(4);
                w.status(&s.st).status(&s.st2).u32(s.calls.len() as u32);
                for c in &s.calls {
                    w.call(c);
                }
                w.opt_u8(s.batt.0).bool(s.batt.1).clock(&s.clock).done()
            }
            ToApp::ModemEvent(e) => Wr::new(5).event(e).done(),
            ToApp::PrefsChanged => Wr::new(6).done(),
            ToApp::LookChanged => Wr::new(7).done(),
            ToApp::Pause => Wr::new(8).done(),
            ToApp::Resume => Wr::new(9).done(),
            ToApp::CallAudio { on } => Wr::new(10).bool(*on).done(),
            ToApp::Quit => Wr::new(11).done(),
            ToApp::Shown(on) => Wr::new(12).bool(*on).done(),
            ToApp::Media { pause_only } => Wr::new(13).bool(*pause_only).done(),
            ToApp::DevAnswer { id, body } => Wr::new(14).u32(*id).bytes(body).done(),
            ToApp::Reopen { arg } => Wr::new(15).str(arg).done(),
        }
    }
    pub fn decode(frame: &[u8]) -> Result<ToApp, Error> {
        let (tag, mut r) = body(frame)?;
        let m = match tag {
            1 => ToApp::Hello { proto: r.u16()?, body_y: r.i16()?, body_h: r.i16()?, host: r.bool()?, data: r.str()? },
            2 => ToApp::Key(r.ev()?),
            3 => ToApp::Draw { dt_ms: r.u16()? },
            4 => {
                let (st, st2) = (r.status()?, r.status()?);
                let n = r.count()?;
                let mut calls = Vec::with_capacity(n);
                for _ in 0..n {
                    calls.push(r.call()?);
                }
                ToApp::Status(Snapshot { st, st2, calls, batt: (r.opt_u8()?, r.bool()?), clock: r.clock()? })
            }
            5 => ToApp::ModemEvent(r.event()?),
            6 => ToApp::PrefsChanged,
            7 => ToApp::LookChanged,
            8 => ToApp::Pause,
            9 => ToApp::Resume,
            10 => ToApp::CallAudio { on: r.bool()? },
            11 => ToApp::Quit,
            12 => ToApp::Shown(r.bool()?),
            13 => ToApp::Media { pause_only: r.bool()? },
            14 => ToApp::DevAnswer { id: r.u32()?, body: r.bytes()? },
            15 => ToApp::Reopen { arg: r.str()? },
            _ => return Err(Error::Bad("tag")),
        };
        r.end()?;
        Ok(m)
    }
}

impl FromApp {
    pub fn encode(&self) -> Vec<u8> {
        match self {
            FromApp::Ready { chrome, kind } => Wr::new(0x81).chrome(chrome).u8(*kind).done(),
            FromApp::Frame { y0, y1, more } => Wr::new(0x82).u16(*y0).u16(*y1).bool(*more).done(),
            FromApp::Chrome(c) => Wr::new(0x83).chrome(c).done(),
            FromApp::Modem(r) => Wr::new(0x84).req(r).done(),
            FromApp::Toast(t) => Wr::new(0x85).str(t).done(),
            FromApp::Notify { kind, title, body, arg } => Wr::new(0x86).u8(kind.ch() as u8).str(title).str(body).str(arg).done(),
            FromApp::PrefsChanged => Wr::new(0x87).done(),
            FromApp::LookChanged => Wr::new(0x88).done(),
            FromApp::AudioReleased => Wr::new(0x89).done(),
            FromApp::Exit { home } => Wr::new(0x8a).bool(*home).done(),
            FromApp::Mascot(e) => Wr::new(0x8b).mood(e).done(),
            FromApp::Open { target, arg } => Wr::new(0x8c).str(target).str(arg).done(),
            FromApp::Background { on, label, playing } => Wr::new(0x8d).bool(*on).str(label).opt_bool(*playing).done(),
            FromApp::Clock(c) => Wr::new(0x8e).clock(c).done(),
            FromApp::Dev { id, req } => Wr::new(0x8f).u32(*id).dev(req).done(),
        }
    }
    pub fn decode(frame: &[u8]) -> Result<FromApp, Error> {
        let (tag, mut r) = body(frame)?;
        let m = match tag {
            0x81 => FromApp::Ready { chrome: r.chrome(1)?, kind: r.u8()? },
            0x82 => FromApp::Frame { y0: r.u16()?, y1: r.u16()?, more: r.bool()? },
            0x83 => FromApp::Chrome(r.chrome(0)?),
            0x84 => FromApp::Modem(r.req()?),
            0x85 => FromApp::Toast(r.str()?),
            0x86 => FromApp::Notify { kind: NKind::from(r.u8()? as char), title: r.str()?, body: r.str()?, arg: r.str()? },
            0x87 => FromApp::PrefsChanged,
            0x88 => FromApp::LookChanged,
            0x89 => FromApp::AudioReleased,
            0x8a => FromApp::Exit { home: r.bool()? },
            0x8b => FromApp::Mascot(r.mood()?),
            0x8c => FromApp::Open { target: r.str()?, arg: r.str()? },
            0x8d => FromApp::Background { on: r.bool()?, label: r.str()?, playing: r.opt_bool()? },
            0x8e => FromApp::Clock(r.clock()?),
            0x8f => FromApp::Dev { id: r.u32()?, req: r.dev()? },
            _ => return Err(Error::Bad("tag")),
        };
        r.end()?;
        Ok(m)
    }
}

// ------------------------------------------------------------ the socket

/// Send one frame as one packet. `wait` false: never block (the core);
/// a full socket is `WouldBlock`.
pub fn send(fd: RawFd, frame: &[u8], wait: bool) -> io::Result<()> {
    if frame.len() > MAX_MSG + 4 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "message too long"));
    }
    let flags = libc::MSG_NOSIGNAL | if wait { 0 } else { libc::MSG_DONTWAIT };
    loop {
        let n = unsafe { libc::send(fd, frame.as_ptr() as *const _, frame.len(), flags) };
        if n >= 0 {
            return Ok(());
        }
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
}

pub enum Recv {
    /// A packet is in the buffer.
    Msg,
    /// Nothing waiting (`wait` false).
    Empty,
    /// The other side closed.
    Eof,
}

/// Receive one packet into `buf` (resized to it). `wait` false: never block.
pub fn recv(fd: RawFd, buf: &mut Vec<u8>, wait: bool) -> io::Result<Recv> {
    let dw = if wait { 0 } else { libc::MSG_DONTWAIT };
    loop {
        // the packet's size first (MSG_TRUNC reports it whole), so the
        // buffer is only as big as the largest message seen
        let mut b = [0u8; 1];
        let n = unsafe { libc::recv(fd, b.as_mut_ptr() as *mut _, 1, libc::MSG_PEEK | libc::MSG_TRUNC | dw) };
        if n < 0 {
            let e = io::Error::last_os_error();
            match e.kind() {
                io::ErrorKind::Interrupted => continue,
                io::ErrorKind::WouldBlock => return Ok(Recv::Empty),
                // the peer closed with messages of ours unread: reported
                // once, before what it sent us (an Exit) is read; EOF follows
                io::ErrorKind::ConnectionReset => continue,
                _ => return Err(e),
            }
        }
        if n == 0 {
            return Ok(Recv::Eof);
        }
        buf.resize(n as usize, 0);
        let m = unsafe { libc::recv(fd, buf.as_mut_ptr() as *mut _, buf.len(), dw) };
        if m < 0 {
            let e = io::Error::last_os_error();
            if matches!(e.kind(), io::ErrorKind::Interrupted | io::ErrorKind::ConnectionReset) {
                continue;
            }
            return Err(e);
        }
        buf.truncate(m as usize);
        return Ok(if m == 0 { Recv::Eof } else { Recv::Msg });
    }
}

/// A connected SOCK_SEQPACKET pair, close-on-exec.
pub fn pair() -> io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::FromRawFd;
    let mut fds = [0; 2];
    if unsafe { libc::socketpair(libc::AF_UNIX, libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC, 0, fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { (std::os::fd::OwnedFd::from_raw_fd(fds[0]), std::os::fd::OwnedFd::from_raw_fd(fds[1])) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;

    fn st() -> Status {
        Status { up: true, csq: Some(21), oper: "Vodafone EG".into(), act: Some(7), creg: Some(1), cgreg: None, cgatt: Some(true), sim: Some(false), apn: "internet".into() }
    }
    fn to_app() -> Vec<ToApp> {
        vec![
            ToApp::Hello { proto: PROTO, body_y: 20, body_h: -3, host: true, data: "/sdcard/.weaveros".into() },
            ToApp::Key(Ev::Press(Key::Digit(7))),
            ToApp::Key(Ev::Repeat(Key::SoftR)),
            ToApp::Key(Ev::Long(Key::Hash)),
            ToApp::Key(Ev::Release(Key::Up)),
            ToApp::Draw { dt_ms: 33 },
            ToApp::Status(Snapshot {
                st: st(),
                st2: Status::default(),
                calls: vec![Call { sim: 1, idx: 2, incoming: true, stat: 4, num: "+201029914996".into() }],
                batt: (Some(64), true),
                clock: ClockSnap { alarm_on: true, alarm: (7, 30), timer_end: Some(123_456), timer_left: 9, timer_set: 300, sw_start: None, sw_acc: 1500, ringing: 2 },
            }),
            ToApp::Status(Snapshot::default()),
            ToApp::ModemEvent(Event::Done(9, false, "ERROR".into())),
            ToApp::ModemEvent(Event::Sms(vec![Sms { idx: 3, mine: false, num: "+20".into(), date: "24/11/20".into(), text: "مرحبا, hi".into() }])),
            ToApp::ModemEvent(Event::SmsSent(true, String::new())),
            ToApp::ModemEvent(Event::SimBook(Ok(vec![("Mum".into(), "0100".into())]))),
            ToApp::ModemEvent(Event::SimBook(Err("no SIM".into()))),
            ToApp::ModemEvent(Event::NewSms),
            ToApp::PrefsChanged,
            ToApp::LookChanged,
            ToApp::Pause,
            ToApp::Resume,
            ToApp::CallAudio { on: true },
            ToApp::Quit,
            ToApp::Shown(false),
            ToApp::Shown(true),
            ToApp::Media { pause_only: true },
            ToApp::DevAnswer { id: 7, body: b"{\"ok\":true}".to_vec() },
            ToApp::Reopen { arg: "conv-1".into() },
            ToApp::Reopen { arg: String::new() },
        ]
    }
    fn from_app() -> Vec<FromApp> {
        let chrome = Chrome { title: "Calculator".into(), keys: ("Clear".into(), "=".into(), "Back".into()), bare: false, keep_awake: false };
        vec![
            FromApp::Ready { chrome: chrome.clone(), kind: kind_code(crate::app::Kind::Term) },
            FromApp::Frame { y0: 20, y1: 294, more: true },
            FromApp::Chrome(Chrome { bare: true, keep_awake: true, ..chrome }),
            FromApp::Modem(Req::Raw(4, "AT+CSQ".into(), 3000)),
            FromApp::Modem(Req::RawOn(1, 5, "AT+COPS?".into(), 9000)),
            FromApp::Modem(Req::SimBook),
            FromApp::Modem(Req::DialOn(1, "*100#".into())),
            FromApp::Modem(Req::Answer),
            FromApp::Modem(Req::Hangup),
            FromApp::Modem(Req::SmsList),
            FromApp::Modem(Req::SmsSend("+20".into(), "hi".into())),
            FromApp::Modem(Req::SmsSendOn(1, "+20".into(), "hi".into())),
            FromApp::Modem(Req::Fast(true)),
            FromApp::Toast("Saved".into()),
            FromApp::Notify { kind: NKind::Sms, title: "t".into(), body: "b".into(), arg: "a".into() },
            FromApp::PrefsChanged,
            FromApp::LookChanged,
            FromApp::AudioReleased,
            FromApp::Exit { home: true },
            FromApp::Open { target: "call".into(), arg: "+201029914996".into() },
            FromApp::Background { on: true, label: "Music · playing".into(), playing: Some(true) },
            FromApp::Background { on: false, label: String::new(), playing: None },
            FromApp::Clock(ClockSnap { sw_start: Some(u64::MAX), ..Default::default() }),
            FromApp::Dev { id: 1, req: DevReq::Home },
            FromApp::Dev { id: 2, req: DevReq::CallMe { num: "+20".into(), text: "hi".into() } },
            FromApp::Dev { id: 3, req: DevReq::Shot },
            FromApp::Dev { id: 4, req: DevReq::Run("/sdcard/apps/x.wasm".into()) },
            FromApp::Dev { id: 5, req: DevReq::CallCtl { what: "volume".into(), on: None, value: Some(-3), step: Some(1), idx: None, held: true, reply: 2 } },
            FromApp::Dev { id: 6, req: DevReq::CallState },
            FromApp::Dev { id: 7, req: DevReq::Tone { hz: 880, ms: 300 } },
            FromApp::Dev { id: 8, req: DevReq::Vibrate { ms: 400 } },
        ]
        .into_iter()
        .chain(every_mood().into_iter().map(FromApp::Mascot))
        .collect()
    }
    fn every_mood() -> Vec<Mood> {
        use Mood::*;
        let v = vec![
            Boot, Key, Open("Music".into()), Lock, Unlock, Incoming, IncomingPrivate, CallUp, CallEnd { long: true }, CallEnd { long: false }, Missed,
            Sms { known: true, funny: false }, Sms { known: false, funny: true }, SmsSent, Notice, BattLow, Charging { low: true }, Full, NetLost, NetBack,
            DataUp, DataDown, CmdRun, Saved, Error, Toast, AgentSent, AgentReady, AgentFailed, Listening, Alarm, WrongPin, Loading, LookChanged, LookReset,
        ];
        // every variant once: the codes are 0..=32 with none missing
        let mut codes: Vec<u8> = v.iter().map(|e| mood_code(e).0).collect();
        codes.dedup();
        assert_eq!(codes, (0..=32).collect::<Vec<u8>>());
        v
    }

    #[test]
    fn every_message_round_trips() {
        for m in to_app() {
            assert_eq!(ToApp::decode(&m.encode()), Ok(m.clone()), "{m:?}");
        }
        for m in from_app() {
            assert_eq!(FromApp::decode(&m.encode()), Ok(m.clone()), "{m:?}");
        }
        // a screenshot fits in one message
        let shot = ToApp::DevAnswer { id: 8, body: vec![0xa5; FB_BYTES] };
        assert!(shot.encode().len() <= MAX_MSG + 4);
        assert_eq!(ToApp::decode(&shot.encode()), Ok(shot));
    }

    /// The keep-awake byte is optional both ways: the fielded core and
    /// wtui-apps from before it (no byte) and from 146e18b (always a byte)
    /// all interoperate with this build.
    #[test]
    fn chrome_keep_awake_byte_is_optional() {
        let c = Chrome { title: "T".into(), keys: ("a".into(), "b".into(), "c".into()), bare: true, keep_awake: false };
        // the PROTO 2 shape, as an old core's strict decoder expects it
        let old = |tag: u8, tail: &[u8]| {
            let mut w = Wr::new(tag);
            w.str("T").str("a").str("b").str("c").bool(true);
            for b in tail {
                w.u8(*b);
            }
            w.done()
        };
        // a cleared flag is sent in exactly the old shape
        assert_eq!(FromApp::Chrome(c.clone()).encode(), old(0x83, &[]));
        assert_eq!(FromApp::Ready { chrome: c.clone(), kind: 4 }.encode(), old(0x81, &[4]));
        // old senders decode: without the byte, and with it written as 0 or 1
        assert_eq!(FromApp::decode(&old(0x83, &[])), Ok(FromApp::Chrome(c.clone())));
        assert_eq!(FromApp::decode(&old(0x83, &[0])), Ok(FromApp::Chrome(c.clone())));
        let on = Chrome { keep_awake: true, ..c.clone() };
        assert_eq!(FromApp::decode(&old(0x83, &[1])), Ok(FromApp::Chrome(on.clone())));
        assert_eq!(FromApp::decode(&old(0x81, &[4])), Ok(FromApp::Ready { chrome: c.clone(), kind: 4 }));
        assert_eq!(FromApp::decode(&old(0x81, &[0, 4])), Ok(FromApp::Ready { chrome: c, kind: 4 }));
        assert_eq!(FromApp::decode(&old(0x81, &[1, 4])), Ok(FromApp::Ready { chrome: on, kind: 4 }));
        // still strict about anything else
        assert!(FromApp::decode(&old(0x83, &[1, 0])).is_err());
        assert!(FromApp::decode(&old(0x83, &[2])).is_err());
    }

    #[test]
    fn every_key_round_trips() {
        let mut keys = vec![Key::Up, Key::Down, Key::Left, Key::Right, Key::Ok, Key::SoftL, Key::SoftR, Key::Call, Key::End, Key::Star, Key::Hash];
        keys.extend((0..10).map(Key::Digit));
        for k in keys {
            for e in [Ev::Press(k), Ev::Repeat(k), Ev::Long(k), Ev::Release(k)] {
                assert_eq!(ToApp::decode(&ToApp::Key(e).encode()), Ok(ToApp::Key(e)));
            }
        }
        for k in [crate::app::Kind::Normal, crate::app::Kind::Home, crate::app::Kind::Call, crate::app::Kind::Lock, crate::app::Kind::Term, crate::app::Kind::Clock] {
            assert!(kind_of(kind_code(k)) == k);
        }
    }

    #[test]
    fn bad_frames_are_errors_not_panics() {
        let good = ToApp::Hello { proto: 1, body_y: 20, body_h: 274, host: false, data: "/d".into() }.encode();
        // every truncation, and every single-byte corruption, decodes or fails cleanly
        for n in 0..good.len() {
            assert!(ToApp::decode(&good[..n]).is_err());
        }
        for i in 0..good.len() {
            for v in [0u8, 1, 0x7f, 0xff] {
                let mut b = good.clone();
                b[i] = v;
                let _ = ToApp::decode(&b);
                let _ = FromApp::decode(&b);
            }
        }
        // a huge list count does not allocate: it is checked against the frame
        let mut f = Wr::new(5);
        f.u8(1).u32(u32::MAX);
        assert_eq!(ToApp::decode(&f.done()), Err(Error::Short));
        // trailing bytes, unknown tag, length over the limit
        let mut b = ToApp::Quit.encode();
        b.push(0);
        assert!(ToApp::decode(&b).is_err());
        assert_eq!(ToApp::decode(&Wr::new(0x7e).done()), Err(Error::Bad("tag")));
        assert_eq!(split(&((MAX_MSG + 1) as u32).to_le_bytes()), Err(Error::Bad("length")));
    }

    #[test]
    fn split_cuts_a_stream() {
        let a = ToApp::Draw { dt_ms: 33 }.encode();
        let b = ToApp::Quit.encode();
        let s: Vec<u8> = a.iter().chain(&b).copied().collect();
        // byte by byte: nothing until a frame is whole
        for n in 0..a.len() {
            assert_eq!(split(&s[..n]), Ok(None));
        }
        let (f, used) = split(&s).unwrap().unwrap();
        assert_eq!((f[0], used), (3, a.len()));
        let (f, used) = split(&s[used..]).unwrap().unwrap();
        assert_eq!((f[0], used), (11, b.len()));
    }

    #[test]
    fn over_the_socket_pair() {
        let (a, b) = pair().unwrap();
        let mut buf = Vec::new();
        assert!(matches!(recv(b.as_raw_fd(), &mut buf, false).unwrap(), Recv::Empty));
        for m in to_app() {
            send(a.as_raw_fd(), &m.encode(), false).unwrap();
        }
        for m in to_app() {
            assert!(matches!(recv(b.as_raw_fd(), &mut buf, false).unwrap(), Recv::Msg));
            assert_eq!(ToApp::decode(&buf), Ok(m));
        }
        // a big message (a long SMS list) arrives whole
        let big = ToApp::ModemEvent(Event::Sms((0..400).map(|i| Sms { idx: i, mine: false, num: "+20".into(), date: String::new(), text: "x".repeat(150) }).collect()));
        send(a.as_raw_fd(), &big.encode(), true).unwrap();
        assert!(matches!(recv(b.as_raw_fd(), &mut buf, true).unwrap(), Recv::Msg));
        assert_eq!(ToApp::decode(&buf), Ok(big));
        drop(a);
        assert!(matches!(recv(b.as_raw_fd(), &mut buf, false).unwrap(), Recv::Eof));
    }

    #[test]
    fn last_words_survive_a_close_with_unread_messages() {
        // the app exits (closing its end) with a Draw of ours unread, right
        // after its Exit: the core must still read the Exit before EOF
        let (core, app) = pair().unwrap();
        send(core.as_raw_fd(), &ToApp::Draw { dt_ms: 33 }.encode(), false).unwrap();
        send(app.as_raw_fd(), &FromApp::Exit { home: false }.encode(), false).unwrap();
        drop(app);
        let mut buf = Vec::new();
        assert!(matches!(recv(core.as_raw_fd(), &mut buf, false).unwrap(), Recv::Msg));
        assert_eq!(FromApp::decode(&buf), Ok(FromApp::Exit { home: false }));
        assert!(matches!(recv(core.as_raw_fd(), &mut buf, false).unwrap(), Recv::Eof));
    }
}
