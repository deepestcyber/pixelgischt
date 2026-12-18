//! The sailors' statistics (ADR 21): the totals per name kept in a file,
//! so that a restarted captain carries on, and the live values sent to
//! gangway for harbour's public page.
//!
//! The file is plain text, a line per name:
//!
//! ```text
//! # pixelgischt sailor totals: name pixels bytes first last
//! anna 1250000 25000000 1765000000 1765003600
//! ```
//!
//! First and last seen are seconds since the Unix epoch. It is written
//! through a temporary file and a rename, so a crash leaves the old one or
//! the new one, never half of one.

use std::collections::{BTreeMap, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::protocol::{TALLY_INTERVAL, check_sailor_name};
use pixelgischt::quarters::{Phase, Status};
use pixelgischt::stats::{MAX_SAILORS, MAX_TOTALS, Numbers, Refused, Sailor, Stats, Total};
use pixelgischt::telemetry::{Reach, Telemetry};

use crate::crew::{Aboard, Crew, SailorId};
use crate::gangway::Notice;
use crate::logbook::Logbook;

/// The first line of the file.
const HEADER: &str = "# pixelgischt sailor totals: name pixels bytes first last";

/// The rates are taken over this long, so that tallies coming every few
/// seconds give an even rate.
pub const RATE_WINDOW: Duration = Duration::from_secs(10);

#[derive(Debug, thiserror::Error)]
pub enum StatsError {
    #[error("reading {0}: {1}")]
    Read(PathBuf, io::Error),
    #[error("{0}, line {1}: {2}")]
    Parse(PathBuf, usize, String),
}

/// The totals stored at `path`; none if there is no file yet.
pub fn load(path: &Path) -> Result<Vec<Total>, StatsError> {
    match fs::read_to_string(path) {
        Ok(text) => parse(&text).map_err(|(line, e)| StatsError::Parse(path.into(), line, e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(StatsError::Read(path.into(), e)),
    }
}

/// Stores `totals` at `path`, through a temporary file next to it.
pub fn store(path: &Path, totals: &[Total]) -> io::Result<()> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(render(totals).as_bytes())?;
        file.sync_all()?;
    }
    fs::rename(&temporary, path)
}

/// The file's text for `totals`.
fn render(totals: &[Total]) -> String {
    let mut text = format!("{HEADER}\n");
    for t in totals {
        text.push_str(&format!(
            "{} {} {} {} {}\n",
            t.name, t.pixels, t.bytes, t.first, t.last
        ));
    }
    text
}

/// The totals in a file's text; on error the line, counted from 1.
fn parse(text: &str) -> Result<Vec<Total>, (usize, String)> {
    let mut totals: BTreeMap<String, Total> = BTreeMap::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let fail = |e: String| (n + 1, e);
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [name, pixels, bytes, first, last] = fields[..] else {
            return Err(fail("expected name pixels bytes first last".into()));
        };
        check_sailor_name(name).map_err(fail)?;
        let number = |s: &str| {
            s.parse::<u64>()
                .map_err(|_| fail(format!("{s:?} is no count")))
        };
        let total = Total {
            name: name.to_string(),
            pixels: number(pixels)?,
            bytes: number(bytes)?,
            first: number(first)?,
            last: number(last)?,
        };
        if totals.insert(name.to_string(), total).is_some() {
            return Err(fail(format!("{name} is there twice")));
        }
    }
    Ok(totals.into_values().collect())
}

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

/// The statistics to send: the first [`MAX_SAILORS`] sailors, and the
/// [`MAX_TOTALS`] totals with the most pixels, the most first, with the
/// crew's `numbers` and the sailors `refused` for their version.
pub fn gather(
    display: String,
    game: Option<(String, Option<String>)>,
    mut sailors: Vec<Sailor>,
    mut totals: Vec<Total>,
    numbers: Numbers,
    refused: Vec<Refused>,
) -> Stats {
    sailors.truncate(MAX_SAILORS);
    totals.sort_by(|a, b| b.pixels.cmp(&a.pixels).then_with(|| a.name.cmp(&b.name)));
    totals.truncate(MAX_TOTALS);
    let (game, source) = game.map_or((None, None), |(name, source)| (Some(name), source));
    Stats {
        display,
        game,
        source,
        sailors,
        totals,
        numbers,
        refused,
    }
}

/// Stores the crew's totals at `path`, as when the captain stops.
pub fn store_totals(crew: &Crew, path: &Path) -> io::Result<()> {
    store(path, &crew.totals().1)
}

/// Every [`TALLY_INTERVAL`] until `stop` is set: posts the statistics and
/// the telemetry from `logbook` on `notice`, and stores the totals at
/// `path`, if given, when they changed.
pub fn run(
    crew: &Crew,
    notice: &Notice,
    logbook: &Logbook,
    path: Option<&Path>,
    stop: &AtomicBool,
) {
    let mut rates = Rates::new();
    let mut stored = crew.totals().0;
    while !stop.load(Ordering::Relaxed) {
        let sailors = rates.sample(&crew.roster(), Instant::now());
        let (tallied, totals) = crew.totals();
        if let Some(path) = path
            && tallied != stored
        {
            match store(path, &totals) {
                Ok(()) => stored = tallied,
                Err(e) => eprintln!("captain: storing the totals in {}: {e}", path.display()),
            }
        }
        let game = game(&notice.read().status);
        let (width, height) = crew.station().size;
        let pixels = u64::from(width) * u64::from(height);
        let numbers = numbers(crew.scene(), &sailors, logbook.sounded(), pixels);
        let stats = gather(
            crew.station().name,
            game,
            sailors,
            totals,
            numbers,
            crew.refused(),
        );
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
            name: name.into(),
            pixels,
            bytes: pixels * 20,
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
    fn totals_survive_the_file() {
        let totals = vec![total("anna", 1_250_000), total("bo", 0)];
        let text = render(&totals);
        assert!(text.starts_with(HEADER));
        assert_eq!(parse(&text), Ok(totals.clone()));
        let dir = std::env::temp_dir().join(format!("captain-stats-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("totals");
        assert_eq!(load(&path).unwrap(), []);
        store(&path, &totals).unwrap();
        assert_eq!(load(&path).unwrap(), totals);
        store(&path, &totals[..1]).unwrap();
        assert_eq!(load(&path).unwrap(), totals[..1]);
        assert!(!dir.join("totals.tmp").exists());
        fs::write(&path, "anna 1 2 3\n").unwrap();
        assert!(matches!(load(&path), Err(StatsError::Parse(_, 1, _))));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_crews_totals_are_stored() {
        let crew = Crew::new(Instant::now(), crate::crew::Station::default());
        let anna = crew.join(1, "anna", Papers::ours());
        crew.tally(anna.id, 30, 600);
        let dir = std::env::temp_dir().join(format!("captain-store-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("totals");
        store_totals(&crew, &path).unwrap();
        let stored = load(&path).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(stored, crew.totals().1);
        assert_eq!((stored[0].pixels, stored[0].bytes), (30, 600));
    }

    #[test]
    fn broken_files_are_refused() {
        for (text, line) in [
            ("anna 1 2 3\n", 1),
            ("# header\n\nanna 1 2 3 4 5\n", 3),
            ("an<na 1 2 3 4\n", 1),
            ("anna 1 -2 3 4\n", 1),
            ("anna 1 2 3 x\n", 1),
            ("anna 1 2 3 4\nanna 5 6 7 8\n", 2),
        ] {
            assert_eq!(parse(text).map_err(|(n, _)| n), Err(line), "{text:?}");
        }
        assert_eq!(parse("\n# nothing\n"), Ok(vec![]));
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
    fn gathering_keeps_the_most_pixels() {
        let totals: Vec<Total> = (0..MAX_TOTALS as u64 + 5)
            .map(|i| total(&format!("n{i}"), i))
            .collect();
        let sailors = vec![
            Sailor {
                name: "a".into(),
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
            "hall".into(),
            None,
            sailors,
            totals,
            Numbers::default(),
            Vec::new(),
        );
        assert_eq!(stats.sailors.len(), MAX_SAILORS);
        assert_eq!(stats.totals.len(), MAX_TOTALS);
        assert_eq!(stats.totals[0].pixels, MAX_TOTALS as u64 + 4);
        assert_eq!(stats.totals.last().unwrap().pixels, 5);
        assert_eq!(stats.check(), Ok(()));
    }
}
