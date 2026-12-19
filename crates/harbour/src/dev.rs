//! Dev routes (ADR 42): a captain in dev mode, on a game author's own
//! machine, opens a route at `/dev/TOKEN`, which serves the phones' page
//! and passes offers and answers between phones and that captain, as a
//! display does for an installation. A route is no installation, display
//! or game: harbour keeps it in memory only. It is gone once its captain
//! has not asked for offers for [`Timing::dev_idle`](crate::Timing::dev_idle), when
//! the captain closes it, when an admin forbids dev routes, or when
//! harbour restarts.
//!
//! Anyone may open a route while an admin allows them, in the office, for
//! the whole harbour; the limits keep harbour from being an open relay:
//! routes per address and in all, offers waiting per route, and the
//! offers per address and the sizes that hold for displays too. The
//! captain proves itself with the secret it got when it opened the
//! route; the phones know only the token.

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::http::header::AUTHORIZATION;
use axum::routing::{get, post};
use rusqlite::OptionalExtension;
use serde::Serialize;

use crate::db::Database;
use crate::http::{self, Client, Reply, read_json};
use crate::{Harbour, Limits, OFFER_WINDOW, Offer, PAGE, Sdp, random_token, wait};

/// The name of the option that allows dev routes, in the database.
const ALLOWED: &str = "dev_routes";

/// One route: the captain's secret, where it was opened from, when its
/// captain asked last, and the offers it has not fetched yet.
struct Route {
    secret: String,
    from: IpAddr,
    seen: Instant,
    pending: VecDeque<Offer>,
    /// When the phones offered, within [`OFFER_WINDOW`].
    offered: VecDeque<Instant>,
    /// Counts the captain's requests for offers: only the newest may take
    /// one, as for installations.
    docks: u64,
}

/// The dev routes harbour holds, and whether they are allowed.
#[derive(Default)]
pub(crate) struct Routes {
    allowed: bool,
    routes: HashMap<String, Route>,
    /// Offers whose phone still waits for the answer, with their route.
    waiting: HashMap<String, String>,
    /// Answers the phones have not picked up yet.
    answers: HashMap<String, String>,
}

impl Routes {
    /// The routes, allowed or not as the database says.
    pub(crate) fn new(allowed: bool) -> Routes {
        Routes {
            allowed,
            ..Routes::default()
        }
    }

    /// Forgets the routes whose captain has not asked for longer than
    /// `idle` at `now`.
    fn prune(&mut self, now: Instant, idle: Duration) {
        self.routes
            .retain(|_, route| now.saturating_duration_since(route.seen) < idle);
        let routes = &self.routes;
        self.waiting.retain(|_, token| routes.contains_key(token));
    }

    /// Opens a route from `from` at `now`: its token and secret, or the
    /// status and reason it is refused with.
    fn open(
        &mut self,
        from: IpAddr,
        limits: Limits,
        now: Instant,
    ) -> Result<(String, String), (u16, &'static str)> {
        if !self.allowed {
            return Err((403, "dev routes are not allowed on this harbour"));
        }
        if self.routes.len() >= limits.dev_routes {
            return Err((429, "too many dev routes"));
        }
        if self.routes.values().filter(|r| r.from == from).count() >= limits.dev_per_address {
            return Err((429, "too many dev routes from this address"));
        }
        let token = loop {
            let token = format!("{:016x}", rand::random::<u64>());
            if !self.routes.contains_key(&token) {
                break token;
            }
        };
        let secret = random_token();
        self.routes.insert(
            token.clone(),
            Route {
                secret: secret.clone(),
                from,
                seen: now,
                pending: VecDeque::new(),
                offered: VecDeque::new(),
                docks: 0,
            },
        );
        Ok((token, secret))
    }

    /// The route `token`, if its captain proves itself with `secret`.
    fn proven(&mut self, token: &str, secret: &str) -> Option<&mut Route> {
        self.routes.get_mut(token).filter(|route| {
            aws_lc_rs::constant_time::verify_slices_are_equal(
                route.secret.as_bytes(),
                secret.as_bytes(),
            )
            .is_ok()
        })
    }

    /// Closes route `token`; its phones' offers go with it.
    fn close(&mut self, token: &str) {
        self.routes.remove(token);
        self.waiting.retain(|_, t| t != token);
    }

    /// Allows or forbids dev routes; forbidding closes those open.
    fn allow(&mut self, allowed: bool) {
        self.allowed = allowed;
        if !allowed {
            self.routes.clear();
            self.waiting.clear();
            self.answers.clear();
        }
    }

    /// Counts an offer to route `token` at `now`: false when the route had
    /// `limit` in the last [`OFFER_WINDOW`] already, or is not open.
    fn count_offer(&mut self, token: &str, limit: usize, now: Instant) -> bool {
        let Some(route) = self.routes.get_mut(token) else {
            return false;
        };
        let offered = &mut route.offered;
        while offered
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= OFFER_WINDOW)
        {
            offered.pop_front();
        }
        if offered.len() >= limit {
            return false;
        }
        offered.push_back(now);
        true
    }

    /// How many routes are open.
    pub(crate) fn open_count(&self) -> usize {
        self.routes.len()
    }

    /// How many offers wait for their route's captain to fetch them.
    pub(crate) fn pending_count(&self) -> usize {
        self.routes.values().map(|r| r.pending.len()).sum()
    }
}

/// Whether the database allows dev routes; not until an admin did.
pub fn allowed(db: &Database) -> rusqlite::Result<bool> {
    Ok(db
        .lock()
        .query_row(
            "SELECT value FROM options WHERE name = ?1",
            [ALLOWED],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// Allows dev routes in the database, or forbids them.
pub fn set_allowed(db: &Database, allowed: bool) -> rusqlite::Result<()> {
    db.lock().execute(
        "INSERT INTO options (name, value) VALUES (?1, ?2)
         ON CONFLICT (name) DO UPDATE SET value = excluded.value",
        rusqlite::params![ALLOWED, allowed],
    )?;
    Ok(())
}

impl Harbour {
    /// Allows dev routes, or forbids them and closes those open, as an
    /// admin does in the office.
    pub fn allow_dev_routes(&self, allowed: bool) -> rusqlite::Result<()> {
        set_allowed(&self.db, allowed)?;
        self.lock().dev.allow(allowed);
        self.changed.notify_waiters();
        Ok(())
    }

    /// Whether dev routes are allowed, and how many are open.
    pub fn dev_routes(&self) -> (bool, usize) {
        let state = self.lock();
        (state.dev.allowed, state.dev.open_count())
    }

    /// Whether route `token` is open at `now`, after forgetting those gone
    /// idle.
    fn dev_open(&self, token: &str, now: Instant) -> bool {
        let idle = self.settings.timing.dev_idle;
        let mut state = self.lock();
        state.dev.prune(now, idle);
        state.dev.routes.contains_key(token)
    }
}

/// The routes of dev routes.
pub(crate) fn routes() -> Router<Arc<Harbour>> {
    Router::new()
        .route("/dev/{token}", get(page))
        .route("/api/dev", post(open))
        .route("/api/dev/{token}", get(info).delete(close))
        .route("/api/dev/{token}/offer", post(offer))
        .route("/api/dev/{token}/dock", get(dock))
        .route("/api/dev/{token}/answer/{id}", post(answer))
}

/// What a captain gets for a route it opened.
#[derive(Serialize)]
struct Opened {
    /// For the phones: the route is at `/dev/TOKEN`.
    token: String,
    /// For the captain's requests, as `Authorization: Bearer SECRET`.
    secret: String,
    /// Seconds without a request for offers after which the route is gone.
    idle: u64,
}

/// A captain opens a route.
async fn open(State(harbour): State<Arc<Harbour>>, Client(from): Client) -> Reply {
    let Some(from) = from else {
        return Reply::error(400, "no client address");
    };
    let (limits, idle) = (harbour.settings.limits, harbour.settings.timing.dev_idle);
    let now = Instant::now();
    let opened = {
        let mut state = harbour.lock();
        state.dev.prune(now, idle);
        state.dev.open(from, limits, now)
    };
    match opened {
        Ok((token, secret)) => Reply::json(
            200,
            &Opened {
                token,
                secret,
                idle: idle.as_secs(),
            },
        ),
        Err((status, reason)) => Reply::error(status, reason),
    }
}

/// The phones' page, at a route that is open.
async fn page(State(harbour): State<Arc<Harbour>>, Path(token): Path<String>) -> Reply {
    if !harbour.dev_open(&token, Instant::now()) {
        return http::not_found().await;
    }
    Reply::html(PAGE.to_string())
}

/// What the phones' page shows of a route, in the shape of a display's.
async fn info(State(harbour): State<Arc<Harbour>>, Path(token): Path<String>) -> Reply {
    if !harbour.dev_open(&token, Instant::now()) {
        return http::not_found().await;
    }
    Reply::json(
        200,
        &serde_json::json!({
            "name": token,
            "title": "Game in development",
            "description": "",
            "dev": true,
        }),
    )
}

/// The secret the request carries, as `Authorization: Bearer SECRET`.
fn secret(headers: &HeaderMap) -> &str {
    http::header(headers, AUTHORIZATION.as_str())
        .and_then(|given| given.strip_prefix("Bearer "))
        .unwrap_or("")
}

/// The captain closes its route.
async fn close(
    State(harbour): State<Arc<Harbour>>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Reply {
    {
        let mut state = harbour.lock();
        if state.dev.proven(&token, secret(&headers)).is_none() {
            return Reply::error(404, "no such route");
        }
        state.dev.close(&token);
    }
    harbour.changed.notify_waiters();
    Reply::json(200, &serde_json::json!({}))
}

/// A phone's offer at a route: queued for its captain, then the phone
/// waits for the answer, as at a display.
async fn offer(
    State(harbour): State<Arc<Harbour>>,
    Path(token): Path<String>,
    Client(from): Client,
    body: Body,
) -> Reply {
    if !harbour.dev_open(&token, Instant::now()) {
        return http::not_found().await;
    }
    let Some(from) = from else {
        return Reply::error(400, "no client address");
    };
    let Sdp { sdp } = match read_json(body).await {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    let limits = harbour.settings.limits;
    let (offers, pending) = (limits.offers, limits.dev_pending);
    let id = format!("{:016x}", rand::random::<u64>());
    let deadline = Instant::now() + harbour.settings.timing.answer;
    {
        let mut state = harbour.lock();
        let Some(route) = state.dev.routes.get(&token) else {
            return Reply::error(404, "no such route");
        };
        if route.pending.len() >= pending {
            return Reply::error(503, "too many phones at once");
        }
        if !state.count_offer(from, offers, Instant::now()) {
            return Reply::error(429, "too many offers from this address");
        }
        if !state
            .dev
            .count_offer(&token, limits.dev_offers, Instant::now())
        {
            return Reply::error(429, "too many offers to this route");
        }
        let dev = &mut state.dev;
        dev.routes
            .get_mut(&token)
            .expect("there, just looked")
            .pending
            .push_back(Offer {
                id: id.clone(),
                sdp,
                display: token.clone(),
            });
        dev.waiting.insert(id.clone(), token.clone());
    }
    harbour.changed.notify_waiters();
    // However the request ends, the offer goes with it.
    let _withdraw = Withdraw {
        harbour: &harbour,
        token: &token,
        id: &id,
    };
    loop {
        let mut notified = std::pin::pin!(harbour.changed.notified());
        notified.as_mut().enable();
        {
            let mut state = harbour.lock();
            if let Some(answer) = state.dev.answers.remove(&id) {
                return Reply::json(200, &Sdp { sdp: answer });
            }
            if !state.dev.routes.contains_key(&token) {
                return Reply::error(404, "the route closed");
            }
            if Instant::now() >= deadline {
                return Reply::error(504, "no captain answered");
            }
        }
        wait(notified, deadline).await;
    }
}

/// Takes a phone's offer back when its request ends.
struct Withdraw<'a> {
    harbour: &'a Harbour,
    token: &'a str,
    id: &'a str,
}

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        let mut state = self.harbour.lock();
        if let Some(route) = state.dev.routes.get_mut(self.token) {
            route.pending.retain(|o| o.id != self.id);
        }
        state.dev.waiting.remove(self.id);
        state.dev.answers.remove(self.id);
    }
}

/// The captain waits for the next offer at its route: 200 with it, 204
/// when none came in time or a newer request took over, 404 when the
/// route is gone (closed, forbidden, idle too long) or the secret is
/// wrong. Each request keeps the route open.
async fn dock(
    State(harbour): State<Arc<Harbour>>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Reply {
    let deadline = Instant::now() + harbour.settings.timing.dock;
    let idle = harbour.settings.timing.dev_idle;
    let mine = {
        let mut state = harbour.lock();
        state.dev.prune(Instant::now(), idle);
        let Some(route) = state.dev.proven(&token, secret(&headers)) else {
            return Reply::error(404, "no such route");
        };
        route.seen = Instant::now();
        route.docks += 1;
        route.docks
    };
    // Older requests waiting give up.
    harbour.changed.notify_waiters();
    loop {
        let mut notified = std::pin::pin!(harbour.changed.notified());
        notified.as_mut().enable();
        {
            let mut state = harbour.lock();
            let Some(route) = state.dev.routes.get_mut(&token) else {
                return Reply::error(404, "the route closed");
            };
            route.seen = Instant::now();
            if route.docks != mine {
                return Reply::empty(204);
            }
            if let Some(offer) = route.pending.pop_front() {
                return Reply::json(200, &offer);
            }
            if Instant::now() >= deadline {
                return Reply::empty(204);
            }
        }
        wait(notified, deadline).await;
    }
}

/// The captain's answer to offer `id` at its route.
async fn answer(
    State(harbour): State<Arc<Harbour>>,
    Path((token, id)): Path<(String, String)>,
    headers: HeaderMap,
    body: Body,
) -> Reply {
    let Sdp { sdp } = match read_json(body).await {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    {
        let mut state = harbour.lock();
        if state.dev.proven(&token, secret(&headers)).is_none() {
            return Reply::error(404, "no such route");
        }
        if state.dev.waiting.get(&id) != Some(&token) {
            return Reply::error(404, "no phone waits for this answer");
        }
        state.dev.waiting.remove(&id);
        state.dev.answers.insert(id, sdp);
    }
    harbour.changed.notify_waiters();
    Reply::json(200, &serde_json::json!({}))
}

/// The routes at harbour's start: none, allowed as the database says.
pub(crate) fn load(db: &Database) -> rusqlite::Result<Routes> {
    allowed(db).map(Routes::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn from(last: u8) -> IpAddr {
        IpAddr::from([10, 0, 0, last])
    }

    #[test]
    fn routes_open_only_while_allowed_and_within_the_limits() {
        let limits = Limits {
            dev_routes: 3,
            dev_per_address: 2,
            ..Limits::default()
        };
        let now = Instant::now();
        let mut routes = Routes::new(false);
        assert_eq!(routes.open(from(1), limits, now).unwrap_err().0, 403);
        routes.allow(true);
        let (a, secret) = routes.open(from(1), limits, now).unwrap();
        assert_eq!(a.len(), 16);
        assert_eq!(secret.len(), 64);
        routes.open(from(1), limits, now).unwrap();
        assert_eq!(routes.open(from(1), limits, now).unwrap_err().0, 429);
        routes.open(from(2), limits, now).unwrap();
        assert_eq!(routes.open(from(3), limits, now).unwrap_err().0, 429);
        assert_eq!(routes.open_count(), 3);
        // Forbidden: all closed, none opens.
        routes.allow(false);
        assert_eq!(routes.open_count(), 0);
        assert_eq!(routes.open(from(4), limits, now).unwrap_err().0, 403);
    }

    #[test]
    fn a_route_is_its_captains_and_goes_when_idle() {
        let now = Instant::now();
        let idle = Duration::from_secs(60);
        let mut routes = Routes::new(true);
        let (token, secret) = routes.open(from(1), Limits::default(), now).unwrap();
        assert!(routes.proven(&token, &secret).is_some());
        assert!(routes.proven(&token, "wrong").is_none());
        assert!(routes.proven(&token, "").is_none());
        assert!(routes.proven("0000000000000000", &secret).is_none());
        routes.waiting.insert("offer".into(), token.clone());
        routes.prune(now + Duration::from_secs(59), idle);
        assert!(routes.routes.contains_key(&token));
        routes.prune(now + idle, idle);
        assert!(!routes.routes.contains_key(&token));
        assert!(routes.waiting.is_empty(), "its phones' offers go with it");
    }

    #[test]
    fn offers_to_a_route_are_counted_within_the_window() {
        let now = Instant::now();
        let mut routes = Routes::new(true);
        let (token, _) = routes.open(from(1), Limits::default(), now).unwrap();
        assert!(routes.count_offer(&token, 2, now));
        assert!(routes.count_offer(&token, 2, now + Duration::from_secs(1)));
        assert!(!routes.count_offer(&token, 2, now + Duration::from_secs(2)));
        // The first leaves the window.
        assert!(routes.count_offer(&token, 2, now + OFFER_WINDOW));
        assert!(!routes.count_offer("0000000000000000", 2, now));
    }

    #[test]
    fn closing_a_route_takes_its_offers() {
        let now = Instant::now();
        let mut routes = Routes::new(true);
        let (a, _) = routes.open(from(1), Limits::default(), now).unwrap();
        let (b, _) = routes.open(from(1), Limits::default(), now).unwrap();
        routes.waiting.insert("1".into(), a.clone());
        routes.waiting.insert("2".into(), b.clone());
        routes.close(&a);
        assert!(!routes.routes.contains_key(&a));
        assert_eq!(routes.waiting.keys().collect::<Vec<_>>(), ["2"]);
    }

    #[test]
    fn the_database_keeps_whether_they_are_allowed() {
        let db = Database::in_memory().unwrap();
        assert!(!allowed(&db).unwrap());
        set_allowed(&db, true).unwrap();
        assert!(allowed(&db).unwrap());
        set_allowed(&db, false).unwrap();
        assert!(!allowed(&db).unwrap());
    }
}
