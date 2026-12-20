//! The logbook (ADR 34): what the captain measured, kept for whoever reads
//! it. It keeps the latest of the game loop and of each phone, which goes
//! to harbour's office as [`Telemetry`], and, when given a file, writes
//! every sample to it as a line of JSON: the trace, to read a game night
//! afterwards.
//!
//! Each line holds the time in milliseconds since the Unix epoch, the kind
//! of sample and its fields:
//!
//! - `phone`: one second of a phone, as gangway saw it
//!   ([`gangway::meter::Sample`]);
//! - `loop`: one second of the game loop ([`LoopSample`]);
//! - `sailor`: a sailor's watch, with its `name` ([`Watch`]);
//! - `sounding`: a sounding of the display, as it is taken (ADR 36,
//!   [`pixelgischt::telemetry::Sounding`], its `age` 0).
//!
//! How to read it: `docs/trace.md`.

use std::collections::{BTreeMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use gangway::meter;
use pixelgischt::protocol::Watch;
use pixelgischt::quarters;
use pixelgischt::stats::{MAX_SOUNDINGS, Numbers, Sounded};
use pixelgischt::telemetry::{MAX_PHONES, Phone, PhoneReport, Sailor, Spread, Telemetry};
use serde::Serialize;

use crate::sounding::Sounding;
use crate::watch::LoopSample;

/// A phone not heard of for this long is gone from the telemetry; gangway
/// sends a sample of each phone every second.
pub const GONE: Duration = Duration::from_secs(5);

/// What was measured last.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Latest {
    /// The game loop's last second, once a game ran.
    pub game_loop: Option<LoopSample>,
}

/// The logbook, shared between the threads that write to it.
#[derive(Debug, Default)]
pub struct Logbook {
    latest: Mutex<Latest>,
    /// The phones by player: the latest of each, and when it came.
    phones: Mutex<BTreeMap<u32, (Phone, Instant)>>,
    /// The last sounding, and when it was taken.
    sounding: Mutex<Option<(Sounding, Instant)>>,
    /// The soundings taken, and the latest of them for harbour, the
    /// latest last (ADR 43).
    soundings: Mutex<(u64, VecDeque<Sounded>)>,
    trace: Option<Mutex<Trace>>,
}

/// The trace file, and whether writing to it fails, so that a failure is
/// told once and not every second.
#[derive(Debug)]
struct Trace {
    file: File,
    path: PathBuf,
    failing: bool,
}

/// A line of the trace.
#[derive(Serialize)]
struct Line<'a, T> {
    time: u64,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(flatten)]
    sample: &'a T,
}

impl Logbook {
    /// A logbook that writes no trace.
    pub fn new() -> Logbook {
        Logbook::default()
    }

    /// A logbook that appends every sample to the file at `path`, made if
    /// there is none: a restart adds to the trace.
    pub fn tracing(path: &Path) -> io::Result<Logbook> {
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        Ok(Logbook {
            latest: Mutex::default(),
            phones: Mutex::default(),
            sounding: Mutex::default(),
            soundings: Mutex::default(),
            trace: Some(Mutex::new(Trace {
                file,
                path: path.to_path_buf(),
                failing: false,
            })),
        })
    }

    /// The game loop's last second.
    pub fn game_loop(&self, sample: LoopSample) {
        self.trace("loop", None, &sample);
        self.lock().game_loop = Some(sample);
    }

    /// Player `player`'s phone came aboard, under `name` as given.
    pub fn aboard(&self, player: u32, name: &str) {
        self.aboard_at(player, name, Instant::now());
    }

    fn aboard_at(&self, player: u32, name: &str, now: Instant) {
        let mut phones = lock(&self.phones);
        if phones.len() >= MAX_PHONES && !phones.contains_key(&player) {
            return;
        }
        let (phone, at) = phones.entry(player).or_insert_with(|| {
            let phone = Phone {
                player,
                ..Phone::default()
            };
            (phone, now)
        });
        phone.name = Some(quarters::name(name, player));
        *at = now;
    }

    /// A phone's last second.
    pub fn phone(&self, sample: &meter::Sample) {
        self.trace("phone", None, sample);
        self.phone_at(sample, Instant::now());
    }

    fn phone_at(&self, sample: &meter::Sample, now: Instant) {
        let mut phones = lock(&self.phones);
        phones.retain(|_, (_, at)| now.saturating_duration_since(*at) < GONE);
        if phones.len() >= MAX_PHONES && !phones.contains_key(&sample.player) {
            return;
        }
        let (phone, at) = phones.entry(sample.player).or_insert_with(|| {
            let phone = Phone {
                player: sample.player,
                ..Phone::default()
            };
            (phone, now)
        });
        let spread = |d: meter::Delay| Spread {
            median: d.median,
            max: d.max,
        };
        let report = sample.report.as_ref().map(|r| PhoneReport {
            frames: r.frames,
            sent: r.sent,
            buffered: r.buffered,
            rtt: r.rtt,
            hidden: r.hidden,
        });
        *phone = Phone {
            player: sample.player,
            name: phone.name.take(),
            received: sample.received,
            lost: sample.lost,
            stale: sample.stale,
            dropped: sample.dropped,
            delay: sample.delay.map(spread),
            // A report comes every 2 seconds; the last one stays.
            report: report.or(phone.report),
        };
        *at = now;
    }

    /// What the sailor `name` measured since its last tally.
    pub fn sailor(&self, name: &str, watch: &Watch) {
        self.trace("sailor", Some(name), watch);
    }

    /// A sounding of the display, taken now, while the crew of `sailors`
    /// sent `rate` pixels a second.
    pub fn sounding(&self, sounding: &Sounding, rate: u64, sailors: u32) {
        let told = sounding.telemetry(0);
        self.trace("sounding", None, &told);
        *lock(&self.sounding) = Some((sounding.clone(), Instant::now()));
        let mut soundings = lock(&self.soundings);
        soundings.0 += 1;
        let sounded = Sounded {
            n: soundings.0,
            at: crate::crew::unix_now(),
            display: told.display,
            threshold: told.threshold,
            steps: told.steps,
            reach: told.reach,
            pixels: told.pixels,
            rate,
            sailors,
        };
        soundings.1.push_back(sounded);
        while soundings.1.len() > MAX_SOUNDINGS {
            soundings.1.pop_front();
        }
    }

    /// The latest soundings taken, the latest last, for harbour.
    pub fn soundings(&self) -> Vec<Sounded> {
        lock(&self.soundings).1.iter().cloned().collect()
    }

    /// The reach of the last sounding and the seconds since it was taken;
    /// none before the first.
    pub fn sounded(&self) -> Option<(Option<crate::sounding::Reach>, u64)> {
        lock(&self.sounding)
            .as_ref()
            .map(|(sounding, at)| (sounding.reach, at.elapsed().as_secs()))
    }

    /// What was measured last.
    pub fn latest(&self) -> Latest {
        self.lock().clone()
    }

    /// The latest of everything, for harbour's office, with the `sailors`'
    /// last watches.
    pub fn telemetry(&self, sailors: Vec<Sailor>) -> Telemetry {
        self.telemetry_at(sailors, Instant::now())
    }

    fn telemetry_at(&self, sailors: Vec<Sailor>, now: Instant) -> Telemetry {
        let mut phones = lock(&self.phones);
        phones.retain(|_, (_, at)| now.saturating_duration_since(*at) < GONE);
        Telemetry {
            game_loop: self.lock().game_loop.clone(),
            phones: phones.values().map(|(phone, _)| phone.clone()).collect(),
            sailors: sailors
                .into_iter()
                .take(pixelgischt::stats::MAX_SAILORS)
                .collect(),
            sounding: lock(&self.sounding).as_ref().map(|(sounding, at)| {
                sounding.telemetry(now.saturating_duration_since(*at).as_secs())
            }),
            numbers: Numbers::default(),
        }
    }

    /// Writes a line of `kind` to the trace, if there is one. A line is
    /// written at once, whole, so that lines from several threads do not
    /// mix and a captain that stops loses none.
    fn trace(&self, kind: &'static str, name: Option<&str>, sample: &impl Serialize) {
        let Some(trace) = &self.trace else {
            return;
        };
        let line = Line {
            time: unix_millis(),
            kind,
            name,
            sample,
        };
        let mut text = match serde_json::to_vec(&line) {
            Ok(text) => text,
            Err(e) => return eprintln!("captain: a {kind} sample for the trace: {e}"),
        };
        text.push(b'\n');
        let mut trace = trace.lock().unwrap_or_else(|e| e.into_inner());
        match trace.file.write_all(&text) {
            Ok(()) if trace.failing => {
                trace.failing = false;
                eprintln!(
                    "captain: writing the trace to {} again",
                    trace.path.display()
                );
            }
            Ok(()) => {}
            Err(e) if !trace.failing => {
                trace.failing = true;
                eprintln!(
                    "captain: writing the trace to {}: {e}",
                    trace.path.display()
                );
            }
            Err(_) => {}
        }
    }

    fn lock(&self) -> MutexGuard<'_, Latest> {
        lock(&self.latest)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// Milliseconds since the Unix epoch; 0 for a clock before it.
fn unix_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::watch::Spread;
    use serde_json::Value;

    #[test]
    fn the_logbook_keeps_the_latest() {
        let logbook = Logbook::new();
        assert_eq!(logbook.latest(), Latest::default());
        for ticks in [1, 2] {
            logbook.game_loop(LoopSample {
                ticks,
                ..LoopSample::default()
            });
        }
        assert_eq!(logbook.latest().game_loop.unwrap().ticks, 2);
        // Without a trace, the rest goes nowhere.
        logbook.phone(&meter::Sample::default());
        logbook.sailor("anna", &Watch::default());
    }

    fn lines(path: &Path) -> Vec<Value> {
        std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn trace_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("captain-logbook-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn every_sample_is_a_line_of_the_trace() {
        let path = trace_file("lines");
        let logbook = Logbook::tracing(&path).unwrap();
        let before = unix_millis();
        logbook.game_loop(LoopSample {
            ticks: 50,
            missed: 2,
            tick: Some(Spread {
                median: 1.5,
                max: 30.0,
            }),
            helm: None,
            calls: 7,
        });
        logbook.phone(&meter::Sample {
            player: 3,
            received: 60,
            lost: 1,
            delay: Some(meter::Delay {
                median: 4.0,
                max: 90.0,
            }),
            ..meter::Sample::default()
        });
        logbook.sailor(
            "anna",
            &Watch {
                batches: 100,
                late_median: 2.0,
                late_max: 40.0,
                round: None,
            },
        );
        let lines = lines(&path);
        assert_eq!(lines.len(), 3);
        for line in &lines {
            let time = line["time"].as_u64().unwrap();
            assert!(time >= before && time <= unix_millis(), "{line}");
        }
        assert_eq!(lines[0]["kind"], "loop");
        assert_eq!(lines[0]["ticks"], 50);
        assert_eq!(lines[0]["missed"], 2);
        assert_eq!(lines[0]["tick"]["max"], 30.0);
        assert!(lines[0]["helm"].is_null());
        assert!(lines[0].get("name").is_none());
        assert_eq!(lines[1]["kind"], "phone");
        assert_eq!(lines[1]["player"], 3);
        assert_eq!(lines[1]["lost"], 1);
        assert_eq!(lines[1]["delay"]["max"], 90.0);
        assert_eq!(lines[2]["kind"], "sailor");
        assert_eq!(lines[2]["name"], "anna");
        assert_eq!(lines[2]["late_max"], 40.0);
        assert!(lines[2]["round"].is_null());
    }

    fn sounding() -> Sounding {
        let rect = |width| crate::sounding::Rect {
            x: 0,
            y: 0,
            width,
            height: 16,
        };
        Sounding {
            display: "hall".into(),
            threshold: 0.35,
            steps: vec![
                crate::sounding::Step {
                    rect: rect(16),
                    share: 1.0,
                },
                crate::sounding::Step {
                    rect: rect(32),
                    share: 0.25,
                },
            ],
            reach: Some(crate::sounding::Reach::About(400)),
            pixels: 1600,
        }
    }

    #[test]
    fn a_sounding_is_a_line_of_the_trace_and_stays_in_the_telemetry() {
        let path = trace_file("sounding");
        let logbook = Logbook::tracing(&path).unwrap();
        let start = Instant::now();
        logbook.sounding(&sounding(), 50_000, 2);
        let lines = lines(&path);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0]["kind"], "sounding");
        assert_eq!(lines[0]["display"], "hall");
        assert_eq!(lines[0]["steps"][1]["pixels"], 512);
        assert_eq!(lines[0]["reach"]["about"], 400);
        // In the telemetry with its age, the latest one only.
        let later = start + Duration::from_secs(90);
        let told = logbook.telemetry_at(Vec::new(), later).sounding.unwrap();
        assert_eq!(told, sounding().telemetry(told.age));
        assert!((89..=90).contains(&told.age), "{told:?}");
        logbook.sounding(
            &Sounding {
                display: "foyer".into(),
                ..sounding()
            },
            0,
            0,
        );
        let told = logbook.telemetry(Vec::new()).sounding.unwrap();
        assert_eq!((told.display.as_str(), told.age), ("foyer", 0));
        assert_eq!(
            logbook.sounded(),
            Some((Some(crate::sounding::Reach::About(400)), 0))
        );
        assert_eq!(Logbook::new().sounded(), None);
    }

    #[test]
    fn the_latest_soundings_are_kept_for_harbour_numbered_with_the_crews_rate() {
        let logbook = Logbook::new();
        assert!(logbook.soundings().is_empty());
        let before = crate::crew::unix_now();
        logbook.sounding(&sounding(), 50_000, 2);
        let after = crate::crew::unix_now();
        let kept = logbook.soundings();
        assert_eq!(kept.len(), 1);
        let first = &kept[0];
        assert_eq!((first.n, first.rate, first.sailors), (1, 50_000, 2));
        assert!((before..=after).contains(&first.at), "{first:?}");
        assert_eq!(first.display, "hall");
        assert_eq!(first.steps, sounding().telemetry(0).steps);
        assert_eq!(first.reach, Some(crate::sounding::Reach::About(400)));
        assert_eq!((first.threshold, first.pixels), (0.35, 1600));
        for _ in 0..MAX_SOUNDINGS + 2 {
            logbook.sounding(&sounding(), 0, 0);
        }
        let kept = logbook.soundings();
        assert_eq!(kept.len(), MAX_SOUNDINGS);
        assert_eq!(kept[0].n, 4);
        assert_eq!(kept.last().unwrap().n, MAX_SOUNDINGS as u64 + 3);
    }

    #[test]
    fn a_restart_adds_to_the_trace() {
        let path = trace_file("restart");
        Logbook::tracing(&path)
            .unwrap()
            .sailor("anna", &Watch::default());
        Logbook::tracing(&path)
            .unwrap()
            .sailor("bert", &Watch::default());
        let names: Vec<_> = lines(&path).iter().map(|l| l["name"].clone()).collect();
        assert_eq!(names, ["anna", "bert"]);
    }

    #[test]
    fn threads_write_whole_lines() {
        let path = trace_file("threads");
        let logbook = Logbook::tracing(&path).unwrap();
        std::thread::scope(|s| {
            for player in 0..8 {
                let logbook = &logbook;
                s.spawn(move || {
                    for _ in 0..200 {
                        logbook.phone(&meter::Sample {
                            player,
                            ..meter::Sample::default()
                        });
                    }
                });
            }
        });
        // Every line reads as JSON.
        assert_eq!(lines(&path).len(), 8 * 200);
    }

    #[test]
    fn the_telemetry_holds_the_latest_of_each() {
        let logbook = Logbook::new();
        let start = Instant::now();
        assert_eq!(
            logbook.telemetry_at(Vec::new(), start),
            Telemetry::default()
        );
        logbook.game_loop(LoopSample {
            ticks: 30,
            ..LoopSample::default()
        });
        logbook.aboard_at(1, "  Anna\n ", start);
        let report = gangway::phone::Report {
            rtt: Some(25.0),
            buffered: 300,
            ..gangway::phone::Report::default()
        };
        logbook.phone_at(
            &meter::Sample {
                player: 1,
                received: 50,
                report: Some(report),
                ..meter::Sample::default()
            },
            start,
        );
        // The next second has no report: the last one stays.
        logbook.phone_at(
            &meter::Sample {
                player: 1,
                received: 60,
                lost: 2,
                delay: Some(meter::Delay {
                    median: 3.0,
                    max: 70.0,
                }),
                ..meter::Sample::default()
            },
            start + Duration::from_secs(1),
        );
        // A phone that never came aboard.
        logbook.phone_at(
            &meter::Sample {
                player: 2,
                ..meter::Sample::default()
            },
            start + Duration::from_secs(2),
        );
        let watch = Watch {
            batches: 3,
            ..Watch::default()
        };
        let deck = Sailor {
            name: "deck".into(),
            protocol: 1,
            software: "0.1.0".into(),
            watch,
        };
        let telemetry = logbook.telemetry_at(vec![deck.clone()], start + Duration::from_secs(2));
        assert_eq!(telemetry.game_loop.unwrap().ticks, 30);
        assert_eq!(
            telemetry.phones[0],
            Phone {
                player: 1,
                name: Some("Anna".into()),
                received: 60,
                lost: 2,
                stale: 0,
                dropped: 0,
                delay: Some(Spread {
                    median: 3.0,
                    max: 70.0,
                }),
                report: Some(PhoneReport {
                    frames: 0.0,
                    sent: 0.0,
                    buffered: 300,
                    rtt: Some(25.0),
                    hidden: false,
                }),
            }
        );
        assert_eq!(
            (telemetry.phones[1].player, &telemetry.phones[1].name),
            (2, &None)
        );
        assert_eq!(telemetry.sailors, [deck]);
        // Phone 1 falls silent; phone 2 a little later.
        let later = logbook.telemetry_at(Vec::new(), start + Duration::from_secs(1) + GONE);
        let players: Vec<_> = later.phones.iter().map(|p| p.player).collect();
        assert_eq!(players, [2]);
        assert!(
            logbook
                .telemetry_at(Vec::new(), start + Duration::from_secs(9))
                .phones
                .is_empty()
        );
    }

    #[test]
    fn the_telemetry_holds_a_bounded_number_of_phones() {
        let logbook = Logbook::new();
        let now = Instant::now();
        for player in 0..(MAX_PHONES as u32 * 2) {
            logbook.aboard_at(player, "x", now);
            logbook.phone_at(
                &meter::Sample {
                    player,
                    ..meter::Sample::default()
                },
                now,
            );
        }
        assert_eq!(
            logbook.telemetry_at(Vec::new(), now).phones.len(),
            MAX_PHONES
        );
    }

    #[test]
    fn a_trace_where_none_can_be_made_is_an_error() {
        let path = trace_file("missing").join("no-such-dir").join("trace");
        assert!(Logbook::tracing(&path).is_err());
    }
}
