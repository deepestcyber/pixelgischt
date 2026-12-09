//! The link to harbour: fetch the phones' offers, post the answers back
//! (ADR 18). Only outgoing HTTP(S); harbour never calls gangway. Each
//! request for offers names the captain's displays, so harbour knows them.
//! The sailors' statistics go to harbour too (ADR 21).

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use pixelgischt::gangway::Hail;
use pixelgischt::stats::Stats;
use serde::{Deserialize, Serialize};
use ureq::Agent;

use crate::board::{Board, Tickets};
use crate::link::Link;
use crate::phone;

/// The longest a request to harbour may take: its long poll and some.
const TIMEOUT: Duration = Duration::from_secs(40);

/// Waits after a failed request.
const RETRY: Duration = Duration::from_secs(2);

/// Waits while the captain has not named its displays.
const UNNAMED: Duration = Duration::from_millis(200);

/// How often the sailors' statistics go to harbour, at most.
pub const STATS_INTERVAL: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum DockError {
    #[error("harbour: {0}")]
    Http(#[from] ureq::Error),
    #[error("harbour answers {0}")]
    Status(u16),
    #[error("harbour's answer: {0}")]
    Json(#[from] serde_json::Error),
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

/// Harbour, as gangway talks to it.
#[derive(Clone)]
pub struct Dock {
    agent: Agent,
    base: String,
    token: String,
}

impl Dock {
    /// `base` is harbour's URL, such as `https://harbour.example.org`.
    pub fn new(base: &str, token: &str) -> Dock {
        Dock {
            agent: Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(TIMEOUT))
                .build()
                .into(),
            base: base.trim_end_matches('/').to_string(),
            token: token.to_string(),
        }
    }

    fn authorization(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// Waits for the next offer for one of `displays`; `None` when none
    /// came in harbour's time.
    pub fn next(&self, displays: &[String]) -> Result<Option<Offer>, DockError> {
        let url = format!("{}/api/dock", self.base);
        let mut request = self.agent.get(&url);
        for display in displays {
            request = request.query("display", display);
        }
        let mut response = request
            .header("Authorization", &self.authorization())
            .call()?;
        match response.status().as_u16() {
            200 => Ok(Some(serde_json::from_str(
                &response.body_mut().read_to_string()?,
            )?)),
            204 => Ok(None),
            status => Err(DockError::Status(status)),
        }
    }

    /// Posts the answer to offer `id`; false when its phone no longer waits.
    pub fn answer(&self, id: &str, sdp: &str) -> Result<bool, DockError> {
        let url = format!("{}/api/answer/{id}", self.base);
        let body = serde_json::to_string(&Answer { sdp })?;
        let response = self
            .agent
            .post(&url)
            .header("Authorization", &self.authorization())
            .header("Content-Type", "application/json")
            .send(&body)?;
        match response.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(DockError::Status(status)),
        }
    }
}

impl Dock {
    /// Has harbour redeem an operator ticket a phone sent (ADR 28): the
    /// admin whose it is, or none when it does not count for this
    /// installation, or no longer.
    pub fn operator(&self, ticket: &str) -> Result<Option<String>, DockError> {
        #[derive(Deserialize)]
        struct Redeemed {
            admin: String,
        }
        let url = format!("{}/api/operator", self.base);
        let body = serde_json::to_string(&serde_json::json!({ "ticket": ticket }))?;
        let mut response = self
            .agent
            .post(&url)
            .header("Authorization", &self.authorization())
            .header("Content-Type", "application/json")
            .send(&body)?;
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

    /// Posts the sailors' statistics; false when harbour takes none, as an
    /// older one.
    pub fn stats(&self, stats: &Stats) -> Result<bool, DockError> {
        let url = format!("{}/api/stats", self.base);
        let body = serde_json::to_string(stats)?;
        let response = self
            .agent
            .post(&url)
            .header("Authorization", &self.authorization())
            .header("Content-Type", "application/json")
            .send(&body)?;
        match response.status().as_u16() {
            200 => Ok(true),
            404 => Ok(false),
            status => Err(DockError::Status(status)),
        }
    }
}

/// Posts the sailors' statistics on `board` to harbour each time they
/// came, at most every `interval`, until `stop` is set.
pub fn report(dock: &Dock, board: &Board, interval: Duration, stop: &AtomicBool) {
    let mut sent = 0;
    let mut refused = false;
    while !stop.load(Ordering::Relaxed) {
        if let (n, Some(stats)) = board.latest_stats()
            && n != sent
        {
            match dock.stats(&stats) {
                Ok(true) => {
                    sent = n;
                    refused = false;
                }
                Ok(false) => {
                    // Once is enough to say.
                    if !refused {
                        eprintln!("gangway: harbour takes no statistics");
                    }
                    refused = true;
                    sent = n;
                }
                Err(e) => eprintln!("gangway: posting the statistics: {e}"),
            }
        }
        // Short naps, so stopping does not wait a whole interval.
        let next = std::time::Instant::now() + interval;
        while std::time::Instant::now() < next && !stop.load(Ordering::Relaxed) {
            thread::sleep(UNNAMED.min(interval));
        }
    }
}

/// Fetches offers for the displays the captain named on `board` until
/// `stop` is set, and serves each phone in a thread of its own, on a socket
/// at `ip`. A phone becomes a player by its ticket, when it says hello.
pub fn run(
    dock: &Dock,
    ip: IpAddr,
    board: &Arc<Board>,
    hails: &Sender<Hail>,
    stop: &Arc<AtomicBool>,
) {
    let tickets = Arc::new(Tickets::new());
    while !stop.load(Ordering::Relaxed) {
        let names = board.displays();
        if names.is_empty() {
            thread::sleep(UNNAMED);
            continue;
        }
        let offer = match dock.next(&names) {
            Ok(Some(offer)) => offer,
            Ok(None) => continue,
            Err(e) => {
                eprintln!("gangway: {e}");
                thread::sleep(RETRY);
                continue;
            }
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
        let (board, tickets, hails, stop, dock) = (
            Arc::clone(board),
            Arc::clone(&tickets),
            hails.clone(),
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
                match phone::serve(link, &display, &board, &tickets, &hails, &operator, &stop) {
                    Ok(()) => println!("gangway: the phone served at {at} is gone"),
                    Err(e) => eprintln!("gangway: the phone served at {at}: {e}"),
                }
            });
        if let Err(e) = spawned {
            eprintln!("gangway: starting a player thread: {e}");
        }
    }
}
