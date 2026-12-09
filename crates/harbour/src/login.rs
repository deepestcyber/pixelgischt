//! The captain's login (ADR 31): it asks for a challenge, signs it with the
//! key an admin registered for its installation, and gets a session, a
//! bearer token for its calls to harbour.
//!
//! A challenge carries the time it was made and a MAC with a key harbour
//! makes at start, so harbour keeps nothing for a challenge until it is
//! used: asking for many costs harbour no memory. A challenge counts for
//! [`CHALLENGE_LIFE`] and once. Sessions live in memory: when harbour starts
//! anew, or a session ends, the captain logs in again.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use aws_lc_rs::hmac;

use pixelgischt::login::PUBLIC_KEY;

use crate::installations::Id;

/// How long a challenge counts.
pub const CHALLENGE_LIFE: Duration = Duration::from_secs(60);

/// How long a session counts.
pub const SESSION_LIFE: Duration = Duration::from_secs(24 * 60 * 60);

/// Sessions at once, at most.
pub const MAX_SESSIONS: usize = 1024;

/// Sessions of one installation at once, at most: a new one ends the
/// oldest, so a captain started again and again takes no room from others.
pub const SESSIONS_EACH: usize = 8;

/// The bytes of a challenge: the milliseconds since harbour started (8),
/// random (24), the MAC of both (32).
pub const CHALLENGE: usize = 64;

const STAMPED: usize = 32;

/// A captain logged in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Session {
    pub installation: Id,
    /// The key it logged in with: when the installation's key changes, the
    /// session no longer counts.
    pub key: [u8; PUBLIC_KEY],
    until: Instant,
}

/// Challenges used and sessions open.
pub struct Login {
    started: Instant,
    mac: hmac::Key,
    /// Challenges used, until they would have run out anyway.
    used: HashMap<[u8; CHALLENGE], Instant>,
    /// By bearer token.
    sessions: HashMap<String, Session>,
}

impl Default for Login {
    fn default() -> Self {
        Login::new(Instant::now())
    }
}

impl Login {
    /// Challenges and sessions from `started` on, with a new MAC key.
    pub fn new(started: Instant) -> Login {
        Login {
            started,
            mac: hmac::Key::new(hmac::HMAC_SHA256, &rand::random::<[u8; 32]>()),
            used: HashMap::new(),
            sessions: HashMap::new(),
        }
    }

    /// A new challenge, made at `now`.
    pub fn challenge(&self, now: Instant) -> [u8; CHALLENGE] {
        let millis = now.saturating_duration_since(self.started).as_millis();
        let mut challenge = [0; CHALLENGE];
        challenge[..8].copy_from_slice(&u64::try_from(millis).unwrap_or(u64::MAX).to_be_bytes());
        challenge[8..STAMPED].copy_from_slice(&rand::random::<[u8; STAMPED - 8]>());
        let tag = hmac::sign(&self.mac, &challenge[..STAMPED]);
        challenge[STAMPED..].copy_from_slice(tag.as_ref());
        challenge
    }

    /// Whether `challenge` is one of harbour's, still counts at `now` and
    /// was not used.
    pub fn valid(&self, challenge: &[u8], now: Instant) -> bool {
        let Ok(challenge) = <[u8; CHALLENGE]>::try_from(challenge) else {
            return false;
        };
        if hmac::verify(&self.mac, &challenge[..STAMPED], &challenge[STAMPED..]).is_err() {
            return false;
        }
        let millis = u64::from_be_bytes(challenge[..8].try_into().expect("eight bytes"));
        let made = self.started + Duration::from_millis(millis);
        now.saturating_duration_since(made) < CHALLENGE_LIFE
            && made <= now
            && !self.used.contains_key(&challenge)
    }

    /// Uses `challenge`, once it was [`Login::valid`] and its signature
    /// checked, and opens a session for `installation` logged in with
    /// `key`: its bearer token. It ends the installation's oldest session
    /// when it has [`SESSIONS_EACH`]. `None` when the challenge was used in
    /// the meantime or there are [`MAX_SESSIONS`].
    pub fn open(
        &mut self,
        challenge: &[u8],
        installation: Id,
        key: [u8; PUBLIC_KEY],
        now: Instant,
    ) -> Option<String> {
        let challenge = <[u8; CHALLENGE]>::try_from(challenge).ok()?;
        if !self.valid(&challenge, now) {
            return None;
        }
        self.used
            .retain(|_, at| now.saturating_duration_since(*at) < CHALLENGE_LIFE);
        self.sessions.retain(|_, s| s.until > now);
        let own = self
            .sessions
            .iter()
            .filter(|(_, s)| s.installation == installation);
        if own.clone().count() >= SESSIONS_EACH
            && let Some(oldest) = own.min_by_key(|(_, s)| s.until).map(|(t, _)| t.clone())
        {
            self.sessions.remove(&oldest);
        }
        if self.sessions.len() >= MAX_SESSIONS {
            return None;
        }
        self.used.insert(challenge, now);
        let token = crate::random_token();
        let session = Session {
            installation,
            key,
            until: now + SESSION_LIFE,
        };
        self.sessions.insert(token.clone(), session);
        Some(token)
    }

    /// The session of bearer token `token`, if it still counts at `now`.
    pub fn session(&self, token: &str, now: Instant) -> Option<Session> {
        self.sessions.get(token).filter(|s| s.until > now).copied()
    }

    /// Ends every session of `installation`, after its key changed.
    pub fn end(&mut self, installation: Id) {
        self.sessions.retain(|_, s| s.installation != installation);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; PUBLIC_KEY] = [7; PUBLIC_KEY];

    #[test]
    fn a_challenge_counts_for_a_while_and_once() {
        let start = Instant::now();
        let mut login = Login::new(start);
        let challenge = login.challenge(start);
        assert!(login.valid(&challenge, start + Duration::from_secs(59)));
        assert!(!login.valid(&challenge, start + CHALLENGE_LIFE));
        let session = login.open(&challenge, 1, KEY, start).unwrap();
        assert_eq!(session.len(), 64);
        assert!(!login.valid(&challenge, start));
        assert_eq!(login.open(&challenge, 1, KEY, start), None);
        // Another challenge, another session.
        let again = login.challenge(start);
        assert_ne!(again, challenge);
        assert!(login.open(&again, 1, KEY, start).is_some());
    }

    #[test]
    fn only_harbours_own_challenges_count() {
        let start = Instant::now();
        let login = Login::new(start);
        let mut challenge = login.challenge(start);
        assert!(login.valid(&challenge, start));
        // Changed, or one of another harbour, or short: none.
        challenge[0] ^= 1;
        assert!(!login.valid(&challenge, start));
        let other = Login::new(start).challenge(start);
        assert!(!login.valid(&other, start));
        assert!(!login.valid(&other[..32], start));
        // From the future: none either.
        let later = login.challenge(start + Duration::from_secs(5));
        assert!(!login.valid(&later, start));
    }

    #[test]
    fn sessions_count_for_their_life_and_end_with_their_key() {
        let start = Instant::now();
        let mut login = Login::new(start);
        let hall = login.open(&login.challenge(start), 1, KEY, start).unwrap();
        let foyer = login.open(&login.challenge(start), 2, KEY, start).unwrap();
        let session = login.session(&hall, start).unwrap();
        assert_eq!((session.installation, session.key), (1, KEY));
        assert_eq!(login.session("made-up", start), None);
        assert_eq!(login.session(&hall, start + SESSION_LIFE), None);
        login.end(1);
        assert_eq!(login.session(&hall, start), None);
        assert!(login.session(&foyer, start).is_some());
    }

    #[test]
    fn there_are_only_so_many_sessions() {
        let start = Instant::now();
        let mut login = Login::new(start);
        let mut installation = 0;
        for n in 0..MAX_SESSIONS {
            if n % SESSIONS_EACH == 0 {
                installation += 1;
            }
            let challenge = login.challenge(start);
            assert!(login.open(&challenge, installation, KEY, start).is_some());
        }
        let challenge = login.challenge(start);
        assert_eq!(login.open(&challenge, installation + 1, KEY, start), None);
        // Once the old ones ran out, there is room again.
        let later = start + SESSION_LIFE;
        assert!(login.open(&login.challenge(later), 1, KEY, later).is_some());
    }

    #[test]
    fn an_installations_new_session_ends_its_oldest_beyond_so_many() {
        let start = Instant::now();
        let mut login = Login::new(start);
        let other = login.open(&login.challenge(start), 2, KEY, start).unwrap();
        let mut own = Vec::new();
        for n in 0..SESSIONS_EACH + 1 {
            let now = start + Duration::from_secs(n as u64);
            own.push(login.open(&login.challenge(now), 1, KEY, now).unwrap());
        }
        let now = start + Duration::from_secs(SESSIONS_EACH as u64);
        assert_eq!(login.session(&own[0], now), None);
        for session in &own[1..] {
            assert!(login.session(session, now).is_some());
        }
        assert!(login.session(&other, now).is_some());
    }
}
