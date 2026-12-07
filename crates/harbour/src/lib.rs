//! harbour: the server on the internet that serves the web app and brings
//! phones and gangways together (ADR 18). Game traffic never passes it.
//!
//! A phone posts its WebRTC offer and waits for the answer; the display's
//! gangway fetches the offer with its token and posts the answer back. HTTPS
//! is done by a reverse proxy in front.
//!
//! See `docs/development/0005-gangway-active.md`.

pub mod config;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Read;
use std::net::IpAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server};

/// The page for phones.
const PAGE: &str = include_str!("../web/index.html");

/// The largest request body taken: an offer with its candidates.
pub const MAX_BODY: usize = 64 * 1024;

/// The window in which offers from one address are counted.
pub const OFFER_WINDOW: Duration = Duration::from_secs(60);

/// Addresses remembered for counting their offers, at most; past that, the
/// ones without an offer in the window are forgotten.
const MAX_ADDRESSES: usize = 10_000;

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
    /// Offers waiting for one display's gangway.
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
    /// The displays by name, each with the token its gangway logs in with.
    pub displays: BTreeMap<String, String>,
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

/// An offer handed to the gangway.
#[derive(Debug, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    pub sdp: String,
}

/// One display's offers and answers.
#[derive(Default)]
struct Quay {
    /// Offers the gangway has not fetched yet, oldest first.
    pending: VecDeque<Offer>,
    /// Offers whose phone still waits for the answer.
    waiting: HashSet<String>,
    /// Answers the phones have not picked up yet.
    answers: HashMap<String, String>,
    /// Counts the gangway's requests for offers. Only the newest may take
    /// one: an older one may be left over from a gangway that went away,
    /// and would take an offer into a closed connection.
    docks: u64,
}

#[derive(Default)]
struct State {
    quays: HashMap<String, Quay>,
    /// When each address made its recent offers.
    offers: HashMap<IpAddr, VecDeque<Instant>>,
}

impl State {
    fn quay(&mut self, display: &str) -> &mut Quay {
        self.quays.entry(display.to_string()).or_default()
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
    state: Mutex<State>,
    changed: Condvar,
    /// Requests being served.
    active: AtomicUsize,
}

impl Harbour {
    pub fn new(settings: Settings) -> Arc<Harbour> {
        Arc::new(Harbour {
            settings,
            state: Mutex::default(),
            changed: Condvar::new(),
            active: AtomicUsize::new(0),
        })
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
}

impl Reply {
    fn json(status: u16, value: &impl Serialize) -> Reply {
        Reply {
            status,
            kind: "application/json",
            body: serde_json::to_string(value).expect("plain structs encode"),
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
        }
    }

    fn html(body: String) -> Reply {
        Reply {
            status: 200,
            kind: "text/html; charset=utf-8",
            body,
        }
    }
}

fn send(request: Request, reply: Reply) {
    let response = Response::from_string(reply.body)
        .with_status_code(reply.status)
        .with_header(header("Content-Type", reply.kind))
        .with_header(header("Cache-Control", "no-store"));
    if let Err(e) = request.respond(response) {
        eprintln!("harbour: answering a request: {e}");
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("plain ASCII headers")
}

fn route(harbour: &Harbour, request: &mut Request) -> Reply {
    let path = request.url().split('?').next().unwrap_or("").to_string();
    let parts: Vec<&str> = path.split('/').skip(1).collect();
    let known = |name: &str| harbour.settings.displays.contains_key(name);
    match (request.method(), parts.as_slice()) {
        (Method::Get, [""]) => index(harbour),
        (Method::Get, ["d", name]) if known(name) => Reply::html(PAGE.to_string()),
        (Method::Post, ["api", "offer", name]) if known(name) => offer(harbour, request, name),
        (Method::Get, ["api", "dock", name]) if known(name) => {
            if !authorised(harbour, request, name) {
                return Reply::error(403, "token");
            }
            dock(harbour, name)
        }
        (Method::Post, ["api", "answer", name, id]) if known(name) => {
            if !authorised(harbour, request, name) {
                return Reply::error(403, "token");
            }
            answer(harbour, request, name, id)
        }
        _ => Reply::error(404, "not found"),
    }
}

/// The list of displays.
fn index(harbour: &Harbour) -> Reply {
    let links: String = harbour
        .settings
        .displays
        .keys()
        .map(|name| format!("<li><a href=\"/d/{name}\">{name}</a></li>"))
        .collect();
    Reply::html(format!(
        "<!DOCTYPE html><title>pixelgischt harbour</title><ul>{links}</ul>"
    ))
}

/// Whether the request carries display `name`'s token.
fn authorised(harbour: &Harbour, request: &Request, name: &str) -> bool {
    let Some(token) = harbour.settings.displays.get(name) else {
        return false;
    };
    let expected = format!("Bearer {token}");
    let given = header_value(request, "Authorization").unwrap_or("");
    // Same time for every wrong token of the same length.
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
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
fn offer(harbour: &Harbour, request: &mut Request, display: &str) -> Reply {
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
    if state.quay(display).pending.len() >= limits.pending {
        return Reply::error(503, "too many phones at once");
    }
    if !state.count_offer(from, limits.offers, Instant::now()) {
        return Reply::error(429, "too many offers from this address");
    }
    let quay = state.quay(display);
    quay.pending.push_back(Offer {
        id: id.clone(),
        sdp,
    });
    quay.waiting.insert(id.clone());
    harbour.changed.notify_all();
    loop {
        let quay = state.quay(display);
        if let Some(answer) = quay.answers.remove(&id) {
            return Reply::json(200, &Sdp { sdp: answer });
        }
        if Instant::now() >= deadline {
            quay.pending.retain(|o| o.id != id);
            quay.waiting.remove(&id);
            return Reply::error(504, "no captain answered");
        }
        state = harbour.wait(state, deadline);
    }
}

/// The gangway waits for the next offer.
fn dock(harbour: &Harbour, display: &str) -> Reply {
    let deadline = Instant::now() + harbour.settings.timing.dock;
    let mut state = harbour.lock();
    let quay = state.quay(display);
    quay.docks += 1;
    let mine = quay.docks;
    // Older requests waiting give up.
    harbour.changed.notify_all();
    loop {
        let quay = state.quay(display);
        if quay.docks != mine {
            return Reply::empty(204);
        }
        if let Some(offer) = quay.pending.pop_front() {
            return Reply::json(200, &offer);
        }
        if Instant::now() >= deadline {
            return Reply::empty(204);
        }
        state = harbour.wait(state, deadline);
    }
}

/// The gangway's answer to offer `id`.
fn answer(harbour: &Harbour, request: &mut Request, display: &str, id: &str) -> Reply {
    let Sdp { sdp } = match body(request) {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    let mut state = harbour.lock();
    let quay = state.quay(display);
    if !quay.waiting.remove(id) {
        return Reply::error(404, "no phone waits for this answer");
    }
    quay.answers.insert(id.to_string(), sdp);
    harbour.changed.notify_all();
    Reply::json(200, &serde_json::json!({}))
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
