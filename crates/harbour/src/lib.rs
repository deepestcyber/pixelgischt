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
pub mod config;
pub mod db;
pub mod displays;
pub mod installations;
pub mod login;
pub mod office;
pub mod tickets;

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::io::Read;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::stats::Stats;
use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server};

use crate::db::Database;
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

/// Statistics older than this are shown as stale: the captain or gangway
/// is gone.
pub const STALE: Duration = Duration::from_secs(60);

/// How long the parties wait for each other.
#[derive(Clone, Copy, Debug)]
pub struct Timing {
    /// A phone for the answer to its offer.
    pub answer: Duration,
    /// The gangway for an offer, in one request.
    pub dock: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing {
            answer: Duration::from_secs(15),
            dock: Duration::from_secs(25),
        }
    }
}

/// What harbour takes, at most.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Offers waiting for gangway.
    pub pending: usize,
    /// Offers from one address in [`OFFER_WINDOW`].
    pub offers: usize,
    /// Requests at once, all together.
    pub requests: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            pending: 32,
            offers: 10,
            requests: 256,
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
}

#[derive(Default)]
struct State {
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
}

impl State {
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

/// The state shared by all requests.
pub struct Harbour {
    settings: Settings,
    db: Database,
    state: Mutex<State>,
    changed: Condvar,
    /// Requests being served.
    active: AtomicUsize,
    /// Logins being checked.
    checking: AtomicUsize,
}

impl Harbour {
    /// harbour with its database and the displays in it.
    pub fn new(settings: Settings, db: Database) -> Result<Arc<Harbour>, displays::DisplayError> {
        let state = State {
            displays: displays::homes(&db)?,
            ..State::default()
        };
        Ok(Arc::new(Harbour {
            settings,
            db,
            state: Mutex::new(state),
            changed: Condvar::new(),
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

    /// The installation that answers phones at display `name`.
    fn home(&self, name: &str) -> Option<Id> {
        self.lock().displays.get(name).copied()
    }

    /// The displays changed in the database: harbour reads them anew, and
    /// the gangways waiting for offers return, to fetch them.
    fn displays_changed(&self) -> Result<(), displays::DisplayError> {
        let homes = displays::homes(&self.db)?;
        let mut state = self.lock();
        state.displays = homes;
        state.revision += 1;
        self.changed.notify_all();
        Ok(())
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state
            .lock()
            .expect("no request panics with the state locked")
    }

    /// Waits on `changed`, at most until `deadline`.
    fn wait<'a>(&self, state: MutexGuard<'a, State>, deadline: Instant) -> MutexGuard<'a, State> {
        let left = deadline.saturating_duration_since(Instant::now());
        self.changed
            .wait_timeout(state, left)
            .expect("no request panics with the state locked")
            .0
    }
}

/// Counts a request as served while it lives.
struct Active(Arc<Harbour>);

impl Drop for Active {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Serves requests until the server ends, each in a thread of its own: phones
/// and gangways wait in their requests.
pub fn serve(server: Server, harbour: &Arc<Harbour>) {
    for request in server.incoming_requests() {
        if harbour.active.fetch_add(1, Ordering::Relaxed) >= harbour.settings.limits.requests {
            harbour.active.fetch_sub(1, Ordering::Relaxed);
            send(request, Reply::error(503, "busy"));
            continue;
        }
        let active = Active(Arc::clone(harbour));
        let spawned = thread::Builder::new()
            .name("request".into())
            .spawn(move || {
                let mut request = request;
                let reply = route(&active.0, &mut request);
                send(request, reply);
            });
        if let Err(e) = spawned {
            eprintln!("harbour: starting a request thread: {e}");
        }
    }
}

/// What a request gets back.
struct Reply {
    status: u16,
    kind: &'static str,
    body: String,
    headers: Vec<(&'static str, String)>,
}

impl Reply {
    fn json(status: u16, value: &impl Serialize) -> Reply {
        Reply {
            status,
            kind: "application/json",
            body: serde_json::to_string(value).expect("plain structs encode"),
            headers: Vec::new(),
        }
    }

    fn error(status: u16, message: &str) -> Reply {
        Reply::json(status, &serde_json::json!({ "error": message }))
    }

    fn empty(status: u16) -> Reply {
        Reply {
            status,
            kind: "text/plain",
            body: String::new(),
            headers: Vec::new(),
        }
    }

    fn html(body: String) -> Reply {
        Reply {
            status: 200,
            kind: "text/html; charset=utf-8",
            body,
            headers: Vec::new(),
        }
    }

    /// 303 to `location`, after a form.
    fn see_other(location: &str) -> Reply {
        Reply::empty(303).with_header("Location", location.to_string())
    }

    fn with_header(mut self, name: &'static str, value: String) -> Reply {
        self.headers.push((name, value));
        self
    }
}

fn send(request: Request, reply: Reply) {
    let mut response = Response::from_string(reply.body)
        .with_status_code(reply.status)
        .with_header(header("Content-Type", reply.kind))
        .with_header(header("Cache-Control", "no-store"));
    for (name, value) in &reply.headers {
        response.add_header(header(name, value));
    }
    if let Err(e) = request.respond(response) {
        eprintln!("harbour: answering a request: {e}");
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("plain ASCII headers")
}

fn route(harbour: &Harbour, request: &mut Request) -> Reply {
    let url = request.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let open = |name: &str| harbour.lock().open(name);
    match (request.method(), parts.as_slice()) {
        (Method::Get, [""]) => index(harbour),
        (Method::Get, ["d", name]) if open(name) => Reply::html(PAGE.to_string()),
        (Method::Get, ["api", "display", name]) if open(name) => display_info(harbour, name),
        (Method::Post, ["api", "offer", name]) if open(name) => match harbour.home(name) {
            Some(installation) => offer(harbour, request, installation, name),
            None => Reply::error(404, "no installation has this display"),
        },
        (Method::Post, ["api", "challenge"]) => challenge(harbour),
        (Method::Post, ["api", "login"]) => log_in(harbour, request),
        (Method::Get, ["api", "dock"]) => match authorised(harbour, request) {
            Ok(installation) => {
                let known = office::parse_form(query).and_then(|mut q| q.remove("displays"));
                dock(harbour, installation, known.as_deref())
            }
            Err(reply) => reply,
        },
        (Method::Get, ["api", "displays"]) => match authorised(harbour, request) {
            Ok(installation) => match displays::listing(&harbour.db, installation) {
                Ok(listing) => Reply::json(200, &listing),
                Err(e) => database_trouble(&e),
            },
            Err(reply) => reply,
        },
        (Method::Post, ["api", "answer", id]) => match authorised(harbour, request) {
            Ok(installation) => answer(harbour, request, installation, id),
            Err(reply) => reply,
        },
        (Method::Post, ["api", "stats"]) => match authorised(harbour, request) {
            Ok(installation) => post_stats(harbour, request, installation),
            Err(reply) => reply,
        },
        (Method::Post, ["api", "crew"]) => match authorised(harbour, request) {
            Ok(installation) => announce(harbour, request, installation),
            Err(reply) => reply,
        },
        (Method::Get, ["api", "crew", name]) => crew(harbour, name),
        (Method::Get, ["api", "stats"]) => stats_json(harbour),
        (Method::Get, ["stats"]) => stats_page(harbour),
        (Method::Post, ["api", "operator"]) => match authorised(harbour, request) {
            Ok(installation) => operator(harbour, request, installation),
            Err(reply) => reply,
        },
        (_, ["admin", rest @ ..]) => office::route(harbour, request, rest, query),
        _ => Reply::error(404, "not found"),
    }
}

/// The list of displays, with their titles.
fn index(harbour: &Harbour) -> Reply {
    let all = match displays::all(&harbour.db) {
        Ok(all) => all,
        Err(e) => return database_trouble(&e),
    };
    let links: String = all
        .iter()
        .map(|d| {
            format!(
                "<li><a href=\"/d/{0}\">{1}</a> ({0})</li>",
                escape(&d.name),
                escape(&d.title)
            )
        })
        .collect();
    Reply::html(format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>pixelgischt harbour</title></head><body><ul>{links}</ul>\
         <p><a href=\"/stats\">Sailors</a></p></body></html>"
    ))
}

/// What the phones' page shows of display `name`: its title and
/// description.
fn display_info(harbour: &Harbour, name: &str) -> Reply {
    match displays::get(&harbour.db, name) {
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

/// The installation whose captain's session the request carries; 403 for
/// none, or a session whose key is no longer the installation's.
fn authorised(harbour: &Harbour, request: &Request) -> Result<Id, Reply> {
    let given = header_value(request, "Authorization").unwrap_or("");
    let Some(token) = given.strip_prefix("Bearer ") else {
        return Err(Reply::error(403, "session"));
    };
    let Some(session) = harbour.lock().login.session(token, Instant::now()) else {
        return Err(Reply::error(403, "session"));
    };
    match installations::key_of(&harbour.db, session.installation) {
        Ok(Some(key)) if key == session.key => Ok(session.installation),
        Ok(_) => Err(Reply::error(403, "session")),
        Err(e) => {
            eprintln!("harbour: looking up a key: {e}");
            Err(Reply::error(500, "database"))
        }
    }
}

/// A challenge for a captain to sign.
fn challenge(harbour: &Harbour) -> Reply {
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
fn log_in(harbour: &Harbour, request: &mut Request) -> Reply {
    use aws_lc_rs::signature::{ED25519, UnparsedPublicKey};
    use pixelgischt::login::{host_header, message, read_key, unhex};

    let Some(host) = header_value(request, "Host").map(host_header) else {
        return Reply::error(400, "no host");
    };
    let signed: Signed = match body(request) {
        Ok(signed) => signed,
        Err(reply) => return reply,
    };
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
    let signed_message = message(&host, &challenge);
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

fn header_value<'a>(request: &'a Request, name: &'static str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|h| h.field.equiv(name))
        .map(|h| h.value.as_str())
}

/// The client's address: the connection's, or behind a reverse proxy the
/// last entry of `X-Forwarded-For`, which the proxy appended.
fn client(harbour: &Harbour, request: &Request) -> Option<IpAddr> {
    if harbour.settings.forwarded {
        let last = header_value(request, "X-Forwarded-For")?
            .rsplit(',')
            .next()?;
        return last.trim().parse().ok();
    }
    request.remote_addr().map(|a| a.ip())
}

/// Reads a JSON body of at most [`MAX_BODY`] bytes.
fn body<T: for<'de> Deserialize<'de>>(request: &mut Request) -> Result<T, Reply> {
    let mut bytes = Vec::new();
    request
        .as_reader()
        .take(MAX_BODY as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| Reply::error(400, "body"))?;
    if bytes.len() > MAX_BODY {
        return Err(Reply::error(413, "too large"));
    }
    serde_json::from_slice(&bytes).map_err(|e| Reply::error(400, &e.to_string()))
}

/// A phone's offer: queued for the gangway, then the phone waits for the
/// answer.
fn offer(harbour: &Harbour, request: &mut Request, installation: Id, display: &str) -> Reply {
    let Some(from) = client(harbour, request) else {
        return Reply::error(400, "no client address");
    };
    let Sdp { sdp } = match body(request) {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    let limits = harbour.settings.limits;
    let id = format!("{:016x}", rand::random::<u64>());
    let deadline = Instant::now() + harbour.settings.timing.answer;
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
            display: display.to_string(),
        });
    state.waiting.insert(id.clone(), installation);
    harbour.changed.notify_all();
    loop {
        if let Some(answer) = state.answers.remove(&id) {
            return Reply::json(200, &Sdp { sdp: answer });
        }
        if Instant::now() >= deadline {
            if let Some(dock) = state.docks.get_mut(&installation) {
                dock.pending.retain(|o| o.id != id);
            }
            state.waiting.remove(&id);
            return Reply::error(504, "no captain answered");
        }
        state = harbour.wait(state, deadline);
    }
}

/// Gangway waits for the next offer. It gets 204 when none came in time,
/// a newer request took over, or the displays changed: while it waited, or
/// before, when `known`, the version of the list it has, is not the one
/// now. Each answer carries the version, so that gangway fetches the list
/// when it changed.
fn dock(harbour: &Harbour, installation: Id, known: Option<&str>) -> Reply {
    let deadline = Instant::now() + harbour.settings.timing.dock;
    // The revision first: a change after it ends the wait below.
    let revision = harbour.lock().revision;
    let version = match displays::listing(&harbour.db, installation) {
        Ok(listing) => listing.version,
        Err(e) => return database_trouble(&e),
    };
    let reply = if known.is_some_and(|k| k != version) {
        Reply::empty(204)
    } else {
        let mut state = harbour.lock();
        let dock = state.docks.entry(installation).or_default();
        dock.docks += 1;
        let mine = dock.docks;
        // Older requests waiting give up.
        harbour.changed.notify_all();
        loop {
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
            state = harbour.wait(state, deadline);
        }
    };
    // After a change while waiting, the version now.
    let version = if reply.status == 204 && harbour.lock().revision != revision {
        match displays::listing(&harbour.db, installation) {
            Ok(listing) => listing.version,
            Err(e) => return database_trouble(&e),
        }
    } else {
        version
    };
    reply.with_header(DISPLAYS_VERSION, version)
}

/// Gangway's answer to offer `id`, which only the installation it went to
/// may give.
fn answer(harbour: &Harbour, request: &mut Request, installation: Id, id: &str) -> Reply {
    let Sdp { sdp } = match body(request) {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    let mut state = harbour.lock();
    if state.waiting.get(id) != Some(&installation) {
        return Reply::error(404, "no phone waits for this answer");
    }
    state.waiting.remove(id);
    state.answers.insert(id.to_string(), sdp);
    harbour.changed.notify_all();
    Reply::json(200, &serde_json::json!({}))
}

#[derive(Deserialize)]
struct Ticket {
    ticket: String,
}

/// gangway redeems an operator ticket a phone sent; harbour says whose it
/// is, if it counts for gangway's installation.
fn operator(harbour: &Harbour, request: &mut Request, installation: Id) -> Reply {
    let Ticket { ticket } = match body(request) {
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

/// gangway posts the sailors' statistics.
fn post_stats(harbour: &Harbour, request: &mut Request, installation: Id) -> Reply {
    let stats: Stats = match body(request) {
        Ok(stats) => stats,
        Err(reply) => return reply,
    };
    if let Err(e) = stats.check() {
        return Reply::error(400, &e);
    }
    harbour.lock().docks.entry(installation).or_default().stats =
        Some((Arc::new(stats), Instant::now()));
    Reply::json(200, &serde_json::json!({}))
}

/// The captain tells where it takes sailors (ADR 29): `HOST:PORT`, as a
/// display's address is written.
fn announce(harbour: &Harbour, request: &mut Request, installation: Id) -> Reply {
    #[derive(Deserialize)]
    struct Announced {
        address: String,
    }
    let announced: Announced = match body(request) {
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
fn crew(harbour: &Harbour, name: &str) -> Reply {
    let (installation, key) = match installations::by_name(&harbour.db, name) {
        Ok(Some((installation, Some(key)))) => (installation, key),
        Ok(Some((_, None))) => return Reply::error(404, "no captain's key registered"),
        Ok(None) => return Reply::error(404, "no such installation"),
        Err(e) => return database_trouble(&e),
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

/// The statistics as posted last, if any yet, with how many seconds ago:
/// of any installation, while there is one.
fn latest(harbour: &Harbour) -> Option<(Arc<Stats>, u64)> {
    let state = harbour.lock();
    let (stats, at) = state
        .docks
        .values()
        .filter_map(|d| d.stats.as_ref())
        .max_by_key(|(_, at)| *at)?;
    Some((Arc::clone(stats), at.elapsed().as_secs()))
}

/// The statistics as JSON, with their age in seconds; `null` before any
/// came.
fn stats_json(harbour: &Harbour) -> Reply {
    #[derive(Serialize)]
    struct Shown<'a> {
        age: u64,
        #[serde(flatten)]
        stats: &'a Stats,
    }
    match latest(harbour) {
        Some((stats, age)) => Reply::json(200, &Shown { age, stats: &stats }),
        None => Reply::json(200, &serde_json::Value::Null),
    }
}

/// The public page with the sailors' statistics; it reloads itself.
fn stats_page(harbour: &Harbour) -> Reply {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Reply::html(render_stats(latest(harbour), now))
}

const STATS_STYLE: &str = "body{font-family:sans-serif;margin:1em;background:#111;color:#eee}\
    table{border-collapse:collapse;margin-bottom:1.5em}\
    th,td{padding:.2em .8em;text-align:right}th:first-child,td:first-child{text-align:left}\
    th{border-bottom:1px solid #666}.stale{color:#f84}";

/// The page for `latest`, at `now` in seconds since the Unix epoch.
fn render_stats(latest: Option<(Arc<Stats>, u64)>, now: u64) -> String {
    let mut page = format!(
        "<!DOCTYPE html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <meta http-equiv=\"refresh\" content=\"10\">\
         <title>pixelgischt sailors</title><style>{STATS_STYLE}</style></head><body>\
         <h1>Sailors</h1>"
    );
    let Some((stats, age)) = latest else {
        page.push_str("<p>No news from the captain yet.</p></body></html>");
        return page;
    };
    let game = stats.game.as_deref().unwrap_or("nothing");
    page.push_str(&format!(
        "<p>Display <b>{}</b>, playing <b>{}</b>.",
        escape(&stats.display),
        escape(game)
    ));
    if age >= STALE.as_secs() {
        page.push_str(&format!(
            " <span class=\"stale\">No news for {}.</span>",
            span(age)
        ));
    }
    page.push_str("</p><h2>Aboard</h2>");
    if stats.sailors.is_empty() {
        page.push_str("<p>No sailor is logged in.</p>");
    } else {
        page.push_str(
            "<table><tr><th>Name</th><th>For</th><th>Pixels/s</th><th>Bytes/s</th>\
             <th>Sprites</th></tr>",
        );
        for s in &stats.sailors {
            page.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                escape(&s.name),
                span(now.saturating_sub(s.since)),
                count(s.pixels_per_second),
                count(s.bytes_per_second),
                s.sprites
            ));
        }
        page.push_str("</table>");
    }
    page.push_str("<h2>All time</h2>");
    if stats.totals.is_empty() {
        page.push_str("<p>Nothing sent yet.</p>");
    } else {
        page.push_str(
            "<table><tr><th>Name</th><th>Pixels</th><th>Bytes</th><th>First seen</th>\
             <th>Last seen</th></tr>",
        );
        for t in &stats.totals {
            page.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{} ago</td><td>{} ago</td></tr>",
                escape(&t.name),
                count(t.pixels),
                count(t.bytes),
                span(now.saturating_sub(t.first)),
                span(now.saturating_sub(t.last))
            ));
        }
        page.push_str("</table>");
    }
    page.push_str("<p>The numbers are what the sailors say.</p></body></html>");
    page
}

/// `text` safe to put in HTML.
fn escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

/// A count, short: 950, 12.3 k, 4.56 M, 7.89 G.
fn count(n: u64) -> String {
    let n = n as f64;
    match n {
        n if n < 1e3 => format!("{n}"),
        n if n < 1e6 => format!("{:.1} k", n / 1e3),
        n if n < 1e9 => format!("{:.2} M", n / 1e6),
        n if n < 1e12 => format!("{:.2} G", n / 1e9),
        n => format!("{:.2} T", n / 1e12),
    }
}

/// A span of `seconds`, roughly: 42 s, 5 min, 3 h 20 min, 2 d 4 h.
fn span(seconds: u64) -> String {
    let (m, h, d) = (seconds / 60, seconds / 3600, seconds / 86400);
    match seconds {
        s if s < 60 => format!("{s} s"),
        s if s < 3600 => format!("{m} min"),
        s if s < 86400 => format!("{h} h {} min", m % 60),
        _ => format!("{d} d {} h", h % 24),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::stats::{Sailor, Total};

    #[test]
    fn only_displays_entered_are_open_to_phones() {
        let mut state = State::default();
        assert!(!state.open("hall"));
        state.displays = BTreeMap::from([("hall".to_string(), 1)]);
        assert!(state.open("hall"));
        assert!(!state.open("foyer"));
    }

    #[test]
    fn counts_offers_per_address_in_a_window() {
        let mut state = State::default();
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
    fn forgets_quiet_addresses_when_too_many() {
        let mut state = State::default();
        let start = Instant::now();
        for i in 0..MAX_ADDRESSES {
            let [_, b, c, d] = (i as u32).to_be_bytes();
            state.count_offer(IpAddr::from([10, b, c, d]), 10, start);
        }
        assert_eq!(state.offers.len(), MAX_ADDRESSES);
        state.count_offer("192.168.0.1".parse().unwrap(), 10, start + OFFER_WINDOW);
        assert_eq!(state.offers.len(), 1);
    }

    #[test]
    fn the_stats_page_shows_what_came_and_escapes_it() {
        let empty = render_stats(None, 0);
        assert!(empty.contains("No news from the captain yet."));
        let stats = Stats {
            display: "hall".into(),
            game: Some("<Pirates & co>".into()),
            sailors: vec![Sailor {
                name: "anna".into(),
                since: 1000,
                pixels_per_second: 12_345,
                bytes_per_second: 250_000,
                sprites: 3,
            }],
            totals: vec![Total {
                name: "anna".into(),
                pixels: 4_560_000,
                bytes: 91_200_000,
                first: 0,
                last: 1000,
            }],
        };
        let page = render_stats(Some((Arc::new(stats.clone()), 5)), 1000 + 3725);
        assert!(page.contains("&lt;Pirates &amp; co&gt;"));
        assert!(!page.contains("<Pirates"));
        assert!(
            page.contains(
                "<td>anna</td><td>1 h 2 min</td><td>12.3 k</td><td>250.0 k</td><td>3</td>"
            )
        );
        assert!(page.contains("<td>4.56 M</td><td>91.20 M</td>"));
        assert!(!page.contains("No news for"));
        let stale = render_stats(Some((Arc::new(stats), 90)), 0);
        assert!(stale.contains("No news for 1 min."));
        let idle = render_stats(Some((Arc::new(Stats::default()), 0)), 0);
        assert!(idle.contains("playing <b>nothing</b>"));
        assert!(idle.contains("No sailor is logged in."));
        assert!(idle.contains("Nothing sent yet."));
    }

    #[test]
    fn counts_and_spans_read_short() {
        assert_eq!(count(950), "950");
        assert_eq!(count(12_345), "12.3 k");
        assert_eq!(count(4_560_000), "4.56 M");
        assert_eq!(count(7_890_000_000), "7.89 G");
        assert_eq!(count(2_000_000_000_000), "2.00 T");
        assert_eq!(span(42), "42 s");
        assert_eq!(span(300), "5 min");
        assert_eq!(span(3600 * 3 + 1200), "3 h 20 min");
        assert_eq!(span(86400 * 2 + 3600 * 4), "2 d 4 h");
        assert_eq!(escape("a'b\"c"), "a&#39;b&quot;c");
    }
}
