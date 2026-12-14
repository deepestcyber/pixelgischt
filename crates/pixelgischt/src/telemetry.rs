//! What the captain measures along the players' input (ADR 34), as it
//! sends the latest of it to harbour for the office: the game loop, each
//! phone, each sailor. JSON on the way; harbour keeps only the latest.

use serde::{Deserialize, Serialize};

use crate::protocol::{Watch, check_sailor_name};
use crate::quarters::MAX_PLAYER_NAME;
use crate::stats::MAX_SAILORS;

/// Phones that are sent along, at most.
pub const MAX_PHONES: usize = 64;

/// The latest of what the captain measured.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    /// The game loop's last second, while a game runs.
    pub game_loop: Option<LoopSample>,
    /// The phones that are connected, by player number.
    pub phones: Vec<Phone>,
    /// The sailors logged in that said how they keep up.
    pub sailors: Vec<Sailor>,
}

/// One second of the game loop.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LoopSample {
    /// Ticks done.
    pub ticks: u32,
    /// Ticks left out because the loop was behind.
    pub missed: u32,
    /// How long a tick took, from taking the calls to handing on the
    /// orders; none without ticks.
    pub tick: Option<Spread>,
    /// How long the helm took to answer a tick; none without ticks.
    pub helm: Option<Spread>,
    /// The most calls taken at once: how many waited for the loop.
    pub calls: u32,
}

/// Median and largest, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Spread {
    pub median: f32,
    pub max: f32,
}

/// A phone's last second, as gangway saw it, with its last report.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Phone {
    pub player: u32,
    /// The player's name, once they came aboard.
    pub name: Option<String>,
    /// States that came, never came (gaps), and came after a newer one.
    pub received: u32,
    pub lost: u32,
    pub stale: u32,
    /// Input the captain's queue had no room for.
    pub dropped: u32,
    /// How late the states came, above the phone's baseline.
    pub delay: Option<Spread>,
    /// What the phone said of itself last.
    pub report: Option<PhoneReport>,
}

/// What a phone says of itself every 2 seconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PhoneReport {
    /// Frames drawn and states sent, per second.
    pub frames: f32,
    pub sent: f32,
    /// The most bytes waiting in the browser to go out.
    pub buffered: u64,
    /// The connection's round trip, in milliseconds.
    pub rtt: Option<f32>,
    /// Whether the page was hidden at some time.
    pub hidden: bool,
}

/// A sailor's last watch.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sailor {
    pub name: String,
    pub watch: Watch,
}

impl Telemetry {
    /// Checks what comes from elsewhere: no more than [`MAX_PHONES`] and
    /// [`MAX_SAILORS`], proper sailor names, player names fit to show.
    pub fn check(&self) -> Result<(), String> {
        if self.phones.len() > MAX_PHONES {
            return Err(format!("more than {MAX_PHONES} phones"));
        }
        if self.sailors.len() > MAX_SAILORS {
            return Err(format!("more than {MAX_SAILORS} sailors"));
        }
        for name in self.phones.iter().filter_map(|p| p.name.as_deref()) {
            if name.chars().count() > MAX_PLAYER_NAME || name.chars().any(char::is_control) {
                return Err(format!("a player name not fit to show: {name:?}"));
            }
        }
        for sailor in &self.sailors {
            check_sailor_name(&sailor.name)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phone(name: &str) -> Phone {
        Phone {
            player: 1,
            name: Some(name.into()),
            ..Phone::default()
        }
    }

    fn sailor(name: &str) -> Sailor {
        Sailor {
            name: name.into(),
            watch: Watch::default(),
        }
    }

    #[test]
    fn checks_what_comes_from_elsewhere() {
        let telemetry = Telemetry {
            game_loop: Some(LoopSample::default()),
            phones: vec![phone("Anna ä"), Phone::default()],
            sailors: vec![sailor("deck")],
        };
        assert_eq!(telemetry.check(), Ok(()));
        assert_eq!(Telemetry::default().check(), Ok(()));
        let bad = [
            Telemetry {
                phones: vec![Phone::default(); MAX_PHONES + 1],
                ..telemetry.clone()
            },
            Telemetry {
                sailors: vec![sailor("deck"); MAX_SAILORS + 1],
                ..telemetry.clone()
            },
            Telemetry {
                phones: vec![phone(&"x".repeat(MAX_PLAYER_NAME + 1))],
                ..telemetry.clone()
            },
            Telemetry {
                phones: vec![phone("a\nb")],
                ..telemetry.clone()
            },
            Telemetry {
                sailors: vec![sailor("<script>")],
                ..telemetry.clone()
            },
        ];
        for bad in bad {
            assert!(bad.check().is_err(), "{bad:?}");
        }
    }

    #[test]
    fn goes_through_json() {
        let telemetry = Telemetry {
            game_loop: Some(LoopSample {
                ticks: 30,
                missed: 1,
                tick: Some(Spread {
                    median: 0.5,
                    max: 12.0,
                }),
                helm: None,
                calls: 4,
            }),
            phones: vec![Phone {
                report: Some(PhoneReport {
                    rtt: Some(20.5),
                    ..PhoneReport::default()
                }),
                ..phone("Bo")
            }],
            sailors: vec![sailor("deck")],
        };
        let json = serde_json::to_string(&telemetry).unwrap();
        assert_eq!(serde_json::from_str::<Telemetry>(&json).unwrap(), telemetry);
    }
}
