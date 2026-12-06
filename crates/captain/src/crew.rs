//! The crew as the captain sees it: every sailor gets every batch, and a
//! sailor that logs in late gets the state so far first. Spreading sprites
//! over the sailors comes with plan 0003, part 7; until then every sailor
//! draws everything.

use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use pixelgischt::protocol::Order;

use crate::chart::Chart;

/// A batch for the sailors, ended by its `Tick`.
pub type Batch = Arc<Vec<Order>>;

#[derive(Debug)]
pub struct Crew {
    /// The captain's clock starts here.
    clock: Instant,
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    chart: Chart,
    /// The last tick sent.
    n: u64,
    sailors: Vec<Sender<Batch>>,
}

impl Crew {
    pub fn new(clock: Instant) -> Crew {
        Crew {
            clock,
            inner: Mutex::default(),
        }
    }

    /// Microseconds on the captain's clock.
    pub fn now(&self) -> u64 {
        u64::try_from(self.clock.elapsed().as_micros()).unwrap_or(u64::MAX)
    }

    pub fn clock(&self) -> Instant {
        self.clock
    }

    /// A sailor joins: the batches from now on, and one that brings it to
    /// the state so far.
    pub fn join(&self) -> (Receiver<Batch>, Batch) {
        let mut inner = self.lock();
        let (send, receive) = mpsc::channel();
        inner.sailors.push(send);
        let now = self.now();
        inner.chart.prune(now);
        let mut orders = inner.chart.replay();
        orders.push(Order::Tick { n: inner.n, t: now });
        (receive, Arc::new(orders))
    }

    /// Sends `orders` as tick `n` to every sailor.
    pub fn order(&self, n: u64, mut orders: Vec<Order>) {
        let mut inner = self.lock();
        for order in &orders {
            inner.chart.apply(order);
        }
        let now = self.now();
        inner.chart.prune(now);
        inner.n = n;
        orders.push(Order::Tick { n, t: now });
        let batch = Arc::new(orders);
        // A sailor gone has dropped its end.
        inner
            .sailors
            .retain(|sailor| sailor.send(Arc::clone(&batch)).is_ok());
    }

    /// Sailors joined and not yet gone, as far as is known.
    pub fn sailors(&self) -> usize {
        self.lock().sailors.len()
    }

    /// Sprites the game has now.
    pub fn sprites(&self) -> usize {
        self.lock().chart.len()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // A panic elsewhere leaves the state as it was: still usable.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sailor_gets_every_batch_and_late_ones_the_state() {
        let crew = Crew::new(Instant::now());
        let (early, first) = crew.join();
        assert!(matches!(first[..], [Order::Tick { n: 0, .. }]));
        let place = Order::Place {
            sprite: 1,
            image: 1,
            frame: 0,
            layer: 0,
            x: 0,
            y: 0,
            vx: 0.0,
            vy: 0.0,
            t: 0,
        };
        crew.order(4, vec![place.clone()]);
        let batch = early.recv().unwrap();
        assert_eq!(batch[0], place);
        assert!(matches!(batch[1], Order::Tick { n: 4, .. }));
        let (late, state) = crew.join();
        assert_eq!(state[0], place);
        assert!(matches!(state[1], Order::Tick { n: 4, .. }));
        crew.order(5, vec![Order::Remove { sprite: 1 }]);
        assert_eq!(early.recv().unwrap()[0], Order::Remove { sprite: 1 });
        assert_eq!(late.recv().unwrap()[0], Order::Remove { sprite: 1 });
        assert_eq!(crew.sprites(), 0);
        // A sailor gone is dropped with the next batch.
        drop(early);
        assert_eq!(crew.sailors(), 2);
        crew.order(6, vec![]);
        assert_eq!(crew.sailors(), 1);
    }
}
