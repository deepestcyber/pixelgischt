//! What the captain measures along the players' input (ADR 34), as it
//! sends the latest of it to harbour for the office: the game loop, each
//! phone, each sailor, and the last sounding of the display (ADR 36).
//! JSON on the way; harbour keeps only the latest.

use serde::{Deserialize, Serialize};

use crate::display::check_name;
use crate::protocol::{Watch, check_sailor_name, check_software};
use crate::quarters::MAX_PLAYER_NAME;
use crate::stats::{MAX_SAILORS, Numbers};

/// Phones that are sent along, at most.
pub const MAX_PHONES: usize = 64;

/// Steps of a sounding sent along, at most; a sounding of the largest
/// display takes some 20.
pub const MAX_STEPS: usize = 40;

/// The latest of what the captain measured.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    /// The game loop's last second, while a game runs.
    pub game_loop: Option<LoopSample>,
    /// The phones that are connected, by player number.
    pub phones: Vec<Phone>,
    /// The sailors logged in that said how they keep up.
    pub sailors: Vec<Sailor>,
    /// The last sounding of the display, once one was taken.
    pub sounding: Option<Sounding>,
    /// The crew's numbers (ADR 37), as with the statistics.
    pub numbers: Numbers,
}

/// A sounding of the display (ADR 36): how much of a rectangle of each
/// size the crew kept, and the reach that follows.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sounding {
    /// The display's name.
    pub display: String,
    /// Seconds since it was taken, as the telemetry left the captain.
    pub age: u64,
    /// The share of a sprite that must be ours to be recognised, 0 to 1.
    pub threshold: f32,
    /// The steps taken, by size.
    pub steps: Vec<Step>,
    /// None without steps.
    pub reach: Option<Reach>,
    /// The display's pixels.
    pub pixels: u64,
}

/// A step of a sounding: a rectangle of `pixels`, of which `share` was
/// ours, 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Step {
    pub pixels: u64,
    pub share: f32,
}

/// The most pixels the crew keeps at the threshold.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Reach {
    /// Fewer than the smallest rectangle's.
    Less(u64),
    /// About this many, between two steps.
    About(u64),
    /// The whole display, this many: no step fell under the threshold.
    All(u64),
    /// Nothing: no sailor was logged in, so none was taken (ADR 36).
    Empty,
}

impl Reach {
    /// The pixels it stands for.
    pub fn pixels(self) -> u64 {
        match self {
            Reach::Less(n) | Reach::About(n) | Reach::All(n) => n,
            Reach::Empty => 0,
        }
    }
}

/// `n` of `of` pixels in whole percent, as `78`; `<1` for some under half
/// a percent; none of none.
pub fn percent(n: u64, of: u64) -> Option<String> {
    if of == 0 {
        return None;
    }
    let share = n as f64 / of as f64 * 100.0;
    Some(if n > 0 && share < 0.5 {
        "<1".into()
    } else {
        format!("{}", share.round())
    })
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

/// A sailor's last watch, with its versions (ADR 39).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sailor {
    pub name: String,
    pub protocol: u32,
    pub software: String,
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
            check_software(&sailor.software)?;
        }
        if let Some(sounding) = &self.sounding {
            sounding.check()?;
        }
        Ok(())
    }
}

impl Sounding {
    /// Checks what comes from elsewhere: a proper display name, no more
    /// than [`MAX_STEPS`], shares from 0 to 1.
    pub fn check(&self) -> Result<(), String> {
        check_sounding(&self.display, self.threshold, &self.steps)
    }
}

/// Checks a sounding of `display` at `threshold` with its `steps`, as
/// [`Sounding::check`] does.
pub fn check_sounding(display: &str, threshold: f32, steps: &[Step]) -> Result<(), String> {
    check_name(display)?;
    if steps.len() > MAX_STEPS {
        return Err(format!("a sounding of more than {MAX_STEPS} steps"));
    }
    let share = |s: f32| (0.0..=1.0).contains(&s);
    if !share(threshold) || !steps.iter().all(|s| share(s.share)) {
        return Err("a share of a sounding outside 0 to 1".into());
    }
    Ok(())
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
            protocol: 1,
            software: "0.1.0".into(),
            watch: Watch::default(),
        }
    }

    fn sounding() -> Sounding {
        Sounding {
            display: "hall".into(),
            age: 60,
            threshold: 0.35,
            steps: vec![
                Step {
                    pixels: 256,
                    share: 1.0,
                },
                Step {
                    pixels: 512,
                    share: 0.25,
                },
            ],
            reach: Some(Reach::About(400)),
            pixels: 2000,
        }
    }

    #[test]
    fn checks_what_comes_from_elsewhere() {
        let telemetry = Telemetry {
            game_loop: Some(LoopSample::default()),
            phones: vec![phone("Anna ä"), Phone::default()],
            sailors: vec![sailor("deck")],
            sounding: Some(sounding()),
            numbers: Numbers::default(),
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
            Telemetry {
                sailors: vec![Sailor {
                    software: "<script>0.1</script> x".into(),
                    ..sailor("deck")
                }],
                ..telemetry.clone()
            },
            Telemetry {
                sounding: Some(Sounding {
                    display: "<b>".into(),
                    ..sounding()
                }),
                ..telemetry.clone()
            },
            Telemetry {
                sounding: Some(Sounding {
                    steps: vec![Step::default(); MAX_STEPS + 1],
                    ..sounding()
                }),
                ..telemetry.clone()
            },
            Telemetry {
                sounding: Some(Sounding {
                    threshold: f32::NAN,
                    ..sounding()
                }),
                ..telemetry.clone()
            },
            Telemetry {
                sounding: Some(Sounding {
                    steps: vec![Step {
                        pixels: 1,
                        share: 1.5,
                    }],
                    ..sounding()
                }),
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
            sounding: Some(sounding()),
            numbers: Numbers::default(),
        };
        let json = serde_json::to_string(&telemetry).unwrap();
        assert!(json.contains(r#""reach":{"about":400}"#), "{json}");
        assert_eq!(serde_json::from_str::<Telemetry>(&json).unwrap(), telemetry);
    }

    #[test]
    fn a_reach_is_a_share_of_the_display() {
        assert_eq!(Reach::About(500).pixels(), 500);
        assert_eq!(Reach::Empty.pixels(), 0);
        assert_eq!(percent(1_607_680, 2_073_600).as_deref(), Some("78"));
        assert_eq!(percent(2_073_600, 2_073_600).as_deref(), Some("100"));
        assert_eq!(percent(0, 2_073_600).as_deref(), Some("0"));
        assert_eq!(percent(256, 2_073_600).as_deref(), Some("<1"));
        assert_eq!(percent(10_368, 2_073_600).as_deref(), Some("1"));
        assert_eq!(percent(5, 0), None);
    }
}
