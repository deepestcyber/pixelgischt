//! Where sailors log in: takes their connections, each in a thread of its
//! own, within limits, so that a machine in the LAN cannot hold the
//! captain's memory or threads before it ever sails (plan 0015).

use std::cell::RefCell;
use std::collections::HashMap;
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use pixelgischt::link::{Captain, Link, LinkError};

use crate::crew::Crew;
use crate::logbook::Logbook;
use crate::sailor;

/// The most sailors welcomed at once.
pub const MAX_SAILORS: usize = 512;

/// The most connections at once not yet welcomed: handshakes and hellos
/// under way.
pub const MAX_WAITING: usize = 64;

/// The most connections at once not yet welcomed from one address. Once
/// welcomed, a sailor no longer counts here: a machine may run as many as
/// it likes.
pub const MAX_WAITING_FROM: usize = 16;

/// How long a connection has to finish its handshake and be welcomed.
pub const HAIL: Duration = Duration::from_secs(10);

/// The bounds of the muster.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Sailors welcomed at once.
    pub sailors: usize,
    /// Connections not yet welcomed, in all.
    pub waiting: usize,
    /// Connections not yet welcomed, from one address.
    pub waiting_from: usize,
    /// Time from the connection to the welcome.
    pub hail: Duration,
    /// Silence after which a sailor counts as gone.
    pub silence: Duration,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            sailors: MAX_SAILORS,
            waiting: MAX_WAITING,
            waiting_from: MAX_WAITING_FROM,
            hail: HAIL,
            silence: pixelgischt::protocol::SILENCE,
        }
    }
}

/// Counts the connections: those waiting, in all and by address, and the
/// sailors welcomed.
#[derive(Debug)]
struct Berths {
    limits: Limits,
    counts: Mutex<Counts>,
}

#[derive(Debug, Default)]
struct Counts {
    waiting: HashMap<IpAddr, usize>,
    aboard: usize,
}

/// One connection counted, until it is dropped: waiting, then perhaps
/// aboard.
#[derive(Debug)]
struct Berth {
    berths: Arc<Berths>,
    from: IpAddr,
    aboard: bool,
}

impl Berths {
    /// A berth for a connection from `from`, waiting; `None` when too many
    /// wait.
    fn take(self: &Arc<Berths>, from: IpAddr) -> Option<Berth> {
        let mut counts = lock(&self.counts);
        let all: usize = counts.waiting.values().sum();
        let here = counts.waiting.get(&from).copied().unwrap_or(0);
        if all >= self.limits.waiting || here >= self.limits.waiting_from {
            return None;
        }
        counts.waiting.insert(from, here + 1);
        Some(Berth {
            berths: Arc::clone(self),
            from,
            aboard: false,
        })
    }
}

impl Counts {
    fn leave_waiting(&mut self, from: IpAddr) {
        if let Some(n) = self.waiting.get_mut(&from) {
            *n -= 1;
            if *n == 0 {
                self.waiting.remove(&from);
            }
        }
    }
}

impl Berth {
    /// Moves the connection aboard; `false` when the crew is full.
    fn board(&mut self) -> bool {
        if self.aboard {
            return true;
        }
        let mut counts = lock(&self.berths.counts);
        if counts.aboard >= self.berths.limits.sailors {
            return false;
        }
        counts.leave_waiting(self.from);
        counts.aboard += 1;
        self.aboard = true;
        true
    }
}

impl Drop for Berth {
    fn drop(&mut self) {
        let mut counts = lock(&self.berths.counts);
        if self.aboard {
            counts.aboard -= 1;
        } else {
            counts.leave_waiting(self.from);
        }
    }
}

/// Serves every sailor that logs in on `muster`, each in a thread of its
/// own, until the listener fails; turns away those without TLS when
/// `tls_only`. A connection over the `limits` for those waiting is closed
/// at once; one not welcomed within their time is closed then; a sailor
/// that would make the crew larger than they allow is refused.
pub fn welcome(
    muster: TcpListener,
    sailors: &Captain,
    tls_only: bool,
    crew: &Arc<Crew>,
    logbook: &Arc<Logbook>,
    stop: &Arc<AtomicBool>,
    limits: Limits,
) {
    let berths = Arc::new(Berths {
        limits,
        counts: Mutex::new(Counts::default()),
    });
    let mut full = false;
    for stream in muster.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(e) => {
                eprintln!("captain: accepting a sailor: {e}");
                continue;
            }
        };
        let Ok(peer) = stream.peer_addr() else {
            continue;
        };
        let Some(berth) = berths.take(peer.ip()) else {
            // Once is enough to say, until one is let in again.
            if !full {
                eprintln!(
                    "captain: sailor {peer} turned away: {} connections waiting at once, {} from one address",
                    limits.waiting, limits.waiting_from
                );
            }
            full = true;
            let _ = stream.shutdown(Shutdown::Both);
            continue;
        };
        full = false;
        let (crew, logbook, stop, sailors) = (
            Arc::clone(crew),
            Arc::clone(logbook),
            Arc::clone(stop),
            sailors.clone(),
        );
        let spawned = thread::Builder::new()
            .name(format!("sailor-{peer}"))
            .spawn(move || {
                // Counted while the thread lives, however it ends.
                let berth = RefCell::new(berth);
                let hailed = watch(&stream, limits.hail);
                let silence = limits.silence;
                // The handshake, too, may not take longer than silence.
                let link = stream
                    .set_read_timeout(Some(silence))
                    .and_then(|()| stream.set_write_timeout(Some(silence)))
                    .map_err(LinkError::from)
                    .and_then(|()| Link::from_sailor(stream, &sailors));
                let link = match link {
                    Ok(link) => link,
                    Err(e) => return eprintln!("captain: sailor {peer}: {e}"),
                };
                if tls_only && !link.is_tls() {
                    if let Err(e) = sailor::refuse_plain(link, silence) {
                        eprintln!("captain: sailor {peer}: {e}");
                    }
                    return;
                }
                // Batches may take longer to go out than a sailor's silence.
                let _ = link.socket().set_write_timeout(None);
                let plain = if link.is_tls() { "" } else { ", without TLS" };
                println!("captain: sailor {peer} logs in{plain}");
                let board = || {
                    let aboard = berth.borrow_mut().board();
                    if aboard {
                        let _ = hailed.send(());
                    }
                    aboard
                };
                match sailor::serve(link, &crew, &logbook, silence, &board, &stop) {
                    Ok(()) => println!("captain: sailor {peer} done"),
                    Err(e) => eprintln!("captain: sailor {peer}: {e}"),
                }
            });
        if let Err(e) = spawned {
            eprintln!("captain: starting a sailor thread: {e}");
        }
    }
}

/// Closes `stream` after `hail` unless the returned sender says it was
/// welcomed before, or is dropped, as the connection is done with.
fn watch(stream: &TcpStream, hail: Duration) -> mpsc::Sender<()> {
    let (hailed, heard) = mpsc::channel();
    if let Ok(watched) = stream.try_clone() {
        let spawned = thread::Builder::new()
            .name("sailor-hail".into())
            .spawn(move || {
                if heard.recv_timeout(hail) == Err(RecvTimeoutError::Timeout) {
                    // Ends the handshake or the read of the hello.
                    let _ = watched.shutdown(Shutdown::Both);
                }
            });
        if let Err(e) = spawned {
            eprintln!("captain: starting a sailor's watch: {e}");
        }
    }
    hailed
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Plain counts: still usable after a panic elsewhere.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};
    use std::net::SocketAddr;
    use std::time::Instant;

    use pixelgischt::protocol::{
        MAX_REPORT, Order, PROTOCOL, Report, SOFTWARE, read_frame, write_frame,
    };

    use super::*;
    use crate::crew::Station;

    /// A captain listening on loopback with `limits`; its sailors here
    /// come without TLS.
    fn muster(limits: Limits) -> (SocketAddr, Arc<Crew>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let station = Station {
            name: "hall".into(),
            display: "127.0.0.1:1".into(),
            size: (100, 40),
        };
        let crew = Arc::new(Crew::new(Instant::now(), station));
        let key = rcgen::KeyPair::generate_for(&rcgen::PKCS_ED25519).unwrap();
        let params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        let certificate = params.self_signed(&key).unwrap();
        let captain = Captain::new(certificate.der().to_vec(), key.serialize_der()).unwrap();
        let (served, logbook, stop) = (
            Arc::clone(&crew),
            Arc::new(Logbook::new()),
            Arc::new(AtomicBool::new(false)),
        );
        // Left blocked in `accept` when the test ends.
        thread::spawn(move || welcome(listener, &captain, false, &served, &logbook, &stop, limits));
        (addr, crew)
    }

    /// Limits for tests: a hail so long that no test runs into it on a
    /// busy machine, but those of the hail itself, which set their own.
    fn limits() -> Limits {
        Limits {
            sailors: 8,
            waiting: 4,
            waiting_from: 4,
            hail: Duration::from_secs(10),
            silence: Duration::from_secs(5),
        }
    }

    /// How long a test waits for the captain to close a connection it
    /// should close at once: well within the hail of [`limits`].
    const AT_ONCE: Duration = Duration::from_secs(5);

    fn connect(addr: SocketAddr) -> TcpStream {
        let stream = TcpStream::connect(addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        stream
    }

    /// A sailor that says hello and is welcomed.
    fn sailor(addr: SocketAddr, name: &str) -> TcpStream {
        try_sailor(addr, name).expect("welcomed")
    }

    /// A sailor that says hello; the stream if it is welcomed.
    fn try_sailor(addr: SocketAddr, name: &str) -> Option<TcpStream> {
        let mut stream = connect(addr);
        let hello = Report::Hello {
            protocol: PROTOCOL,
            seed: 1,
            name: name.into(),
            software: SOFTWARE.into(),
            gang: String::new(),
        };
        write_frame(&mut stream, &hello).ok()?;
        matches!(
            read_frame::<Order>(&mut stream),
            Ok(Some(Order::Welcome { .. }))
        )
        .then_some(stream)
    }

    /// Whether the captain closed `stream`, within `within`.
    fn closed(stream: &mut TcpStream, within: Duration) -> bool {
        stream.set_read_timeout(Some(within)).unwrap();
        let mut buffer = [0; 1024];
        let deadline = Instant::now() + within;
        while Instant::now() < deadline {
            match stream.read(&mut buffer) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    return false;
                }
                Err(_) => return true,
            }
        }
        false
    }

    #[test]
    fn a_connection_over_the_limit_is_closed_at_once() {
        // A hail long enough that "at once" stays well before it, also on a
        // busy machine.
        let (addr, crew) = muster(Limits {
            hail: Duration::from_secs(3),
            ..limits()
        });
        let mut held: Vec<TcpStream> = (0..4).map(|_| connect(addr)).collect();
        let mut over = connect(addr);
        assert!(closed(&mut over, Duration::from_secs(5)));
        assert!(!closed(&mut held[0], Duration::from_millis(50)));
        // Once the silent ones are let go, at their hail, there is room
        // again.
        for stream in &mut held {
            assert!(closed(stream, Duration::from_secs(5)));
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        let _aboard = loop {
            if let Some(stream) = try_sailor(addr, "deck") {
                break stream;
            }
            assert!(Instant::now() < deadline, "no room again");
            thread::sleep(Duration::from_millis(20));
        };
        assert_eq!(crew.sailors(), 1);
        held.clear();
    }

    #[test]
    fn connections_from_one_address_are_bounded() {
        let (addr, _crew) = muster(Limits {
            waiting_from: 2,
            ..limits()
        });
        let _held: Vec<TcpStream> = (0..2).map(|_| connect(addr)).collect();
        let mut over = connect(addr);
        assert!(closed(&mut over, AT_ONCE));
    }

    #[test]
    fn welcomed_sailors_no_longer_count_against_their_address() {
        let (addr, crew) = muster(Limits {
            waiting_from: 2,
            ..limits()
        });
        let _aboard: Vec<TcpStream> = (0..6).map(|i| sailor(addr, &format!("deck{i}"))).collect();
        assert_eq!(crew.sailors(), 6);
        // Still room for two waiting from there.
        let _held: Vec<TcpStream> = (0..2).map(|_| connect(addr)).collect();
        let mut over = connect(addr);
        assert!(closed(&mut over, AT_ONCE));
    }

    #[test]
    fn a_sailor_over_the_crews_limit_is_refused() {
        let (addr, crew) = muster(Limits {
            sailors: 2,
            ..limits()
        });
        let _aboard: Vec<TcpStream> = (0..2).map(|i| sailor(addr, &format!("deck{i}"))).collect();
        let mut late = connect(addr);
        let hello = Report::Hello {
            protocol: PROTOCOL,
            seed: 1,
            name: "late".into(),
            software: SOFTWARE.into(),
            gang: String::new(),
        };
        write_frame(&mut late, &hello).unwrap();
        assert!(matches!(
            read_frame::<Order>(&mut late).unwrap(),
            Some(Order::Refused { .. })
        ));
        assert_eq!(crew.sailors(), 2);
    }

    #[test]
    fn a_connection_that_does_not_hail_in_time_is_closed() {
        let hail = Duration::from_millis(500);
        let (addr, _crew) = muster(Limits { hail, ..limits() });
        // Before the connection: the hail cannot start earlier.
        let started = Instant::now();
        let mut slow = connect(addr);
        // A frame that trickles in, a byte at a time, never done; for half
        // the hail, and a write after the captain closed counts for nothing.
        let _ = slow.write_all(&16u32.to_le_bytes());
        while started.elapsed() < hail / 2 {
            let _ = slow.write_all(&[0]);
            thread::sleep(Duration::from_millis(50));
        }
        assert!(closed(&mut slow, AT_ONCE));
        // Not before the hail was up.
        assert!(started.elapsed() >= hail);
    }

    #[test]
    fn a_welcomed_sailor_stays_after_the_hail() {
        let hail = Duration::from_secs(2);
        let (addr, crew) = muster(Limits { hail, ..limits() });
        let mut aboard = sailor(addr, "deck");
        thread::sleep(hail + Duration::from_millis(500));
        write_frame(&mut aboard, &Report::Ping { sent: 7 }).unwrap();
        loop {
            match read_frame::<Order>(&mut aboard).unwrap() {
                Some(Order::Pong { sent: 7, .. }) => break,
                Some(_) => {}
                None => panic!("the captain closed a welcomed sailor"),
            }
        }
        assert_eq!(crew.sailors(), 1);
    }

    #[test]
    fn a_large_frame_from_a_sailor_ends_its_connection_unread() {
        let (addr, _crew) = muster(limits());
        let mut big = connect(addr);
        let header = u32::try_from(MAX_REPORT + 1).unwrap().to_le_bytes();
        big.write_all(&header).unwrap();
        assert!(closed(&mut big, AT_ONCE));
    }
}
