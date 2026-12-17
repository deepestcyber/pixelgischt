//! Keeping the sailor going (ADR 39): a panic in one of its parts is
//! caught, logged and the part started over, and waiting between attempts
//! grows, with a little chance in it, up to a bound.

use std::any::Any;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// The first wait after a failure.
pub const MIN_WAIT: Duration = Duration::from_millis(100);

/// The longest wait between attempts at the captain or harbour: about once
/// a minute, however long they are gone.
pub const CAPTAIN_WAIT: Duration = Duration::from_secs(60);

/// The longest wait before a part that panicked starts over.
pub const PANIC_WAIT: Duration = Duration::from_secs(5);

/// A part that ran this long before it panicked starts over after the
/// shortest wait again.
const HEALTHY: Duration = Duration::from_secs(10);

/// Waits between attempts: from `min`, doubling up to `max`, each with up
/// to a fifth more by chance, so that many sailors do not all come at once.
#[derive(Clone, Debug)]
pub struct Backoff {
    min: Duration,
    max: Duration,
    next: Duration,
}

impl Backoff {
    pub fn new(min: Duration, max: Duration) -> Backoff {
        Backoff {
            min,
            max,
            next: min,
        }
    }

    /// The wait for now; the one after is twice as long, up to the bound.
    pub fn wait(&mut self) -> Duration {
        let wait = self.next;
        self.next = (self.next * 2).min(self.max);
        wait + wait.mul_f64(rand::random::<f64>() / 5.0)
    }

    /// The next wait is the shortest again, after something worked.
    pub fn reset(&mut self) {
        self.next = self.min;
    }
}

/// What a panic said, as far as it said anything.
pub fn panic_message(payload: &(dyn Any + Send)) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_string()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        "a panic without a message".to_string()
    }
}

/// Runs `part` and catches a panic in it: what it returned, or what the
/// panic said. Whatever `part` changed before it panicked is to be thrown
/// away by the caller, as it may be half done.
pub fn guard<T>(part: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(part)).map_err(|payload| panic_message(&*payload))
}

/// Runs `part` until it returns, starting it over each time it panics,
/// after a wait from `backoff`, unless `stop` is set by then. `what` names
/// the part in the log.
pub fn keep_going(what: &str, stop: &AtomicBool, mut backoff: Backoff, mut part: impl FnMut()) {
    loop {
        let started = Instant::now();
        let Err(message) = guard(&mut part) else {
            return;
        };
        if started.elapsed() >= HEALTHY {
            backoff.reset();
        }
        if stop.load(Ordering::Relaxed) {
            return;
        }
        crate::warn!("sailor: {what} panicked: {message}; starting it again");
        thread::sleep(backoff.wait());
        if stop.load(Ordering::Relaxed) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    #[test]
    fn waits_double_up_to_their_bound_with_a_fifth_of_chance() {
        let (min, max) = (Duration::from_millis(100), Duration::from_millis(1000));
        let mut backoff = Backoff::new(min, max);
        let mut plain = min;
        for _ in 0..10 {
            let wait = backoff.wait();
            assert!(
                wait >= plain && wait <= plain.mul_f64(1.2),
                "{wait:?} for {plain:?}"
            );
            plain = (plain * 2).min(max);
        }
        backoff.reset();
        assert!(backoff.wait() <= min.mul_f64(1.2));
    }

    #[test]
    fn waits_differ_by_chance() {
        let waits: Vec<Duration> = (0..20)
            .map(|_| Backoff::new(Duration::from_secs(1), CAPTAIN_WAIT).wait())
            .collect();
        assert!(waits.iter().any(|w| *w != waits[0]));
    }

    #[test]
    fn the_wait_at_the_captain_grows_to_a_minute_and_no_more() {
        let mut backoff = Backoff::new(MIN_WAIT, CAPTAIN_WAIT);
        let waits: Vec<Duration> = (0..30).map(|_| backoff.wait()).collect();
        assert!(waits.iter().all(|w| *w <= CAPTAIN_WAIT.mul_f64(1.2)));
        assert!(waits[29] >= CAPTAIN_WAIT);
    }

    #[test]
    fn a_panic_is_caught_with_what_it_said() {
        assert_eq!(guard(|| 7), Ok(7));
        assert_eq!(
            guard(|| -> u8 { panic!("lost at sea") }),
            Err("lost at sea".into())
        );
        let ship = "Pinta";
        assert_eq!(
            guard(|| -> u8 { panic!("lost the {ship}") }),
            Err("lost the Pinta".into())
        );
        assert_eq!(
            guard(|| -> u8 { std::panic::panic_any(3_u8) }),
            Err("a panic without a message".into())
        );
    }

    #[test]
    fn a_part_that_panics_is_started_again_until_it_returns() {
        let runs = AtomicU32::new(0);
        let stop = AtomicBool::new(false);
        let tiny = Backoff::new(Duration::from_millis(1), Duration::from_millis(4));
        keep_going("the test", &stop, tiny, || {
            if runs.fetch_add(1, Ordering::Relaxed) < 3 {
                panic!("not yet");
            }
        });
        assert_eq!(runs.load(Ordering::Relaxed), 4);
    }

    #[test]
    fn a_part_that_panics_once_stopped_is_not_started_again() {
        let runs = AtomicU32::new(0);
        let stop = AtomicBool::new(false);
        let tiny = Backoff::new(Duration::from_millis(1), Duration::from_millis(4));
        keep_going("the test", &stop, tiny, || {
            runs.fetch_add(1, Ordering::Relaxed);
            stop.store(true, Ordering::Relaxed);
            panic!("stopping");
        });
        assert_eq!(runs.load(Ordering::Relaxed), 1);
    }
}
