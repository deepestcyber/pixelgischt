//! The link to the captain: TCP with postcard frames
//! ([`pixelgischt::gangway`]). Lost while the captain is away, input is
//! dropped: it would be stale when the captain is back.

use std::io::{BufReader, BufWriter, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use pixelgischt::game::Input;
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

/// Keeps a connection to the captain at `addr` and passes `input` on, until
/// `stop` is set or `input` closes.
pub fn run(addr: &str, input: &Receiver<Input>, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        match serve(addr, input, stop) {
            Ok(()) => return,
            Err(e) => eprintln!("gangway: captain at {addr}: {e}"),
        }
        thread::sleep(RETRY);
        // What came while the captain was away is stale.
        while input.try_recv().is_ok() {}
    }
}

/// One connection: greets the captain, then passes input on. `Ok` when
/// `stop` is set or `input` closed.
pub fn serve(addr: &str, input: &Receiver<Input>, stop: &AtomicBool) -> Result<(), CaptainError> {
    let stream = TcpStream::connect(addr).map_err(ProtocolError::from)?;
    let mut from = BufReader::new(stream.try_clone().map_err(ProtocolError::from)?);
    let mut to = BufWriter::new(stream);
    write_frame(&mut to, &Hail::Hello { version: VERSION })?;
    to.flush().map_err(ProtocolError::from)?;
    match read_frame::<Signal>(&mut from)? {
        Some(Signal::Welcome) => println!("gangway: the captain at {addr} welcomes us"),
        Some(Signal::Refused { reason }) => return Err(CaptainError::Refused(reason)),
        None => return Err(CaptainError::Closed),
    }
    loop {
        match input.recv_timeout(Duration::from_millis(200)) {
            Ok(event) => {
                write_frame(&mut to, &Hail::Input(event))?;
                // Whatever else is ready goes in the same write.
                while let Ok(event) = input.try_recv() {
                    write_frame(&mut to, &Hail::Input(event))?;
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
