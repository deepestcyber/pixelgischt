//! What gangway's threads share: what the captain said, and the players'
//! seats.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, MutexGuard};

use pixelgischt::controller::Controller;

/// The game's ticks a second until the captain says.
pub const RATE: u32 = 30;

/// Seats remembered, at most; past that, the oldest are forgotten.
pub const MAX_SEATS: usize = 10_000;

/// The shortest and longest seat token taken.
pub const SEAT: std::ops::RangeInclusive<usize> = 16..=64;

/// What the captain said: its displays, its tick rate, the controller of
/// the game running.
#[derive(Debug)]
pub struct Board {
    displays: Mutex<Vec<String>>,
    rate: AtomicU32,
    /// A counter of changes, and the controller.
    controller: Mutex<(u64, Controller)>,
}

impl Default for Board {
    fn default() -> Board {
        Board {
            displays: Mutex::default(),
            rate: AtomicU32::new(RATE),
            controller: Mutex::default(),
        }
    }
}

impl Board {
    pub fn new() -> Board {
        Board::default()
    }

    /// The captain's displays; none before it said.
    pub fn displays(&self) -> Vec<String> {
        lock(&self.displays).clone()
    }

    /// The game's ticks a second, at least 1.
    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed).max(1)
    }

    /// What the captain says when it welcomes gangway.
    pub fn welcome(&self, displays: Vec<String>, rate: u32) {
        *lock(&self.displays) = displays;
        self.rate.store(rate, Ordering::Relaxed);
    }

    /// Posts the controller of the game now running.
    pub fn post(&self, controller: Controller) {
        let mut posted = lock(&self.controller);
        if posted.1 != controller {
            posted.0 += 1;
            posted.1 = controller;
        }
    }

    /// The counter of changes to the controller.
    pub fn changes(&self) -> u64 {
        lock(&self.controller).0
    }

    /// The controller posted, with the counter of changes.
    pub fn controller(&self) -> (u64, Controller) {
        lock(&self.controller).clone()
    }
}

/// Players by the seat token their page keeps, so a phone that comes back
/// is the same player. Numbered as they come, from 1.
#[derive(Debug, Default)]
pub struct Seats {
    inner: Mutex<SeatsInner>,
}

#[derive(Debug, Default)]
struct SeatsInner {
    players: HashMap<String, u32>,
    /// The tokens, oldest first.
    order: VecDeque<String>,
    last: u32,
}

impl Seats {
    pub fn new() -> Seats {
        Seats::default()
    }

    /// The player of seat `token`: the one it had, or a new one. `None`
    /// for a token that is too short, too long or not letters and digits.
    pub fn take(&self, token: &str) -> Option<u32> {
        let fits = SEAT.contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric());
        if !fits {
            return None;
        }
        let mut seats = lock(&self.inner);
        if let Some(&player) = seats.players.get(token) {
            return Some(player);
        }
        if seats.order.len() >= MAX_SEATS
            && let Some(oldest) = seats.order.pop_front()
        {
            seats.players.remove(&oldest);
        }
        seats.last += 1;
        let player = seats.last;
        seats.players.insert(token.to_string(), player);
        seats.order.push_back(token.to_string());
        Some(player)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Plain values: still usable after a panic elsewhere.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seat_keeps_its_player() {
        let seats = Seats::new();
        let a = "a".repeat(16);
        let b = "B9".repeat(10);
        assert_eq!(seats.take(&a), Some(1));
        assert_eq!(seats.take(&b), Some(2));
        assert_eq!(seats.take(&a), Some(1));
        assert_eq!(seats.take("short"), None);
        assert_eq!(seats.take(&"a".repeat(65)), None);
        assert_eq!(seats.take(&format!("{a}-")), None);
    }

    #[test]
    fn the_oldest_seats_are_forgotten() {
        let seats = Seats::new();
        let token = |i: usize| format!("{i:016}");
        for i in 0..MAX_SEATS {
            seats.take(&token(i));
        }
        assert_eq!(seats.take(&token(0)), Some(1));
        // One more pushes the oldest out; it comes back as a new player.
        assert_eq!(seats.take(&token(MAX_SEATS)), Some(MAX_SEATS as u32 + 1));
        assert_eq!(seats.take(&token(0)), Some(MAX_SEATS as u32 + 2));
    }

    #[test]
    fn the_board_counts_changes() {
        let board = Board::new();
        assert_eq!(board.rate(), RATE);
        assert!(board.displays().is_empty());
        board.welcome(vec!["hall".into()], 0);
        assert_eq!(board.rate(), 1);
        assert_eq!(board.displays(), ["hall"]);
        assert_eq!(board.changes(), 0);
        board.post(Controller::default());
        assert_eq!(board.changes(), 0);
        let portrait = Controller {
            orientation: pixelgischt::controller::Orientation::Portrait,
            ..Controller::default()
        };
        board.post(portrait.clone());
        assert_eq!(board.controller(), (1, portrait));
    }
}
