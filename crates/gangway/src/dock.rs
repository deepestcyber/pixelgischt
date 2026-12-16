//! The link to harbour: fetch the phones' offers, post the answers back
//! (ADR 18). Only outgoing HTTP(S); harbour never calls the captain. The
//! dock logs in with the captain's key (ADR 31) and keeps the session.
//! Each answer to a request for offers carries the versions of the
//! installation's list of displays and of its games, which admins keep in
//! harbour (ADR 30, ADR 32); the dock fetches a list when it changes and
//! hands it to the captain.
//! The sailors' statistics go to harbour too (ADR 21).

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use pixelgischt::display::Listing;
use pixelgischt::games::Games;
use pixelgischt::login::{PUBLIC_KEY, check_harbour_url, hex, host_of, message, unhex, write_key};
use pixelgischt::stats::Stats;
use pixelgischt::telemetry::Telemetry;
use serde::{Deserialize, Serialize};
use ureq::http::Response;
use ureq::{Agent, Body};

use crate::board::{Board, Tickets};
use crate::link::Link;
use crate::{Deck, phone};

/// The longest a request to harbour may take: its long poll and some.
const TIMEOUT: Duration = Duration::from_secs(40);

/// Waits after a failed request.
const RETRY: Duration = Duration::from_secs(2);

/// How long [`report`] naps between looks at `stop`.
const NAP: Duration = Duration::from_millis(200);

/// The header with the version of the list of displays, as harbour sends
/// it.
const DISPLAYS_VERSION: &str = "Displays-Version";

/// The header with the version of the games, likewise.
const GAMES_VERSION: &str = "Games-Version";

/// The versions of the lists the captain has, or harbour has: of the
/// displays and of the games.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Versions {
    pub displays: Option<String>,
    pub games: Option<String>,
}

/// How often the sailors' statistics go to harbour, at most.
pub const STATS_INTERVAL: Duration = Duration::from_secs(5);

/// The most phones held at once; further offers get no answer.
pub const MAX_PHONES: usize = 64;

/// Counts the phones held.
#[derive(Debug, Default)]
pub struct Phones {
    held: AtomicUsize,
}

/// One phone held: counted until it is dropped, also when its thread ends
/// in a panic.
#[derive(Debug)]
pub struct Held {
    phones: Arc<Phones>,
}

impl Phones {
    pub fn new() -> Arc<Phones> {
        Arc::new(Phones::default())
    }

    /// Holds one more phone; `None` when there are [`MAX_PHONES`] already.
    pub fn hold(self: &Arc<Phones>) -> Option<Held> {
        self.held
            .try_update(Ordering::AcqRel, Ordering::Acquire, |n| {
                (n < MAX_PHONES).then_some(n + 1)
            })
            .ok()
            .map(|_| Held {
                phones: Arc::clone(self),
            })
    }

    /// The phones held.
    pub fn count(&self) -> usize {
        self.held.load(Ordering::Acquire)
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        self.phones.held.fetch_sub(1, Ordering::AcqRel);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DockError {
    #[error("harbour: {0}")]
    Http(#[from] ureq::Error),
    #[error("harbour answers {0}")]
    Status(u16),
    #[error("harbour's answer: {0}")]
    Json(#[from] serde_json::Error),
    #[error("harbour's URL {0:?} is not one")]
    Url(String),
    #[error("{0}")]
    Plain(String),
    #[error("harbour's challenge is not hex")]
    Challenge,
    #[error("harbour refuses the captain's key: register it with the installation")]
    Refused,
}

/// A phone's offer, as harbour hands it out, with the display it was
/// opened at.
#[derive(Debug, Deserialize)]
pub struct Offer {
    pub id: String,
    pub sdp: String,
    pub display: String,
}

#[derive(Serialize)]
struct Answer<'a> {
    sdp: &'a str,
}

/// The captain's key, as the dock logs in with it (ADR 31): its public key,
/// and signatures made with it.
pub trait Signer: Send + Sync {
    /// The public key, which an admin registered with the installation.
    fn public_key(&self) -> [u8; PUBLIC_KEY];
    /// The signature of `message`.
    fn sign(&self, message: &[u8]) -> Vec<u8>;
}

/// Harbour, as gangway talks to it. Clones share the session.
#[derive(Clone)]
pub struct Dock {
    agent: Agent,
    base: String,
    /// harbour's host, as the login signs it.
    host: String,
    signer: Arc<dyn Signer>,
    /// The session, once logged in.
    session: Arc<Mutex<Option<String>>>,
}

impl Dock {
    /// `base` is harbour's URL, such as `https://harbour.example.org`; the
    /// dock logs in with `signer` when it first needs to.
    pub fn new(base: &str, signer: Arc<dyn Signer>) -> Result<Dock, DockError> {
        let host = host_of(base).ok_or_else(|| DockError::Url(base.to_string()))?;
        check_harbour_url(base).map_err(DockError::Plain)?;
        Ok(Dock {
            agent: Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(TIMEOUT))
                .build()
                .into(),
            base: base.trim_end_matches('/').to_string(),
            host,
            signer,
            session: Arc::new(Mutex::new(None)),
        })
    }

    /// Logs in: asks for a challenge, signs it, and gets a session.
    pub fn log_in(&self) -> Result<String, DockError> {
        #[derive(Deserialize)]
        struct Challenge {
            challenge: String,
        }
        #[derive(Deserialize)]
        struct Session {
            session: String,
        }
        let mut response = self
            .agent
            .post(&format!("{}/api/challenge", self.base))
            .send("")?;
        if response.status() != 200 {
            return Err(DockError::Status(response.status().as_u16()));
        }
        let Challenge { challenge } = serde_json::from_str(&response.body_mut().read_to_string()?)?;
        let bytes = unhex(&challenge).ok_or(DockError::Challenge)?;
        let signature = self.signer.sign(&message(&self.host, &bytes));
        let body = serde_json::to_string(&serde_json::json!({
            "key": write_key(&self.signer.public_key()),
            "challenge": challenge,
            "signature": hex(&signature),
        }))?;
        let mut response = self
            .agent
            .post(&format!("{}/api/login", self.base))
            .header("Content-Type", "application/json")
            .send(&body)?;
        match response.status().as_u16() {
            200 => {
                let Session { session } =
                    serde_json::from_str(&response.body_mut().read_to_string()?)?;
                *self.lock() = Some(session.clone());
                Ok(session)
            }
            403 => Err(DockError::Refused),
            status => Err(DockError::Status(status)),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Option<String>> {
        // A plain value: still usable after a panic elsewhere.
        self.session.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Makes a request with `call`, given the `Authorization` header:
    /// logged in first if need be, and once more when harbour no longer
    /// takes the session.
    fn call(
        &self,
        call: impl Fn(&str) -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, DockError> {
        let known = self.lock().clone();
        let session = match known {
            Some(session) => session,
            None => self.log_in()?,
        };
        let response = call(&format!("Bearer {session}"))?;
        if response.status() != 403 {
            return Ok(response);
        }
        // Harbour started anew, or the session ran out: once more.
        *self.lock() = None;
        let session = self.log_in()?;
        Ok(call(&format!("Bearer {session}"))?)
    }

    /// Waits for the next offer; `None` when none came in harbour's time
    /// or the displays or games are no longer those of the versions
    /// `known`, the ones the captain has. With it the versions harbour
    /// said.
    pub fn next(&self, known: &Versions) -> Result<(Option<Offer>, Versions), DockError> {
        let url = format!("{}/api/dock", self.base);
        let mut response = self.call(|authorization| {
            let mut request = self.agent.get(&url);
            if let Some(known) = &known.displays {
                request = request.query("displays", known);
            }
            if let Some(known) = &known.games {
                request = request.query("games", known);
            }
            request.header("Authorization", authorization).call()
        })?;
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let version = Versions {
            displays: header(DISPLAYS_VERSION),
            games: header(GAMES_VERSION),
        };
        match response.status().as_u16() {
            200 => Ok((
                Some(serde_json::from_str(
                    &response.body_mut().read_to_string()?,
                )?),
                version,
            )),
            204 => Ok((None, version)),
            status => Err(DockError::Status(status)),
        }
    }

    /// The installation's displays, oldest first, with their version.
    pub fn displays(&self) -> Result<Listing, DockError> {
        let url = format!("{}/api/displays", self.base);
        let mut response = self.call(|authorization| {
            self.agent
                .get(&url)
                .header("Authorization", authorization)
                .call()
        })?;
        match response.status().as_u16() {
            200 => Ok(serde_json::from_str(
                &response.body_mut().read_to_string()?,
            )?),
            status => Err(DockError::Status(status)),
        }
    }

    /// The games the installation offers and its figurehead, with their
    /// version.
    pub fn games(&self) -> Result<Games, DockError> {
        let url = format!("{}/api/games", self.base);
        let mut response = self.call(|authorization| {
            self.agent
                .get(&url)
                .header("Authorization", authorization)
                .call()
        })?;
        match response.status().as_u16() {
            200 => Ok(serde_json::from_str(
                &response.body_mut().read_to_string()?,
            )?),
            status => Err(DockError::Status(status)),
        }
    }

    /// Posts `body`, JSON, to `path` with the session.
    fn post(&self, path: &str, body: &str) -> Result<Response<Body>, DockError> {
        let url = format!("{}{path}", self.base);
        self.call(|authorization| {
            self.agent
                .post(&url)
                .header("Authorization", authorization)
                .header("Content-Type", "application/json")
                .send(body)
        })
    }

    /// Posts the answer to offer `id`; false when its phone no longer waits.
    pub fn answer(&self, id: &str, sdp: &str) -> Result<bool, DockError> {
        let body = serde_json::to_string(&Answer { sdp })?;
        let response = self.post(&format!("/api/answer/{id}"), &body)?;
        match response.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(DockError::Status(status)),
        }
    }

    /// Has harbour redeem an operator ticket a phone sent (ADR 28): the
    /// admin whose it is, or none when it does not count for this
    /// installation, or no longer.
    pub fn operator(&self, ticket: &str) -> Result<Option<String>, DockError> {
        #[derive(Deserialize)]
        struct Redeemed {
            admin: String,
        }
        let body = serde_json::to_string(&serde_json::json!({ "ticket": ticket }))?;
        let mut response = self.post("/api/operator", &body)?;
        match response.status().as_u16() {
            200 => {
                let redeemed: Redeemed =
                    serde_json::from_str(&response.body_mut().read_to_string()?)?;
                Ok(Some(redeemed.admin))
            }
            404 => Ok(None),
            status => Err(DockError::Status(status)),
        }
    }

    /// Tells harbour where sailors reach the captain, `HOST:PORT` (ADR 29).
    pub fn announce(&self, address: &str) -> Result<(), DockError> {
        let body = serde_json::to_string(&serde_json::json!({ "address": address }))?;
        let response = self.post("/api/crew", &body)?;
        match response.status().as_u16() {
            200 => Ok(()),
            status => Err(DockError::Status(status)),
        }
    }

    /// Posts the sailors' statistics; false when harbour takes none, as an
    /// older one.
    pub fn stats(&self, stats: &Stats) -> Result<bool, DockError> {
        let body = serde_json::to_string(stats)?;
        let response = self.post("/api/stats", &body)?;
        match response.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(DockError::Status(status)),
        }
    }

    /// Posts the latest of what the captain measured (ADR 34); false when
    /// harbour takes none, as an older one.
    pub fn telemetry(&self, telemetry: &Telemetry) -> Result<bool, DockError> {
        let body = serde_json::to_string(telemetry)?;
        let response = self.post("/api/telemetry", &body)?;
        match response.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(DockError::Status(status)),
        }
    }
}

/// What was last posted of one kind, and whether harbour refused it.
#[derive(Default)]
struct Posting {
    sent: u64,
    refused: bool,
}

impl Posting {
    /// Posts version `n` with `post` unless it went out already; `what`
    /// says what it is when posting fails or harbour takes none.
    fn post(&mut self, n: u64, what: &str, post: impl FnOnce() -> Result<bool, DockError>) {
        if n == self.sent {
            return;
        }
        match post() {
            Ok(true) => {
                self.sent = n;
                self.refused = false;
            }
            Ok(false) => {
                // Once is enough to say.
                if !self.refused {
                    eprintln!("gangway: harbour takes no {what}");
                }
                self.refused = true;
                self.sent = n;
            }
            Err(e) => eprintln!("gangway: posting the {what}: {e}"),
        }
    }
}

/// Posts the sailors' statistics and the captain's telemetry on `board`
/// to harbour each time they came, at most every `interval`, until `stop`
/// is set.
pub fn report(dock: &Dock, board: &Board, interval: Duration, stop: &AtomicBool) {
    let (mut stats, mut telemetry) = (Posting::default(), Posting::default());
    while !stop.load(Ordering::Relaxed) {
        if let (n, Some(latest)) = board.latest_stats() {
            stats.post(n, "statistics", || dock.stats(&latest));
        }
        if let (n, Some(latest)) = board.latest_telemetry() {
            telemetry.post(n, "telemetry", || dock.telemetry(&latest));
        }
        // Short naps, so stopping does not wait a whole interval.
        let next = std::time::Instant::now() + interval;
        while std::time::Instant::now() < next && !stop.load(Ordering::Relaxed) {
            thread::sleep(NAP.min(interval));
        }
    }
}

/// Fetches offers for the installation's displays until `stop` is set,
/// and serves each phone in a thread of its own, on a socket at the address
/// `ip` gives, at most [`MAX_PHONES`] at once; while it gives none, offers
/// go unanswered. A phone becomes a player by its ticket,
/// when it says hello, and hands what it does to `deck`. The list of
/// displays goes to `listed`, the games to `offered`, each first and
/// whenever harbour says it changed.
pub fn run(
    dock: &Dock,
    ip: &dyn Fn() -> Option<IpAddr>,
    board: &Arc<Board>,
    deck: &Deck,
    listed: &dyn Fn(Listing),
    offered: &dyn Fn(Games),
    stop: &Arc<AtomicBool>,
) {
    let tickets = Arc::new(Tickets::new());
    let phones = Phones::new();
    let mut full = false;
    // The versions of the lists the captain has.
    let mut known = Versions::default();
    // Each asked again before or after the next request for offers when
    // fetching it failed.
    let fetch_displays = |known: &mut Versions| match dock.displays() {
        Ok(listing) => {
            known.displays = Some(listing.version.clone());
            listed(listing);
        }
        Err(e) => eprintln!("gangway: fetching the displays: {e}"),
    };
    let fetch_games = |known: &mut Versions| match dock.games() {
        Ok(games) => {
            known.games = Some(games.version.clone());
            offered(games);
        }
        Err(e) => eprintln!("gangway: fetching the games: {e}"),
    };
    while !stop.load(Ordering::Relaxed) {
        if known.displays.is_none() {
            fetch_displays(&mut known);
        }
        if known.games.is_none() {
            fetch_games(&mut known);
        }
        let (offer, version) = match dock.next(&known) {
            Ok(next) => next,
            Err(e) => {
                eprintln!("gangway: {e}");
                thread::sleep(RETRY);
                continue;
            }
        };
        if version.displays.is_some() && version.displays != known.displays {
            fetch_displays(&mut known);
        }
        if version.games.is_some() && version.games != known.games {
            fetch_games(&mut known);
        }
        let Some(offer) = offer else {
            continue;
        };
        let Some(held) = phones.hold() else {
            // Once is enough to say, until there is room again.
            if !full {
                eprintln!("gangway: {MAX_PHONES} phones already; more get no answer");
            }
            full = true;
            continue;
        };
        full = false;
        let Some(ip) = ip() else {
            eprintln!("gangway: offer {}: no address for phones yet", offer.id);
            continue;
        };
        let (link, answer) = match Link::answer(ip, &offer.sdp) {
            Ok(answered) => answered,
            Err(e) => {
                eprintln!("gangway: offer {}: {e}", offer.id);
                continue;
            }
        };
        match dock.answer(&offer.id, &answer) {
            Ok(true) => {}
            Ok(false) => {
                eprintln!("gangway: offer {}: the phone gave up", offer.id);
                continue;
            }
            Err(e) => {
                eprintln!("gangway: answering offer {}: {e}", offer.id);
                continue;
            }
        }
        let display = offer.display;
        let at = link.local();
        println!("gangway: a phone at display {display}, served at {at}");
        let (board, tickets, deck, stop, dock) = (
            Arc::clone(board),
            Arc::clone(&tickets),
            Arc::clone(deck),
            Arc::clone(stop),
            dock.clone(),
        );
        let operator = move |ticket: &str| match dock.operator(ticket) {
            Ok(admin) => admin,
            Err(e) => {
                eprintln!("gangway: redeeming an operator ticket: {e}");
                None
            }
        };
        let spawned = thread::Builder::new()
            .name(format!("phone-{at}"))
            .spawn(move || {
                // Counted while the thread lives, however it ends.
                let _held = held;
                match phone::serve(link, &display, &board, &tickets, &deck, &operator, &stop) {
                    Ok(()) => println!("gangway: the phone served at {at} is gone"),
                    Err(e) => eprintln!("gangway: the phone served at {at}: {e}"),
                }
            });
        if let Err(e) = spawned {
            eprintln!("gangway: starting a player thread: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn holds_at_most_the_most_phones() {
        let phones = Phones::new();
        let held: Vec<Held> = (0..MAX_PHONES).map(|_| phones.hold().unwrap()).collect();
        assert_eq!(phones.count(), MAX_PHONES);
        assert!(phones.hold().is_none());
        drop(held);
        assert_eq!(phones.count(), 0);
        assert!(phones.hold().is_some());
    }

    #[test]
    fn a_phone_whose_thread_panics_is_let_go() {
        let phones = Phones::new();
        let held = phones.hold().unwrap();
        let ended = thread::spawn(move || {
            let _held = held;
            panic!("a fault in one phone's thread");
        })
        .join();
        assert!(ended.is_err());
        assert_eq!(phones.count(), 0);
    }
}
