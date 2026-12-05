//! Statistics: what clients and fog draw, in total and per connection, as
//! counts and as rates per second.
//!
//! Counting stays off the hot path: each connection counts in plain local
//! variables and publishes its running totals once per read from the socket;
//! a sampler turns totals into rates once per second.

use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

/// What one connection did, as running totals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    /// `PX` writes inside the canvas.
    pub pixels: u64,
    /// `PX` writes outside the canvas, ignored.
    pub outside: u64,
    /// `PX` reads.
    pub reads: u64,
    /// Lines that were no valid request, dropped.
    pub invalid: u64,
    /// Lines over the length limit, dropped.
    pub overlong: u64,
}

impl Counts {
    fn add(&mut self, other: &Counts) {
        self.pixels += other.pixels;
        self.outside += other.outside;
        self.reads += other.reads;
        self.invalid += other.invalid;
        self.overlong += other.overlong;
    }
}

impl fmt::Display for Counts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "pixels={} outside={} reads={} invalid={} overlong={}",
            self.pixels, self.outside, self.reads, self.invalid, self.overlong
        )
    }
}

/// The published totals of one open connection. Only its connection thread
/// writes them.
#[derive(Debug)]
struct Entry {
    id: u64,
    peer: String,
    pixels: AtomicU64,
    outside: AtomicU64,
    reads: AtomicU64,
    invalid: AtomicU64,
    overlong: AtomicU64,
}

impl Entry {
    fn load(&self) -> Counts {
        Counts {
            pixels: self.pixels.load(Ordering::Relaxed),
            outside: self.outside.load(Ordering::Relaxed),
            reads: self.reads.load(Ordering::Relaxed),
            invalid: self.invalid.load(Ordering::Relaxed),
            overlong: self.overlong.load(Ordering::Relaxed),
        }
    }
}

/// One open connection's place in the statistics. Dropping it moves the
/// connection's totals into the totals of closed connections.
#[derive(Debug)]
pub struct Connection {
    stats: Arc<Stats>,
    entry: Arc<Entry>,
}

impl Connection {
    /// Publishes the connection's running totals.
    pub fn publish(&self, counts: &Counts) {
        let e = &self.entry;
        e.pixels.store(counts.pixels, Ordering::Relaxed);
        e.outside.store(counts.outside, Ordering::Relaxed);
        e.reads.store(counts.reads, Ordering::Relaxed);
        e.invalid.store(counts.invalid, Ordering::Relaxed);
        e.overlong.store(counts.overlong, Ordering::Relaxed);
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        let mut state = self.stats.state();
        state.open.retain(|e| e.id != self.entry.id);
        let counts = self.entry.load();
        state.closed.add(&counts);
    }
}

/// Per open connection in a [`Report`].
#[derive(Clone, Debug, PartialEq)]
pub struct ConnectionReport {
    pub id: u64,
    pub peer: String,
    pub counts: Counts,
    pub pixels_per_second: f64,
}

/// Per fog area in a [`Report`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogReport {
    pub pixels: u64,
    pub pixels_per_second: f64,
}

/// The statistics at one sample.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// All connections, open and closed.
    pub counts: Counts,
    pub pixels_per_second: f64,
    pub connections_total: u64,
    /// Connections closed right away by the limit per host.
    pub connections_refused: u64,
    pub connections: Vec<ConnectionReport>,
    pub fog: Vec<FogReport>,
}

impl fmt::Display for Report {
    /// One line for the clients in total, one per open connection, one per
    /// fog area: `key=value` pairs separated by spaces.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        writeln!(
            f,
            "total pixels_per_second={:.0} {} connections_open={} connections_total={} \
             connections_refused={}",
            self.pixels_per_second,
            self.counts,
            self.connections.len(),
            self.connections_total,
            self.connections_refused
        )?;
        for c in &self.connections {
            writeln!(
                f,
                "connection id={} peer={} pixels_per_second={:.0} {}",
                c.id, c.peer, c.pixels_per_second, c.counts
            )?;
        }
        for (i, fog) in self.fog.iter().enumerate() {
            writeln!(
                f,
                "fog area={i} pixels_per_second={:.0} pixels={}",
                fog.pixels_per_second, fog.pixels
            )?;
        }
        Ok(())
    }
}

impl Report {
    /// A one-line summary, e.g. for a window title or a log line.
    pub fn summary(&self) -> String {
        format!(
            "{:.2} Mpx/s from {} connection(s), {} invalid, {} overlong",
            self.pixels_per_second / 1e6,
            self.connections.len(),
            self.counts.invalid,
            self.counts.overlong
        )
    }
}

#[derive(Debug, Default)]
struct State {
    next_id: u64,
    open: Vec<Arc<Entry>>,
    closed: Counts,
    /// Pixel totals at the previous sample: all connections, and per open
    /// connection by id.
    previous_total: u64,
    previous_per_connection: HashMap<u64, u64>,
    previous_fog: Vec<u64>,
    report: Report,
}

/// The statistics of one drydock.
#[derive(Debug)]
pub struct Stats {
    state: Mutex<State>,
    fog: Vec<AtomicU64>,
    refused: AtomicU64,
}

impl Stats {
    pub fn new(fog_areas: usize) -> Arc<Stats> {
        Arc::new(Stats {
            state: Mutex::new(State::default()),
            fog: (0..fog_areas).map(|_| AtomicU64::new(0)).collect(),
            refused: AtomicU64::new(0),
        })
    }

    /// The running pixel total of a fog area, written by its fog thread.
    ///
    /// # Panics
    ///
    /// If `area` is not below the number of areas given to [`Stats::new`].
    pub fn fog_counter(&self, area: usize) -> &AtomicU64 {
        &self.fog[area]
    }

    /// Counts a connection closed right away by the limit per host.
    pub fn refuse(&self) {
        self.refused.fetch_add(1, Ordering::Relaxed);
    }

    /// Registers a new connection.
    pub fn connect(self: &Arc<Stats>, peer: String) -> Connection {
        let mut state = self.state();
        let id = state.next_id;
        state.next_id += 1;
        let entry = Arc::new(Entry {
            id,
            peer,
            pixels: AtomicU64::new(0),
            outside: AtomicU64::new(0),
            reads: AtomicU64::new(0),
            invalid: AtomicU64::new(0),
            overlong: AtomicU64::new(0),
        });
        state.open.push(Arc::clone(&entry));
        Connection {
            stats: Arc::clone(self),
            entry,
        }
    }

    /// Takes a sample: `elapsed` is the time since the previous one. Rates
    /// are pixels drawn in between, divided by `elapsed`.
    pub fn sample(&self, elapsed: Duration) -> Report {
        let seconds = elapsed.as_secs_f64();
        let rate = |now: u64, before: u64| {
            if seconds > 0.0 {
                now.saturating_sub(before) as f64 / seconds
            } else {
                0.0
            }
        };
        let mut state = self.state();
        let mut counts = state.closed;
        let mut connections = Vec::with_capacity(state.open.len());
        let mut per_connection = HashMap::with_capacity(state.open.len());
        for entry in &state.open {
            let c = entry.load();
            counts.add(&c);
            let before = state
                .previous_per_connection
                .get(&entry.id)
                .copied()
                .unwrap_or(0);
            connections.push(ConnectionReport {
                id: entry.id,
                peer: entry.peer.clone(),
                counts: c,
                pixels_per_second: rate(c.pixels, before),
            });
            per_connection.insert(entry.id, c.pixels);
        }
        let fog_now: Vec<u64> = self.fog.iter().map(|f| f.load(Ordering::Relaxed)).collect();
        let fog = fog_now
            .iter()
            .enumerate()
            .map(|(i, &now)| FogReport {
                pixels: now,
                pixels_per_second: rate(now, state.previous_fog.get(i).copied().unwrap_or(0)),
            })
            .collect();
        let report = Report {
            counts,
            pixels_per_second: rate(counts.pixels, state.previous_total),
            connections_total: state.next_id,
            connections_refused: self.refused.load(Ordering::Relaxed),
            connections,
            fog,
        };
        state.previous_total = counts.pixels;
        state.previous_per_connection = per_connection;
        state.previous_fog = fog_now;
        state.report = report.clone();
        report
    }

    /// The report of the latest sample.
    pub fn latest(&self) -> Report {
        self.state().report.clone()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock leaves plain counters behind, which
        // are still usable.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    fn counts(pixels: u64) -> Counts {
        Counts {
            pixels,
            ..Counts::default()
        }
    }

    #[test]
    fn empty_stats() {
        let stats = Stats::new(0);
        let report = stats.sample(SECOND);
        assert_eq!(report, Report::default());
        assert_eq!(stats.latest(), report);
    }

    #[test]
    fn rates_come_from_the_difference_between_samples() {
        let stats = Stats::new(0);
        let conn = stats.connect("a".into());
        conn.publish(&counts(1000));
        assert_eq!(stats.sample(SECOND).pixels_per_second, 1000.0);
        conn.publish(&counts(1500));
        let report = stats.sample(Duration::from_millis(500));
        assert_eq!(report.pixels_per_second, 1000.0);
        assert_eq!(report.connections[0].pixels_per_second, 1000.0);
        assert_eq!(report.counts.pixels, 1500);
    }

    #[test]
    fn per_connection_and_total() {
        let stats = Stats::new(0);
        let a = stats.connect("a".into());
        let b = stats.connect("b".into());
        a.publish(&Counts {
            pixels: 10,
            outside: 1,
            reads: 2,
            invalid: 3,
            overlong: 4,
        });
        b.publish(&counts(20));
        let report = stats.sample(SECOND);
        assert_eq!(report.connections.len(), 2);
        assert_eq!(report.connections[0].peer, "a");
        assert_eq!(report.connections[1].pixels_per_second, 20.0);
        assert_eq!(
            report.counts,
            Counts {
                pixels: 30,
                outside: 1,
                reads: 2,
                invalid: 3,
                overlong: 4
            }
        );
        assert_eq!(report.connections_total, 2);
    }

    #[test]
    fn closed_connections_keep_their_totals_but_not_their_rate() {
        let stats = Stats::new(0);
        let a = stats.connect("a".into());
        a.publish(&counts(100));
        stats.sample(SECOND);
        drop(a);
        let report = stats.sample(SECOND);
        assert!(report.connections.is_empty());
        assert_eq!(report.counts.pixels, 100);
        assert_eq!(report.pixels_per_second, 0.0);
        assert_eq!(report.connections_total, 1);
    }

    #[test]
    fn a_connection_closing_between_samples_still_counts_in_the_total_rate() {
        let stats = Stats::new(0);
        stats.sample(SECOND);
        let a = stats.connect("a".into());
        a.publish(&counts(300));
        drop(a);
        assert_eq!(stats.sample(SECOND).pixels_per_second, 300.0);
    }

    #[test]
    fn fog_counters() {
        let stats = Stats::new(2);
        stats.fog_counter(1).store(50, Ordering::Relaxed);
        let report = stats.sample(SECOND);
        assert_eq!(
            report.fog[0],
            FogReport {
                pixels: 0,
                pixels_per_second: 0.0
            }
        );
        assert_eq!(
            report.fog[1],
            FogReport {
                pixels: 50,
                pixels_per_second: 50.0
            }
        );
        stats.fog_counter(1).store(150, Ordering::Relaxed);
        assert_eq!(stats.sample(SECOND).fog[1].pixels_per_second, 100.0);
    }

    #[test]
    fn zero_elapsed_gives_zero_rates() {
        let stats = Stats::new(0);
        stats.connect("a".into()).publish(&counts(5));
        assert_eq!(stats.sample(Duration::ZERO).pixels_per_second, 0.0);
    }

    #[test]
    fn report_lines() {
        let stats = Stats::new(1);
        let a = stats.connect("127.0.0.1:5000".into());
        a.publish(&Counts {
            pixels: 7,
            outside: 1,
            reads: 2,
            invalid: 3,
            overlong: 4,
        });
        stats.fog_counter(0).store(9, Ordering::Relaxed);
        let text = stats.sample(SECOND).to_string();
        assert_eq!(
            text,
            "total pixels_per_second=7 pixels=7 outside=1 reads=2 invalid=3 overlong=4 \
             connections_open=1 connections_total=1 connections_refused=0\n\
             connection id=0 peer=127.0.0.1:5000 pixels_per_second=7 pixels=7 outside=1 \
             reads=2 invalid=3 overlong=4\n\
             fog area=0 pixels_per_second=9 pixels=9\n"
        );
    }

    #[test]
    fn summary_line() {
        let stats = Stats::new(0);
        let a = stats.connect("a".into());
        a.publish(&Counts {
            pixels: 2_500_000,
            invalid: 3,
            ..Counts::default()
        });
        assert_eq!(
            stats.sample(SECOND).summary(),
            "2.50 Mpx/s from 1 connection(s), 3 invalid, 0 overlong"
        );
    }
}
