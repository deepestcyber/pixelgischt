//! What an installation's captain measured (ADR 34), made ready for the
//! office: its live page and the summary on the installation's page.

use pixelgischt::telemetry::{Spread, Telemetry};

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
    pub batches: u32,
    pub late: String,
    pub round: String,
}

/// Delay above a phone's baseline, in milliseconds, from which it is
/// shown as trouble; a frame at 60 Hz is about 17.
const LATE_PHONE: f32 = 100.0;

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
                batches: s.watch.batches,
                late: if s.watch.batches == 0 {
                    "–".into()
                } else {
                    format!("{} / {}", number(s.watch.late_median), ms(s.watch.late_max))
                },
                round: s.watch.round.map_or_else(|| "–".into(), ms),
            })
            .collect(),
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
                watch: Watch {
                    batches: 15,
                    late_median: 0.4,
                    late_max: 12.0,
                    round: Some(850.0),
                },
            }],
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
        assert!(live_of_age(STALE).stale);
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
