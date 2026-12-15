//! What the sailors did, as the captain sums it up (ADR 21): live values
//! for the sailors logged in and totals per name over all sessions. The
//! captain sends them to gangway, gangway passes them to harbour, which
//! shows them on a public page. The numbers are what the sailors say.

use serde::{Deserialize, Serialize};

use crate::protocol::check_sailor_name;
use crate::telemetry::Reach;

/// Sailors logged in that are sent along, at most.
pub const MAX_SAILORS: usize = 100;

/// Names whose totals are sent along, at most: those with the most pixels.
pub const MAX_TOTALS: usize = 200;

/// The longest name of a display or a game that is sent along, in bytes.
pub const MAX_LABEL: usize = 64;

/// The sailors' statistics, with the display played on and the game.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// The display the crew draws on.
    pub display: String,
    /// The game being played, by its name; none while nothing is.
    pub game: Option<String>,
    /// The sailors logged in.
    pub sailors: Vec<Sailor>,
    /// Totals per name, the most pixels first.
    pub totals: Vec<Total>,
    /// The crew's numbers, as they are now.
    pub numbers: Numbers,
}

/// The crew's numbers (ADR 37): what the scene asks for, what the crew
/// sends and what it keeps recognisable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Numbers {
    /// The pixels a round of the scene sends.
    pub scene: u64,
    /// The pixels a second of all sailors together.
    pub rate: u64,
    /// The reach of the last sounding, none before the first or without
    /// steps.
    pub reach: Option<Reach>,
    /// Seconds since the last sounding, none before the first.
    pub sounded: Option<u64>,
}

/// A sailor logged in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sailor {
    pub name: String,
    /// When it logged in, in seconds since the Unix epoch.
    pub since: u64,
    pub pixels_per_second: u64,
    pub bytes_per_second: u64,
    /// The sprites it draws.
    pub sprites: u32,
}

/// What the sailors of one name sent over all their sessions.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Total {
    pub name: String,
    pub pixels: u64,
    pub bytes: u64,
    /// First and last seen, in seconds since the Unix epoch.
    pub first: u64,
    pub last: u64,
}

impl Stats {
    /// Checks what comes from elsewhere: no more than [`MAX_SAILORS`] and
    /// [`MAX_TOTALS`], proper sailor names, labels of at most
    /// [`MAX_LABEL`] bytes.
    pub fn check(&self) -> Result<(), String> {
        if self.sailors.len() > MAX_SAILORS {
            return Err(format!("more than {MAX_SAILORS} sailors"));
        }
        if self.totals.len() > MAX_TOTALS {
            return Err(format!("more than {MAX_TOTALS} totals"));
        }
        let labels = std::iter::once(&self.display).chain(&self.game);
        if labels.into_iter().any(|label| label.len() > MAX_LABEL) {
            return Err(format!("a display or game name over {MAX_LABEL} bytes"));
        }
        let names = self.sailors.iter().map(|s| &s.name);
        for name in names.chain(self.totals.iter().map(|t| &t.name)) {
            check_sailor_name(name)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sailor(name: &str) -> Sailor {
        Sailor {
            name: name.into(),
            since: 1,
            pixels_per_second: 2,
            bytes_per_second: 3,
            sprites: 4,
        }
    }

    fn total(name: &str) -> Total {
        Total {
            name: name.into(),
            pixels: 1,
            bytes: 2,
            first: 3,
            last: 4,
        }
    }

    #[test]
    fn checks_what_comes_from_elsewhere() {
        let stats = Stats {
            display: "hall".into(),
            game: Some("Pixel Pirates".into()),
            sailors: vec![sailor("anna")],
            totals: vec![total("anna"), total("bo")],
            numbers: Numbers {
                scene: 1,
                rate: 2,
                reach: Some(Reach::About(3)),
                sounded: Some(4),
            },
        };
        assert_eq!(stats.check(), Ok(()));
        let json = serde_json::to_string(&stats).unwrap();
        assert!(
            json.contains(r#""numbers":{"scene":1,"rate":2,"reach":{"about":3},"sounded":4}"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Stats>(&json).unwrap(), stats);
        assert_eq!(Stats::default().check(), Ok(()));
        let bad = [
            Stats {
                sailors: vec![sailor("an na")],
                ..stats.clone()
            },
            Stats {
                totals: vec![total("<script>")],
                ..stats.clone()
            },
            Stats {
                sailors: vec![sailor("a"); MAX_SAILORS + 1],
                ..stats.clone()
            },
            Stats {
                totals: vec![total("a"); MAX_TOTALS + 1],
                ..stats.clone()
            },
            Stats {
                game: Some("g".repeat(MAX_LABEL + 1)),
                ..stats.clone()
            },
            Stats {
                display: "d".repeat(MAX_LABEL + 1),
                ..stats.clone()
            },
        ];
        for stats in bad {
            assert!(stats.check().is_err(), "{stats:?}");
        }
    }
}
