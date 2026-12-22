//! harbour: the server on the internet that serves the web app and brings
//! phones and gangways together (ADR 18). Game traffic never passes it.
//!
//! harbour keeps installations in its database (ADR 28): each one captain
//! with its crew, which plays on one of several displays at a time. Admins
//! enter the displays ([`displays`], ADR 32); each has a QR code to
//! `/d/NAME`, and display names are unique across installations. The
//! captain logs in with its key (ADR 31, [`login`]) and fetches its
//! installation's displays. A phone posts its WebRTC offer for its display
//! and waits for the answer; the display's captain, in its gangway,
//! fetches the offer with its session and posts the answer back. HTTPS is
//! done by a reverse proxy in front.
//!
//! gangway also posts the sailors' statistics (ADR 21), which harbour shows
//! on a public page, `/stats`, and as JSON at `/api/stats`.
//!
//! See `docs/development/0005-gangway-completed.md`.

pub mod admins;
pub mod chart;
pub mod config;
pub mod db;
pub mod dev;
pub mod displays;
pub mod expeditions;
pub mod games;
pub mod http;
pub mod installations;
pub mod login;
pub mod office;
pub mod pages;
pub mod telemetry;
pub mod tickets;
pub mod yeoman;

pub use http::{router, serve};

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::routing::{get, post};
pub use pixelgischt::loader::GITHUB;
use pixelgischt::stats::Stats;
use pixelgischt::telemetry::Telemetry;
use serde::{Deserialize, Serialize};
use tokio::sync::Notify;

use crate::db::Database;
use crate::http::{Captain, Client, Reply, blocking, read_json};
use crate::installations::{Id, Key};

/// The page for phones.
const PAGE: &str = include_str!("../web/index.html");

/// The largest request body taken: an offer with its candidates.
pub const MAX_BODY: usize = 64 * 1024;

/// The window in which offers from one address are counted.
pub const OFFER_WINDOW: Duration = Duration::from_secs(60);

/// Addresses remembered for counting their offers, at most; past that, the
/// ones without an offer in the window are forgotten.
const MAX_ADDRESSES: usize = 10_000;

/// The header with the version of the installation's list of displays, on
/// each answer to gangway's request for offers.
pub const DISPLAYS_VERSION: &str = "Displays-Version";

/// The header with the version of the installation's games, likewise.
pub const GAMES_VERSION: &str = "Games-Version";

/// Statistics older than this are shown as stale: the captain or gangway
/// is gone.
pub const STALE: Duration = Duration::from_secs(60);

/// How long the parties wait for each other.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// A phone for the answer to its offer.
    pub answer: Duration,
    /// The captain for an offer, in one request.
    pub dock: Duration,
    /// A request in all, its body and its wait included; past that it
    /// gets 408. Longer than the other two.
    pub request: Duration,
    /// A dev route without a request for offers from its captain, until it
    /// is gone (ADR 42); longer than `dock`.
    pub dev_idle: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            answer: Duration::from_secs(15),
            dock: Duration::from_secs(25),
            request: Duration::from_secs(60),
            dev_idle: Duration::from_secs(60),
        }
    }
}

/// What harbour takes, at most.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Offers waiting for gangway.
    pub pending: usize,
    /// Offers from one address in [`OFFER_WINDOW`]: as many as a whole
    /// installation's phones make, twice, as an event's phones come from
    /// the one address of its NAT. A phone that never comes aboard holds
    /// its place in gangway only for a few seconds, so that more from one
    /// host cannot lock the others out.
    pub offers: usize,
    /// Requests at once, all together.
    pub requests: usize,
    /// Dev routes open at once, all together (ADR 42).
    pub dev_routes: usize,
    /// Dev routes open at once from one address.
    pub dev_per_address: usize,
    /// Offers waiting for a dev route's captain: a developer's few phones.
    pub dev_pending: usize,
    /// Offers to one dev route in [`OFFER_WINDOW`], from all addresses.
    pub dev_offers: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            pending: 32,
            offers: 128,
            requests: 256,
            dev_routes: 64,
            dev_per_address: 4,
            dev_pending: 8,
            dev_offers: 60,
        }
    }
}

/// What harbour serves.
#[derive(Clone, Debug)]
pub struct Settings {
    /// Whether requests come through a reverse proxy, which appends the
    /// client's address to `X-Forwarded-For`; the last entry then counts.
    pub forwarded: bool,
    pub timing: Timing,
    pub limits: Limits,
    /// Where games' archives come from (ADR 14): [`GITHUB`], or a stand-in
    /// in tests.
    pub github: String,
}

/// A session description, as phone and gangway exchange it.
#[derive(Debug, Serialize, Deserialize)]
pub struct Sdp {
    pub sdp: String,
}

/// An offer handed to gangway, with the display the phone was opened at.
#[derive(Debug, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    pub sdp: String,
    pub display: String,
}

/// What harbour holds for one installation's gangway.
#[derive(Default)]
struct Dock {
    /// Offers the gangway has not fetched yet, oldest first.
    pending: VecDeque<Offer>,
    /// Counts the gangway's requests for offers. Only the newest may take
    /// one: an older one may be left over from a gangway that went away,
    /// and would take an offer into a closed connection.
    docks: u64,
    /// The sailors' statistics as gangway posted them last, and when.
    stats: Option<(Arc<Stats>, Instant)>,
    /// What the captain measured, as gangway posted it last, and when
    /// (ADR 34); for admins only.
    telemetry: Option<(Arc<Telemetry>, Instant)>,
}

/// What goes on: offers, answers, sessions, tickets, failed logins.
#[derive(Default)]
struct Logbook {
    /// Each display's installation, as the database has them.
    displays: BTreeMap<String, Id>,
    /// Counts the changes to the displays, so that gangways waiting for
    /// offers return and fetch the list anew.
    revision: u64,
    /// By installation.
    docks: HashMap<Id, Dock>,
    /// Offers whose phone still waits for the answer, with the installation
    /// that is to answer.
    waiting: HashMap<String, Id>,
    /// Answers the phones have not picked up yet.
    answers: HashMap<String, String>,
    /// When each address made its recent offers.
    offers: HashMap<IpAddr, VecDeque<Instant>>,
    /// Recent failed logins of admins.
    failures: office::Failures,
    /// Operator tickets given out.
    tickets: tickets::Tickets,
    /// The captains' challenges and sessions.
    login: login::Login,
    /// Where each installation's captain takes sailors, as it said last.
    crews: HashMap<Id, String>,
    /// The dev routes (ADR 42).
    dev: dev::Routes,
}

impl Logbook {
    /// Whether phones may come for display `name`: one an admin entered.
    fn open(&self, name: &str) -> bool {
        self.displays.contains_key(name)
    }

    /// Counts an offer from `from`; false when it has made too many lately.
    fn count_offer(&mut self, from: IpAddr, limit: usize, now: Instant) -> bool {
        let recent = |t: &Instant| now.duration_since(*t) < OFFER_WINDOW;
        if self.offers.len() >= MAX_ADDRESSES {
            self.offers
                .retain(|_, times| times.back().is_some_and(recent));
        }
        let times = self.offers.entry(from).or_default();
        while times.front().is_some_and(|t| !recent(t)) {
            times.pop_front();
        }
        if times.len() >= limit {
            return false;
        }
        times.push_back(now);
        true
    }
}

/// The state shared by all requests: the database and the logbook of what
/// goes on.
pub struct Harbour {
    settings: Settings,
    db: Database,
    state: Mutex<Logbook>,
    /// Wakes the requests waiting for a change: an offer, an answer, a
    /// newer request of the captain, the displays.
    changed: Notify,
    /// Requests being served.
    active: AtomicUsize,
    /// Logins being checked.
    checking: AtomicUsize,
}

impl Harbour {
    /// harbour with its database and the displays in it.
    pub fn new(settings: Settings, db: Database) -> Result<Arc<Harbour>, displays::DisplayError> {
        let state = Logbook {
            displays: displays::homes(&db)?,
            dev: dev::load(&db).map_err(db::DbError::from)?,
            ..Logbook::default()
        };
        Ok(Arc::new(Harbour {
            settings,
            db,
            state: Mutex::new(state),
            changed: Notify::new(),
            active: AtomicUsize::new(0),
            checking: AtomicUsize::new(0),
        }))
    }

    /// harbour with a database in memory and one installation, `main`,
    /// whose captain's key is `key`, with displays `hall` at
    /// 10.0.0.5:1337 and `foyer` at 10.0.0.6:1337, in that order: for
    /// tests, here and of gangway.
    pub fn single(settings: Settings, key: &Key) -> Arc<Harbour> {
        let db = Database::in_memory().expect("SQLite opens in memory");
        installations::add(&db, "main").expect("a new database takes an installation");
        installations::register(&db, "main", key).expect("the installation was just made");
        for (name, address, title) in [
            ("hall", "10.0.0.5:1337", "Hall"),
            ("foyer", "10.0.0.6:1337", "Foyer"),
        ] {
            let fields = displays::Fields {
                name: name.into(),
                address: address.into(),
                title: title.into(),
                description: String::new(),
            };
            displays::add(&db, "main", &fields).expect("proper displays for a new installation");
        }
        Harbour::new(settings, db).expect("a new database reads")
    }

    /// How many offers wait for a gangway or a dev route's captain to
    /// fetch them, of all installations and routes.
    pub fn offers_waiting(&self) -> usize {
        let state = self.lock();
        let docks: usize = state.docks.values().map(|d| d.pending.len()).sum();
        docks + state.dev.pending_count()
    }

    /// How many requests for offers the gangways have begun to wait with,
    /// of all installations, since harbour started: once it counts one
    /// more, that request waits, and a change from then on ends its wait.
    pub fn docks_come(&self) -> u64 {
        self.lock().docks.values().map(|d| d.docks).sum()
    }

    /// Adds a display to installation `installation`, as an admin does in
    /// the office.
    pub fn add_display(
        &self,
        installation: &str,
        fields: &displays::Fields,
    ) -> Result<(), displays::DisplayError> {
        displays::add(&self.db, installation, fields)?;
        self.displays_changed()
    }

    /// Enters a game that was checked, as an admin does in the office.
    pub fn add_game(
        &self,
        checked: &games::Checked,
        following: bool,
    ) -> Result<i64, games::GameError> {
        let id = games::add(&self.db, checked, following)?;
        self.games_changed();
        Ok(id)
    }

    /// The installation that answers phones at display `name`.
    fn home(&self, name: &str) -> Option<Id> {
        self.lock().displays.get(name).copied()
    }

    /// The games on offer or a figurehead changed: the gangways waiting
    /// for offers return, to fetch them.
    fn games_changed(&self) {
        self.lock().revision += 1;
        self.changed.notify_waiters();
    }

    /// The displays changed in the database: harbour reads them anew, and
    /// the gangways waiting for offers return, to fetch them.
    fn displays_changed(&self) -> Result<(), displays::DisplayError> {
        let homes = displays::homes(&self.db)?;
        let mut state = self.lock();
        state.displays = homes;
        state.revision += 1;
        drop(state);
        self.changed.notify_waiters();
        Ok(())
    }

    /// Installation `installation` was removed: its captain's sessions
    /// end, and what harbour kept of it goes: its crew's address, its
    /// gangway's offers and numbers, its phones' offers waiting. Its
    /// displays go from the list.
    fn installation_removed(&self, installation: Id) -> Result<(), displays::DisplayError> {
        {
            let mut state = self.lock();
            state.login.end(installation);
            state.crews.remove(&installation);
            state.docks.remove(&installation);
            state.waiting.retain(|_, i| *i != installation);
        }
        self.displays_changed()
    }

    fn lock(&self) -> MutexGuard<'_, Logbook> {
        self.state
            .lock()
            .expect("no request panics with the state locked")
    }
}

/// harbour's own routes; the office's are in [`office::routes`].
fn routes() -> Router<Arc<Harbour>> {
    Router::new()
        .route("/", get(index))
        .route("/d/{name}", get(phones_page))
        .route("/api/display/{name}", get(display_info))
        .route("/api/offer/{name}", post(offer))
        .route("/api/challenge", post(challenge))
        .route("/api/login", post(log_in))
        .route("/api/dock", get(dock))
        .route("/api/displays", get(displays_of))
        .route("/api/games", get(games_of))
        .route("/api/answer/{id}", post(answer))
        .route("/api/stats", get(stats_json).post(post_stats))
        .route("/api/telemetry", post(post_telemetry))
        .route("/api/crew", post(announce).get(default_crew))
        .route("/api/crew/{name}", get(crew))
        .route("/api/operator", post(operator))
        .route("/stats", get(stats_page))
        .route("/api/stats/history", get(history_json))
        .route("/api/stats/minutes.csv", get(minutes_csv))
        .merge(pages::routes())
        .merge(dev::routes())
}

/// The list of displays, with their titles.
async fn index(State(harbour): State<Arc<Harbour>>) -> Reply {
    blocking(&harbour, index_page).await
}

fn index_page(harbour: &Harbour) -> Reply {
    match displays::all(&harbour.db) {
        Ok(mut displays) => {
            displays.retain(|d| !d.hidden);
            Reply::page(200, &pages::IndexPage { displays })
        }
        Err(e) => database_trouble(&e),
    }
}

/// The phones' page, at a display an admin entered.
async fn phones_page(State(harbour): State<Arc<Harbour>>, Path(name): Path<String>) -> Reply {
    if !harbour.lock().open(&name) {
        return http::not_found().await;
    }
    Reply::html(PAGE.to_string())
}

/// What the phones' page shows of display `name`: its title and
/// description.
async fn display_info(State(harbour): State<Arc<Harbour>>, Path(name): Path<String>) -> Reply {
    if !harbour.lock().open(&name) {
        return http::not_found().await;
    }
    blocking(&harbour, move |harbour| {
        match displays::get(&harbour.db, &name) {
            Ok(Some(d)) => Reply::json(
                200,
                &serde_json::json!({
                    "name": d.name,
                    "title": d.title,
                    "description": d.description,
                }),
            ),
            Ok(None) => Reply::error(404, "no such display"),
            Err(e) => database_trouble(&e),
        }
    })
    .await
}

/// 500 for trouble with the database, which is logged.
fn database_trouble(e: &dyn std::fmt::Display) -> Reply {
    eprintln!("harbour: {e}");
    Reply::error(500, "database")
}

/// A new random token: 64 hex digits, for sessions and tickets.
pub fn random_token() -> String {
    pixelgischt::login::hex(&rand::random::<[u8; 32]>())
}

/// A challenge for a captain to sign.
async fn challenge(State(harbour): State<Arc<Harbour>>) -> Reply {
    let challenge = harbour.lock().login.challenge(Instant::now());
    Reply::json(
        200,
        &serde_json::json!({ "challenge": pixelgischt::login::hex(&challenge) }),
    )
}

/// What a captain sends to log in.
#[derive(Deserialize)]
struct Signed {
    /// Its public key, as `pixelgischt::login::write_key` writes it.
    key: String,
    /// The challenge, in hex.
    challenge: String,
    /// Its signature of the message, in hex.
    signature: String,
}

/// A captain logs in with a challenge signed with its key: a session for
/// its installation, or 403 for a key no installation has, a challenge
/// that does not count or a wrong signature.
async fn log_in(State(harbour): State<Arc<Harbour>>, headers: HeaderMap, body: Body) -> Reply {
    let Some(host) = http::header(&headers, "Host").map(pixelgischt::login::host_header) else {
        return Reply::error(400, "no host");
    };
    let signed: Signed = match read_json(body).await {
        Ok(signed) => signed,
        Err(reply) => return reply,
    };
    blocking(&harbour, move |harbour| {
        check_login(harbour, &host, &signed)
    })
    .await
}

fn check_login(harbour: &Harbour, host: &str, signed: &Signed) -> Reply {
    use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
    use pixelgischt::login::{message, read_key, unhex};

    let (Ok(key), Some(challenge), Some(signature)) = (
        read_key(&signed.key),
        unhex(&signed.challenge),
        unhex(&signed.signature),
    ) else {
        return Reply::error(400, "key, challenge or signature");
    };
    let refused = || Reply::error(403, "not logged in");
    if !harbour.lock().login.valid(&challenge, Instant::now()) {
        return refused();
    }
    let installation = match installations::by_key(&harbour.db, &key) {
        Ok(Some(installation)) => installation,
        Ok(None) => return refused(),
        Err(e) => {
            eprintln!("harbour: looking up a key: {e}");
            return Reply::error(500, "database");
        }
    };
    let signed_message = message(host, &challenge);
    if UnparsedPublicKey::new(&ED25519, key)
        .verify(&signed_message, &signature)
        .is_err()
    {
        return refused();
    }
    let opened = harbour
        .lock()
        .login
        .open(&challenge, installation, key, Instant::now());
    match opened {
        Some(session) => Reply::json(200, &serde_json::json!({ "session": session })),
        None => refused(),
    }
}

/// Waits until `changed` is notified or `deadline` passes, whichever is
/// first. `notified` is enabled before the state is looked at, so that no
/// change in between is missed.
async fn wait(notified: std::pin::Pin<&mut tokio::sync::futures::Notified<'_>>, deadline: Instant) {
    let _ = tokio::time::timeout_at(deadline.into(), notified).await;
}

/// A phone's offer: queued for the captain, then the phone waits for the
/// answer.
async fn offer(
    State(harbour): State<Arc<Harbour>>,
    Path(display): Path<String>,
    Client(from): Client,
    body: Body,
) -> Reply {
    if !harbour.lock().open(&display) {
        return http::not_found().await;
    }
    let Some(installation) = harbour.home(&display) else {
        return Reply::error(404, "no installation has this display");
    };
    let Some(from) = from else {
        return Reply::error(400, "no client address");
    };
    let Sdp { sdp } = match read_json(body).await {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    let limits = harbour.settings.limits;
    let id = format!("{:016x}", rand::random::<u64>());
    let deadline = Instant::now() + harbour.settings.timing.answer;
    {
        let mut state = harbour.lock();
        if state
            .docks
            .get(&installation)
            .map_or(0, |d| d.pending.len())
            >= limits.pending
        {
            return Reply::error(503, "too many phones at once");
        }
        if !state.count_offer(from, limits.offers, Instant::now()) {
            return Reply::error(429, "too many offers from this address");
        }
        state
            .docks
            .entry(installation)
            .or_default()
            .pending
            .push_back(Offer {
                id: id.clone(),
                sdp,
                display,
            });
        state.waiting.insert(id.clone(), installation);
    }
    harbour.changed.notify_waiters();
    // However the request ends, the offer goes with it.
    let _withdraw = Withdraw {
        harbour: &harbour,
        installation,
        id: &id,
    };
    loop {
        let mut notified = std::pin::pin!(harbour.changed.notified());
        notified.as_mut().enable();
        {
            let mut state = harbour.lock();
            if let Some(answer) = state.answers.remove(&id) {
                return Reply::json(200, &Sdp { sdp: answer });
            }
            if Instant::now() >= deadline {
                return Reply::error(504, "no captain answered");
            }
        }
        wait(notified, deadline).await;
    }
}

/// Takes a phone's offer back when its request ends: answered, given up,
/// or gone with its connection.
struct Withdraw<'a> {
    harbour: &'a Harbour,
    installation: Id,
    id: &'a str,
}

impl Drop for Withdraw<'_> {
    fn drop(&mut self) {
        let mut state = self.harbour.lock();
        if let Some(dock) = state.docks.get_mut(&self.installation) {
            dock.pending.retain(|o| o.id != self.id);
        }
        state.waiting.remove(self.id);
        state.answers.remove(self.id);
    }
}

/// The versions of the displays' list and of the games the captain has,
/// if any.
#[derive(Deserialize)]
struct Known {
    displays: Option<String>,
    games: Option<String>,
}

/// The captain waits for the next offer. It gets 204 when none came in
/// time, a newer request took over, or the displays or the games changed:
/// while it waited, or before, when `displays` or `games`, the versions of
/// the lists it has, are not the ones now. Each answer carries both
/// versions, so that the captain fetches a list when it changed.
async fn dock(
    State(harbour): State<Arc<Harbour>>,
    Captain(installation): Captain,
    Query(known): Query<Known>,
) -> Reply {
    let deadline = Instant::now() + harbour.settings.timing.dock;
    // The revision first: a change after it ends the wait below.
    let revision = harbour.lock().revision;
    let now = match versions(&harbour, installation).await {
        Ok(now) => now,
        Err(reply) => return reply,
    };
    let differs = |given: &Option<String>, now: &String| given.as_ref().is_some_and(|g| g != now);
    let reply = if differs(&known.displays, &now.0) || differs(&known.games, &now.1) {
        Reply::empty(204)
    } else {
        let mine = {
            let mut state = harbour.lock();
            let dock = state.docks.entry(installation).or_default();
            dock.docks += 1;
            dock.docks
        };
        // Older requests waiting give up.
        harbour.changed.notify_waiters();
        loop {
            let mut notified = std::pin::pin!(harbour.changed.notified());
            notified.as_mut().enable();
            {
                let mut state = harbour.lock();
                let changed = state.revision != revision;
                let dock = state.docks.entry(installation).or_default();
                if dock.docks != mine || changed {
                    break Reply::empty(204);
                }
                if let Some(offer) = dock.pending.pop_front() {
                    break Reply::json(200, &offer);
                }
                if Instant::now() >= deadline {
                    break Reply::empty(204);
                }
            }
            wait(notified, deadline).await;
        }
    };
    // After a change while waiting, the versions now.
    let (displays, games) = if reply.status == 204 && harbour.lock().revision != revision {
        match versions(&harbour, installation).await {
            Ok(changed) => changed,
            Err(reply) => return reply,
        }
    } else {
        now
    };
    reply
        .with_header(DISPLAYS_VERSION, displays)
        .with_header(GAMES_VERSION, games)
}

/// The versions of the installation's displays and games, or the answer
/// to give when the database fails.
async fn versions(harbour: &Arc<Harbour>, installation: Id) -> Result<(String, String), Reply> {
    blocking(harbour, move |h| {
        let displays = displays::listing(&h.db, installation).map_err(|e| database_trouble(&e))?;
        let games = games::listing(&h.db, installation).map_err(|e| database_trouble(&e))?;
        Ok((displays.version, games.version))
    })
    .await
}

/// The installation's displays, for its captain.
async fn displays_of(State(harbour): State<Arc<Harbour>>, Captain(installation): Captain) -> Reply {
    blocking(&harbour, move |harbour| {
        match displays::listing(&harbour.db, installation) {
            Ok(listing) => Reply::json(200, &listing),
            Err(e) => database_trouble(&e),
        }
    })
    .await
}

/// The games the captain's installation offers, and its figurehead
/// (ADR 30, ADR 32).
async fn games_of(State(harbour): State<Arc<Harbour>>, Captain(installation): Captain) -> Reply {
    blocking(&harbour, move |harbour| {
        match games::listing(&harbour.db, installation) {
            Ok(listing) => Reply::json(200, &listing),
            Err(e) => database_trouble(&e),
        }
    })
    .await
}

/// The captain's answer to offer `id`, which only the installation it went
/// to may give.
async fn answer(
    State(harbour): State<Arc<Harbour>>,
    Captain(installation): Captain,
    Path(id): Path<String>,
    body: Body,
) -> Reply {
    let Sdp { sdp } = match read_json(body).await {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    {
        let mut state = harbour.lock();
        if state.waiting.get(&id) != Some(&installation) {
            return Reply::error(404, "no phone waits for this answer");
        }
        state.waiting.remove(&id);
        state.answers.insert(id, sdp);
    }
    harbour.changed.notify_waiters();
    Reply::json(200, &serde_json::json!({}))
}

#[derive(Deserialize)]
struct Ticket {
    ticket: String,
}

/// The captain redeems an operator ticket a phone sent; harbour says whose
/// it is, if it counts for the captain's installation.
async fn operator(
    State(harbour): State<Arc<Harbour>>,
    Captain(installation): Captain,
    body: Body,
) -> Reply {
    let Ticket { ticket } = match read_json(body).await {
        Ok(ticket) => ticket,
        Err(reply) => return reply,
    };
    let redeemed = harbour
        .lock()
        .tickets
        .redeem(&ticket, installation, Instant::now());
    match redeemed {
        Some(admin) => Reply::json(200, &serde_json::json!({ "admin": admin })),
        None => Reply::error(404, "no such ticket"),
    }
}

/// The captain posts the sailors' statistics.
async fn post_stats(
    State(harbour): State<Arc<Harbour>>,
    Captain(installation): Captain,
    body: Body,
) -> Reply {
    let stats: Stats = match read_json(body).await {
        Ok(stats) => stats,
        Err(reply) => return reply,
    };
    if let Err(e) = stats.check() {
        return Reply::error(400, &e);
    }
    let stats = Arc::new(stats);
    harbour.lock().docks.entry(installation).or_default().stats =
        Some((Arc::clone(&stats), Instant::now()));
    // Kept over time (ADR 43); what fails to be kept now is counted with
    // the next report, as the sailing's last totals stay as they were.
    let kept = blocking(&harbour, move |h| {
        yeoman::record(&h.db, installation, &stats, unix_now())
    })
    .await;
    match kept {
        Ok(true) => Reply::json(200, &serde_json::json!({})),
        Ok(false) => Reply::error(409, "the sailing is another installation's"),
        Err(e) => {
            eprintln!("harbour: keeping the statistics: {e}");
            Reply::error(500, "database")
        }
    }
}

/// The captain posts what it measured (ADR 34). harbour keeps only the
/// latest, in memory, for the office.
async fn post_telemetry(
    State(harbour): State<Arc<Harbour>>,
    Captain(installation): Captain,
    body: Body,
) -> Reply {
    let telemetry: Telemetry = match read_json(body).await {
        Ok(telemetry) => telemetry,
        Err(reply) => return reply,
    };
    if let Err(e) = telemetry.check() {
        return Reply::error(400, &e);
    }
    harbour
        .lock()
        .docks
        .entry(installation)
        .or_default()
        .telemetry = Some((Arc::new(telemetry), Instant::now()));
    Reply::json(200, &serde_json::json!({}))
}

/// What installation `id`'s captain measured last, with how many seconds
/// ago; none before it posted any.
fn telemetry_of(harbour: &Harbour, id: Id) -> Option<(Arc<Telemetry>, u64)> {
    let state = harbour.lock();
    let (telemetry, at) = state.docks.get(&id)?.telemetry.as_ref()?;
    Some((Arc::clone(telemetry), at.elapsed().as_secs()))
}

/// The captain tells where it takes sailors (ADR 29): `HOST:PORT`, as a
/// display's address is written.
async fn announce(
    State(harbour): State<Arc<Harbour>>,
    Captain(installation): Captain,
    body: Body,
) -> Reply {
    #[derive(Deserialize)]
    struct Announced {
        address: String,
    }
    let announced: Announced = match read_json(body).await {
        Ok(announced) => announced,
        Err(reply) => return reply,
    };
    if let Err(e) = pixelgischt::display::check_address(&announced.address) {
        return Reply::error(400, &e);
    }
    harbour.lock().crews.insert(installation, announced.address);
    Reply::json(200, &serde_json::json!({}))
}

/// Where installation `name`'s captain takes sailors, for anyone to ask
/// (ADR 29): its address, `null` while it has not said, and the pin of the
/// key registered, which its certificate has.
async fn crew(State(harbour): State<Arc<Harbour>>, Path(name): Path<String>) -> Reply {
    blocking(&harbour, move |harbour| {
        match installations::by_name(&harbour.db, &name) {
            Ok(Some((installation, key))) => crew_of(harbour, installation, key),
            Ok(None) => Reply::error(404, "no such installation"),
            Err(e) => database_trouble(&e),
        }
    })
    .await
}

/// The crew of the default installation, for sailors that name none
/// (ADR 46).
async fn default_crew(State(harbour): State<Arc<Harbour>>) -> Reply {
    blocking(&harbour, move |harbour| {
        let installation = match installations::default(&harbour.db) {
            Ok(Some(installation)) => installation,
            Ok(None) => {
                return Reply::error(404, "no default installation: name one, as /api/crew/NAME");
            }
            Err(e) => return database_trouble(&e),
        };
        match installations::key_of(&harbour.db, installation) {
            Ok(key) => crew_of(harbour, installation, key),
            Err(e) => database_trouble(&e),
        }
    })
    .await
}

/// Where the captain of `installation` takes sailors, and the pin of its
/// key.
fn crew_of(harbour: &Harbour, installation: Id, key: Option<Key>) -> Reply {
    let Some(key) = key else {
        return Reply::error(404, "no captain's key registered");
    };
    let address = harbour.lock().crews.get(&installation).cloned();
    Reply::json(
        200,
        &serde_json::json!({
            "address": address,
            "pin": pixelgischt::login::write_pin(&pixelgischt::login::pin(&key)),
        }),
    )
}

/// The statistics as posted last, if any yet, with how many seconds ago
/// and the installation they are of: of any installation, while there
/// is one.
fn latest_of(harbour: &Harbour) -> Option<(Id, Arc<Stats>, u64)> {
    let state = harbour.lock();
    let (installation, (stats, at)) = state
        .docks
        .iter()
        .filter_map(|(id, d)| Some((*id, d.stats.as_ref()?)))
        .max_by_key(|(_, (_, at))| *at)?;
    Some((installation, Arc::clone(stats), at.elapsed().as_secs()))
}

fn latest(harbour: &Harbour) -> Option<(Arc<Stats>, u64)> {
    latest_of(harbour).map(|(_, stats, age)| (stats, age))
}

/// The installation whose history is shown: the one whose statistics
/// came last since harbour started, else the one whose captain reported
/// last before.
fn shown(harbour: &Harbour) -> rusqlite::Result<Option<Id>> {
    match latest_of(harbour) {
        Some((installation, _, _)) => Ok(Some(installation)),
        None => yeoman::latest_installation(&harbour.db),
    }
}

/// What a history is asked for with.
#[derive(Deserialize)]
struct Asked {
    #[serde(default)]
    over: yeoman::Over,
    /// An expedition's id, in place of `over`.
    expedition: Option<i64>,
}

/// What a history came to.
enum Found {
    History(Option<Box<yeoman::History>>),
    /// The installation shown has no such expedition.
    NoExpedition,
}

/// The history of the installation shown, as `asked`; none before any
/// captain reported.
fn history(harbour: &Harbour, asked: &Asked) -> rusqlite::Result<Found> {
    let Some(installation) = shown(harbour)? else {
        return Ok(Found::History(None));
    };
    let db = &harbour.db;
    Ok(match asked.expedition {
        Some(id) => match yeoman::expedition_history(db, installation, id, unix_now())? {
            Some(history) => Found::History(Some(Box::new(history))),
            None => Found::NoExpedition,
        },
        None => Found::History(Some(Box::new(yeoman::history(
            db,
            installation,
            asked.over,
            unix_now(),
        )?))),
    })
}

/// The history as JSON (ADR 43); `null` before any captain reported.
async fn history_json(State(harbour): State<Arc<Harbour>>, Query(asked): Query<Asked>) -> Reply {
    match blocking(&harbour, move |h| history(h, &asked)).await {
        Ok(Found::History(history)) => Reply::json(200, &history),
        Ok(Found::NoExpedition) => Reply::error(404, "no such expedition"),
        Err(e) => {
            eprintln!("harbour: reading the history: {e}");
            Reply::error(500, "database")
        }
    }
}

/// A stretch of minutes asked for, in seconds since the Unix epoch.
#[derive(Deserialize)]
struct Stretch {
    from: Option<u64>,
    to: Option<u64>,
}

/// The longest stretch of minutes given at once as CSV.
const LONGEST_CSV: u64 = 7 * 86_400;

/// The minutes of the installation shown as CSV, from `from` to before
/// `to`, in seconds since the Unix epoch: the last hour unless asked, a
/// week at most.
async fn minutes_csv(
    State(harbour): State<Arc<Harbour>>,
    Query(Stretch { from, to }): Query<Stretch>,
) -> Reply {
    let to = to.unwrap_or_else(|| unix_now() + 60);
    let from = from.unwrap_or_else(|| to.saturating_sub(3600));
    if from > to || to - from > LONGEST_CSV {
        return Reply::error(400, "from must come before to, at most a week before");
    }
    let minutes = blocking(&harbour, move |h| match shown(h)? {
        Some(installation) => yeoman::minutes(&h.db, installation, from, to),
        None => Ok(Vec::new()),
    })
    .await;
    match minutes {
        Ok(minutes) => Reply::csv(yeoman::csv(&minutes)),
        Err(e) => {
            eprintln!("harbour: reading the minutes: {e}");
            Reply::error(500, "database")
        }
    }
}

/// The statistics as JSON, with their age in seconds; `null` before any
/// came.
async fn stats_json(State(harbour): State<Arc<Harbour>>) -> Reply {
    #[derive(Serialize)]
    struct Shown<'a> {
        age: u64,
        #[serde(flatten)]
        stats: &'a Stats,
    }
    match latest(&harbour) {
        Some((stats, age)) => Reply::json(200, &Shown { age, stats: &stats }),
        None => Reply::json(200, &serde_json::Value::Null),
    }
}

/// The public page with the sailors' statistics and their history over
/// `over`; it reloads itself.
async fn stats_page(State(harbour): State<Arc<Harbour>>, Query(asked): Query<Asked>) -> Reply {
    let history = match blocking(&harbour, move |h| history(h, &asked)).await {
        Ok(Found::History(history)) => history,
        Ok(Found::NoExpedition) => return Reply::error(404, "no such expedition"),
        Err(e) => {
            // The page still shows what came last.
            eprintln!("harbour: reading the history: {e}");
            None
        }
    };
    let page = pages::stats_page(latest(&harbour), unix_now());
    Reply::page(200, &pages::with_history(page, history.as_deref()))
}

/// Now, in seconds since the Unix epoch.
pub(crate) fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The phones' page counts one seat as "1 player"; the script is not
    /// run here, so this holds it to its source.
    #[test]
    fn the_phones_say_one_player_not_one_players() {
        assert!(PAGE.contains(r#"g.players[0] + (g.players[0] === 1 ? " player" : " players")"#));
        assert!(PAGE.contains(r#"g.players[0] + "–" + g.players[1] + " players""#));
    }

    #[test]
    fn only_displays_entered_are_open_to_phones() {
        let mut state = Logbook::default();
        assert!(!state.open("hall"));
        state.displays = BTreeMap::from([("hall".to_string(), 1)]);
        assert!(state.open("hall"));
        assert!(!state.open("foyer"));
    }

    #[test]
    fn counts_offers_per_address_in_a_window() {
        let mut state = Logbook::default();
        let (a, b): (IpAddr, IpAddr) = ("10.0.0.1".parse().unwrap(), "10.0.0.2".parse().unwrap());
        let start = Instant::now();
        assert!(state.count_offer(a, 2, start));
        assert!(state.count_offer(a, 2, start));
        assert!(!state.count_offer(a, 2, start));
        assert!(state.count_offer(b, 2, start));
        // Once the window has passed, the address may offer again.
        assert!(state.count_offer(a, 2, start + OFFER_WINDOW));
    }

    #[test]
    fn a_whole_event_behind_one_address_may_join_within_a_minute() {
        // The phones of an event come from one address behind its NAT: an
        // installation's 64 phones, each perhaps twice, pass.
        let mut state = Logbook::default();
        let event: IpAddr = "198.51.100.7".parse().unwrap();
        let start = Instant::now();
        let limit = Limits::default().offers;
        for i in 0..128 {
            assert!(state.count_offer(event, limit, start), "offer {i}");
        }
    }

    #[test]
    fn forgets_quiet_addresses_when_too_many() {
        let mut state = Logbook::default();
        let start = Instant::now();
        for i in 0..MAX_ADDRESSES {
            let [_, b, c, d] = (i as u32).to_be_bytes();
            state.count_offer(IpAddr::from([10, b, c, d]), 10, start);
        }
        assert_eq!(state.offers.len(), MAX_ADDRESSES);
        state.count_offer("192.168.0.1".parse().unwrap(), 10, start + OFFER_WINDOW);
        assert_eq!(state.offers.len(), 1);
    }
}
