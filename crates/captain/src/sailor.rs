//! One sailor, as the captain serves it: login, then every batch of the crew,
//! and pongs for its pings, until it goes or falls silent
//! (`docs/protocol.md`).

use std::io::{self, BufReader, BufWriter, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use pixelgischt::link::Link;
use pixelgischt::protocol::{
    MAX_REPORT, Order, ProtocolError, Report, VERSION, check_sailor_name, read_frame_within,
    write_frame,
};

use crate::crew::{Crew, Joined, SailorId};
use crate::logbook::Logbook;

/// How often the batch writer looks whether to stop.
const LOOK: Duration = Duration::from_millis(50);

#[derive(Debug, thiserror::Error)]
pub enum SailorError {
    #[error("talking to the sailor: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the sailor did not start with Hello")]
    NoHello,
    #[error("the sailor speaks protocol version {0}")]
    Version(u32),
    #[error("{0}")]
    Name(String),
    #[error("the sailor said Hello again")]
    HelloAgain,
    #[error("the crew is full")]
    Full,
    #[error("the sailor fell silent")]
    Silent,
    #[error("the sailor came without TLS, which is not taken with harbour")]
    Plain,
}

impl From<io::Error> for SailorError {
    fn from(e: io::Error) -> SailorError {
        SailorError::Protocol(e.into())
    }
}

/// Serves the sailor on `link` until `stop` is set, the sailor closes the
/// connection, or it falls `silent` that long:
/// [`SILENCE`](pixelgischt::protocol::SILENCE), shorter in tests. The sailor
/// draws on the crew's display, and is told when the crew moves. `board`
/// is asked once its hello is right whether it may join; when not, it is
/// refused. What it sends is at most [`MAX_REPORT`] bytes a frame.
pub fn serve(
    link: Link,
    crew: &Crew,
    logbook: &Logbook,
    silent: Duration,
    board: &dyn Fn() -> bool,
    stop: &AtomicBool,
) -> Result<(), SailorError> {
    link.socket().set_read_timeout(Some(silent))?;
    // Pongs and batches go out at once, not held back to fill a packet.
    link.socket().set_nodelay(true)?;
    let mut input = BufReader::new(link.reader()?);
    let out = Mutex::new(BufWriter::new(link.writer()?));
    let refuse = |reason: String| -> Result<(), SailorError> {
        let mut out = lock(&out);
        write_frame(&mut *out, &Order::Refused { reason })?;
        out.flush()?;
        Ok(())
    };
    let (seed, name) = match read_frame_within::<Report>(&mut input, MAX_REPORT).map_err(silence)? {
        Some(Report::Hello { version, .. }) if version != VERSION => {
            refuse(format!("protocol version {VERSION} only"))?;
            return Err(SailorError::Version(version));
        }
        Some(Report::Hello { seed, name, .. }) => match check_sailor_name(&name) {
            Ok(()) => (seed, name),
            Err(reason) => {
                refuse(reason.clone())?;
                return Err(SailorError::Name(reason));
            }
        },
        _ => return Err(SailorError::NoHello),
    };
    if !board() {
        refuse("the crew is full; try again later".into())?;
        return Err(SailorError::Full);
    }
    // Joined first, so that a move of the crew after the welcome reaches
    // the sailor.
    let joined = crew.join(seed, &name);
    let welcomed = {
        let mut out = lock(&out);
        let station = &joined.station;
        write_frame(
            &mut *out,
            &Order::Welcome {
                display: station.display.clone(),
                width: station.size.0,
                height: station.size.1,
            },
        )
        .and_then(|()| Ok(out.flush()?))
    };
    if let Err(e) = welcomed {
        crew.leave(joined.id);
        return Err(e.into());
    }
    if joined.twin {
        eprintln!(
            "captain: another sailor has seed {seed}: the two send their pixels in the same order"
        );
    }
    let id = joined.id;
    let gone = AtomicBool::new(false);
    let served = thread::scope(|scope| {
        let listener = scope.spawn(|| {
            let heard = listen(&mut input, &out, crew, logbook, (id, &name));
            gone.store(true, Ordering::Relaxed);
            heard
        });
        let sailed = sail(&out, joined, stop, &gone);
        // Ends the listener's read, should the sailor still be there.
        link.shutdown();
        let heard = listener.join().expect("the listener does not panic");
        sailed?;
        match heard {
            // Shut down from this side, the read fails: no news.
            Err(_) if stop.load(Ordering::Relaxed) => Ok(()),
            heard => heard,
        }
    });
    crew.leave(id);
    served
}

/// Turns away a sailor that came without TLS while the captain works with
/// harbour, which hands every sailor the captain's pin: answers its Hello
/// with `Refused`, so that it learns why.
pub fn refuse_plain(link: Link, silent: Duration) -> Result<(), SailorError> {
    link.socket().set_read_timeout(Some(silent))?;
    let mut input = BufReader::new(link.reader()?);
    // Read first: closing on an unread Hello may reset the connection
    // before the sailor reads the reason.
    if !matches!(
        read_frame_within::<Report>(&mut input, MAX_REPORT).map_err(silence)?,
        Some(Report::Hello { .. })
    ) {
        return Err(SailorError::NoHello);
    }
    let mut out = BufWriter::new(link.writer()?);
    write_frame(
        &mut out,
        &Order::Refused {
            reason: "the captain takes sailors only with TLS; follow harbour, or give --pin".into(),
        },
    )?;
    out.flush()?;
    link.shutdown();
    Err(SailorError::Plain)
}

/// Answers the pings of sailor `id` and takes its tallies and watches, the
/// watches into `logbook` too, until it closes the connection or falls
/// silent.
fn listen(
    input: &mut impl io::Read,
    out: &Mutex<impl Write>,
    crew: &Crew,
    logbook: &Logbook,
    (id, name): (SailorId, &str),
) -> Result<(), SailorError> {
    loop {
        match read_frame_within::<Report>(input, MAX_REPORT).map_err(silence)? {
            None => return Ok(()),
            Some(Report::Ping { sent }) => {
                let mut out = lock(out);
                write_frame(
                    &mut *out,
                    &Order::Pong {
                        sent,
                        time: crew.now(),
                    },
                )?;
                out.flush()?;
            }
            Some(Report::Tally { pixels, bytes }) => crew.tally(id, pixels, bytes),
            Some(Report::Watch(watch)) => {
                logbook.sailor(name, &watch);
                crew.watch(id, watch);
            }
            Some(Report::Hello { .. }) => return Err(SailorError::HelloAgain),
        }
    }
}

/// Sends the state so far, then every batch, until `stop` is set or the
/// sailor is `gone`.
fn sail(
    out: &Mutex<impl Write>,
    joined: Joined,
    stop: &AtomicBool,
    gone: &AtomicBool,
) -> Result<(), SailorError> {
    let Joined { batches, state, .. } = joined;
    let mut batch = state;
    loop {
        {
            let mut out = lock(out);
            for order in batch.iter() {
                write_frame(&mut *out, order)?;
            }
            out.flush()?;
        }
        batch = loop {
            if stop.load(Ordering::Relaxed) || gone.load(Ordering::Relaxed) {
                return Ok(());
            }
            match batches.recv_timeout(LOOK) {
                Ok(batch) => break batch,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return Ok(()),
            }
        };
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A writer stays usable after a panic elsewhere.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// A read that timed out means the sailor fell silent.
fn silence(e: ProtocolError) -> SailorError {
    match e {
        ProtocolError::Io(io)
            if matches!(
                io.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            SailorError::Silent
        }
        e => SailorError::Protocol(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::Station;
    use pixelgischt::protocol::{Watch, read_frame};
    use std::net::{TcpListener, TcpStream};
    use std::sync::Arc;
    use std::time::Instant;

    fn crew() -> Arc<Crew> {
        Arc::new(Crew::new(
            Instant::now(),
            Station {
                name: "wall".into(),
                display: "wall:1337".into(),
                size: (100, 40),
            },
        ))
    }

    /// Serves one sailor on a local connection; returns the sailor's end
    /// and the serving thread.
    fn muster(
        crew: Arc<Crew>,
        stop: Arc<AtomicBool>,
    ) -> (TcpStream, thread::JoinHandle<Result<(), SailorError>>) {
        muster_logged(crew, Arc::new(Logbook::new()), stop)
    }

    /// The same, writing to `logbook`.
    fn muster_logged(
        crew: Arc<Crew>,
        logbook: Arc<Logbook>,
        stop: Arc<AtomicBool>,
    ) -> (TcpStream, thread::JoinHandle<Result<(), SailorError>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            serve(
                Link::plain(stream),
                &crew,
                &logbook,
                Duration::from_millis(200),
                &|| true,
                &stop,
            )
        });
        let sailor = TcpStream::connect(addr).unwrap();
        sailor
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        (sailor, handle)
    }

    fn hello(sailor: &mut TcpStream, version: u32) {
        hello_as(sailor, version, "deck");
    }

    fn hello_as(sailor: &mut TcpStream, version: u32, name: &str) {
        let name = name.to_string();
        write_frame(
            sailor,
            &Report::Hello {
                version,
                seed: 1,
                name,
            },
        )
        .unwrap();
    }

    fn next(sailor: &mut TcpStream) -> Order {
        read_frame(sailor).unwrap().unwrap()
    }

    #[test]
    fn welcomes_a_sailor_and_sends_the_crews_batches() {
        let crew = crew();
        crew.order(3, vec![Order::Remove { sprite: 1 }], &[]);
        let stop = Arc::new(AtomicBool::new(false));
        let (mut sailor, handle) = muster(Arc::clone(&crew), Arc::clone(&stop));
        hello(&mut sailor, VERSION);
        assert!(matches!(
            next(&mut sailor),
            Order::Welcome {
                width: 100,
                height: 40,
                ..
            }
        ));
        // The state so far: nothing yet.
        assert!(matches!(next(&mut sailor), Order::Tick { n: 3, .. }));
        while crew.sailors() == 0 {
            thread::sleep(Duration::from_millis(1));
        }
        crew.order(4, vec![Order::Clear], &[]);
        assert_eq!(next(&mut sailor), Order::Clear);
        assert!(matches!(next(&mut sailor), Order::Tick { n: 4, .. }));
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn tells_the_sailor_when_the_crew_moves() {
        let crew = crew();
        let stop = Arc::new(AtomicBool::new(false));
        let (mut sailor, handle) = muster(Arc::clone(&crew), Arc::clone(&stop));
        hello(&mut sailor, VERSION);
        assert!(matches!(
            next(&mut sailor),
            Order::Welcome { display, .. } if display == "wall:1337"
        ));
        assert!(matches!(next(&mut sailor), Order::Tick { .. }));
        crew.moved(Station {
            name: "foyer".into(),
            display: "foyer:1234".into(),
            size: (32, 16),
        });
        assert_eq!(
            next(&mut sailor),
            Order::Moved {
                display: "foyer:1234".into(),
                width: 32,
                height: 16
            }
        );
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn answers_pings() {
        let crew = crew();
        let (mut sailor, handle) = muster(crew, Arc::new(AtomicBool::new(false)));
        hello(&mut sailor, VERSION);
        write_frame(&mut sailor, &Report::Ping { sent: 77 }).unwrap();
        let pong = loop {
            if let Order::Pong { sent, .. } = next(&mut sailor) {
                break sent;
            }
        };
        assert_eq!(pong, 77);
        drop(sailor);
        handle.join().unwrap().unwrap();
    }

    #[test]
    fn refuses_plain_sailors_with_a_reason() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            refuse_plain(Link::plain(stream), Duration::from_millis(200))
        });
        let mut sailor = TcpStream::connect(addr).unwrap();
        sailor
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        hello(&mut sailor, VERSION);
        assert!(matches!(
            next(&mut sailor),
            Order::Refused { reason } if reason.contains("TLS")
        ));
        assert!(matches!(handle.join().unwrap(), Err(SailorError::Plain)));
    }

    #[test]
    fn refusing_a_plain_sailor_waits_for_its_hello_no_longer_than_silence() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            refuse_plain(Link::plain(stream), Duration::from_millis(100))
        });
        let _sailor = TcpStream::connect(addr).unwrap();
        assert!(matches!(handle.join().unwrap(), Err(SailorError::Silent)));
    }

    #[test]
    fn refuses_other_versions() {
        let crew = crew();
        let (mut sailor, handle) = muster(crew, Arc::new(AtomicBool::new(false)));
        hello(&mut sailor, VERSION + 1);
        assert!(matches!(next(&mut sailor), Order::Refused { .. }));
        assert!(matches!(
            handle.join().unwrap(),
            Err(SailorError::Version(v)) if v == VERSION + 1
        ));
    }

    #[test]
    fn refuses_improper_names() {
        let crew = crew();
        let (mut sailor, handle) = muster(Arc::clone(&crew), Arc::new(AtomicBool::new(false)));
        hello_as(&mut sailor, VERSION, "<b>bold</b>");
        assert!(matches!(next(&mut sailor), Order::Refused { .. }));
        assert!(matches!(handle.join().unwrap(), Err(SailorError::Name(_))));
        assert_eq!(crew.totals().1, []);
    }

    #[test]
    fn takes_the_sailors_tallies_under_its_name() {
        let crew = crew();
        let trace = std::env::temp_dir().join(format!("captain-sailor-{}", std::process::id()));
        let _ = std::fs::remove_file(&trace);
        let logbook = Arc::new(Logbook::tracing(&trace).unwrap());
        let (mut sailor, handle) =
            muster_logged(Arc::clone(&crew), logbook, Arc::new(AtomicBool::new(false)));
        hello_as(&mut sailor, VERSION, "anna");
        assert!(matches!(next(&mut sailor), Order::Welcome { .. }));
        write_frame(
            &mut sailor,
            &Report::Tally {
                pixels: 12,
                bytes: 240,
            },
        )
        .unwrap();
        let watch = Watch {
            batches: 100,
            late_median: 2.0,
            late_max: 40.0,
            round: Some(500.0),
        };
        write_frame(&mut sailor, &Report::Watch(watch)).unwrap();
        // The ping after it shows the tally was read.
        write_frame(&mut sailor, &Report::Ping { sent: 1 }).unwrap();
        while !matches!(next(&mut sailor), Order::Pong { .. }) {}
        assert_eq!(crew.watches(), [("anna".to_string(), watch)]);
        // And into the trace, under its name.
        let line = std::fs::read_to_string(&trace).unwrap();
        assert!(
            line.contains(r#""kind":"sailor","name":"anna","batches":100"#),
            "{line}"
        );
        let _ = std::fs::remove_file(&trace);
        let roster = crew.roster();
        assert_eq!(roster.len(), 1);
        assert_eq!(
            (roster[0].name.as_str(), roster[0].pixels, roster[0].bytes),
            ("anna", 12, 240)
        );
        drop(sailor);
        handle.join().unwrap().unwrap();
        let totals = crew.totals().1;
        assert_eq!((totals[0].name.as_str(), totals[0].pixels), ("anna", 12));
        // Gone, and its watch with it.
        assert_eq!(crew.watches(), []);
    }

    #[test]
    fn notices_a_silent_sailor() {
        let crew = crew();
        let (mut sailor, handle) = muster(crew, Arc::new(AtomicBool::new(false)));
        hello(&mut sailor, VERSION);
        assert!(matches!(handle.join().unwrap(), Err(SailorError::Silent)));
    }

    #[test]
    fn a_second_hello_or_garbage_ends_the_connection() {
        let crew = crew();
        let (mut sailor, handle) = muster(Arc::clone(&crew), Arc::new(AtomicBool::new(false)));
        hello(&mut sailor, VERSION);
        hello(&mut sailor, VERSION);
        assert!(matches!(
            handle.join().unwrap(),
            Err(SailorError::HelloAgain)
        ));
        let (mut sailor, handle) = muster(crew, Arc::new(AtomicBool::new(false)));
        sailor.write_all(&[1, 0, 0, 0, 200]).unwrap();
        assert!(matches!(
            handle.join().unwrap(),
            Err(SailorError::Protocol(_))
        ));
    }
}
