//! Internet: the mobile data link and a request test.
//!
//! Says plainly what the build can do. Where there is no modem underneath
//! it says "not in this build" and nothing pretends to connect.

use alloc::boxed::Box;
use alloc::string::String;
use core::fmt::Write;

use wp_living::{palette as P, text, Framebuffer};

use crate::platform::{HttpRequest, HttpState, Key, NetLink, Platform};
use crate::ui::{self, Ctx, List, Row};
use crate::{Nav, Screen, Sys};

/// Plain http first: it needs the link, DNS and TCP but no TLS.
pub const TEST_HTTP: &str = "http://example.com/";
/// The itel hub: https, the host the Agent relay will also live on.
pub const TEST_HTTPS: &str = "https://itel-hub.onrender.com/";

pub struct Internet {
    list: List,
    link: NetLink,
    /// The request in flight was started from this row.
    running: Option<&'static str>,
    received: u32,
    /// Start this as soon as the link is up.
    queued: Option<(&'static str, bool)>,
    result: Option<String>,
    body: Option<alloc::vec::Vec<u8>>,
    /// The last https test failed on the certificate: offer to go on.
    cert_retry: bool,
    /// The link's name and how it gets out (`Platform::net_via`).
    via: (&'static str, &'static str),
}

impl Default for Internet {
    fn default() -> Self {
        Self::new()
    }
}

impl Internet {
    pub fn new() -> Self {
        Internet {
            list: List::new(30),
            link: NetLink::Unavailable,
            running: None,
            received: 0,
            queued: None,
            result: None,
            body: None,
            cert_retry: false,
            via: ("Mobile data", "through the SIM"),
        }
    }

    fn start(&mut self, url: &'static str, trust: bool, sys: &mut Sys, p: &mut dyn Platform) {
        if self.running.is_some() {
            sys.say("A request is still running.");
            return;
        }
        match self.link {
            NetLink::Unavailable => {
                self.result = Some(String::from("Not in this build: no modem underneath."));
            }
            NetLink::Online => {
                let mut req = HttpRequest::get(url);
                req.trust_any_cert = trust;
                req.max_body = 16 * 1024;
                self.result = None;
                self.body = None;
                self.cert_retry = false;
                self.received = 0;
                // A failed start is reported by the next poll.
                let _ = p.http_start(&req);
                self.running = Some(url);
            }
            _ => {
                // Bring the link up first, then run the test.
                self.queued = Some((url, trust));
                self.result = None;
                if self.link != NetLink::Connecting && !p.net_connect() {
                    self.queued = None;
                    self.result = Some(String::from("Mobile data could not start."));
                }
            }
        }
    }
}

impl Screen for Internet {
    fn tick(&mut self, sys: &mut Sys, p: &mut dyn Platform, _now: u32) {
        self.link = p.net_link();
        self.via = p.net_via();
        if let Some((url, trust)) = self.queued {
            match self.link {
                NetLink::Online => {
                    self.queued = None;
                    self.start(url, trust, sys, p);
                    return; // poll from the next frame on
                }
                NetLink::Connecting => {}
                _ => self.queued = None,
            }
        }
        if self.running.is_none() {
            return;
        }
        match p.http_poll() {
            HttpState::Busy(n) => self.received = n,
            HttpState::Done(a) => {
                let mut s = String::new();
                let _ = write!(s, "HTTP {} , {} bytes", a.status, a.body.len());
                if a.truncated {
                    s.push_str(" (cut)");
                }
                if a.untrusted {
                    s.push_str("\nCertificate NOT verified.");
                }
                s.push('\n');
                let head = &a.body[..a.body.len().min(240)];
                s.push_str(&ui::printable(head));
                self.result = Some(s);
                self.body = Some(a.body);
                self.running = None;
            }
            HttpState::Failed(why) => {
                self.cert_retry = self.running == Some(TEST_HTTPS) && why.contains("certificate");
                self.result = Some(why);
                self.running = None;
            }
            HttpState::Idle => self.running = None,
        }
    }

    fn key(&mut self, k: Key, sys: &mut Sys, p: &mut dyn Platform, _now: u32) -> Nav {
        if self.list.key(k, 3) {
            return Nav::Stay;
        }
        self.link = p.net_link();
        match k {
            Key::Ok | Key::SoftL => match self.list.sel {
                0 => match self.link {
                    NetLink::Unavailable => sys.say("Not in this build."),
                    NetLink::Online | NetLink::Connecting => {
                        self.queued = None;
                        self.running = None;
                        p.http_cancel();
                        p.net_disconnect();
                    }
                    _ => {
                        if !p.net_connect() {
                            sys.say("Mobile data could not start.");
                        }
                    }
                },
                1 => self.start(TEST_HTTP, false, sys, p),
                _ => {
                    let trust = self.cert_retry;
                    self.start(TEST_HTTPS, trust, sys, p)
                }
            },
            Key::Right => {
                if let Some(b) = &self.body {
                    return Nav::Push(Box::new(crate::screens::reader::Reader::new("Answer", b)));
                }
            }
            Key::SoftR | Key::End => return Nav::Pop,
            _ => {}
        }
        Nav::Stay
    }

    fn leave(&mut self, p: &mut dyn Platform) {
        // The link stays up for other apps; only our own test is dropped.
        p.http_cancel();
        let _ = p.http_poll(); // collect, so no answer stays held in memory
    }

    fn softkeys(&self) -> (&str, &str, &str) {
        let l = match (self.list.sel, self.link) {
            (0, NetLink::Online) | (0, NetLink::Connecting) => "Off",
            (0, _) => "On",
            (2, _) if self.cert_retry => "Trust",
            _ => "Test",
        };
        (l, if self.body.is_some() { "> View" } else { "" }, "Back")
    }

    fn draw(&mut self, fb: &mut Framebuffer, cx: &Ctx, _sys: &Sys) -> bool {
        ui::title(fb, ui::BODY_Y + 6, "Internet", P::DIM);
        let (state, colour) = match self.link {
            NetLink::Unavailable => ("not in this build", P::DIM),
            NetLink::Off => ("off", P::DIM),
            NetLink::Connecting => ("connecting", P::accent()),
            NetLink::Online => ("online", P::ok()),
            NetLink::Failed(_) => ("failed", P::DANGER),
        };
        let https_sub = if self.cert_retry { "go on without checking the certificate" } else { TEST_HTTPS };
        let rows = [
            Row { title: self.via.0, sub: self.via.1, accent: colour, right: state },
            Row { title: "Test plain HTTP", sub: TEST_HTTP, accent: P::accent(), right: "" },
            Row { title: "Test HTTPS", sub: https_sub, accent: P::accent(), right: "" },
        ];
        let anim = self.list.draw(fb, cx, ui::BODY_Y + 24, 120, &rows);

        let y = ui::BODY_Y + 150;
        let mut busy = String::new();
        let msg: &str = if let Some(url) = self.running {
            let _ = write!(busy, "Asking {} ... {} bytes", url, self.received);
            &busy
        } else if self.queued.is_some() {
            "Connecting mobile data first..."
        } else if let Some(r) = &self.result {
            r
        } else if let NetLink::Failed(why) = self.link {
            why
        } else {
            "Tests use a few KB of mobile data."
        };
        let c = if self.running.is_some() || self.queued.is_some() { P::accent() } else { P::INK };
        text::small(|| text::wrap(Some(fb), 8, y, 44, msg, 0, 11, c));
        anim || self.running.is_some() || self.queued.is_some() || self.link == NetLink::Connecting
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{HttpAnswer, MockPlatform};

    fn sys() -> Sys {
        crate::Shell::new_minimal().sys
    }

    #[test]
    fn says_so_when_the_build_has_no_modem() {
        let (mut s, mut p, mut sys) = (Internet::new(), MockPlatform::new(), sys());
        s.tick(&mut sys, &mut p, 0);
        s.list.sel = 1;
        s.key(Key::Ok, &mut sys, &mut p, 0);
        assert!(s.result.as_deref().unwrap().contains("Not in this build"));
        assert!(p.http_started.is_empty());
        assert_eq!(p.net_connects, 0);
    }

    #[test]
    fn a_test_brings_the_link_up_first_then_shows_the_answer() {
        let (mut s, mut p, mut sys) = (Internet::new(), MockPlatform::new(), sys());
        p.net = Some(NetLink::Off);
        p.net_after_connect = Some(NetLink::Connecting);
        s.tick(&mut sys, &mut p, 0);
        s.list.sel = 1;
        s.key(Key::Ok, &mut sys, &mut p, 0);
        assert_eq!(p.net_connects, 1);
        s.tick(&mut sys, &mut p, 0);
        assert!(p.http_started.is_empty(), "nothing is sent before the link is up");
        p.net = Some(NetLink::Online);
        s.tick(&mut sys, &mut p, 0);
        assert_eq!(p.http_started, alloc::vec![(String::from(TEST_HTTP), false)]);
        p.http_script = alloc::vec![
            HttpState::Busy(10),
            HttpState::Done(HttpAnswer { status: 200, body: b"hello".to_vec(), truncated: false, untrusted: false }),
        ];
        s.tick(&mut sys, &mut p, 0);
        assert_eq!(s.received, 10);
        s.tick(&mut sys, &mut p, 0);
        let r = s.result.as_deref().unwrap();
        assert!(r.contains("HTTP 200") && r.contains("hello"), "{r}");
        assert!(s.running.is_none());
    }

    #[test]
    fn a_failed_link_drops_the_queued_test() {
        let (mut s, mut p, mut sys) = (Internet::new(), MockPlatform::new(), sys());
        p.net = Some(NetLink::Off);
        p.net_after_connect = Some(NetLink::Failed("The network refused mobile data."));
        s.tick(&mut sys, &mut p, 0);
        s.list.sel = 2;
        s.key(Key::Ok, &mut sys, &mut p, 0);
        s.tick(&mut sys, &mut p, 0);
        assert!(s.queued.is_none());
        assert!(p.http_started.is_empty());
    }

    #[test]
    fn an_untrusted_certificate_is_never_accepted_without_asking() {
        let (mut s, mut p, mut sys) = (Internet::new(), MockPlatform::new(), sys());
        p.net = Some(NetLink::Online);
        s.tick(&mut sys, &mut p, 0);
        s.list.sel = 2;
        s.key(Key::Ok, &mut sys, &mut p, 0);
        assert_eq!(p.http_started.last().unwrap(), &(String::from(TEST_HTTPS), false));
        p.http_script =
            alloc::vec![HttpState::Failed(String::from("The server's certificate is not trusted by this phone."))];
        s.tick(&mut sys, &mut p, 0);
        assert!(s.cert_retry);
        assert_eq!(s.softkeys().0, "Trust");
        s.key(Key::Ok, &mut sys, &mut p, 0);
        assert_eq!(p.http_started.last().unwrap(), &(String::from(TEST_HTTPS), true));
    }
}
