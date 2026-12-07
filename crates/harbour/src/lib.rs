//! harbour: the server on the internet that serves the web app and brings
//! phones and gangways together (ADR 18). Game traffic never passes it.
//!
//! A phone posts its WebRTC offer and waits for the answer; the display's
//! gangway fetches the offer with its token and posts the answer back. HTTPS
//! is done by a reverse proxy in front.
//!
//! See `docs/development/0005-gangway-active.md`.

pub mod config;

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tiny_http::{Header, Method, Request, Response, Server};

/// The page for phones.
const PAGE: &str = include_str!("../web/index.html");

/// The largest request body taken: an offer with its candidates.
pub const MAX_BODY: usize = 64 * 1024;

/// Offers waiting for the gangway at most; more are turned away.
pub const MAX_PENDING: usize = 32;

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

/// What harbour serves: one display, whose gangway logs in with `token`.
#[derive(Clone, Debug)]
pub struct Settings {
    pub display: String,
    pub token: String,
    pub timing: Timing,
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

#[derive(Default)]
struct State {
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

/// The state shared by all requests.
pub struct Harbour {
    settings: Settings,
    state: Mutex<State>,
    changed: Condvar,
}

impl Harbour {
    pub fn new(settings: Settings) -> Arc<Harbour> {
        Arc::new(Harbour {
            settings,
            state: Mutex::default(),
            changed: Condvar::new(),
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

/// Serves requests until the server ends, each in a thread of its own: phones
/// and gangway wait in their requests.
pub fn serve(server: Server, harbour: &Arc<Harbour>) {
    for request in server.incoming_requests() {
        let harbour = Arc::clone(harbour);
        let spawned = thread::Builder::new()
            .name("request".into())
            .spawn(move || respond(&harbour, request));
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

fn respond(harbour: &Harbour, mut request: Request) {
    let reply = route(harbour, &mut request);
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
    let display = harbour.settings.display.as_str();
    match (request.method(), parts.as_slice()) {
        (Method::Get, [""]) => Reply::html(format!(
            "<!DOCTYPE html><title>pixelgischt harbour</title>\
             <p><a href=\"/d/{display}\">{display}</a></p>"
        )),
        (Method::Get, ["d", name]) if *name == display => Reply::html(PAGE.to_string()),
        (Method::Post, ["api", "offer", name]) if *name == display => offer(harbour, request),
        (Method::Get, ["api", "dock", name]) if *name == display => {
            if !authorised(harbour, request) {
                return Reply::error(403, "token");
            }
            dock(harbour)
        }
        (Method::Post, ["api", "answer", name, id]) if *name == display => {
            if !authorised(harbour, request) {
                return Reply::error(403, "token");
            }
            answer(harbour, request, id)
        }
        _ => Reply::error(404, "not found"),
    }
}

/// Whether the request carries the display's token.
fn authorised(harbour: &Harbour, request: &Request) -> bool {
    let expected = format!("Bearer {}", harbour.settings.token);
    let given = request
        .headers()
        .iter()
        .find(|h| h.field.equiv("Authorization"))
        .map(|h| h.value.as_str())
        .unwrap_or("");
    // Same time for every wrong token of the same length.
    given.len() == expected.len()
        && given
            .bytes()
            .zip(expected.bytes())
            .fold(0, |diff, (a, b)| diff | (a ^ b))
            == 0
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
fn offer(harbour: &Harbour, request: &mut Request) -> Reply {
    let Sdp { sdp } = match body(request) {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    let id = format!("{:016x}", rand::random::<u64>());
    let deadline = Instant::now() + harbour.settings.timing.answer;
    let mut state = harbour.lock();
    if state.pending.len() >= MAX_PENDING {
        return Reply::error(503, "too many phones at once");
    }
    state.pending.push_back(Offer {
        id: id.clone(),
        sdp,
    });
    state.waiting.insert(id.clone());
    harbour.changed.notify_all();
    loop {
        if let Some(answer) = state.answers.remove(&id) {
            return Reply::json(200, &Sdp { sdp: answer });
        }
        if Instant::now() >= deadline {
            state.pending.retain(|o| o.id != id);
            state.waiting.remove(&id);
            return Reply::error(504, "no captain answered");
        }
        state = harbour.wait(state, deadline);
    }
}

/// The gangway waits for the next offer.
fn dock(harbour: &Harbour) -> Reply {
    let deadline = Instant::now() + harbour.settings.timing.dock;
    let mut state = harbour.lock();
    state.docks += 1;
    let mine = state.docks;
    // Older requests waiting give up.
    harbour.changed.notify_all();
    loop {
        if state.docks != mine {
            return Reply::empty(204);
        }
        if let Some(offer) = state.pending.pop_front() {
            return Reply::json(200, &offer);
        }
        if Instant::now() >= deadline {
            return Reply::empty(204);
        }
        state = harbour.wait(state, deadline);
    }
}

/// The gangway's answer to offer `id`.
fn answer(harbour: &Harbour, request: &mut Request, id: &str) -> Reply {
    let Sdp { sdp } = match body(request) {
        Ok(sdp) => sdp,
        Err(reply) => return reply,
    };
    let mut state = harbour.lock();
    if !state.waiting.remove(id) {
        return Reply::error(404, "no phone waits for this answer");
    }
    state.answers.insert(id.to_string(), sdp);
    harbour.changed.notify_all();
    Reply::json(200, &serde_json::json!({}))
}
