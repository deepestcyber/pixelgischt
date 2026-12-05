//! The fleet: the broadsides the connections fire, swappable while they do,
//! and the salvos each connection fires once.
//!
//! A moved sprite gets a new broadside, rendered aside while the old one is
//! still fired. [`Fleet::store`] then swaps in the new set; every connection
//! notices at its next write and goes on with it. Checking costs one atomic
//! load per write, so output never waits for rendering.
//!
//! A **salvo** goes with a store: lines every connection fires exactly once
//! when it takes up that store, before going on, such as the pixels a moved
//! sprite left. As each connection fires it after everything it sent before,
//! a salvo lands after the last old pixel, whichever connection carried it.

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use pixelgischt::Broadside;

/// One broadside per sprite, as fired in a round.
pub type Broadsides = Arc<Vec<Arc<Broadside>>>;

/// Salvos are kept for this many stores. A connection further behind has
/// lost its connection anyway and misses the oldest.
pub const KEPT_SALVOS: u64 = 1024;

#[derive(Debug)]
pub struct Fleet {
    /// Counts the stores, so connections can tell cheaply that they are
    /// behind.
    generation: AtomicU64,
    state: Mutex<State>,
}

#[derive(Debug)]
struct State {
    broadsides: Broadsides,
    /// Salvos with the generation of the store they came with, oldest first.
    salvos: VecDeque<(u64, Arc<Broadside>)>,
}

impl Fleet {
    pub fn new(broadsides: Vec<Arc<Broadside>>) -> Fleet {
        Fleet {
            generation: AtomicU64::new(0),
            state: Mutex::new(State {
                broadsides: Arc::new(broadsides),
                salvos: VecDeque::new(),
            }),
        }
    }

    /// The current broadsides and their generation.
    pub fn load(&self) -> (u64, Broadsides) {
        let state = self.state();
        // Read under the lock, so the generation belongs to these broadsides.
        (
            self.generation.load(Ordering::Acquire),
            Arc::clone(&state.broadsides),
        )
    }

    /// Like [`load`](Fleet::load), and the salvos stored after generation
    /// `since`, oldest first.
    pub fn load_since(&self, since: u64) -> (u64, Broadsides, Vec<Arc<Broadside>>) {
        let state = self.state();
        let salvos = state
            .salvos
            .iter()
            .filter(|(generation, _)| *generation > since)
            .map(|(_, salvo)| Arc::clone(salvo))
            .collect();
        (
            self.generation.load(Ordering::Acquire),
            Arc::clone(&state.broadsides),
            salvos,
        )
    }

    /// The generation of the current broadsides; it changes with every
    /// [`store`](Fleet::store).
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// Replaces the broadsides, with a salvo to fire once.
    pub fn store(&self, broadsides: Vec<Arc<Broadside>>, salvo: Option<Arc<Broadside>>) {
        let mut state = self.state();
        state.broadsides = Arc::new(broadsides);
        let generation = self.generation.fetch_add(1, Ordering::Release) + 1;
        if let Some(salvo) = salvo {
            state.salvos.push_back((generation, salvo));
        }
        while state
            .salvos
            .front()
            .is_some_and(|(g, _)| *g + KEPT_SALVOS <= generation)
        {
            state.salvos.pop_front();
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // Plain values stay usable after a panic elsewhere.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn salvo() -> Option<Arc<Broadside>> {
        Some(Arc::new(Broadside::new()))
    }

    #[test]
    fn store_replaces_and_counts() {
        let fleet = Fleet::new(vec![Arc::new(Broadside::new())]);
        let (generation, first) = fleet.load();
        assert_eq!(first.len(), 1);
        assert_eq!(fleet.generation(), generation);
        fleet.store(vec![], None);
        assert_ne!(fleet.generation(), generation);
        let (later, second) = fleet.load();
        assert_eq!(later, fleet.generation());
        assert!(second.is_empty());
        // What was loaded before stays as it was.
        assert_eq!(first.len(), 1);
    }

    #[test]
    fn salvos_since_a_generation() {
        let fleet = Fleet::new(vec![]);
        let (start, _) = fleet.load();
        fleet.store(vec![], salvo());
        fleet.store(vec![], None);
        fleet.store(vec![], salvo());
        let (now, _, salvos) = fleet.load_since(start);
        assert_eq!(salvos.len(), 2);
        assert_eq!(fleet.load_since(start + 1).2.len(), 1);
        assert!(fleet.load_since(now).2.is_empty());
    }

    #[test]
    fn old_salvos_are_dropped() {
        let fleet = Fleet::new(vec![]);
        fleet.store(vec![], salvo());
        for _ in 1..KEPT_SALVOS {
            fleet.store(vec![], None);
        }
        assert_eq!(fleet.load_since(0).2.len(), 1);
        fleet.store(vec![], None);
        assert!(fleet.load_since(0).2.is_empty());
    }
}
