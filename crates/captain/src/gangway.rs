//! The link to gangway (ADR 18): gangway logs in over TCP and passes on what
//! the players do on their phones.

use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::Sender;
use std::thread;

use pixelgischt::game::Input;
use pixelgischt::gangway::{Hail, Signal, VERSION};
use pixelgischt::protocol::{ProtocolError, read_frame, write_frame};

#[derive(Debug, thiserror::Error)]
pub enum GangwayError {
    #[error(transparent)]
    Protocol(#[from] ProtocolError),
    #[error("the first message was not Hello")]
    NoHello,
    #[error("gangway speaks version {0}, the captain {VERSION}")]
    Version(u32),
}

/// Takes gangway connections on `listener` and sends their input on
/// `input`, one thread for each connection.
pub fn listen(listener: TcpListener, input: Sender<Input>) {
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
        let input = input.clone();
        let spawned = thread::Builder::new()
            .name(format!("gangway-{peer}"))
            .spawn(move || match serve(stream, &input) {
                Ok(()) => println!("captain: gangway {peer} done"),
                Err(e) => eprintln!("captain: gangway {peer}: {e}"),
            });
        if let Err(e) = spawned {
            eprintln!("captain: starting a gangway thread: {e}");
        }
    }
}

/// Serves one gangway until it goes or the captain does.
pub fn serve(stream: TcpStream, input: &Sender<Input>) -> Result<(), GangwayError> {
    let mut out = stream.try_clone().map_err(ProtocolError::from)?;
    let mut from = BufReader::new(stream);
    match read_frame::<Hail>(&mut from)? {
        Some(Hail::Hello { version }) if version == VERSION => {
            write_frame(&mut out, &Signal::Welcome)?;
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
        match hail {
            Hail::Input(event) => {
                // The captain is going: nothing to play for.
                if input.send(event).is_err() {
                    return Ok(());
                }
            }
            Hail::Hello { .. } => return Err(GangwayError::NoHello),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    fn start() -> (TcpStream, mpsc::Receiver<Input>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (send, events) = mpsc::channel();
        thread::spawn(move || listen(listener, send));
        (TcpStream::connect(addr).unwrap(), events)
    }

    fn turn(player: u32) -> Input {
        Input {
            player,
            control: "turn".into(),
            value: 1.0,
        }
    }

    #[test]
    fn passes_input_on() {
        let (mut gangway, events) = start();
        write_frame(&mut gangway, &Hail::Hello { version: VERSION }).unwrap();
        assert_eq!(
            read_frame::<Signal>(&mut gangway).unwrap(),
            Some(Signal::Welcome)
        );
        write_frame(&mut gangway, &Hail::Input(turn(1))).unwrap();
        write_frame(&mut gangway, &Hail::Input(turn(2))).unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(events.recv_timeout(wait).unwrap(), turn(1));
        assert_eq!(events.recv_timeout(wait).unwrap(), turn(2));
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
        assert_eq!(
            read_frame::<Signal>(&mut gangway).unwrap(),
            Some(Signal::Welcome)
        );
        write_frame(&mut gangway, &Hail::Hello { version: VERSION }).unwrap();
        assert_eq!(read_frame::<Signal>(&mut gangway).unwrap(), None);
    }
}
