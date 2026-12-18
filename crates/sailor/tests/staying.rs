//! The sailor as a process keeps going (ADR 39): refused, left by its
//! captain or without one for a while, it logs in again.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::io::{self, Read};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::protocol::{Order, PROTOCOL, Report, SOFTWARE, read_frame, write_frame};

/// The sailor, killed when the test ends however it ends.
struct Sailor(Child);

impl Drop for Sailor {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

impl Sailor {
    fn command(captain: SocketAddr) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_sailor"));
        command.args([
            "--captain",
            &captain.to_string(),
            "--plain",
            "--name",
            "deck",
            "--gang",
            "galley",
        ]);
        command
    }

    fn start(captain: SocketAddr) -> Sailor {
        let mut command = Sailor::command(captain);
        command.stdout(Stdio::null()).stderr(Stdio::null());
        Sailor(command.spawn().unwrap())
    }

    /// A sailor whose output nobody reads any more, as when the terminal
    /// it was started in is gone.
    fn start_unheard(captain: SocketAddr) -> Sailor {
        let mut command = Sailor::command(captain);
        command.stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        drop(child.stdout.take());
        drop(child.stderr.take());
        Sailor(child)
    }

    fn is_running(&mut self) -> bool {
        self.0.try_wait().unwrap().is_none()
    }
}

/// The next connection to `listener`, within `within`.
fn accept(listener: &TcpListener, within: Duration) -> TcpStream {
    listener.set_nonblocking(true).unwrap();
    let deadline = Instant::now() + within;
    loop {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                return stream;
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => panic!("no sailor came: {e}"),
        }
    }
}

/// Takes the sailor's `Hello` and checks it.
fn hello(stream: &mut TcpStream) {
    let report: Option<Report> = read_frame(stream).unwrap();
    assert_eq!(
        report,
        Some(Report::Hello {
            protocol: PROTOCOL,
            seed: match report {
                Some(Report::Hello { seed, .. }) => seed,
                _ => 0,
            },
            name: "deck".into(),
            software: SOFTWARE.into(),
            gang: "galley".into(),
        })
    );
}

/// A display that takes whatever comes and keeps nothing.
fn display() -> SocketAddr {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            thread::spawn(move || io::copy(&mut stream, &mut io::sink()));
        }
    });
    addr
}

#[test]
fn a_sailor_refused_left_and_without_a_captain_comes_back() {
    let captain = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = captain.local_addr().unwrap();
    let mut sailor = Sailor::start(addr);

    // Refused, as by a captain too old for it.
    let mut first = accept(&captain, Duration::from_secs(10));
    hello(&mut first);
    write_frame(
        &mut first,
        &Order::Refused {
            reason: "protocol version 2 is too new".into(),
        },
    )
    .unwrap();
    drop(first);

    // It tries again; then the captain is gone for a while.
    let mut again = accept(&captain, Duration::from_secs(10));
    hello(&mut again);
    drop(again);
    drop(captain);
    thread::sleep(Duration::from_secs(3));
    assert!(sailor.is_running());

    // A captain at the same address again, which welcomes it.
    let captain = TcpListener::bind(addr).unwrap();
    let mut welcomed = accept(&captain, Duration::from_secs(20));
    hello(&mut welcomed);
    write_frame(
        &mut welcomed,
        &Order::Welcome {
            display: display().to_string(),
            width: 64,
            height: 32,
        },
    )
    .unwrap();
    write_frame(&mut welcomed, &Order::Tick { n: 1, t: 0 }).unwrap();
    // It pings the captain, as a sailor that was welcomed does.
    let ping: Option<Report> = read_frame(&mut welcomed).unwrap();
    assert!(matches!(ping, Some(Report::Ping { .. })), "{ping:?}");

    // The captain leaves; the sailor logs in again.
    drop(welcomed);
    let mut back = accept(&captain, Duration::from_secs(20));
    hello(&mut back);
    let mut rest = Vec::new();
    back.set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let _ = back.read_to_end(&mut rest);
    assert!(sailor.is_running());
}

/// Welcomes the sailor on `stream` and waits for its first ping.
fn welcome(stream: &mut TcpStream) {
    write_frame(
        stream,
        &Order::Welcome {
            display: display().to_string(),
            width: 64,
            height: 32,
        },
    )
    .unwrap();
    write_frame(stream, &Order::Tick { n: 1, t: 0 }).unwrap();
    let ping: Option<Report> = read_frame(stream).unwrap();
    assert!(matches!(ping, Some(Report::Ping { .. })), "{ping:?}");
}

#[test]
fn a_sailor_nobody_listens_to_keeps_going() {
    let captain = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut sailor = Sailor::start_unheard(captain.local_addr().unwrap());
    for _ in 0..2 {
        let mut stream = accept(&captain, Duration::from_secs(20));
        hello(&mut stream);
        welcome(&mut stream);
    }
    assert!(sailor.is_running());
}
