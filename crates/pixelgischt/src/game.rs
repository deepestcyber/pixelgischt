//! What captain and helm say about the game they run (ADR 13): the captain
//! starts the game and gives it the pace and the players' input; the helm
//! answers with orders for the crew.
//!
//! Frames as in [`crate::protocol`]: [`write_frame`](crate::protocol::write_frame)
//! and [`read_frame`](crate::protocol::read_frame), over the helm's standard
//! input and output.

use serde::{Deserialize, Serialize};

use crate::controller::{Change, Controller, Item, Picture};
use crate::protocol::Order;
use crate::settings::Chosen;
use crate::stats::Numbers;

/// From captain to helm.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    /// The first message: the display's size, the captain's time `t` at
    /// which the game starts, the players seated in it, the settings
    /// chosen in its lobby (ADR 27), those not given at their defaults,
    /// the crew's numbers (ADR 41), and for the figurehead its display's
    /// join code (ADR 45).
    Start {
        width: u32,
        height: u32,
        t: u64,
        players: Vec<Player>,
        settings: Chosen,
        crew: Numbers,
        join: Option<JoinCode>,
    },
    /// Tick `n` at time `t`, with the players who joined or left, the
    /// input since the last, how many players wait for a seat, and the
    /// crew's numbers as the captain last counted them (ADR 41).
    Tick {
        n: u64,
        t: u64,
        events: Vec<Event>,
        input: Vec<Input>,
        waiting: u32,
        crew: Numbers,
    },
}

/// The join code of a display (ADR 45), for the figurehead: the display's
/// name, the page the code leads to, whether it is the plain code (else
/// the generator's image, which may say more itself), and the code as an
/// image, `rgba` row by row, `width` × `height`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JoinCode {
    pub display: String,
    pub url: String,
    pub plain: bool,
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// A player seated in the game: their number and the name they gave.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Player {
    pub number: u32,
    pub name: String,
}

/// A player came or went while the game runs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Event {
    Join(Player),
    Leave(u32),
}

/// How a game ended, as the game tells it: a text and a list of items,
/// such as the players in their order.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    pub text: String,
    pub items: Vec<Item>,
}

/// The weights of sprites placed in an answer, where not 1: the share of
/// the crew that draws each, greater than 0 and at most 1 (ADR 17).
pub type Weights = Vec<(u32, f32)>;

/// From helm to captain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Answer {
    /// Answer to `Start`: the game's name, its first orders, images
    /// included, its controller with the images the phones may show, and
    /// what its start changed on the controllers.
    Ready {
        name: String,
        orders: Vec<Order>,
        weights: Weights,
        controller: Controller,
        pictures: Vec<Picture>,
        changes: Vec<Change>,
    },
    /// Answer to `Tick` `n`: the orders the game gave, perhaps none, what
    /// it changed on the controllers, the players it lets go, and its
    /// outcome when it is over.
    Orders {
        n: u64,
        orders: Vec<Order>,
        weights: Weights,
        changes: Vec<Change>,
        leaving: Vec<u32>,
        over: Option<Outcome>,
    },
    /// The game failed or broke a limit, and ends; the helm exits.
    Failed { reason: String },
}

/// Something a player did: control `control` took `value`, 1 for a button
/// pressed and 0 for one released, or where an axis stands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Input {
    pub player: u32,
    pub control: String,
    pub value: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{read_frame, write_frame};

    #[test]
    fn messages_survive_a_round_trip() {
        let commands = [
            Command::Start {
                width: 1920,
                height: 1080,
                t: 5,
                players: vec![Player {
                    number: 1,
                    name: "Anna".into(),
                }],
                settings: Chosen::from([("scale".into(), 1)]),
                crew: Numbers::default(),
                join: Some(JoinCode {
                    display: "hall".into(),
                    url: "https://harbour.example/d/hall".into(),
                    plain: true,
                    width: 1,
                    height: 2,
                    rgba: vec![0, 0, 0, 255, 255, 255, 255, 255],
                }),
            },
            Command::Tick {
                n: 3,
                t: 99,
                events: vec![
                    Event::Join(Player {
                        number: 2,
                        name: "Bo".into(),
                    }),
                    Event::Leave(1),
                ],
                input: vec![Input {
                    player: 2,
                    control: "fire".into(),
                    value: 1.0,
                }],
                waiting: 2,
                crew: Numbers {
                    scene: 4000,
                    rate: 900_000,
                    reach: Some(crate::telemetry::Reach::About(30_000)),
                    sounded: Some(12),
                    sailors: 3,
                    pixels: 2_073_600,
                },
            },
        ];
        let answers = [
            Answer::Ready {
                name: "Tracer".into(),
                orders: vec![Order::Clear],
                weights: vec![],
                controller: Controller::default(),
                pictures: vec![Picture {
                    name: "ship".into(),
                    frames: 2,
                    png: vec![1, 2, 3],
                }],
                changes: vec![Change::Layout {
                    player: None,
                    name: "lobby".into(),
                }],
            },
            Answer::Orders {
                n: 3,
                orders: vec![Order::Remove { sprite: 1 }],
                weights: vec![(1, 0.25)],
                changes: vec![],
                leaving: vec![2],
                over: Some(Outcome {
                    text: "Bo wins".into(),
                    items: vec![Item {
                        text: "Bo".into(),
                        ..Item::default()
                    }],
                }),
            },
            Answer::Failed {
                reason: "out of time".into(),
            },
        ];
        let mut wire = Vec::new();
        for command in &commands {
            write_frame(&mut wire, command).unwrap();
        }
        let mut input = &wire[..];
        for command in commands {
            assert_eq!(read_frame::<Command>(&mut input).unwrap(), Some(command));
        }
        let mut wire = Vec::new();
        for answer in &answers {
            write_frame(&mut wire, answer).unwrap();
        }
        let mut input = &wire[..];
        for answer in answers {
            assert_eq!(read_frame::<Answer>(&mut input).unwrap(), Some(answer));
        }
    }
}
