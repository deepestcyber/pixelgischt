//! gangway: holds the players' phones for the captain (ADR 18), inside the
//! captain's process (ADR 31). It fetches their WebRTC offers from harbour,
//! answers them, keeps the data channels, and hands what the players do to
//! the captain's game loop through a [`Deck`].
//!
//! See `docs/development/0005-gangway-completed.md` and part 5 of
//! `docs/development/0008-harbour-administration-active.md`.

use std::sync::Arc;

use pixelgischt::game::Input;
use pixelgischt::quarters::Request;

pub mod board;
pub mod dock;
pub mod link;
pub mod phone;

/// What a phone hands to the captain.
#[derive(Clone, Debug, PartialEq)]
pub enum Hail {
    /// A player did something.
    Input(Input),
    /// A player's phone came aboard, opened at the display of this name,
    /// with the name the player gave; again when the name changes.
    Aboard {
        player: u32,
        display: String,
        name: String,
    },
    /// A player asks to open, join, start or leave a game, or an operator
    /// ends it.
    Request { player: u32, request: Request },
}

/// Hands a hail to the captain; false once the captain is gone. The
/// captain decides what it takes when its game loop falls behind.
pub type Deck = Arc<dyn Fn(Hail) -> bool + Send + Sync>;
