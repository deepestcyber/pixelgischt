//! The installation's state of play, as players see it and change it
//! (ADR 20): which games are on offer, whether one is being gathered,
//! played or over, and who sits where. The captain keeps it; gangway passes
//! it to the phones (JSON) and their requests back (postcard).

use serde::{Deserialize, Serialize};

use crate::game::{Outcome, Player};
use crate::settings::{Chosen, Setting};

/// The longest name of a player, in characters.
pub const MAX_PLAYER_NAME: usize = 16;

/// What a player asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Request {
    /// Opens a lobby for the game of this id at the player's display; while
    /// another game is open, a waiting lobby in the queue.
    Open(String),
    /// Takes a seat in the lobby, or in a running game that lets players
    /// join late, or waits for a seat in it while it is full (ADR 25); only
    /// at the player's display.
    Join,
    /// Starts the lobby's game; only its opener, once enough are seated.
    Start,
    /// Gives up the player's seat, in the lobby, the game or the queue, or
    /// their place among those waiting for a seat.
    Leave,
    /// Takes a seat in the waiting lobby of the player with this number.
    Queue(u32),
    /// Ends the lobby or the game running: only an operator (ADR 28).
    /// gangway sends it once harbour has redeemed the operator ticket the
    /// phone gave; it never passes it on from a phone itself.
    End,
    /// Chooses `value`, as the manifest writes it, for the setting
    /// `setting` of the player's lobby or waiting lobby; only its opener
    /// (ADR 27).
    Set { setting: String, value: String },
    /// Brings a game from GitHub, `owner/repo[/path][@ref]`, and opens a
    /// lobby for it as `Open` would, once it is loaded; only where the
    /// installation allows it (ADR 40).
    Bring(String),
    /// Starts the game running anew from its files as they are now, with
    /// the same players and settings, or the figurehead while nothing is
    /// played; only on a captain in dev mode (ADR 42).
    Restart,
}

/// A game a player is bringing (ADR 40): loading, or why it did not load.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Bringing {
    pub player: u32,
    /// The reference as the player gave it.
    pub reference: String,
    /// Why it did not load; none while it loads.
    pub failed: Option<String>,
}

/// A lobby that waits in the queue for the game open to end.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub game: String,
    /// The display it gathers at, and the next game is played on.
    pub display: String,
    pub opener: u32,
    pub seats: Vec<Player>,
    /// The settings chosen, by name: the index of each choice.
    pub settings: Chosen,
}

/// What a game says of itself, from its manifest (ADR 35): told to the
/// phones apart from the state of play, as it changes only with the games
/// on offer.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub description: String,
    pub authors: Vec<String>,
    pub instructions: String,
    /// The icon's PNG file, if the game has one.
    pub icon: Option<std::sync::Arc<Vec<u8>>>,
    /// Its version, and what changed, if it says (ADR 35, as amended on
    /// 2026-12-18).
    pub version: Option<String>,
    pub changelog: Option<String>,
}

/// A game on offer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offering {
    /// Its id: the name of its directory.
    pub id: String,
    pub name: String,
    /// The fewest and most players.
    pub players: [u32; 2],
    /// Whether players may join while it runs.
    pub late: bool,
    /// What the opener of its lobby chooses (ADR 27).
    pub settings: Vec<Setting>,
    /// Where it comes from: `owner/repo[/path]@` and the first seven
    /// characters of its commit (ADR 40); none for a game from a directory.
    pub source: Option<String>,
}

/// Where the installation stands. Each game is at a display: its lobby
/// gathers there, and it is played there.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Nothing is played; any player can open a game.
    Free,
    /// The players of game `game` gather; `opener` may start it. `invited`
    /// are the last game's players, for whom the seats left are kept a
    /// while: a rematch.
    Lobby {
        game: String,
        display: String,
        opener: u32,
        seats: Vec<Player>,
        invited: Vec<u32>,
        /// The settings chosen, by name: the index of each choice.
        settings: Chosen,
    },
    /// Game `game` is played by `seats`; `waiting` wait for a seat, first
    /// first.
    Running {
        game: String,
        display: String,
        seats: Vec<Player>,
        waiting: Vec<Player>,
    },
    /// Game `game` is over, with its outcome if it gave one.
    Over {
        game: String,
        display: String,
        seats: Vec<Player>,
        outcome: Option<Outcome>,
    },
}

/// What every phone is told of the installation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    /// The display the crew plays on.
    pub display: String,
    pub games: Vec<Offering>,
    pub phase: Phase,
    /// The lobbies waiting for the next game, first first.
    pub queue: Vec<Waiting>,
    /// Games not on offer that the lobby, the game or the queue plays:
    /// those players brought (ADR 40), and those gone from the offer.
    pub others: Vec<Offering>,
    /// The games players are bringing.
    pub bringing: Vec<Bringing>,
    /// Whether players may bring their own games here (ADR 40).
    pub own: bool,
}

impl Default for Status {
    fn default() -> Status {
        Status {
            display: String::new(),
            games: Vec::new(),
            phase: Phase::Free,
            queue: Vec::new(),
            others: Vec::new(),
            bringing: Vec::new(),
            own: false,
        }
    }
}

/// A player's name as given, made fit to show: without control characters
/// and spaces at the ends, at most [`MAX_PLAYER_NAME`] characters;
/// `Player N` when nothing is left.
pub fn name(given: &str, player: u32) -> String {
    let clean: String = given
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_PLAYER_NAME)
        .collect();
    let clean = clean.trim_end().to_string();
    if clean.is_empty() {
        format!("Player {player}")
    } else {
        clean
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{read_frame, write_frame};
    use crate::settings::Choice;

    #[test]
    fn names_are_made_fit_to_show() {
        assert_eq!(name("  Anna ", 1), "Anna");
        assert_eq!(name("A\u{7}n\nna", 1), "Anna");
        assert_eq!(name("", 3), "Player 3");
        assert_eq!(name(" \t ", 3), "Player 3");
        assert_eq!(name(&"ä".repeat(20), 1), "ä".repeat(MAX_PLAYER_NAME));
        assert_eq!(name("Captain Herring!", 1), "Captain Herring!");
        assert_eq!(name("Captain Herrings X", 1), "Captain Herrings");
    }

    #[test]
    fn survives_postcard_and_json() {
        let anna = Player {
            number: 1,
            name: "Anna".into(),
        };
        let status = Status {
            display: "hall".into(),
            games: vec![Offering {
                id: "tracer".into(),
                name: "Tracer".into(),
                players: [1, 8],
                late: true,
                settings: vec![Setting {
                    name: "scale".into(),
                    label: "Size".into(),
                    choices: vec![Choice {
                        value: "1".into(),
                        label: "Small".into(),
                    }],
                    default: 0,
                }],
                source: Some("anna/games/tracer@0123456".into()),
            }],
            phase: Phase::Lobby {
                game: "tracer".into(),
                display: "hall".into(),
                opener: 1,
                seats: vec![anna.clone()],
                invited: vec![2],
                settings: Chosen::from([("scale".into(), 0)]),
            },
            queue: vec![Waiting {
                game: "tracer".into(),
                display: "foyer".into(),
                opener: 3,
                seats: vec![],
                settings: Chosen::new(),
            }],
            others: vec![],
            bringing: vec![Bringing {
                player: 2,
                reference: "anna/games/race@main".into(),
                failed: Some("not found".into()),
            }],
            own: true,
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &status).unwrap();
        write_frame(&mut wire, &Request::Open("tracer".into())).unwrap();
        let mut read = &wire[..];
        assert_eq!(
            read_frame::<Status>(&mut read).unwrap(),
            Some(status.clone())
        );
        assert_eq!(
            read_frame::<Request>(&mut read).unwrap(),
            Some(Request::Open("tracer".into()))
        );
        let json = serde_json::to_string(&status).unwrap();
        assert!(
            json.contains(
                r#""phase":{"lobby":{"game":"tracer","display":"hall","opener":1,"seats":[{"number":1,"name":"Anna"}],"invited":[2],"settings":{"scale":0}}}"#
            ),
            "{json}"
        );
        assert_eq!(serde_json::to_string(&Phase::Free).unwrap(), r#""free""#);
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"open":"tracer"}"#).unwrap(),
            Request::Open("tracer".into())
        );
        assert_eq!(
            serde_json::from_str::<Request>(r#""join""#).unwrap(),
            Request::Join
        );
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"queue":3}"#).unwrap(),
            Request::Queue(3)
        );
        assert_eq!(
            serde_json::from_str::<Request>(r#""end""#).unwrap(),
            Request::End
        );
        assert_eq!(
            serde_json::from_str::<Request>(r#""restart""#).unwrap(),
            Request::Restart
        );
        // Last of the requests: those before keep their numbers on the
        // wire.
        let mut wire = Vec::new();
        write_frame(&mut wire, &Request::Restart).unwrap();
        assert_eq!(wire, [1, 0, 0, 0, 8]);
        let set = Request::Set {
            setting: "scale".into(),
            value: "2".into(),
        };
        assert_eq!(
            serde_json::from_str::<Request>(r#"{"set":{"setting":"scale","value":"2"}}"#).unwrap(),
            set
        );
        let mut wire = Vec::new();
        write_frame(&mut wire, &set).unwrap();
        assert_eq!(read_frame::<Request>(&mut &wire[..]).unwrap(), Some(set));
    }
}
