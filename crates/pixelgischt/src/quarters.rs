//! The installation's state of play, as players see it and change it
//! (ADR 20): which games are on offer, whether one is being gathered,
//! played or over, and who sits where. The captain keeps it; gangway passes
//! it to the phones (JSON) and their requests back (postcard).

use serde::{Deserialize, Serialize};

use crate::game::{Outcome, Player};

/// The longest name of a player, in characters.
pub const MAX_PLAYER_NAME: usize = 16;

/// What a player asks for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Request {
    /// Opens a lobby for the game of this id, when nothing is played.
    Open(String),
    /// Takes a seat in the lobby, or in a running game that lets players
    /// join late.
    Join,
    /// Starts the lobby's game; only its opener, once enough are seated.
    Start,
    /// Gives up the player's seat.
    Leave,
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
}

/// Where the installation stands.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    /// Nothing is played; any player can open a game.
    Free,
    /// The players of game `game` gather; `opener` may start it.
    Lobby {
        game: String,
        opener: u32,
        seats: Vec<Player>,
    },
    /// Game `game` is played by `seats`.
    Running { game: String, seats: Vec<Player> },
    /// Game `game` is over, with its outcome if it gave one.
    Over {
        game: String,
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
}

impl Default for Status {
    fn default() -> Status {
        Status {
            display: String::new(),
            games: Vec::new(),
            phase: Phase::Free,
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
            }],
            phase: Phase::Lobby {
                game: "tracer".into(),
                opener: 1,
                seats: vec![anna.clone()],
            },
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
            json.contains(r#""phase":{"lobby":{"game":"tracer","opener":1,"seats":[{"number":1,"name":"Anna"}]}}"#),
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
    }
}
