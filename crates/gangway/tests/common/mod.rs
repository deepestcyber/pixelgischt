//! A phone made of str0m: offers the two channels the page opens, and talks
//! as the page does.

// Test code throughout, but `allow-unwrap-in-tests` only covers `#[test]`
// functions, and not every test file uses every piece.
#![allow(clippy::unwrap_used, dead_code)]

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use aws_lc_rs::rand::SystemRandom;
use aws_lc_rs::signature::{Ed25519KeyPair, KeyPair};
use gangway::dock::Signer;
use gangway::link::{Happening, Link};
use gangway::phone::{AboutInfo, CONTROL, INPUT, ToPhone};
use pixelgischt::login::PUBLIC_KEY;
use pixelgischt::quarters::Status;
use str0m::change::SdpPendingOffer;
use str0m::channel::{ChannelConfig, ChannelId, Reliability};

pub const LOCAL: IpAddr = IpAddr::V4(Ipv4Addr::LOCALHOST);

/// A captain's key, made for a test.
pub struct TestKey(Ed25519KeyPair);

impl TestKey {
    pub fn new() -> Arc<TestKey> {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        Arc::new(TestKey(Ed25519KeyPair::from_pkcs8(pkcs8.as_ref()).unwrap()))
    }
}

impl Signer for TestKey {
    fn public_key(&self) -> [u8; PUBLIC_KEY] {
        self.0.public_key().as_ref().try_into().unwrap()
    }

    fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.0.sign(message).as_ref().to_vec()
    }
}

pub struct Phone {
    pub link: Link,
    pending: Option<SdpPendingOffer>,
    pub ctl: Option<ChannelId>,
    pub input: Option<ChannelId>,
    /// Messages that came on `ctl`, but the state of play and what the
    /// games say of themselves.
    pub said: Vec<ToPhone>,
    /// The states of play that came on `ctl`.
    pub statuses: Vec<Status>,
    /// What the games say of themselves, each time it came.
    pub abouts: Vec<Vec<AboutInfo>>,
    /// The crew's numbers, each time they came.
    pub crews: Vec<pixelgischt::stats::Numbers>,
    /// Binary messages that came on `ctl`: the images.
    pub chunks: Vec<Vec<u8>>,
    pub seq: u64,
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
            statuses: Vec::new(),
            abouts: Vec::new(),
            crews: Vec::new(),
            chunks: Vec::new(),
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
                    Happening::Data {
                        id,
                        binary: false,
                        data,
                    } if Some(id) == self.ctl => match serde_json::from_slice(&data).unwrap() {
                        ToPhone::Status(status) => self.statuses.push(status),
                        ToPhone::About(about) => self.abouts.push(about),
                        ToPhone::Crew(numbers) => self.crews.push(numbers),
                        said => self.said.push(said),
                    },
                    Happening::Data {
                        id,
                        binary: true,
                        data,
                    } if Some(id) == self.ctl => self.chunks.push(data),
                    _ => {}
                }
            }
        }
    }

    /// Waits until both channels are open.
    pub fn open(&mut self) {
        self.pump_until(|p| p.ctl.is_some() && p.input.is_some());
    }

    /// Says hello with `ticket`, without a motion sensor, and returns
    /// gangway's answer.
    pub fn hello(&mut self, version: u32, ticket: &str) -> ToPhone {
        self.hello_with(version, ticket, false)
    }

    /// Says hello with `ticket` and whether the phone has a motion sensor,
    /// and returns gangway's answer.
    pub fn hello_with(&mut self, version: u32, ticket: &str, motion: bool) -> ToPhone {
        self.say(&format!(
            r#"{{"hello":{{"version":{version},"ticket":"{ticket}","motion":{motion}}}}}"#
        ));
        self.next()
    }

    /// Sends `text` on `ctl`.
    pub fn say(&mut self, text: &str) {
        let ctl = self.ctl.unwrap();
        assert!(self.link.send(ctl, text.as_bytes()).unwrap());
    }

    /// Takes the game, the layout and what is set on it, as gangway sends
    /// them after a welcome; the game's controller.
    pub fn game(&mut self) -> ToPhone {
        let game = self.next();
        assert!(matches!(game, ToPhone::Game { .. }), "{game:?}");
        let layout = self.next();
        assert!(matches!(layout, ToPhone::Layout(_)), "{layout:?}");
        game
    }

    /// The next state of play not yet taken.
    pub fn status(&mut self) -> Status {
        self.pump_until(|p| !p.statuses.is_empty());
        self.statuses.remove(0)
    }

    /// The next message on `ctl` not yet taken, but the state of play.
    pub fn next(&mut self) -> ToPhone {
        self.pump_until(|p| !p.said.is_empty());
        self.said.remove(0)
    }

    /// Sends the state of the controls, as the page does on every frame:
    /// `buttons` as JSON, such as `{"turn":[1,true]}`.
    pub fn state(&mut self, buttons: &str) {
        self.state_with(buttons, "{}");
    }

    /// Sends the state of buttons and axes, each as JSON.
    pub fn state_with(&mut self, buttons: &str, axes: &str) {
        let text = format!(
            r#"{{"seq":{},"buttons":{buttons},"axes":{axes}}}"#,
            self.seq
        );
        self.send_state(text);
    }

    /// Sends the state of the controls with the phone's time `t` in
    /// milliseconds, as a newer page does (ADR 34).
    pub fn state_at(&mut self, buttons: &str, t: f64) {
        let text = format!(r#"{{"seq":{},"t":{t},"buttons":{buttons}}}"#, self.seq);
        self.send_state(text);
    }

    fn send_state(&mut self, text: String) {
        self.seq += 1;
        let input = self.input.unwrap();
        assert!(self.link.send(input, text.as_bytes()).unwrap());
        self.link.poll(Duration::from_millis(5)).unwrap();
    }
}
