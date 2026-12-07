//! The link to the captain: TCP with postcard frames
//! ([`pixelgischt::gangway`]). The captain names its displays when it
//! welcomes gangway. Lost while the captain is away, what the players do is
//! dropped: it would be stale when the captain is back.

use std::io::{BufReader, BufWriter, Write};
use std::net::TcpStream;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use pixelgischt::gangway::{Hail, Signal, VERSION};
use pixelgischt::protocol::{ProtocolError, read_frame, write_frame};

/// Waits between attempts to reach the captain.
const RETRY: Duration = Duration::from_secs(1);

#[derive(Debug, thiserror::Error)]
pub enum CaptainError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("the captain refused: {0}")]
    Refused(String),
    #[error("the captain closed the connection")]
    Closed,
}

/// Keeps a connection to the captain at `addr` and passes `hails` on, until
/// `stop` is set or `hails` closes. The captain's displays go into
/// `displays`.
pub fn run(addr: &str, hails: &Receiver<Hail>, displays: &Mutex<Vec<String>>, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        match serve(addr, hails, displays, stop) {
            Ok(()) => return,
            Err(e) => eprintln!("gangway: captain at {addr}: {e}"),
        }
        thread::sleep(RETRY);
        // What came while the captain was away is stale.
        while hails.try_recv().is_ok() {}
    }
}

/// One connection: greets the captain, notes its displays, then passes
/// `hails` on. `Ok` when `stop` is set or `hails` closed.
pub fn serve(
    addr: &str,
    hails: &Receiver<Hail>,
    displays: &Mutex<Vec<String>>,
    stop: &AtomicBool,
) -> Result<(), CaptainError> {
    let stream = TcpStream::connect(addr).map_err(ProtocolError::from)?;
    let mut from = BufReader::new(stream.try_clone().map_err(ProtocolError::from)?);
    let mut to = BufWriter::new(stream);
    write_frame(&mut to, &Hail::Hello { version: VERSION })?;
    to.flush().map_err(ProtocolError::from)?;
    match read_frame::<Signal>(&mut from)? {
        Some(Signal::Welcome { displays: names }) => {
            println!(
                "gangway: the captain at {addr} welcomes us; displays {}",
                names.join(", ")
            );
            *displays.lock().unwrap_or_else(|e| e.into_inner()) = names;
        }
        Some(Signal::Refused { reason }) => return Err(CaptainError::Refused(reason)),
        None => return Err(CaptainError::Closed),
    }
    loop {
        match hails.recv_timeout(Duration::from_millis(200)) {
            Ok(hail) => {
                write_frame(&mut to, &hail)?;
                // Whatever else is ready goes in the same write.
                while let Ok(hail) = hails.try_recv() {
                    write_frame(&mut to, &hail)?;
                }
                to.flush().map_err(ProtocolError::from)?;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
    }
}
