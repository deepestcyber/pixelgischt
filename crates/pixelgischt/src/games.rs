//! The games on offer as harbour lists them for an installation's captain
//! (ADR 30, ADR 32): GitHub references for the loader (ADR 14), with what
//! harbour read from their manifests, and the figurehead.

use serde::{Deserialize, Serialize};

/// The games an installation offers, and the list's version, which changes
/// with any change to it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Games {
    pub version: String,
    /// The entries on offer, the oldest first; hidden ones are left out.
    pub games: Vec<Listed>,
    /// The game shown while nothing is played, if an admin chose one; it
    /// may be hidden from the offer.
    pub figurehead: Option<Listed>,
}

/// A game on offer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    /// harbour's number for the entry: it stays when the entry moves on to
    /// another commit.
    pub id: i64,
    /// What to load: `owner/repo[/path]@commit` for a pinned entry, the
    /// branch or tag as entered for one that follows.
    pub reference: String,
    /// The game's name and its fewest and most players, as its manifest
    /// said when harbour read it.
    pub name: String,
    pub players: [u32; 2],
}
