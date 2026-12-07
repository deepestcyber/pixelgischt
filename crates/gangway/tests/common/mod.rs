//! A phone made of str0m: offers the two channels the page opens, and talks
//! as the page does.

// Test code throughout, but `allow-unwrap-in-tests` only covers `#[test]`
// functions, and not every test file uses every piece.
#![allow(clippy::unwrap_used, dead_code)]

use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use gangway::link::{Happening, Link};
use gangway::phone::{CONTROL, INPUT, ToPhone};
use str0m::change::SdpPendingOffer;
use str0m::channel::{ChannelConfig, ChannelId, Reliability};

pub const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

pub struct Phone {
    pub link: Link,
    pending: Option<SdpPendingOffer>,
    pub ctl: Option<ChannelId>,
    pub input: Option<ChannelId>,
    /// Messages that came on `ctl`.
    pub said: Vec<ToPhone>,
    seq: u64,
}

impl Phone {
    /// A phone and its offer.
    pub fn new() -> (Phone, String) {
        let channels = vec![
            ChannelConfig {
                label: CONTROL.into(),
                ..Default::default()
            },
            ChannelConfig {
                label: INPUT.into(),
                ordered: false,
                reliability: Reliability::MaxRetransmits { retransmits: 0 },
                ..Default::default()
            },
        ];
        let (link, offer, pending) = Link::offer(LOCAL, channels).unwrap();
        let phone = Phone {
            link,
            pending: Some(pending),
            ctl: None,
            input: None,
            said: Vec::new(),
            seq: 0,
        };
        (phone, offer)
    }

    pub fn accept(&mut self, answer: &str) {
        let pending = self.pending.take().expect("one answer");
        self.link.accept(pending, answer).unwrap();
    }

    /// Drives the link until `done` holds, at most 10 seconds.
    pub fn pump_until(&mut self, mut done: impl FnMut(&Phone) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !done(self) {
            assert!(Instant::now() < deadline, "the phone waited in vain");
            for happening in self.link.poll(Duration::from_millis(20)).unwrap() {
                match happening {
                    Happening::Open { id, label } if label == CONTROL => self.ctl = Some(id),
                    Happening::Open { id, label } if label == INPUT => self.input = Some(id),
                    Happening::Data { id, data } if Some(id) == self.ctl => {
                        self.said.push(serde_json::from_slice(&data).unwrap());
                    }
                    _ => {}
                }
            }
        }
    }

    /// Waits until both channels are open.
    pub fn open(&mut self) {
        self.pump_until(|p| p.ctl.is_some() && p.input.is_some());
    }

    /// Says hello with `seat`, and returns gangway's answer.
    pub fn hello(&mut self, version: u32, seat: &str) -> ToPhone {
        let text = format!(r#"{{"hello":{{"version":{version},"seat":"{seat}"}}}}"#);
        let ctl = self.ctl.unwrap();
        assert!(self.link.send(ctl, text.as_bytes()).unwrap());
        self.next()
    }

    /// The next message on `ctl` not yet taken.
    pub fn next(&mut self) -> ToPhone {
        self.pump_until(|p| !p.said.is_empty());
        self.said.remove(0)
    }

    /// Sends the state of the controls, as the page does on every frame:
    /// `buttons` as JSON, such as `{"turn":[1,true]}`.
    pub fn state(&mut self, buttons: &str) {
        let text = format!(r#"{{"seq":{},"buttons":{buttons}}}"#, self.seq);
        self.seq += 1;
        let input = self.input.unwrap();
        assert!(self.link.send(input, text.as_bytes()).unwrap());
        self.link.poll(Duration::from_millis(5)).unwrap();
    }
}
