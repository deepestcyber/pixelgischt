//! The link to the captain: TCP with postcard frames
//! ([`pixelgischt::gangway`]). The captain names its displays and its tick
//! rate when it welcomes gangway, then sends the controller of each game.
//! Lost while the captain is away, what the players do is dropped: it would
//! be stale when the captain is back.

use std::io::{BufReader, BufWriter, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::thread;
use std::time::Duration;

use pixelgischt::gangway::{Hail, Signal, VERSION};
use pixelgischt::protocol::{ProtocolError, read_frame, write_frame};

use crate::board::Board;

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
    #[error("the captain said {0:?} out of turn")]
    OutOfTurn(Box<Signal>),
}

/// Keeps a connection to the captain at `addr` and passes `hails` on, until
/// `stop` is set or `hails` closes. What the captain says goes on `board`.
pub fn run(addr: &str, hails: &Receiver<Hail>, board: &Board, stop: &AtomicBool) {
    while !stop.load(Ordering::Relaxed) {
        match serve(addr, hails, board, stop) {
            Ok(()) => return,
            Err(e) => eprintln!("gangway: captain at {addr}: {e}"),
        }
        thread::sleep(RETRY);
        // What came while the captain was away is stale.
        while hails.try_recv().is_ok() {}
    }
}

/// One connection: greets the captain, notes what it says, and passes
/// `hails` on. `Ok` when `stop` is set or `hails` closed.
pub fn serve(
    addr: &str,
    hails: &Receiver<Hail>,
    board: &Board,
    stop: &AtomicBool,
) -> Result<(), CaptainError> {
    let stream = TcpStream::connect(addr).map_err(ProtocolError::from)?;
    let mut from = BufReader::new(stream.try_clone().map_err(ProtocolError::from)?);
    let mut to = BufWriter::new(stream.try_clone().map_err(ProtocolError::from)?);
    write_frame(&mut to, &Hail::Hello { version: VERSION })?;
    to.flush().map_err(ProtocolError::from)?;
    match read_frame::<Signal>(&mut from)? {
        Some(Signal::Welcome { displays, rate }) => {
            println!(
                "gangway: the captain at {addr} welcomes us; displays {}; {rate} ticks a second",
                displays.join(", ")
            );
            board.welcome(displays, rate);
        }
        Some(Signal::Refused { reason }) => return Err(CaptainError::Refused(reason)),
        Some(other) => return Err(CaptainError::OutOfTurn(Box::new(other))),
        None => return Err(CaptainError::Closed),
    }
    let done = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let heard = listen(&mut from, board);
            done.store(true, Ordering::Relaxed);
            heard
        });
        let passed = pass(&mut to, hails, stop, &done);
        // Ends the reader's read, should the captain still be there.
        let _ = stream.shutdown(Shutdown::Both);
        let heard = reader.join().expect("the reader does not panic");
        // Shut down from this side, the read ends: no news.
        match passed {
            Ok(()) => Ok(()),
            Err(e) => heard.and(Err(e)),
        }
    })
}

/// Notes what the captain sends, until it goes.
fn listen(from: &mut BufReader<TcpStream>, board: &Board) -> Result<(), CaptainError> {
    loop {
        match read_frame::<Signal>(from)? {
            Some(Signal::Controller {
                controller,
                pictures,
            }) => board.post(controller, pictures),
            Some(Signal::Rig(rig)) => board.rig(rig),
            Some(Signal::Status(status)) => board.status(status),
            Some(Signal::Stats(stats)) => board.stats(stats),
            Some(other) => return Err(CaptainError::OutOfTurn(Box::new(other))),
            None => return Err(CaptainError::Closed),
        }
    }
}

/// Passes `hails` on until `stop` is set, `hails` closes or the captain is
/// `done`.
fn pass(
    to: &mut impl Write,
    hails: &Receiver<Hail>,
    stop: &AtomicBool,
    done: &AtomicBool,
) -> Result<(), CaptainError> {
    loop {
        if done.load(Ordering::Relaxed) {
            return Err(CaptainError::Closed);
        }
        match hails.recv_timeout(Duration::from_millis(200)) {
            Ok(hail) => {
                write_frame(to, &hail)?;
                // Whatever else is ready goes in the same write.
                while let Ok(hail) = hails.try_recv() {
                    write_frame(to, &hail)?;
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
