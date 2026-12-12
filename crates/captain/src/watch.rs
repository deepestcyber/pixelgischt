//! The watch on the bridge (ADR 34): whether the game loop keeps up. It
//! counts each tick, how long it took and how long the helm took to
//! answer, the ticks missed when the loop fell behind, and how many calls
//! waited, and hands that on once a second as a [`LoopSample`].

use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

/// How often a sample is taken.
pub const EVERY: Duration = Duration::from_secs(1);

/// The most ticks a second keeps the durations of; the loop does not tick
/// faster than this.
const MAX_TICKS: usize = 1000;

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

/// The counters of the game loop.
#[derive(Debug)]
pub struct Watch {
    since: Instant,
    missed: u32,
    ticks: Vec<f32>,
    helm: Vec<f32>,
    calls: u32,
}

impl Watch {
    pub fn new(now: Instant) -> Watch {
        Watch {
            since: now,
            missed: 0,
            ticks: Vec::new(),
            helm: Vec::new(),
            calls: 0,
        }
    }

    /// A tick was done: it took `took`, the helm `helm` of that, and
    /// `calls` were waiting for it.
    pub fn tick(&mut self, took: Duration, helm: Duration, calls: u32) {
        if self.ticks.len() < MAX_TICKS {
            self.ticks.push(ms(took));
            self.helm.push(ms(helm));
        }
        self.calls = self.calls.max(calls);
    }

    /// The loop left out `n` ticks, being behind.
    pub fn missed(&mut self, n: u32) {
        self.missed = self.missed.saturating_add(n);
    }

    /// The sample of the second that ended, once a second has passed at
    /// `now`; the counters start anew.
    pub fn sample(&mut self, now: Instant) -> Option<LoopSample> {
        if now.duration_since(self.since) < EVERY {
            return None;
        }
        self.since = now;
        let sample = LoopSample {
            ticks: u32::try_from(self.ticks.len()).expect("at most MAX_TICKS"),
            missed: std::mem::take(&mut self.missed),
            tick: spread(&mut self.ticks),
            helm: spread(&mut self.helm),
            calls: std::mem::take(&mut self.calls),
        };
        self.ticks.clear();
        self.helm.clear();
        Some(sample)
    }
}

/// When the next tick is due, `next` being when it was meant to be at
/// `now`, `tick` apart; and how many ticks were left out. A loop behind
/// does not catch up: it goes on a tick from now.
pub fn next_tick(next: Instant, now: Instant, tick: Duration) -> (Instant, u32) {
    if next >= now {
        return (next, 0);
    }
    let behind = now.duration_since(next).as_nanos() / tick.as_nanos().max(1);
    let missed = u32::try_from(behind + 1).unwrap_or(u32::MAX);
    (now + tick, missed)
}

fn ms(duration: Duration) -> f32 {
    #[allow(clippy::cast_possible_truncation)]
    // Why: milliseconds of a tick fit an f32 by far.
    let ms = (duration.as_secs_f64() * 1000.0) as f32;
    ms
}

fn spread(values: &mut [f32]) -> Option<Spread> {
    if values.is_empty() {
        return None;
    }
    values.sort_by(f32::total_cmp);
    Some(Spread {
        median: values[values.len() / 2],
        max: values[values.len() - 1],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn a_second_of_ticks_becomes_a_sample() {
        let start = Instant::now();
        let mut watch = Watch::new(start);
        for (took, helm, calls) in [(4, 3, 2), (6, 5, 9), (5, 4, 0)] {
            watch.tick(ms(took), ms(helm), calls);
        }
        watch.missed(2);
        assert_eq!(watch.sample(start + ms(999)), None);
        let sample = watch.sample(start + ms(1000)).unwrap();
        assert_eq!(sample.ticks, 3);
        assert_eq!(sample.missed, 2);
        assert_eq!(sample.calls, 9);
        let tick = sample.tick.unwrap();
        assert!((tick.median - 5.0).abs() < 0.01 && (tick.max - 6.0).abs() < 0.01);
        let helm = sample.helm.unwrap();
        assert!((helm.median - 4.0).abs() < 0.01 && (helm.max - 5.0).abs() < 0.01);
        // Anew.
        let idle = watch.sample(start + ms(2000)).unwrap();
        assert_eq!(idle, LoopSample::default());
    }

    #[test]
    fn a_slow_game_shows() {
        let start = Instant::now();
        let mut watch = Watch::new(start);
        // Ticks of 10 ms that take 35 ms, nearly all of it in the helm.
        let mut next = start;
        let mut now = start;
        while now < start + ms(1000) {
            let (due, missed) = next_tick(next + ms(10), now, ms(10));
            watch.missed(missed);
            next = due;
            now += ms(35);
            watch.tick(ms(35), ms(33), 1);
        }
        let sample = watch.sample(now).unwrap();
        assert!(sample.ticks >= 28 && sample.ticks <= 29, "{sample:?}");
        // About two of every three ticks left out.
        assert!(sample.missed >= 2 * sample.ticks - 2, "{sample:?}");
        assert!((sample.helm.unwrap().median - 33.0).abs() < 0.01);
    }

    #[test]
    fn the_next_tick_is_due_or_a_tick_from_now() {
        let start = Instant::now();
        assert_eq!(
            next_tick(start + ms(10), start, ms(10)),
            (start + ms(10), 0)
        );
        assert_eq!(next_tick(start, start, ms(10)), (start, 0));
        // 1 ms late: one tick left out.
        assert_eq!(next_tick(start, start + ms(1), ms(10)), (start + ms(11), 1));
        // 25 ms late: three.
        assert_eq!(
            next_tick(start, start + ms(25), ms(10)),
            (start + ms(35), 3)
        );
    }

    #[test]
    fn a_flood_of_ticks_keeps_its_durations_bounded() {
        let mut watch = Watch::new(Instant::now());
        for _ in 0..MAX_TICKS * 2 {
            watch.tick(ms(1), ms(1), 0);
        }
        assert_eq!(watch.ticks.len(), MAX_TICKS);
    }
}
