//! The link to gangway (ADR 18): gangway logs in over TCP, learns the
//! displays' names, and passes on what the players do on their phones.

use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Sender;
use std::thread;

use pixelgischt::gangway::{Hail, Signal, VERSION};
use pixelgischt::protocol::{ProtocolError, read_frame, write_frame};

use crate::bridge::Call;

#[derive(Debug, thiserror::Error)]
pub enum GangwayError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("the first message was not Hello")]
    NoHello,
    #[error("gangway speaks version {0}, the captain {VERSION}")]
    Version(u32),
}

/// Takes gangway connections on `listener`, tells them the names of the
/// `displays` and sends their calls on `input`, one thread for each
/// connection.
pub fn listen(listener: TcpListener, displays: Vec<String>, input: Sender<Call>) {
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(e) => {
                eprintln!("captain: accepting gangway: {e}");
                continue;
            }
        };
        let peer = stream
            .peer_addr()
            .map_or_else(|_| "?".to_string(), |a| a.to_string());
        println!("captain: gangway {peer} logs in");
        let (input, displays) = (input.clone(), displays.clone());
        let spawned = thread::Builder::new()
            .name(format!("gangway-{peer}"))
            .spawn(move || match serve(stream, displays, &input) {
                Ok(()) => println!("captain: gangway {peer} done"),
                Err(e) => eprintln!("captain: gangway {peer}: {e}"),
            });
        if let Err(e) = spawned {
            eprintln!("captain: starting a gangway thread: {e}");
        }
    }
}

/// Serves one gangway until it goes or the captain does.
pub fn serve(
    stream: TcpStream,
    displays: Vec<String>,
    input: &Sender<Call>,
) -> Result<(), GangwayError> {
    let mut out = stream.try_clone().map_err(ProtocolError::from)?;
    let mut from = BufReader::new(stream);
    match read_frame::<Hail>(&mut from)? {
        Some(Hail::Hello { version }) if version == VERSION => {
            write_frame(&mut out, &Signal::Welcome { displays })?;
        }
        Some(Hail::Hello { version }) => {
            let reason = format!("the captain speaks version {VERSION}");
            write_frame(&mut out, &Signal::Refused { reason })?;
            return Err(GangwayError::Version(version));
        }
        Some(_) => return Err(GangwayError::NoHello),
        None => return Ok(()),
    }
    while let Some(hail) = read_frame::<Hail>(&mut from)? {
        let call = match hail {
            Hail::Input(event) => Call::Input(event),
            Hail::Aboard { player, display } => Call::Aboard { player, display },
            Hail::Hello { .. } => return Err(GangwayError::NoHello),
        };
        // The captain is going: nothing to play for.
        if input.send(call).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::game::Input;
    use std::sync::mpsc;
    use std::time::Duration;

    fn start() -> (TcpStream, mpsc::Receiver<Call>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (send, events) = mpsc::channel();
        let displays = vec!["hall".to_string(), "foyer".to_string()];
        thread::spawn(move || listen(listener, displays, send));
        (TcpStream::connect(addr).unwrap(), events)
    }

    fn turn(player: u32) -> Input {
        Input {
            player,
            control: "turn".into(),
            value: 1.0,
        }
    }

    fn welcome() -> Option<Signal> {
        Some(Signal::Welcome {
            displays: vec!["hall".into(), "foyer".into()],
        })
    }

    #[test]
    fn tells_the_displays_and_passes_input_on() {
        let (mut gangway, events) = start();
        write_frame(&mut gangway, &Hail::Hello { version: VERSION }).unwrap();
        assert_eq!(read_frame::<Signal>(&mut gangway).unwrap(), welcome());
        let aboard = Hail::Aboard {
            player: 1,
            display: "foyer".into(),
        };
        write_frame(&mut gangway, &aboard).unwrap();
        write_frame(&mut gangway, &Hail::Input(turn(1))).unwrap();
        write_frame(&mut gangway, &Hail::Input(turn(2))).unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(
            events.recv_timeout(wait).unwrap(),
            Call::Aboard {
                player: 1,
                display: "foyer".into()
            }
        );
        assert_eq!(events.recv_timeout(wait).unwrap(), Call::Input(turn(1)));
        assert_eq!(events.recv_timeout(wait).unwrap(), Call::Input(turn(2)));
    }

    #[test]
    fn refuses_another_version() {
        let (mut gangway, events) = start();
        write_frame(&mut gangway, &Hail::Hello { version: 99 }).unwrap();
        assert!(matches!(
            read_frame::<Signal>(&mut gangway).unwrap(),
            Some(Signal::Refused { .. })
        ));
        assert_eq!(read_frame::<Signal>(&mut gangway).unwrap(), None);
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn input_before_hello_ends_the_connection() {
        let (mut gangway, events) = start();
        write_frame(&mut gangway, &Hail::Input(turn(1))).unwrap();
        assert_eq!(read_frame::<Signal>(&mut gangway).unwrap(), None);
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_second_hello_ends_the_connection() {
        let (mut gangway, _events) = start();
        write_frame(&mut gangway, &Hail::Hello { version: VERSION }).unwrap();
        assert_eq!(read_frame::<Signal>(&mut gangway).unwrap(), welcome());
        write_frame(&mut gangway, &Hail::Hello { version: VERSION }).unwrap();
        assert_eq!(read_frame::<Signal>(&mut gangway).unwrap(), None);
    }
}
