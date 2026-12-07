//! The link to harbour: fetch the phones' offers, post the answers back
//! (ADR 18). Only outgoing HTTP(S); harbour never calls gangway.

use std::net::IpAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::thread;
use std::time::Duration;

use pixelgischt::game::Input;
use serde::{Deserialize, Serialize};
use ureq::Agent;

use crate::link::Link;
use crate::phone;

/// The longest a request to harbour may take: its long poll and some.
const TIMEOUT: Duration = Duration::from_secs(40);

/// Waits after a failed request.
const RETRY: Duration = Duration::from_secs(2);

#[derive(Debug, thiserror::Error)]
pub enum DockError {
    #[error("harbour: {0}")]
    Http(#[from] ureq::Error),
    #[error("harbour answers {0}")]
    Status(u16),
    #[error("harbour's answer: {0}")]
    Json(#[from] serde_json::Error),
}

/// A phone's offer, as harbour hands it out.
#[derive(Debug, Deserialize)]
pub struct Offer {
    pub id: String,
    pub sdp: String,
}

#[derive(Serialize)]
struct Answer<'a> {
    sdp: &'a str,
}

/// Harbour, as one display's gangway talks to it.
pub struct Dock {
    agent: Agent,
    base: String,
    display: String,
    token: String,
}

impl Dock {
    /// `base` is harbour's URL, such as `https://harbour.example.org`.
    pub fn new(base: &str, display: &str, token: &str) -> Dock {
        Dock {
            agent: Agent::config_builder()
                .http_status_as_error(false)
                .timeout_global(Some(TIMEOUT))
                .build()
                .into(),
            base: base.trim_end_matches('/').to_string(),
            display: display.to_string(),
            token: token.to_string(),
        }
    }

    fn authorization(&self) -> String {
        format!("Bearer {}", self.token)
    }

    /// Waits for the next offer; `None` when none came in harbour's time.
    pub fn next(&self) -> Result<Option<Offer>, DockError> {
        let url = format!("{}/api/dock/{}", self.base, self.display);
        let mut response = self
            .agent
            .get(&url)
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
        let url = format!("{}/api/answer/{}/{id}", self.base, self.display);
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

/// Fetches offers until `stop` is set, and serves each phone in a thread of
/// its own, on a socket at `ip`. Players are numbered as they come, from 1.
pub fn run(dock: &Dock, ip: IpAddr, input: &Sender<Input>, stop: &Arc<AtomicBool>) {
    let players = AtomicU32::new(1);
    while !stop.load(Ordering::Relaxed) {
        let offer = match dock.next() {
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
        let player = players.fetch_add(1, Ordering::Relaxed);
        println!("gangway: player {player} at {}", link.local());
        let (input, stop) = (input.clone(), Arc::clone(stop));
        let spawned = thread::Builder::new()
            .name(format!("player-{player}"))
            .spawn(move || match phone::serve(link, player, &input, &stop) {
                Ok(()) => println!("gangway: player {player} gone"),
                Err(e) => eprintln!("gangway: player {player}: {e}"),
            });
        if let Err(e) = spawned {
            eprintln!("gangway: starting a player thread: {e}");
        }
    }
}
