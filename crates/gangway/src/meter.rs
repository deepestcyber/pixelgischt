//! What gangway measures about a phone (ADR 34): the states that came on
//! `input`, those lost and those stale, how late they came, the input the
//! captain's queue had no room for, and the phone's own report. Counted as
//! they come and handed on once a second as a [`Sample`].
//!
//! The phone's clock and gangway's are not set against each other, so the
//! delay is relative: the smallest difference between arrival and the
//! phone's time over the last [`WINDOW`] seconds is the baseline, and a
//! state's delay is how far it lies above it. That shows delay that grows
//! and jitter, not the one-way delay itself.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::phone::{MAX_RATE, Report};

/// The seconds the baseline of the delay looks back.
pub const WINDOW: usize = 10;

/// How often a sample is taken.
pub const EVERY: Duration = Duration::from_secs(1);

/// The most states lost counted for one gap in `seq`: a bigger jump is no
/// loss but a phone that counts anew.
const MAX_GAP: u64 = 1000;

/// One second of a phone, as gangway saw it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub player: u32,
    /// States that came on `input`.
    pub received: u32,
    /// States that never came: gaps in `seq`.
    pub lost: u32,
    /// States that came after a newer one, and were dropped.
    pub stale: u32,
    /// Input the captain's queue had no room for.
    pub dropped: u32,
    /// How late the states came, above the baseline; none without states
    /// that carry the phone's time.
    pub delay: Option<Delay>,
    /// The phone's last report, if one came in this second.
    pub report: Option<Report>,
}

/// Delay above the baseline, in milliseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Delay {
    pub median: f32,
    pub max: f32,
}

/// The counters of one phone.
#[derive(Debug)]
pub struct Meter {
    player: u32,
    /// Where gangway's own milliseconds start.
    epoch: Instant,
    /// When the current second began.
    since: Instant,
    received: u32,
    lost: u32,
    stale: u32,
    dropped: u32,
    newest: Option<u64>,
    /// The delays of this second, in milliseconds.
    delays: Vec<f32>,
    /// The smallest offset, arrival less the phone's time, of this second.
    least: Option<f64>,
    /// The smallest offsets of the seconds before, with when their second
    /// ended, the newest last.
    window: VecDeque<(Instant, f64)>,
    report: Option<Report>,
}

impl Meter {
    pub fn new(player: u32, now: Instant) -> Meter {
        Meter {
            player,
            epoch: now,
            since: now,
            received: 0,
            lost: 0,
            stale: 0,
            dropped: 0,
            newest: None,
            delays: Vec::new(),
            least: None,
            window: VecDeque::with_capacity(WINDOW),
            report: None,
        }
    }

    /// A state came at `now`, with its `seq` and the phone's time `t`.
    pub fn state(&mut self, seq: u64, t: Option<f64>, now: Instant) {
        self.received = self.received.saturating_add(1);
        match self.newest {
            Some(newest) if seq <= newest => {
                self.stale = self.stale.saturating_add(1);
                return;
            }
            Some(newest) => {
                let gap = (seq - newest - 1).min(MAX_GAP);
                self.lost = self
                    .lost
                    .saturating_add(u32::try_from(gap).expect("capped"));
            }
            None => {}
        }
        self.newest = Some(seq);
        let Some(t) = t.filter(|t| t.is_finite()) else {
            return;
        };
        let arrival = now.duration_since(self.epoch).as_secs_f64() * 1000.0;
        let offset = arrival - t;
        self.least = Some(self.least.map_or(offset, |least| least.min(offset)));
        self.forget(now);
        let baseline = self
            .window
            .iter()
            .map(|&(_, least)| least)
            .chain(self.least)
            .fold(f64::INFINITY, f64::min);
        // A phone sends at most MAX_RATE messages a second; that bounds this.
        if self.delays.len() < MAX_RATE as usize {
            #[allow(clippy::cast_possible_truncation)]
            // Why: milliseconds of delay fit an f32 by far.
            self.delays.push((offset - baseline) as f32);
        }
    }

    /// Input for the captain found its queue full.
    pub fn dropped(&mut self) {
        self.dropped = self.dropped.saturating_add(1);
    }

    /// The phone reported what it measured.
    pub fn report(&mut self, report: Report) {
        self.report = Some(report);
    }

    /// The sample of the second that ended, once a second has passed at
    /// `now`; the counters start anew.
    pub fn sample(&mut self, now: Instant) -> Option<Sample> {
        if now.duration_since(self.since) < EVERY {
            return None;
        }
        self.since = now;
        let delay = median_and_max(&mut self.delays);
        if let Some(least) = self.least.take() {
            self.window.push_back((now, least));
        }
        self.forget(now);
        self.delays.clear();
        let sample = Sample {
            player: self.player,
            received: std::mem::take(&mut self.received),
            lost: std::mem::take(&mut self.lost),
            stale: std::mem::take(&mut self.stale),
            dropped: std::mem::take(&mut self.dropped),
            delay,
            report: self.report.take(),
        };
        Some(sample)
    }
}

impl Meter {
    /// Forgets the seconds that ended a window ago or longer.
    fn forget(&mut self, now: Instant) {
        let window = EVERY * u32::try_from(WINDOW).expect("a small window");
        while self
            .window
            .front()
            .is_some_and(|&(at, _)| now.duration_since(at) >= window)
        {
            self.window.pop_front();
        }
    }
}

fn median_and_max(delays: &mut [f32]) -> Option<Delay> {
    if delays.is_empty() {
        return None;
    }
    delays.sort_by(f32::total_cmp);
    Some(Delay {
        median: delays[delays.len() / 2],
        max: delays[delays.len() - 1],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A meter, and its start.
    fn meter() -> (Meter, Instant) {
        let start = Instant::now();
        (Meter::new(7, start), start)
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_steady_phone_has_no_delay_and_loses_nothing() {
        let (mut meter, start) = meter();
        // The phone's clock runs 5 s ahead; that does not count.
        for i in 0..60 {
            meter.state(i, Some(5000.0 + i as f64 * 16.0), start + ms(i * 16));
        }
        assert_eq!(meter.sample(start + ms(999)), None);
        let sample = meter.sample(start + ms(1000)).unwrap();
        assert_eq!(sample.player, 7);
        assert_eq!(sample.received, 60);
        assert_eq!((sample.lost, sample.stale, sample.dropped), (0, 0, 0));
        let delay = sample.delay.unwrap();
        assert!(
            delay.median.abs() < 0.01 && delay.max.abs() < 0.01,
            "{delay:?}"
        );
        // The counters start anew.
        let empty = meter.sample(start + ms(2000)).unwrap();
        assert_eq!(empty.received, 0);
        assert_eq!(empty.delay, None);
    }

    #[test]
    fn growing_delay_shows_above_the_baseline() {
        let (mut meter, start) = meter();
        // Each state comes 10 ms later than the one before it would.
        for i in 0..10 {
            meter.state(i, Some(i as f64 * 100.0), start + ms(i * 110));
        }
        let delay = meter.sample(start + ms(1100)).unwrap().delay.unwrap();
        assert!((delay.max - 90.0).abs() < 0.5, "{delay:?}");
        assert!((delay.median - 50.0).abs() < 0.5, "{delay:?}");
        // The next second remembers the baseline of the one before: this
        // state comes 1 s later than the first.
        meter.state(10, Some(1000.0), start + ms(2000));
        let delay = meter.sample(start + ms(2200)).unwrap().delay.unwrap();
        assert!((delay.max - 1000.0).abs() < 0.5, "{delay:?}");
    }

    #[test]
    fn the_baseline_forgets_after_its_window() {
        let (mut meter, start) = meter();
        meter.state(0, Some(0.0), start);
        let mut now = start;
        for second in 1..=WINDOW as u64 {
            now = start + Duration::from_secs(second);
            meter.sample(now);
        }
        // 1.5 s later than the first state, whose second ended a window
        // ago: forgotten, so this one is the baseline.
        meter.state(1, Some(9500.0), now + ms(1000));
        let sample = meter.sample(now + ms(1000)).unwrap();
        assert!(sample.delay.unwrap().max.abs() < 0.01, "{sample:?}");
    }

    #[test]
    fn gaps_are_lost_and_late_states_stale() {
        let (mut meter, start) = meter();
        for seq in [3, 4, 7, 5, 8, 8, 2000] {
            meter.state(seq, None, start);
        }
        meter.dropped();
        meter.dropped();
        let sample = meter.sample(start + EVERY).unwrap();
        assert_eq!(sample.received, 7);
        // 5 and 6 between 4 and 7, and a jump capped at MAX_GAP.
        assert_eq!(sample.lost, 2 + MAX_GAP as u32);
        assert_eq!(sample.stale, 2);
        assert_eq!(sample.dropped, 2);
        // No times, no delay.
        assert_eq!(sample.delay, None);
    }

    #[test]
    fn the_report_comes_along_once() {
        let (mut meter, start) = meter();
        let report = Report {
            frames: 60.0,
            rtt: Some(12.0),
            ..Report::default()
        };
        meter.report(report.clone());
        assert_eq!(meter.sample(start + EVERY).unwrap().report, Some(report));
        assert_eq!(meter.sample(start + EVERY * 2).unwrap().report, None);
    }

    #[test]
    fn times_that_are_no_numbers_count_as_none() {
        let (mut meter, start) = meter();
        meter.state(1, Some(f64::NAN), start);
        meter.state(2, Some(f64::INFINITY), start);
        let sample = meter.sample(start + EVERY).unwrap();
        assert_eq!(sample.received, 2);
        assert_eq!(sample.delay, None);
    }

    #[test]
    fn a_flood_keeps_its_delays_bounded() {
        let (mut meter, start) = meter();
        for i in 0..(MAX_RATE as u64 * 3) {
            meter.state(i, Some(0.0), start);
        }
        assert_eq!(meter.delays.len(), MAX_RATE as usize);
    }
}
