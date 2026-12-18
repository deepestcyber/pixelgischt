//! One run: drydock, then the captain once drydock takes Pixelflut, then
//! the sailors once the captain takes them; their output passed through
//! with their names, the phones' page with its QR code whenever the
//! captain opens a dev route, and all stopped on Ctrl+C or when one ends.

use std::io::Write;
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use crate::config::Config;
use crate::fleet::{Event, Fleet};
use crate::qr;

/// How long each child may take to be up.
const UP: Duration = Duration::from_secs(30);

/// How long children told to stop by Ctrl+C may take to end.
const GRACE: Duration = Duration::from_secs(3);

/// What the captain says when it opened a dev route (ADR 42).
const PAGE: &str = "captain: phones play at ";

/// What the captain says once it takes sailors, its display answering.
const READY: &str = "; sailors log in at ";

/// How a child shows it is up.
#[derive(Clone, Copy)]
enum Ready {
    /// It takes connections at this address.
    Takes(SocketAddr),
    /// It says a line with this in it.
    Says(&'static str),
}

/// How a run ended.
#[derive(Debug, PartialEq, Eq)]
pub enum Ended {
    /// On Ctrl+C.
    Stopped,
    /// Child `0` ended, or did not come up; the others were stopped.
    Child(String),
}

/// The page of a dev route, if the captain says it opened one in `line`.
pub fn page(line: &str) -> Option<&str> {
    line.strip_prefix(PAGE).map(str::trim)
}

/// Runs the fleet as `config` says, with the binaries found from `own`,
/// shipyard's own path; events come on `events`, Ctrl+C included, and what
/// is said goes to `out`.
pub fn run(
    config: &Config,
    own: &Path,
    fleet: &mut Fleet,
    events: &Receiver<Event>,
    out: &mut dyn Write,
) -> Result<Ended, String> {
    let ports = config.ports();
    let local = |port: u16| SocketAddr::from(([127, 0, 0, 1], port));
    let launch = |fleet: &mut Fleet, name: &str, args: Vec<std::ffi::OsString>| {
        fleet
            .launch(name, &config.binary(own, name), &args)
            .map_err(|e| format!("starting {name}: {e}"))
    };
    launch(fleet, "drydock", config.drydock())?;
    if let Some(ended) = up(events, out, Ready::Takes(local(ports.display)), "drydock")? {
        fleet.stop(GRACE);
        return Ok(ended);
    }
    launch(fleet, "captain", config.captain())?;
    // Once its display answers; it says so. Knocking at its port would
    // be a sailor that does not log in.
    if let Some(ended) = up(events, out, Ready::Says(READY), "captain")? {
        fleet.stop(GRACE);
        return Ok(ended);
    }
    for n in 1..=config.sailors {
        let name = format!("sailor-{n}");
        fleet
            .launch(&name, &config.binary(own, "sailor"), &config.sailor(n))
            .map_err(|e| format!("starting {name}: {e}"))?;
    }
    loop {
        let event = events.recv().map_err(|_| "no more events".to_string())?;
        if let Some(ended) = tell(out, event)? {
            fleet.stop(GRACE);
            return Ok(ended);
        }
    }
}

/// Tells `event` on `out`: what a child said, with its name, and the
/// phones' page with its QR code; how the run ends, if it does.
fn tell(out: &mut dyn Write, event: Event) -> Result<Option<Ended>, String> {
    let wrote = |e: std::io::Error| format!("writing: {e}");
    match event {
        Event::Said { name, line } => {
            writeln!(out, "{name:>9} | {line}").map_err(wrote)?;
            if name == "captain"
                && let Some(page) = page(&line)
            {
                let code = qr::render(page)?;
                writeln!(out, "\nshipyard: phones play at {page}\n\n{code}").map_err(wrote)?;
            }
            Ok(None)
        }
        Event::Ended(name) => {
            writeln!(out, "shipyard: {name} ended; stopping all").map_err(wrote)?;
            Ok(Some(Ended::Child(name)))
        }
        Event::Stop => {
            writeln!(out, "shipyard: stopping all").map_err(wrote)?;
            Ok(Some(Ended::Stopped))
        }
    }
}

/// Waits until child `name` is `ready`, telling events meanwhile; how the
/// run ends instead, if it does.
fn up(
    events: &Receiver<Event>,
    out: &mut dyn Write,
    ready: Ready,
    name: &str,
) -> Result<Option<Ended>, String> {
    let until = Instant::now() + UP;
    loop {
        if let Ready::Takes(at) = ready
            && TcpStream::connect_timeout(&at, Duration::from_millis(200)).is_ok()
        {
            return Ok(None);
        }
        if Instant::now() >= until {
            writeln!(out, "shipyard: {name} is not up after {UP:?}; stopping all")
                .map_err(|e| format!("writing: {e}"))?;
            return Ok(Some(Ended::Child(name.to_string())));
        }
        match events.recv_timeout(Duration::from_millis(100)) {
            Ok(event) => {
                let says = match (&event, ready) {
                    (Event::Said { name: who, line }, Ready::Says(what)) => {
                        who == name && line.contains(what)
                    }
                    _ => false,
                };
                if let Some(ended) = tell(out, event)? {
                    return Ok(Some(ended));
                }
                if says {
                    return Ok(None);
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Err("no more events".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_captains_page_is_found_in_its_line() {
        assert_eq!(
            page("captain: phones play at https://h.example/dev/0123456789abcdef"),
            Some("https://h.example/dev/0123456789abcdef")
        );
        assert_eq!(page("captain: dev mode, the phones through …"), None);
    }

    #[test]
    fn lines_go_out_with_their_name_and_the_page_with_its_code() {
        let mut out = Vec::new();
        let said = |name: &str, line: &str| Event::Said {
            name: name.into(),
            line: line.into(),
        };
        assert_eq!(tell(&mut out, said("sailor-1", "hello")), Ok(None));
        assert_eq!(
            tell(
                &mut out,
                said(
                    "captain",
                    "captain: phones play at https://h.example/dev/ab"
                )
            ),
            Ok(None)
        );
        // Another said it: no code.
        assert_eq!(
            tell(
                &mut out,
                said("drydock", "captain: phones play at https://x")
            ),
            Ok(None)
        );
        let text = String::from_utf8(out).expect("text");
        assert!(text.starts_with(" sailor-1 | hello\n"), "{text}");
        assert!(text.contains("shipyard: phones play at https://h.example/dev/ab"));
        assert_eq!(text.matches("shipyard: phones play at").count(), 1);
        assert!(text.contains('█'));
        let mut out = Vec::new();
        assert_eq!(
            tell(&mut out, Event::Ended("captain".into())),
            Ok(Some(Ended::Child("captain".into())))
        );
        assert_eq!(tell(&mut out, Event::Stop), Ok(Some(Ended::Stopped)));
    }
}
