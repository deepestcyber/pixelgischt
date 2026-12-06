//! The captain's clock, as the sailor keeps it (plan 0003, part 3).
//!
//! Every `Pong` is a sample: the sailor sent its `Ping` at `sent` and got the
//! answer at `received`, both on its own clock, and the captain's clock read
//! `time` somewhere in between. Taking the middle, the captain's clock is
//! the sailor's plus `time − (sent + received) / 2`, wrong by at most half
//! the round trip.
//!
//! Round trips vary: a sample that waited in a queue on the way says less.
//! The estimate follows the sample with the shortest round trip among the
//! last [`WINDOW`], so a slow answer does not move it, and drift between the
//! two clocks is followed as old samples leave the window.

use std::collections::VecDeque;
use std::time::Instant;

/// Samples the estimate is taken from: at one ping a second, the last few
/// seconds.
pub const WINDOW: usize = 8;

/// One `Pong`, on the sailor's clock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sample {
    /// Captain's clock minus the sailor's, in microseconds.
    offset: i64,
    /// From `Ping` to `Pong`, in microseconds.
    round_trip: u64,
}

/// What the clock currently believes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Estimate {
    /// Captain's clock minus the sailor's, in microseconds.
    pub offset: i64,
    /// Round trip of the sample it comes from, in microseconds; the offset
    /// is wrong by at most half of it.
    pub round_trip: u64,
}

/// The captain's clock, estimated from `Pong`s.
#[derive(Debug)]
pub struct Clock {
    /// Where the sailor's own clock starts; `Ping`s carry times on it.
    start: Instant,
    samples: VecDeque<Sample>,
    /// Samples taken so far, for reporting.
    taken: u64,
}

impl Clock {
    /// A clock with no samples yet, the sailor's own starting at `start`.
    pub fn new(start: Instant) -> Clock {
        Clock {
            start,
            samples: VecDeque::with_capacity(WINDOW),
            taken: 0,
        }
    }

    /// Where the sailor's own clock starts.
    pub fn start(&self) -> Instant {
        self.start
    }

    /// The sailor's own clock, in microseconds since `start`.
    pub fn own(&self) -> u64 {
        u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    /// Takes a `Pong` with `sent` and `time`, received at `received` on the
    /// sailor's clock. Returns false, taking nothing, if `sent` lies after
    /// `received`: then it was not the sailor's ping.
    pub fn sample(&mut self, sent: u64, time: u64, received: u64) -> bool {
        let Some(round_trip) = received.checked_sub(sent) else {
            return false;
        };
        let middle = sent + round_trip / 2;
        let offset = i128::from(time) - i128::from(middle);
        let offset = i64::try_from(offset).unwrap_or(if offset < 0 { i64::MIN } else { i64::MAX });
        if self.samples.len() == WINDOW {
            self.samples.pop_front();
        }
        self.samples.push_back(Sample { offset, round_trip });
        self.taken += 1;
        true
    }

    /// Samples taken so far.
    pub fn taken(&self) -> u64 {
        self.taken
    }

    /// The current estimate, `None` before the first sample: from the
    /// sample with the shortest round trip, the newest of equals.
    pub fn estimate(&self) -> Option<Estimate> {
        self.samples
            .iter()
            .rev()
            .min_by_key(|sample| sample.round_trip)
            .map(|sample| Estimate {
                offset: sample.offset,
                round_trip: sample.round_trip,
            })
    }

    /// The captain's clock at `own` on the sailor's, `None` before the first
    /// sample.
    pub fn captain_at(&self, own: u64) -> Option<u64> {
        let offset = self.estimate()?.offset;
        let time = i128::from(own) + i128::from(offset);
        Some(u64::try_from(time.max(0)).unwrap_or(u64::MAX))
    }

    /// The captain's clock now, `None` before the first sample.
    pub fn captain_now(&self) -> Option<u64> {
        self.captain_at(self.own())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn clock() -> Clock {
        Clock::new(Instant::now())
    }

    #[test]
    fn nothing_is_known_before_the_first_pong() {
        let clock = clock();
        assert_eq!(clock.estimate(), None);
        assert_eq!(clock.captain_at(5), None);
        assert_eq!(clock.captain_now(), None);
        assert_eq!(clock.taken(), 0);
    }

    #[test]
    fn the_captains_time_lies_in_the_middle_of_the_round_trip() {
        let mut clock = clock();
        // Sent at 1000, back at 1400; the captain read 50_200 at 1200.
        assert!(clock.sample(1000, 50_200, 1400));
        assert_eq!(
            clock.estimate(),
            Some(Estimate {
                offset: 49_000,
                round_trip: 400
            })
        );
        assert_eq!(clock.captain_at(2000), Some(51_000));
        assert_eq!(clock.taken(), 1);
    }

    #[test]
    fn a_captain_behind_the_sailor_has_a_negative_offset() {
        let mut clock = clock();
        assert!(clock.sample(10_000, 100, 10_000));
        assert_eq!(clock.estimate().unwrap().offset, -9_900);
        assert_eq!(clock.captain_at(10_100), Some(200));
        // Before the captain started: its time 0.
        assert_eq!(clock.captain_at(0), Some(0));
    }

    #[test]
    fn the_shortest_round_trip_wins() {
        let mut clock = clock();
        clock.sample(0, 1_000, 100);
        // Waited on the way back: its middle is too late.
        clock.sample(1_000, 2_000, 3_000);
        clock.sample(5_000, 5_960, 5_020);
        assert_eq!(
            clock.estimate(),
            Some(Estimate {
                offset: 950,
                round_trip: 20
            })
        );
        // Equal round trips: the newest.
        clock.sample(9_000, 9_970, 9_020);
        assert_eq!(clock.estimate().unwrap().offset, 960);
    }

    #[test]
    fn old_samples_leave_the_window() {
        let mut clock = clock();
        clock.sample(0, 1_000, 2);
        for i in 1..WINDOW as u64 {
            clock.sample(i * 1_000, i * 1_000 + 2_000, i * 1_000 + 100);
        }
        assert_eq!(clock.estimate().unwrap().round_trip, 2);
        // The fast one drops out; the clock follows the rest.
        clock.sample(9_000, 11_000, 9_100);
        assert_eq!(
            clock.estimate(),
            Some(Estimate {
                offset: 1_950,
                round_trip: 100
            })
        );
        assert_eq!(clock.taken(), WINDOW as u64 + 1);
    }

    #[test]
    fn a_pong_from_before_its_ping_is_refused() {
        let mut clock = clock();
        assert!(!clock.sample(500, 1_000, 499));
        assert_eq!(clock.estimate(), None);
        assert_eq!(clock.taken(), 0);
    }

    #[test]
    fn the_own_clock_runs_from_start() {
        let clock = Clock::new(Instant::now() - Duration::from_secs(3));
        assert!(clock.own() >= 3_000_000);
    }

    #[test]
    fn extreme_times_do_not_overflow() {
        let mut clock = clock();
        assert!(clock.sample(0, u64::MAX, u64::MAX));
        assert_eq!(clock.estimate().unwrap().offset, i64::MAX);
        assert_eq!(clock.captain_at(u64::MAX), Some(u64::MAX));
    }
}
