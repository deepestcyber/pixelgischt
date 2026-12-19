//! What the sailors did, as the captain sums it up (ADR 21): live values
//! for the sailors logged in and totals per name over all sessions. The
//! captain sends them to gangway, gangway passes them to harbour, which
//! shows them on a public page. The numbers are what the sailors say.

use serde::{Deserialize, Serialize};

use crate::protocol::{check_gang, check_sailor_name, check_software};
use crate::telemetry::{Reach, Step, check_sounding};

/// Sailors logged in that are sent along, at most.
pub const MAX_SAILORS: usize = 100;

/// Totals that are sent along, at most: those counted last.
pub const MAX_TOTALS: usize = 200;

/// The longest name of a display or a game that is sent along, in bytes.
pub const MAX_LABEL: usize = 64;

/// The longest source of a game that is sent along, in bytes.
pub const MAX_SOURCE: usize = 256;

/// Sailors refused for their version that are sent along, at most.
pub const MAX_REFUSED: usize = 50;

/// Voyages that are sent along, at most: the latest (ADR 43).
pub const MAX_VOYAGES: usize = 20;

/// Soundings that are sent along, at most: the latest (ADR 43).
pub const MAX_SOUNDINGS: usize = 20;

/// The length of a sailing's id: 16 hex digits (ADR 43).
pub const SAILING: usize = 16;

/// The sailors' statistics, with the display played on and the game.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    /// The captain's sailing: drawn at random as it starts, [`SAILING`]
    /// lowercase hex digits (ADR 43).
    pub sailing: String,
    /// The captain's release, as a sailor's software.
    pub version: String,
    /// The display the crew draws on.
    pub display: String,
    /// The game being played, by its name; none while nothing is.
    pub game: Option<String>,
    /// Where the game being played comes from, as [`Offering::source`]
    /// says; none for a game from a directory.
    ///
    /// [`Offering::source`]: crate::quarters::Offering::source
    #[serde(default)]
    pub source: Option<String>,
    /// The sailors logged in.
    pub sailors: Vec<Sailor>,
    /// Totals per display, name and gang since the captain started: those
    /// counted last, at most [`MAX_TOTALS`].
    pub totals: Vec<Total>,
    /// The crew's numbers, as they are now.
    pub numbers: Numbers,
    /// Sailors the captain refused for their protocol version lately
    /// (ADR 39), the latest first.
    pub refused: Vec<Refused>,
    /// The sailing's latest games played, the latest last (ADR 43).
    pub voyages: Vec<Voyage>,
    /// The sailing's latest soundings of the display, the latest last
    /// (ADR 36, ADR 43).
    pub soundings: Vec<Sounded>,
}

/// A sounding of the display as taken (ADR 36), with what the crew sent
/// while it was taken (ADR 43).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sounded {
    /// Its number in the sailing.
    pub n: u64,
    /// When it was taken, in seconds since the Unix epoch.
    pub at: u64,
    /// The display, the threshold, the steps, the reach and the display's
    /// pixels, as in [`telemetry::Sounding`].
    ///
    /// [`telemetry::Sounding`]: crate::telemetry::Sounding
    pub display: String,
    pub threshold: f32,
    pub steps: Vec<Step>,
    pub reach: Option<Reach>,
    pub pixels: u64,
    /// The pixels the crew sent a second while it was taken, and the
    /// sailors logged in then; none without sailors.
    pub rate: u64,
    pub sailors: u32,
}

/// A game played, from its start to its end (ADR 43); the figurehead is
/// none.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Voyage {
    /// Its number in the sailing.
    pub n: u64,
    /// The game's id, its name, and where it comes from as
    /// [`Offering::source`] says.
    ///
    /// [`Offering::source`]: crate::quarters::Offering::source
    pub game: String,
    pub name: String,
    pub source: Option<String>,
    /// The display it is played on.
    pub display: String,
    /// When it started and ended, in seconds since the Unix epoch; no end
    /// while it runs.
    pub started: u64,
    pub ended: Option<u64>,
    /// How it ended; none while it runs.
    pub ending: Option<Ending>,
    /// The most players seated at once, and the players seated over all.
    pub most: u32,
    pub players: u32,
}

/// How a voyage ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Ending {
    /// The game said it is over.
    Over,
    /// Its players left it, let it lie idle, or an operator ended it.
    Closed,
    /// Started anew, as in dev mode (ADR 42).
    Restarted,
    /// The game failed, was late or went.
    Failed,
}

impl Ending {
    /// Its name, as in JSON.
    pub fn name(self) -> &'static str {
        match self {
            Ending::Over => "over",
            Ending::Closed => "closed",
            Ending::Restarted => "restarted",
            Ending::Failed => "failed",
        }
    }
}

/// Why a sailor's protocol version was refused: older than the captain's
/// minimum, or newer than its newest.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Too {
    Old,
    New,
}

/// A sailor the captain refused for its protocol version.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub name: String,
    pub protocol: u32,
    pub software: String,
    pub too: Too,
    /// When it was last refused, in seconds since the Unix epoch.
    pub at: u64,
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
    /// The sailors logged in.
    pub sailors: u32,
    /// The display's pixels, of which the reach is a share.
    pub pixels: u64,
}

/// A sailor logged in.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sailor {
    pub name: String,
    /// Its gang, empty for none (ADR 43).
    pub gang: String,
    /// The protocol version it speaks and its release (ADR 39).
    pub protocol: u32,
    pub software: String,
    /// When it logged in, in seconds since the Unix epoch.
    pub since: u64,
    pub pixels_per_second: u64,
    pub bytes_per_second: u64,
    /// The sprites it draws.
    pub sprites: u32,
}

/// What the sailors of one name and gang sent on one display since the
/// captain started (ADR 43).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Total {
    /// The display, by its name.
    pub display: String,
    pub name: String,
    /// Empty for none.
    pub gang: String,
    pub pixels: u64,
    pub bytes: u64,
    /// Its sailors logged in now.
    pub sessions: u32,
    /// First and last seen, in seconds since the Unix epoch.
    pub first: u64,
    pub last: u64,
}

/// Checks a sailing's id: [`SAILING`] lowercase hex digits.
pub fn check_sailing(sailing: &str) -> Result<(), String> {
    let fits = sailing.len() == SAILING
        && sailing
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
    if fits {
        Ok(())
    } else {
        Err(format!(
            "sailing {sailing:?}: {SAILING} lowercase hex digits"
        ))
    }
}

impl Stats {
    /// Checks what comes from elsewhere: no more than [`MAX_SAILORS`] and
    /// [`MAX_TOTALS`], proper sailor names, labels of at most
    /// [`MAX_LABEL`] bytes.
    pub fn check(&self) -> Result<(), String> {
        check_sailing(&self.sailing)?;
        check_software(&self.version)?;
        if self.sailors.len() > MAX_SAILORS {
            return Err(format!("more than {MAX_SAILORS} sailors"));
        }
        if self.totals.len() > MAX_TOTALS {
            return Err(format!("more than {MAX_TOTALS} totals"));
        }
        if self.refused.len() > MAX_REFUSED {
            return Err(format!("more than {MAX_REFUSED} refused sailors"));
        }
        if self.voyages.len() > MAX_VOYAGES {
            return Err(format!("more than {MAX_VOYAGES} voyages"));
        }
        if self.soundings.len() > MAX_SOUNDINGS {
            return Err(format!("more than {MAX_SOUNDINGS} soundings"));
        }
        for sounded in &self.soundings {
            check_sounding(&sounded.display, sounded.threshold, &sounded.steps)?;
        }
        for voyage in &self.voyages {
            let labels = [&voyage.name, &voyage.display];
            if labels.iter().any(|label| label.len() > MAX_LABEL) {
                return Err(format!(
                    "a voyage's game or display name over {MAX_LABEL} bytes"
                ));
            }
            let sources = std::iter::once(&voyage.game).chain(&voyage.source);
            for text in sources.chain(labels) {
                if text.len() > MAX_SOURCE || text.chars().any(char::is_control) {
                    return Err(format!(
                        "a voyage's game over {MAX_SOURCE} bytes or with control characters"
                    ));
                }
            }
        }
        let displays = self.totals.iter().map(|t| &t.display);
        let labels = std::iter::once(&self.display)
            .chain(&self.game)
            .chain(displays);
        if labels.into_iter().any(|label| label.len() > MAX_LABEL) {
            return Err(format!("a display or game name over {MAX_LABEL} bytes"));
        }
        if let Some(source) = &self.source
            && (source.len() > MAX_SOURCE || source.chars().any(char::is_control))
        {
            return Err(format!(
                "a source over {MAX_SOURCE} bytes or with control characters"
            ));
        }
        let names = self.sailors.iter().map(|s| &s.name);
        let names = names.chain(self.totals.iter().map(|t| &t.name));
        for name in names.chain(self.refused.iter().map(|r| &r.name)) {
            check_sailor_name(name)?;
        }
        let gangs = self.sailors.iter().map(|s| &s.gang);
        for gang in gangs.chain(self.totals.iter().map(|t| &t.gang)) {
            check_gang(gang)?;
        }
        let software = self.sailors.iter().map(|s| &s.software);
        for software in software.chain(self.refused.iter().map(|r| &r.software)) {
            check_software(software)?;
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
            gang: "galley".into(),
            protocol: 1,
            software: "0.1.0".into(),
            since: 1,
            pixels_per_second: 2,
            bytes_per_second: 3,
            sprites: 4,
        }
    }

    fn refused(name: &str) -> Refused {
        Refused {
            name: name.into(),
            protocol: 2,
            software: "0.2.0".into(),
            too: Too::New,
            at: 5,
        }
    }

    fn sounded(n: u64) -> Sounded {
        Sounded {
            n,
            at: 100,
            display: "hall".into(),
            threshold: 0.5,
            steps: vec![
                Step {
                    pixels: 256,
                    share: 0.75,
                },
                Step {
                    pixels: 1024,
                    share: 0.25,
                },
            ],
            reach: Some(Reach::About(512)),
            pixels: 2_073_600,
            rate: 80_000,
            sailors: 2,
        }
    }

    fn voyage(n: u64) -> Voyage {
        Voyage {
            n,
            game: "anna/games/pirates@0123456".into(),
            name: "Pixel Pirates".into(),
            source: Some("anna/games/pirates@0123456".into()),
            display: "hall".into(),
            started: 10,
            ended: Some(70),
            ending: Some(Ending::Over),
            most: 4,
            players: 5,
        }
    }

    fn total(name: &str) -> Total {
        Total {
            display: "hall".into(),
            name: name.into(),
            gang: String::new(),
            pixels: 1,
            bytes: 2,
            sessions: 1,
            first: 3,
            last: 4,
        }
    }

    #[test]
    fn checks_what_comes_from_elsewhere() {
        let stats = Stats {
            sailing: "0123456789abcdef".into(),
            version: "0.1.0".into(),
            display: "hall".into(),
            game: Some("Pixel Pirates".into()),
            source: Some("anna/games/pirates@0123456".into()),
            sailors: vec![sailor("anna")],
            totals: vec![total("anna"), total("bo")],
            numbers: Numbers {
                scene: 1,
                rate: 2,
                reach: Some(Reach::About(3)),
                sounded: Some(4),
                sailors: 5,
                pixels: 6,
            },
            refused: vec![refused("cy")],
            voyages: vec![voyage(1)],
            soundings: vec![sounded(1)],
        };
        assert_eq!(stats.check(), Ok(()));
        let json = serde_json::to_string(&stats).unwrap();
        assert!(
            json.contains(
                r#""numbers":{"scene":1,"rate":2,"reach":{"about":3},"sounded":4,"sailors":5,"pixels":6}"#
            ),
            "{json}"
        );
        assert!(
            json.contains(r#""protocol":1,"software":"0.1.0""#)
                && json.contains(
                    r#""refused":[{"name":"cy","protocol":2,"software":"0.2.0","too":"new","at":5}]"#
                ),
            "{json}"
        );
        assert!(
            json.contains(r#""ended":70,"ending":"over","most":4"#),
            "{json}"
        );
        assert!(
            json.contains(r#""reach":{"about":512},"pixels":2073600,"rate":80000"#),
            "{json}"
        );
        assert_eq!(serde_json::from_str::<Stats>(&json).unwrap(), stats);
        // A captain says its sailing and version.
        assert!(Stats::default().check().is_err());
        let bad = [
            Stats {
                sailing: "0123456789ABCDEF".into(),
                ..stats.clone()
            },
            Stats {
                voyages: (0..MAX_VOYAGES as u64 + 1).map(voyage).collect(),
                ..stats.clone()
            },
            Stats {
                soundings: (0..MAX_SOUNDINGS as u64 + 1).map(sounded).collect(),
                ..stats.clone()
            },
            Stats {
                soundings: vec![Sounded {
                    threshold: 1.5,
                    ..sounded(1)
                }],
                ..stats.clone()
            },
            Stats {
                soundings: vec![Sounded {
                    display: "<b>".into(),
                    ..sounded(1)
                }],
                ..stats.clone()
            },
            Stats {
                voyages: vec![Voyage {
                    name: "n".repeat(MAX_LABEL + 1),
                    ..voyage(1)
                }],
                ..stats.clone()
            },
            Stats {
                voyages: vec![Voyage {
                    game: "pirates\n".into(),
                    ..voyage(1)
                }],
                ..stats.clone()
            },
            Stats {
                sailing: "0123456789abcde".into(),
                ..stats.clone()
            },
            Stats {
                version: String::new(),
                ..stats.clone()
            },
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
                source: Some("s".repeat(MAX_SOURCE + 1)),
                ..stats.clone()
            },
            Stats {
                source: Some("anna/games\n@0123456".into()),
                ..stats.clone()
            },
            Stats {
                display: "d".repeat(MAX_LABEL + 1),
                ..stats.clone()
            },
            Stats {
                sailors: vec![Sailor {
                    software: "0.1 beta".into(),
                    ..sailor("anna")
                }],
                ..stats.clone()
            },
            Stats {
                refused: vec![refused("<b>")],
                ..stats.clone()
            },
            Stats {
                sailors: vec![Sailor {
                    gang: "two words".into(),
                    ..sailor("anna")
                }],
                ..stats.clone()
            },
            Stats {
                totals: vec![Total {
                    gang: "<b>".into(),
                    ..total("anna")
                }],
                ..stats.clone()
            },
            Stats {
                totals: vec![Total {
                    display: "d".repeat(MAX_LABEL + 1),
                    ..total("anna")
                }],
                ..stats.clone()
            },
            Stats {
                refused: vec![Refused {
                    software: String::new(),
                    ..refused("cy")
                }],
                ..stats.clone()
            },
            Stats {
                refused: vec![refused("cy"); MAX_REFUSED + 1],
                ..stats.clone()
            },
        ];
        for stats in bad {
            assert!(stats.check().is_err(), "{stats:?}");
        }
    }
}
