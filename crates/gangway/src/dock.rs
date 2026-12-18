//! The link to harbour: fetch the phones' offers, post the answers back
//! (ADR 18). Only outgoing HTTP(S); harbour never calls the captain. The
//! dock logs in with the captain's key (ADR 31) and keeps the session.
//! Each answer to a request for offers carries the versions of the
//! installation's list of displays and of its games, which admins keep in
//! harbour (ADR 30, ADR 32); the dock fetches a list when it changes and
//! hands it to the captain.
//! The sailors' statistics go to harbour too (ADR 21).
//!
//! A captain in dev mode has no installation: its dock opens a dev route
//! instead (ADR 42), fetches the offers of the route's phones and answers
//! them with the route's secret, and opens another route when harbour no
//! longer has it. It fetches no lists and posts nothing else.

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
#[derive(Debug, PartialEq, Eq, Deserialize)]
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

/// Harbour, as gangway talks to it. Clones share the session, or the
/// route.
#[derive(Clone)]
pub struct Dock {
    agent: Agent,
    base: String,
    access: Access,
}

/// How the dock is let in: as an installation's captain, or by a dev
/// route.
#[derive(Clone)]
enum Access {
    Key {
        /// harbour's host, as the login signs it.
        host: String,
        signer: Arc<dyn Signer>,
        /// The session, once logged in.
        session: Arc<Mutex<Option<String>>>,
    },
    Route {
        /// The display the route's phones play at, the captain's.
        display: String,
        /// The route, once opened.
        route: Arc<Mutex<Option<Route>>>,
        /// Told the page's URL of each route opened.
        opened: Arc<dyn Fn(&str) + Send + Sync>,
    },
}

/// A dev route, as harbour opened it (ADR 42).
#[derive(Clone, Debug, Deserialize)]
struct Route {
    token: String,
    secret: String,
}

impl Dock {
    /// `base` is harbour's URL, such as `https://harbour.example.org`; the
    /// dock logs in with `signer` when it first needs to.
    pub fn new(base: &str, signer: Arc<dyn Signer>) -> Result<Dock, DockError> {
        let host = host_of(base).ok_or_else(|| DockError::Url(base.to_string()))?;
        Dock::with(
            base,
            Access::Key {
                host,
                signer,
                session: Arc::new(Mutex::new(None)),
            },
        )
    }

    /// The dock of a captain in dev mode (ADR 42): it opens a dev route on
    /// harbour at `base` when it first needs one, and another when harbour
    /// no longer has it, and tells `opened` the URL of the page of each.
    /// Its phones play at the captain's `display`.
    pub fn dev(
        base: &str,
        display: &str,
        opened: impl Fn(&str) + Send + Sync + 'static,
    ) -> Result<Dock, DockError> {
        host_of(base).ok_or_else(|| DockError::Url(base.to_string()))?;
        Dock::with(
            base,
            Access::Route {
                display: display.to_string(),
                route: Arc::new(Mutex::new(None)),
                opened: Arc::new(opened),
            },
        )
    }

    fn with(base: &str, access: Access) -> Result<Dock, DockError> {
        check_harbour_url(base).map_err(DockError::Plain)?;
        Ok(Dock {
            agent: Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(TIMEOUT))
                .build()
                .into(),
            base: base.trim_end_matches('/').to_string(),
            access,
        })
    }

    /// Whether this is the dock of a captain in dev mode.
    pub fn dev_mode(&self) -> bool {
        matches!(self.access, Access::Route { .. })
    }

    /// Opens a dev route: the URL of its page, for the phones. Only in dev
    /// mode.
    pub fn open_route(&self) -> Result<String, DockError> {
        let Access::Route { route, opened, .. } = &self.access else {
            return Err(DockError::Plain("not in dev mode".into()));
        };
        let mut response = self
            .agent
            .post(&format!("{}/api/dev", self.base))
            .send("")?;
        let opening: Route = match response.status().as_u16() {
            200 => serde_json::from_str(&response.body_mut().read_to_string()?)?,
            403 => {
                return Err(DockError::Plain(
                    "harbour allows no dev routes; an admin allows them in its office".into(),
                ));
            }
            429 => {
                return Err(DockError::Plain(
                    "harbour has too many dev routes open, from here or in all".into(),
                ));
            }
            status => return Err(DockError::Status(status)),
        };
        let url = format!("{}/dev/{}", self.base, opening.token);
        *lock(route) = Some(opening);
        opened(&url);
        Ok(url)
    }

    /// The dev route, opened first if need be, with its display.
    fn route(&self) -> Result<(Route, String), DockError> {
        let Access::Route { route, display, .. } = &self.access else {
            return Err(DockError::Plain("not in dev mode".into()));
        };
        if let Some(open) = lock(route).clone() {
            return Ok((open, display.clone()));
        }
        self.open_route()?;
        let open = lock(route)
            .clone()
            .ok_or_else(|| DockError::Plain("the dev route closed at once".into()))?;
        Ok((open, display.clone()))
    }

    /// Forgets the dev route, which harbour no longer has.
    fn lose_route(&self) {
        if let Access::Route { route, .. } = &self.access {
            *lock(route) = None;
        }
    }

    /// Closes the dev route, if one is open, as the captain ends.
    pub fn close_route(&self) -> Result<(), DockError> {
        let Access::Route { route, .. } = &self.access else {
            return Ok(());
        };
        let Some(open) = lock(route).take() else {
            return Ok(());
        };
        self.agent
            .delete(&format!("{}/api/dev/{}", self.base, open.token))
            .header("Authorization", &format!("Bearer {}", open.secret))
            .call()?;
        Ok(())
    }

    /// Logs in: asks for a challenge, signs it, and gets a session.
    pub fn log_in(&self) -> Result<String, DockError> {
        let Access::Key {
            host,
            signer,
            session,
        } = &self.access
        else {
            return Err(DockError::Plain("a dev route needs no login".into()));
        };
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
        let signature = signer.sign(&message(host, &bytes));
        let body = serde_json::to_string(&serde_json::json!({
            "key": write_key(&signer.public_key()),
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
                let Session { session: new } =
                    serde_json::from_str(&response.body_mut().read_to_string()?)?;
                *lock(session) = Some(new.clone());
                Ok(new)
            }
            403 => Err(DockError::Refused),
            status => Err(DockError::Status(status)),
        }
    }

    /// Makes a request with `call`, given the `Authorization` header:
    /// logged in first if need be, and once more when harbour no longer
    /// takes the session.
    fn call(
        &self,
        call: impl Fn(&str) -> Result<Response<Body>, ureq::Error>,
    ) -> Result<Response<Body>, DockError> {
        let Access::Key { session, .. } = &self.access else {
            return Err(DockError::Plain("a dev route has no session".into()));
        };
        let known = lock(session).clone();
        let session_now = match known {
            Some(session) => session,
            None => self.log_in()?,
        };
        let response = call(&format!("Bearer {session_now}"))?;
        if response.status() != 403 {
            return Ok(response);
        }
        // Harbour started anew, or the session ran out: once more.
        *lock(session) = None;
        let session = self.log_in()?;
        Ok(call(&format!("Bearer {session}"))?)
    }

    /// Waits for the next offer; `None` when none came in harbour's time
    /// or the displays or games are no longer those of the versions
    /// `known`, the ones the captain has. With it the versions harbour
    /// said.
    pub fn next(&self, known: &Versions) -> Result<(Option<Offer>, Versions), DockError> {
        if self.dev_mode() {
            return Ok((self.next_at_route()?, Versions::default()));
        }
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

    /// Waits for the next offer at the dev route; `None` when none came in
    /// harbour's time. The offer is at the captain's display.
    fn next_at_route(&self) -> Result<Option<Offer>, DockError> {
        let (route, display) = self.route()?;
        let mut response = self
            .agent
            .get(&format!("{}/api/dev/{}/dock", self.base, route.token))
            .header("Authorization", &format!("Bearer {}", route.secret))
            .call()?;
        match response.status().as_u16() {
            200 => {
                let offer: Offer = serde_json::from_str(&response.body_mut().read_to_string()?)?;
                Ok(Some(Offer { display, ..offer }))
            }
            204 => Ok(None),
            404 => {
                self.lose_route();
                Err(DockError::Plain(
                    "harbour no longer has the dev route; opening another".into(),
                ))
            }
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
        let response = if self.dev_mode() {
            let (route, _) = self.route()?;
            self.agent
                .post(&format!(
                    "{}/api/dev/{}/answer/{id}",
                    self.base, route.token
                ))
                .header("Authorization", &format!("Bearer {}", route.secret))
                .header("Content-Type", "application/json")
                .send(&body)?
        } else {
            self.post(&format!("/api/answer/{id}"), &body)?
        };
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
        // A dev route has no installation to be an operator of.
        if self.dev_mode() {
            return Ok(None);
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
        // Sailors of a captain in dev mode run on its machine.
        if self.dev_mode() {
            return Ok(());
        }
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
        if self.dev_mode() {
            return Ok(false);
        }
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
        if self.dev_mode() {
            return Ok(false);
        }
        let body = serde_json::to_string(telemetry)?;
        let response = self.post("/api/telemetry", &body)?;
        match response.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(DockError::Status(status)),
        }
    }
}

/// The value behind `mutex`: a plain value, still usable after a panic
/// elsewhere.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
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
/// `ip` gives, at most [`MAX_PHONES`] at once, counted on `board`; while it gives none, offers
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
    let phones = Arc::clone(board.phones());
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
    // A captain in dev mode has its displays and games of its own.
    let lists = !dock.dev_mode();
    while !stop.load(Ordering::Relaxed) {
        if lists && known.displays.is_none() {
            fetch_displays(&mut known);
        }
        if lists && known.games.is_none() {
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
