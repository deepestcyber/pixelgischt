//! What an installation's captain measured (ADR 34), made ready for the
//! office: its live page and the summary on the installation's page.

use pixelgischt::stats::Numbers;
use pixelgischt::telemetry::{self, Reach, Spread, Telemetry};

use crate::pages::count;

/// The captain's numbers are stale after this many seconds without news;
/// gangway posts them every 5 seconds.
pub const STALE: u64 = 10;

/// The latest telemetry, ready to show.
pub struct Live {
    /// How long ago it came, and whether that is too long.
    pub age: u64,
    pub stale: bool,
    pub game_loop: Option<GameLoop>,
    pub phones: Vec<Phone>,
    pub sailors: Vec<Sailor>,
    pub sounding: Option<Sounding>,
    pub crew: Crew,
}

/// The crew's numbers (ADR 37), ready to show.
pub struct Crew {
    /// The scene's pixels a round.
    pub scene: String,
    /// The crew's pixels a second.
    pub rate: String,
    /// The sailors logged in: `3 sailors`.
    pub sailors: String,
    pub reach: String,
    /// How long ago the last sounding was taken: `12 min ago`, `–`.
    pub sounded: String,
    /// Whether the scene is larger than the reach: it fades into the fog.
    pub over: bool,
}

/// The crew's `numbers`, from statistics or telemetry `age` seconds old.
pub fn crew(numbers: &Numbers, age: u64) -> Crew {
    let limit = numbers.reach.map(Reach::pixels);
    Crew {
        scene: format!("{} px", count(numbers.scene)),
        rate: format!("{} px/s", count(numbers.rate)),
        sailors: match numbers.sailors {
            1 => "1 sailor".into(),
            n => format!("{n} sailors"),
        },
        reach: reach(numbers.reach, numbers.pixels),
        sounded: numbers
            .sounded
            .map_or_else(|| "–".into(), |s| ago(s.saturating_add(age))),
        over: limit.is_some_and(|limit| numbers.scene > limit),
    }
}

/// A reach on a display of `pixels`: `about 30.5 k px (50 %)`, without
/// the share if the display's size is not known; `–` for none.
fn reach(reach: Option<Reach>, pixels: u64) -> String {
    let of = |n| telemetry::percent(n, pixels).map_or_else(String::new, |p| format!(" ({p} %)"));
    match reach {
        Some(Reach::Less(n)) => format!("under {} px{}", count(n), of(n)),
        Some(Reach::About(n)) => format!("about {} px{}", count(n), of(n)),
        Some(Reach::All(n)) => format!("all {} px{}", count(n), of(n)),
        Some(Reach::Empty) => "0 px, no sailors".into(),
        None => "–".into(),
    }
}

/// The last sounding of the display (ADR 36).
pub struct Sounding {
    pub display: String,
    /// How long ago it was taken: `12 min ago`.
    pub taken: String,
    pub threshold: String,
    /// The most pixels the crew keeps recognisable: `about 3354 px`.
    pub reach: String,
    pub steps: Vec<Step>,
}

pub struct Step {
    pub pixels: u64,
    pub share: String,
    /// Whether the share is under the threshold.
    pub under: bool,
}

pub struct GameLoop {
    pub ticks: u32,
    pub missed: u32,
    pub tick: String,
    pub helm: String,
    pub calls: u32,
    /// Whether the loop fell behind.
    pub behind: bool,
}

pub struct Phone {
    pub title: String,
    pub received: u32,
    pub lost: u32,
    pub stale: u32,
    pub dropped: u32,
    pub delay: String,
    pub rtt: String,
    pub buffered: String,
    pub sent: String,
    pub hidden: bool,
    /// Whether something here holds the input back.
    pub trouble: bool,
}

pub struct Sailor {
    pub name: String,
    /// Its release and protocol version: `0.1.0, protocol 1`.
    pub version: String,
    pub batches: u32,
    pub late: String,
    pub round: String,
}

/// Delay above a phone's baseline, in milliseconds, from which it is
/// shown as trouble; a frame at 60 Hz is about 17.
const LATE_PHONE: f32 = 100.0;

/// A sailor's versions, as shown: `0.1.0, protocol 1` (ADR 39).
pub fn version(software: &str, protocol: u32) -> String {
    format!("{software}, protocol {protocol}")
}

/// `telemetry`, `age` seconds old, ready to show.
pub fn live(telemetry: &Telemetry, age: u64) -> Live {
    Live {
        age,
        stale: age >= STALE,
        game_loop: telemetry.game_loop.as_ref().map(|l| GameLoop {
            ticks: l.ticks,
            missed: l.missed,
            tick: spread(l.tick),
            helm: spread(l.helm),
            calls: l.calls,
            behind: l.missed > 0,
        }),
        phones: telemetry
            .phones
            .iter()
            .map(|p| {
                let report = p.report.as_ref();
                Phone {
                    title: match &p.name {
                        Some(name) => format!("{name} (player {})", p.player),
                        None => format!("Player {}", p.player),
                    },
                    received: p.received,
                    lost: p.lost,
                    stale: p.stale,
                    dropped: p.dropped,
                    delay: spread(p.delay),
                    rtt: report
                        .and_then(|r| r.rtt)
                        .map_or_else(|| "–".into(), |rtt| format!("{rtt:.0} ms")),
                    buffered: report.map_or_else(|| "–".into(), |r| format!("{} B", r.buffered)),
                    sent: report.map_or_else(|| "–".into(), |r| format!("{:.0}/s", r.sent)),
                    hidden: report.is_some_and(|r| r.hidden),
                    trouble: p.dropped > 0
                        || p.delay.is_some_and(|d| d.max >= LATE_PHONE)
                        || report.is_some_and(|r| r.hidden || r.buffered > 0),
                }
            })
            .collect(),
        sailors: telemetry
            .sailors
            .iter()
            .map(|s| Sailor {
                name: s.name.clone(),
                version: version(&s.software, s.protocol),
                batches: s.watch.batches,
                late: if s.watch.batches == 0 {
                    "–".into()
                } else {
                    format!("{} / {}", number(s.watch.late_median), ms(s.watch.late_max))
                },
                round: s.watch.round.map_or_else(|| "–".into(), ms),
            })
            .collect(),
        crew: crew(&telemetry.numbers, age),
        sounding: telemetry.sounding.as_ref().map(|s| sounding(s, age)),
    }
}

/// The sounding `s`, from telemetry `age` seconds old.
fn sounding(s: &telemetry::Sounding, age: u64) -> Sounding {
    Sounding {
        display: s.display.clone(),
        taken: ago(s.age.saturating_add(age)),
        threshold: percent(s.threshold),
        reach: reach(s.reach, s.pixels),
        steps: s
            .steps
            .iter()
            .map(|step| Step {
                pixels: step.pixels,
                share: percent(step.share),
                under: step.share < s.threshold,
            })
            .collect(),
    }
}

/// A share as whole percent: `35 %`.
fn percent(share: f32) -> String {
    format!("{:.0} %", share * 100.0)
}

/// `40 s ago`, `12 min ago`, `3 h ago`.
fn ago(seconds: u64) -> String {
    match seconds {
        0..60 => format!("{seconds} s ago"),
        60..3600 => format!("{} min ago", seconds / 60),
        _ => format!("{} h ago", seconds / 3600),
    }
}

/// Median and largest: `1.5 / 30 ms`; `–` without.
fn spread(spread: Option<Spread>) -> String {
    spread.map_or_else(
        || "–".into(),
        |s| format!("{} / {}", number(s.median), ms(s.max)),
    )
}

/// Milliseconds: `4.0 ms`, `250 ms`.
fn ms(ms: f32) -> String {
    format!("{} ms", number(ms))
}

/// A number of milliseconds, with a decimal below 10.
fn number(ms: f32) -> String {
    if ms < 10.0 {
        format!("{ms:.1}")
    } else {
        format!("{ms:.0}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::protocol::Watch;
    use pixelgischt::telemetry::{self, LoopSample, PhoneReport};

    #[test]
    fn telemetry_is_made_ready_to_show() {
        let t = Telemetry {
            game_loop: Some(LoopSample {
                ticks: 30,
                missed: 2,
                tick: Some(Spread {
                    median: 1.25,
                    max: 45.6,
                }),
                helm: None,
                calls: 3,
            }),
            phones: vec![
                telemetry::Phone {
                    player: 2,
                    name: Some("Anna".into()),
                    received: 60,
                    delay: Some(Spread {
                        median: 2.0,
                        max: 8.0,
                    }),
                    report: Some(PhoneReport {
                        sent: 59.6,
                        rtt: Some(23.4),
                        ..PhoneReport::default()
                    }),
                    ..telemetry::Phone::default()
                },
                telemetry::Phone {
                    player: 3,
                    dropped: 4,
                    ..telemetry::Phone::default()
                },
            ],
            sailors: vec![telemetry::Sailor {
                name: "deck".into(),
                protocol: 1,
                software: "0.1.0-rc.1".into(),
                watch: Watch {
                    batches: 15,
                    late_median: 0.4,
                    late_max: 12.0,
                    round: Some(850.0),
                },
            }],
            sounding: Some(telemetry::Sounding {
                display: "hall".into(),
                age: 700,
                threshold: 0.35,
                steps: vec![
                    telemetry::Step {
                        pixels: 256,
                        share: 0.98,
                    },
                    telemetry::Step {
                        pixels: 512,
                        share: 0.3,
                    },
                ],
                reach: Some(Reach::About(470)),
                pixels: 2000,
            }),
            numbers: pixelgischt::stats::Numbers::default(),
        };
        let live = live(&t, 3);
        assert!(!live.stale);
        let l = live.game_loop.unwrap();
        assert_eq!((l.tick.as_str(), l.helm.as_str()), ("1.2 / 46 ms", "–"));
        assert!(l.behind);
        let anna = &live.phones[0];
        assert_eq!(anna.title, "Anna (player 2)");
        assert_eq!(
            (anna.delay.as_str(), anna.rtt.as_str(), anna.sent.as_str()),
            ("2.0 / 8.0 ms", "23 ms", "60/s")
        );
        assert_eq!(anna.buffered, "0 B");
        assert!(!anna.trouble);
        let other = &live.phones[1];
        assert_eq!(
            (
                other.title.as_str(),
                other.rtt.as_str(),
                other.delay.as_str()
            ),
            ("Player 3", "–", "–")
        );
        assert!(other.trouble, "it dropped input");
        let deck = &live.sailors[0];
        assert_eq!(
            (deck.late.as_str(), deck.round.as_str()),
            ("0.4 / 12 ms", "850 ms")
        );
        assert_eq!(deck.version, "0.1.0-rc.1, protocol 1");
        let s = live.sounding.unwrap();
        assert_eq!(
            (s.display.as_str(), s.taken.as_str(), s.threshold.as_str()),
            ("hall", "11 min ago", "35 %")
        );
        assert_eq!(s.reach, "about 470 px (24 %)");
        let steps: Vec<_> = s
            .steps
            .iter()
            .map(|s| (s.pixels, s.share.as_str(), s.under))
            .collect();
        assert_eq!(steps, [(256, "98 %", false), (512, "30 %", true)]);
        assert!(live_of_age(STALE).stale);
        assert!(live_of_age(0).sounding.is_none());
    }

    #[test]
    fn the_crews_numbers_are_made_ready_to_show() {
        let numbers = Numbers {
            scene: 42_000,
            rate: 812_345,
            reach: Some(Reach::About(30_500)),
            sounded: Some(100),
            sailors: 3,
            pixels: 61_000,
        };
        let c = crew(&numbers, 30);
        assert_eq!(
            (
                c.scene.as_str(),
                c.rate.as_str(),
                c.reach.as_str(),
                c.sounded.as_str()
            ),
            (
                "42.0 k px",
                "812.3 k px/s",
                "about 30.5 k px (50 %)",
                "2 min ago"
            )
        );
        assert!(c.over);
        assert_eq!(c.sailors, "3 sailors");
        let one = crew(
            &Numbers {
                sailors: 1,
                ..numbers
            },
            0,
        );
        assert_eq!(one.sailors, "1 sailor");
        assert_eq!(crew(&Numbers::default(), 0).sailors, "0 sailors");
        let under = crew(
            &Numbers {
                scene: 30_500,
                ..numbers
            },
            0,
        );
        assert!(!under.over);
        let none = crew(&Numbers::default(), 0);
        assert_eq!((none.reach.as_str(), none.sounded.as_str()), ("–", "–"));
        assert!(!none.over);
        // A sounding without steps: its age, no reach, nothing over.
        let empty = crew(
            &Numbers {
                scene: 1,
                sounded: Some(5),
                ..Numbers::default()
            },
            0,
        );
        assert_eq!(
            (empty.reach.as_str(), empty.sounded.as_str()),
            ("–", "5 s ago")
        );
        assert!(!empty.over);
        // Without sailors: 0, and any scene is over it.
        let crewless = crew(
            &Numbers {
                scene: 1,
                reach: Some(Reach::Empty),
                sounded: Some(5),
                ..Numbers::default()
            },
            0,
        );
        assert_eq!(crewless.reach, "0 px, no sailors");
        assert!(crewless.over);
    }

    #[test]
    fn a_sounding_tells_its_reach_and_age() {
        let reach = |reach| {
            let s = telemetry::Sounding {
                reach,
                pixels: 4608,
                ..telemetry::Sounding::default()
            };
            sounding(&s, 0).reach
        };
        assert_eq!(reach(Some(Reach::Less(16))), "under 16 px (<1 %)");
        assert_eq!(reach(Some(Reach::Less(256))), "under 256 px (6 %)");
        assert_eq!(reach(Some(Reach::All(4608))), "all 4.6 k px (100 %)");
        assert_eq!(reach(Some(Reach::Empty)), "0 px, no sailors");
        assert_eq!(reach(None), "–");
        assert_eq!(ago(59), "59 s ago");
        assert_eq!(ago(60), "1 min ago");
        assert_eq!(ago(3599), "59 min ago");
        assert_eq!(ago(7300), "2 h ago");
    }

    fn live_of_age(age: u64) -> Live {
        live(&Telemetry::default(), age)
    }

    #[test]
    fn trouble_shows_on_a_phone() {
        let phone = |delay: f32, buffered: u64, hidden: bool| {
            let t = Telemetry {
                phones: vec![telemetry::Phone {
                    delay: Some(Spread {
                        median: 0.0,
                        max: delay,
                    }),
                    report: Some(PhoneReport {
                        buffered,
                        hidden,
                        ..PhoneReport::default()
                    }),
                    ..telemetry::Phone::default()
                }],
                ..Telemetry::default()
            };
            live(&t, 0).phones[0].trouble
        };
        assert!(!phone(20.0, 0, false));
        assert!(phone(LATE_PHONE, 0, false));
        assert!(phone(0.0, 1, false));
        assert!(phone(0.0, 0, true));
    }
}
