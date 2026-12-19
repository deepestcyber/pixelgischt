//! The sailors' statistics (ADR 21, ADR 43): the live values and the
//! totals per display, name and gang since the captain started, sent to
//! gangway for harbour, which keeps them over time.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use aws_lc_rs::rand::{SecureRandom, SystemRandom};
use pixelgischt::protocol::TALLY_INTERVAL;
use pixelgischt::quarters::{Phase, Status};
use pixelgischt::stats::{
    MAX_SAILORS, MAX_TOTALS, Numbers, Refused, SAILING, Sailor, Stats, Total,
};
use pixelgischt::telemetry::{Reach, Telemetry};

use crate::crew::{Aboard, Crew, SailorId};
use crate::gangway::Notice;
use crate::logbook::Logbook;

/// The rates are taken over this long, so that tallies coming every few
/// seconds give an even rate.
pub const RATE_WINDOW: Duration = Duration::from_secs(10);

/// Pixels and bytes a second, per sailor, from the counts it said it sent
/// in the last [`RATE_WINDOW`].
#[derive(Debug, Default)]
pub struct Rates {
    samples: BTreeMap<SailorId, VecDeque<(Instant, u64, u64)>>,
}

impl Rates {
    pub fn new() -> Rates {
        Rates::default()
    }

    /// Takes the counts of the sailors on `roster` at `now`; their live
    /// values. Sailors no longer on it are forgotten.
    pub fn sample(&mut self, roster: &[Aboard], now: Instant) -> Vec<Sailor> {
        self.samples
            .retain(|id, _| roster.iter().any(|aboard| aboard.id == *id));
        roster
            .iter()
            .map(|aboard| {
                let samples = self.samples.entry(aboard.id).or_default();
                samples.push_back((now, aboard.pixels, aboard.bytes));
                // Keeps one sample at least a window old, if there is one.
                while samples
                    .get(1)
                    .is_some_and(|&(t, ..)| now.duration_since(t) >= RATE_WINDOW)
                {
                    samples.pop_front();
                }
                let (pixels_per_second, bytes_per_second) = rate(samples);
                Sailor {
                    name: aboard.name.clone(),
                    gang: aboard.papers.gang.clone(),
                    protocol: aboard.papers.protocol,
                    software: aboard.papers.software.clone(),
                    since: aboard.since,
                    pixels_per_second,
                    bytes_per_second,
                    sprites: aboard.sprites,
                }
            })
            .collect()
    }
}

/// From the first sample to the last.
fn rate(samples: &VecDeque<(Instant, u64, u64)>) -> (u64, u64) {
    let (Some(&(t0, p0, b0)), Some(&(t1, p1, b1))) = (samples.front(), samples.back()) else {
        return (0, 0);
    };
    let seconds = t1.duration_since(t0).as_secs_f64();
    if seconds <= 0.0 {
        return (0, 0);
    }
    let per_second = |from: u64, to: u64| (to.saturating_sub(from) as f64 / seconds).round() as u64;
    (per_second(p0, p1), per_second(b0, b1))
}

/// The game being played, by its name, and where it comes from: on offer
/// or not, such as one a player brought.
pub fn game(status: &Status) -> Option<(String, Option<String>)> {
    let Phase::Running { game, .. } = &status.phase else {
        return None;
    };
    let offered = status
        .games
        .iter()
        .chain(&status.others)
        .find(|o| o.id == *game);
    Some(offered.map_or_else(
        || (game.clone(), None),
        |o| (o.name.clone(), o.source.clone()),
    ))
}

/// The crew's numbers (ADR 37): the scene's pixels a round, the sum of
/// the `sailors`' pixels a second, and the reach of the last sounding with
/// its age, from `sounded`, how many `sailors` there are and the display's
/// `pixels`.
pub fn numbers(
    scene: u64,
    sailors: &[Sailor],
    sounded: Option<(Option<Reach>, u64)>,
    pixels: u64,
) -> Numbers {
    Numbers {
        scene,
        rate: sailors.iter().map(|s| s.pixels_per_second).sum(),
        reach: sounded.and_then(|(reach, _)| reach),
        sounded: sounded.map(|(_, age)| age),
        sailors: u32::try_from(sailors.len()).unwrap_or(u32::MAX),
        pixels,
    }
}

/// A new sailing's id (ADR 43): 8 random bytes as [`SAILING`] hex
/// digits.
pub fn sailing() -> String {
    let mut bytes = [0u8; SAILING / 2];
    SystemRandom::new()
        .fill(&mut bytes)
        .expect("the system gives random bytes");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The statistics of sailing `sailing` to send: the first
/// [`MAX_SAILORS`] sailors, and the [`MAX_TOTALS`] totals counted last,
/// the latest first, as only those may have grown since harbour saw them
/// (ADR 43), with the crew's `numbers` and the sailors `refused` for their
/// version.
pub fn gather(
    sailing: &str,
    display: String,
    game: Option<(String, Option<String>)>,
    mut sailors: Vec<Sailor>,
    mut totals: Vec<Total>,
    numbers: Numbers,
    refused: Vec<Refused>,
) -> Stats {
    sailors.truncate(MAX_SAILORS);
    totals.sort_by(|a, b| {
        b.last
            .cmp(&a.last)
            .then_with(|| (&a.display, &a.name, &a.gang).cmp(&(&b.display, &b.name, &b.gang)))
    });
    totals.truncate(MAX_TOTALS);
    let (game, source) = game.map_or((None, None), |(name, source)| (Some(name), source));
    Stats {
        sailing: sailing.to_string(),
        version: pixelgischt::protocol::SOFTWARE.to_string(),
        display,
        game,
        source,
        sailors,
        totals,
        numbers,
        refused,
        voyages: Vec::new(),
        soundings: Vec::new(),
    }
}

/// Every [`TALLY_INTERVAL`] until `stop` is set: posts the statistics of
/// sailing `sailing` and the telemetry from `logbook` on `notice`.
pub fn run(crew: &Crew, notice: &Notice, logbook: &Logbook, sailing: &str, stop: &AtomicBool) {
    let mut rates = Rates::new();
    while !stop.load(Ordering::Relaxed) {
        let sailors = rates.sample(&crew.roster(), Instant::now());
        let (_, totals) = crew.totals();
        let (game, voyages) = {
            let posted = notice.read();
            (game(&posted.status), (*posted.voyages).clone())
        };
        let (width, height) = crew.station().size;
        let pixels = u64::from(width) * u64::from(height);
        let numbers = numbers(crew.scene(), &sailors, logbook.sounded(), pixels);
        let stats = Stats {
            voyages,
            soundings: logbook.soundings(),
            ..gather(
                sailing,
                crew.station().name,
                game,
                sailors,
                totals,
                numbers,
                crew.refused(),
            )
        };
        notice.stats(stats);
        notice.telemetry(Telemetry {
            numbers,
            ..logbook.telemetry(crew.watches())
        });
        thread::sleep(TALLY_INTERVAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::Papers;
    use pixelgischt::quarters::Offering;

    fn total(name: &str, pixels: u64) -> Total {
        Total {
            display: "hall".into(),
            name: name.into(),
            gang: String::new(),
            pixels,
            bytes: pixels * 20,
            sessions: 0,
            first: 1_765_000_000,
            last: 1_765_003_600,
        }
    }

    fn aboard(id: SailorId, pixels: u64) -> Aboard {
        Aboard {
            id,
            name: format!("s{id}"),
            papers: Papers::ours(),
            since: 7,
            pixels,
            bytes: pixels * 20,
            sprites: 3,
        }
    }

    #[test]
    fn each_sailing_has_an_id_of_its_own() {
        let (a, b) = (sailing(), sailing());
        assert_eq!(pixelgischt::stats::check_sailing(&a), Ok(()));
        assert_ne!(a, b);
    }

    #[test]
    fn the_live_values_show_the_gang() {
        let mut rates = Rates::new();
        let in_gang = Aboard {
            papers: Papers::in_gang("galley"),
            ..aboard(1, 0)
        };
        let live = rates.sample(&[in_gang, aboard(2, 0)], Instant::now());
        assert_eq!(
            (live[0].gang.as_str(), live[1].gang.as_str()),
            ("galley", "")
        );
    }

    #[test]
    fn rates_are_taken_over_a_window() {
        let mut rates = Rates::new();
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        // Nothing to go by yet.
        let first = rates.sample(&[aboard(1, 0)], at(0));
        assert_eq!(first[0].pixels_per_second, 0);
        assert_eq!(
            (first[0].name.as_str(), first[0].since, first[0].sprites),
            ("s1", 7, 3)
        );
        // Tallies come in steps; the rate goes over all of the window.
        rates.sample(&[aboard(1, 0)], at(2));
        rates.sample(&[aboard(1, 6000)], at(4));
        let live = rates.sample(&[aboard(1, 6000), aboard(2, 50)], at(6));
        assert_eq!(live[0].pixels_per_second, 1000);
        assert_eq!(live[0].bytes_per_second, 20_000);
        assert_eq!(live[1].pixels_per_second, 0);
        // Older samples drop out of the window.
        rates.sample(&[aboard(1, 8000)], at(12));
        let live = rates.sample(&[aboard(1, 10000)], at(16));
        assert_eq!(live[0].pixels_per_second, (10000 - 6000) / 10);
        // Sailor 2 went and comes back as new.
        assert_eq!(rates.samples.len(), 1);
        // A count that went back gives no negative rate.
        let live = rates.sample(&[aboard(1, 0)], at(18));
        assert_eq!(live[0].pixels_per_second, 0);
    }

    #[test]
    fn the_game_is_named_while_it_runs() {
        let offering = Offering {
            settings: Vec::new(),
            id: "pirates".into(),
            name: "Pixel Pirates".into(),
            players: [1, 8],
            late: true,
            source: Some("anna/games/pirates@0123456".into()),
        };
        let mut status = Status {
            games: vec![offering],
            ..Status::default()
        };
        assert_eq!(game(&status), None);
        status.phase = Phase::Running {
            game: "pirates".into(),
            display: "hall".into(),
            seats: Vec::new(),
            waiting: Vec::new(),
        };
        let pirates = (
            "Pixel Pirates".to_string(),
            Some("anna/games/pirates@0123456".to_string()),
        );
        assert_eq!(game(&status), Some(pirates.clone()));
        // A game not on offer, such as one a player brought, is named too.
        status.others = std::mem::take(&mut status.games);
        assert_eq!(game(&status), Some(pirates));
        status.others.clear();
        assert_eq!(game(&status), Some(("pirates".to_string(), None)));
    }

    #[test]
    fn the_crews_numbers_sum_the_rates_and_tell_the_last_sounding() {
        let sailor = |pixels_per_second| Sailor {
            name: "a".into(),
            gang: String::new(),
            protocol: 1,
            software: "0.1.0".into(),
            since: 1,
            pixels_per_second,
            bytes_per_second: 1,
            sprites: 1,
        };
        let sailors = [sailor(300), sailor(500)];
        assert_eq!(
            numbers(1234, &sailors, None, 2000),
            Numbers {
                scene: 1234,
                rate: 800,
                reach: None,
                sounded: None,
                sailors: 2,
                pixels: 2000,
            }
        );
        let sounded = Some((Some(Reach::About(5000)), 90));
        assert_eq!(
            numbers(0, &[], sounded, 0),
            Numbers {
                scene: 0,
                rate: 0,
                reach: Some(Reach::About(5000)),
                sounded: Some(90),
                sailors: 0,
                pixels: 0,
            }
        );
        // A sounding without steps: its age, no reach.
        assert_eq!(numbers(0, &[], Some((None, 5)), 0).sounded, Some(5));
    }

    #[test]
    fn gathering_keeps_the_totals_counted_last() {
        // The most pixels counted longest ago.
        let totals: Vec<Total> = (0..MAX_TOTALS as u64 + 5)
            .map(|i| Total {
                last: 1_765_000_000 + i,
                ..total(&format!("n{i}"), 1000 - i)
            })
            .collect();
        let sailors = vec![
            Sailor {
                name: "a".into(),
                gang: String::new(),
                protocol: 1,
                software: "0.1.0".into(),
                since: 1,
                pixels_per_second: 1,
                bytes_per_second: 1,
                sprites: 1,
            };
            MAX_SAILORS + 1
        ];
        let stats = gather(
            "0123456789abcdef",
            "hall".into(),
            None,
            sailors,
            totals,
            Numbers::default(),
            Vec::new(),
        );
        assert_eq!(stats.sailors.len(), MAX_SAILORS);
        assert_eq!(stats.totals.len(), MAX_TOTALS);
        assert_eq!(stats.totals[0].name, format!("n{}", MAX_TOTALS + 4));
        assert_eq!(stats.totals.last().unwrap().name, "n5");
        assert_eq!(
            (stats.sailing.as_str(), stats.version.as_str()),
            ("0123456789abcdef", pixelgischt::protocol::SOFTWARE)
        );
        assert_eq!(stats.check(), Ok(()));
    }
}
