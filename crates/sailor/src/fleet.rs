//! The fleet: the broadsides the connections fire, swappable while they do.
//!
//! A moved sprite gets a new broadside, rendered aside while the old one is
//! still fired. [`Fleet::store`] then swaps in the new set; every connection
//! notices at its next write and goes on with it. Checking costs one atomic
//! load per write, so output never waits for rendering.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use pixelgischt::Broadside;

/// One broadside per sprite, as fired in a round.
pub type Broadsides = Arc<Vec<Arc<Broadside>>>;

#[derive(Debug)]
pub struct Fleet {
    /// Counts the stores, so connections can tell cheaply that they are
    /// behind.
    generation: AtomicU64,
    current: Mutex<Broadsides>,
}

impl Fleet {
    pub fn new(broadsides: Vec<Arc<Broadside>>) -> Fleet {
        Fleet {
            generation: AtomicU64::new(0),
            current: Mutex::new(Arc::new(broadsides)),
        }
    }

    /// The current broadsides and their generation.
    pub fn load(&self) -> (u64, Broadsides) {
        let current = self.current();
        // Read under the lock, so the generation belongs to these broadsides.
        (
            self.generation.load(Ordering::Acquire),
            Arc::clone(&current),
        )
    }

    /// The generation of the current broadsides; it changes with every
    /// [`store`](Fleet::store).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Replaces the broadsides.
    pub fn store(&self, broadsides: Vec<Arc<Broadside>>) {
        let mut current = self.current();
        *current = Arc::new(broadsides);
        self.generation.fetch_add(1, Ordering::Release);
    }

    fn current(&self) -> MutexGuard<'_, Broadsides> {
        // A plain value stays usable after a panic elsewhere.
        self.current.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn store_replaces_and_counts() {
        let fleet = Fleet::new(vec![Arc::new(Broadside::new())]);
        let (generation, first) = fleet.load();
        assert_eq!(first.len(), 1);
        assert_eq!(fleet.generation(), generation);
        fleet.store(vec![]);
        assert_ne!(fleet.generation(), generation);
        let (later, second) = fleet.load();
        assert_eq!(later, fleet.generation());
        assert!(second.is_empty());
        // What was loaded before stays as it was.
        assert_eq!(first.len(), 1);
    }
}
