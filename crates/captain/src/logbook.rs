//! The logbook (ADR 34): what the captain measured, kept for whoever reads
//! it. It keeps the latest sample of the game loop, for harbour's office
//! later (plan 0011, part 6), and, when given a file, writes every sample
//! to it as a line of JSON: the trace, to read a game night afterwards.
//!
//! Each line holds the time in milliseconds since the Unix epoch, the kind
//! of sample and its fields:
//!
//! - `phone`: one second of a phone, as gangway saw it
//!   ([`gangway::meter::Sample`]);
//! - `loop`: one second of the game loop ([`LoopSample`]);
//! - `sailor`: a sailor's watch, with its `name` ([`Watch`]).
//!
//! How to read it: `docs/trace.md`.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use gangway::meter;
use pixelgischt::protocol::Watch;
use serde::Serialize;

use crate::watch::LoopSample;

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

    /// A phone's last second.
    pub fn phone(&self, sample: &meter::Sample) {
        self.trace("phone", None, sample);
    }

    /// What the sailor `name` measured since its last tally.
    pub fn sailor(&self, name: &str, watch: &Watch) {
        self.trace("sailor", Some(name), watch);
    }

    /// What was measured last.
    pub fn latest(&self) -> Latest {
        self.lock().clone()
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
        self.latest.lock().unwrap_or_else(|e| e.into_inner())
    }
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
    fn a_trace_where_none_can_be_made_is_an_error() {
        let path = trace_file("missing").join("no-such-dir").join("trace");
        assert!(Logbook::tracing(&path).is_err());
    }
}
