//! Operator tickets (ADR 28): an admin's page gets one from harbour for the
//! installation of its display and sends it to gangway over the data
//! channel; gangway has harbour redeem it before the captain ends the game.
//! A ticket counts once, for its installation, for a minute. Only memory
//! keeps them: a restart of harbour ends them all, which costs nothing.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::installations::Id;

/// How long a ticket counts.
pub const LIFE: Duration = Duration::from_secs(60);

/// Tickets kept at most; more are refused until some are redeemed or
/// expire.
pub const MOST: usize = 1024;

struct Ticket {
    installation: Id,
    admin: String,
    issued: Instant,
}

/// The tickets given out and not yet redeemed.
#[derive(Default)]
pub struct Tickets {
    open: HashMap<String, Ticket>,
}

impl Tickets {
    /// A new ticket of `admin` for `installation`; none while [`MOST`]
    /// count.
    pub fn issue(&mut self, installation: Id, admin: &str, now: Instant) -> Option<String> {
        if self.open.len() >= MOST {
            self.open.retain(|_, t| now.duration_since(t.issued) < LIFE);
            if self.open.len() >= MOST {
                return None;
            }
        }
        let ticket = crate::installations::token();
        self.open.insert(
            ticket.clone(),
            Ticket {
                installation,
                admin: admin.to_string(),
                issued: now,
            },
        );
        Some(ticket)
    }

    /// The admin whose `ticket` this is, if it counts for `installation`
    /// now. Either way it is used up.
    pub fn redeem(&mut self, ticket: &str, installation: Id, now: Instant) -> Option<String> {
        let found = self.open.remove(ticket)?;
        (found.installation == installation && now.duration_since(found.issued) < LIFE)
            .then_some(found.admin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_counts_once_for_its_installation_within_its_life() {
        let mut tickets = Tickets::default();
        let now = Instant::now();
        let ticket = tickets.issue(1, "anna", now).unwrap();
        assert_eq!(ticket.len(), 64);
        assert_eq!(tickets.redeem(&ticket, 1, now).as_deref(), Some("anna"));
        assert_eq!(tickets.redeem(&ticket, 1, now), None);
        // Another installation's: used up all the same.
        let other = tickets.issue(2, "anna", now).unwrap();
        assert_eq!(tickets.redeem(&other, 1, now), None);
        assert_eq!(tickets.redeem(&other, 2, now), None);
        // Too late.
        let old = tickets.issue(1, "anna", now).unwrap();
        assert_eq!(tickets.redeem(&old, 1, now + LIFE), None);
        assert_eq!(tickets.redeem("made-up", 1, now), None);
    }

    #[test]
    fn only_so_many_are_open_at_once() {
        let mut tickets = Tickets::default();
        let now = Instant::now();
        for _ in 0..MOST {
            tickets.issue(1, "anna", now).unwrap();
        }
        assert!(tickets.issue(1, "anna", now).is_none());
        // Expired ones make room.
        assert!(tickets.issue(1, "anna", now + LIFE).is_some());
    }
}
