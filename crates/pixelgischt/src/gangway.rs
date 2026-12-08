//! Between gangway and captain (ADR 18), version [`VERSION`]: gangway holds
//! the players' phones and passes on what they do.
//!
//! Frames as in [`crate::protocol`], over TCP. Specified in
//! `docs/protocol.md`. The order of the variants and their fields is the
//! wire format: new ones go at the end.

use serde::{Deserialize, Serialize};

use crate::controller::{Controller, Picture, Rig};
use crate::game::Input;
use crate::quarters::{Request, Status};
use crate::stats::Stats;

/// The version of this protocol.
pub const VERSION: u32 = 1;

/// From gangway to captain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Hail {
    /// The first message.
    Hello { version: u32 },
    /// A player did something.
    Input(Input),
    /// A player's phone came aboard, opened at the display of this name,
    /// with the name the player gave; again when the name changes.
    Aboard {
        player: u32,
        display: String,
        name: String,
    },
    /// A player asks to open, join, start or leave a game.
    Request { player: u32, request: Request },
}

/// From captain to gangway.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Signal {
    /// Answer to a `Hello` the captain takes, with the names of the
    /// displays, which gangway tells harbour, and the game's ticks a
    /// second, at which gangway turns the phones' state into input.
    Welcome { displays: Vec<String>, rate: u32 },
    /// Answer to a `Hello` the captain does not take; it closes the
    /// connection.
    Refused { reason: String },
    /// The controller of the game now running, with the images the phones
    /// may show; after `Welcome` and when a game starts.
    Controller {
        controller: Controller,
        pictures: Vec<Picture>,
    },
    /// What the game set on its players' controllers, all of it: after
    /// `Controller` and whenever it changes.
    Rig(Rig),
    /// Where the installation stands: after `Welcome` and whenever it
    /// changes.
    Status(Status),
    /// The sailors' statistics (ADR 21), for harbour: every few seconds
    /// while they change.
    Stats(Stats),
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{read_frame, write_frame};

    #[test]
    fn messages_survive_a_round_trip() {
        let hails = [
            Hail::Hello { version: VERSION },
            Hail::Input(Input {
                player: 2,
                control: "turn".into(),
                value: 1.0,
            }),
            Hail::Aboard {
                player: 2,
                display: "hall".into(),
                name: "Anna".into(),
            },
            Hail::Request {
                player: 2,
                request: Request::Open("tracer".into()),
            },
        ];
        let signals = [
            Signal::Welcome {
                displays: vec!["hall".into(), "foyer".into()],
                rate: 30,
            },
            Signal::Controller {
                controller: Controller::default(),
                pictures: vec![],
            },
            Signal::Rig(Rig::default()),
            Signal::Status(Status::default()),
            Signal::Refused {
                reason: "old".into(),
            },
            Signal::Stats(Stats {
                display: "hall".into(),
                game: Some("Pixel Pirates".into()),
                ..Stats::default()
            }),
        ];
        let mut bytes = Vec::new();
        for hail in &hails {
            write_frame(&mut bytes, hail).unwrap();
        }
        for signal in &signals {
            write_frame(&mut bytes, signal).unwrap();
        }
        let mut input = bytes.as_slice();
        for hail in &hails {
            assert_eq!(read_frame::<Hail>(&mut input).unwrap().as_ref(), Some(hail));
        }
        for signal in &signals {
            assert_eq!(
                read_frame::<Signal>(&mut input).unwrap().as_ref(),
                Some(signal)
            );
        }
        assert_eq!(read_frame::<Signal>(&mut input).unwrap(), None);
    }
}
