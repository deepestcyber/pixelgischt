//! The logbook (ADR 34): what the captain measured, kept for whoever reads
//! it. For now the latest sample of the game loop; the trace file and
//! harbour's office read from here later (plan 0011, parts 5 and 6).

use std::sync::{Mutex, MutexGuard};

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
}

impl Logbook {
    pub fn new() -> Logbook {
        Logbook::default()
    }

    /// The game loop's last second.
    pub fn game_loop(&self, sample: LoopSample) {
        self.lock().game_loop = Some(sample);
    }

    /// What was measured last.
    pub fn latest(&self) -> Latest {
        self.lock().clone()
    }

    fn lock(&self) -> MutexGuard<'_, Latest> {
        self.latest.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    }
}
