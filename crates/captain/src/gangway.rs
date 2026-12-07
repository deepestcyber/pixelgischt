//! The link to gangway (ADR 18): gangway logs in over TCP, learns the
//! displays' names, the tick rate and the controller of the game running,
//! and passes on what the players do on their phones.

use std::io::{BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use pixelgischt::controller::Controller;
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

/// How often a gangway's writer looks whether its reader is done.
const LOOK: Duration = Duration::from_millis(100);

/// The controller of the game running, posted by the bridge for gangway.
#[derive(Debug, Default)]
pub struct Notice {
    /// A counter of changes, and the controller.
    posted: Mutex<(u64, Controller)>,
    changed: Condvar,
}

impl Notice {
    pub fn new() -> Notice {
        Notice::default()
    }

    /// Posts `controller`, if it is not posted already.
    pub fn post(&self, controller: Controller) {
        let mut posted = self.lock();
        if posted.1 != controller {
            posted.0 += 1;
            posted.1 = controller;
            self.changed.notify_all();
        }
    }

    /// The controller posted, with the counter of changes.
    pub fn read(&self) -> (u64, Controller) {
        self.lock().clone()
    }

    /// Waits at most `timeout` for a change after `seen`; the new
    /// controller, if one came.
    pub fn wait(&self, seen: u64, timeout: Duration) -> Option<(u64, Controller)> {
        let posted = self.lock();
        let (posted, _) = self
            .changed
            .wait_timeout_while(posted, timeout, |p| p.0 == seen)
            .unwrap_or_else(|e| e.into_inner());
        (posted.0 != seen).then(|| posted.clone())
    }

    fn lock(&self) -> MutexGuard<'_, (u64, Controller)> {
        self.posted.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// What a gangway is told on login.
#[derive(Clone, Debug)]
pub struct Terms {
    /// The displays' names.
    pub displays: Vec<String>,
    /// The game's ticks a second.
    pub rate: u32,
}

/// Takes gangway connections on `listener`, tells them the `terms` and the
/// controllers posted on `notice`, and sends their calls on `input`, one
/// thread for each connection.
pub fn listen(listener: TcpListener, terms: Terms, notice: Arc<Notice>, input: Sender<Call>) {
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
        let (input, terms, notice) = (input.clone(), terms.clone(), Arc::clone(&notice));
        let spawned = thread::Builder::new()
            .name(format!("gangway-{peer}"))
            .spawn(move || match serve(stream, terms, &notice, &input) {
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
    terms: Terms,
    notice: &Notice,
    input: &Sender<Call>,
) -> Result<(), GangwayError> {
    let mut out = stream.try_clone().map_err(ProtocolError::from)?;
    let mut from = BufReader::new(stream.try_clone().map_err(ProtocolError::from)?);
    match read_frame::<Hail>(&mut from)? {
        Some(Hail::Hello { version }) if version == VERSION => {
            let Terms { displays, rate } = terms;
            write_frame(&mut out, &Signal::Welcome { displays, rate })?;
        }
        Some(Hail::Hello { version }) => {
            let reason = format!("the captain speaks version {VERSION}");
            write_frame(&mut out, &Signal::Refused { reason })?;
            return Err(GangwayError::Version(version));
        }
        Some(_) => return Err(GangwayError::NoHello),
        None => return Ok(()),
    }
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        let reader = scope.spawn(|| {
            let heard = hear(&mut from, input);
            done.store(true, Ordering::Relaxed);
            heard
        });
        let told = tell(&mut out, notice, &done);
        // Ends the reader's read, should gangway still be there.
        let _ = stream.shutdown(Shutdown::Both);
        let heard = reader.join().expect("the reader does not panic");
        heard.and(told)
    })
}

/// Passes gangway's hails on until it goes.
fn hear(from: &mut BufReader<TcpStream>, input: &Sender<Call>) -> Result<(), GangwayError> {
    while let Some(hail) = read_frame::<Hail>(from)? {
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

/// Sends the controller posted, then every new one, until `done`.
fn tell(out: &mut impl Write, notice: &Notice, done: &AtomicBool) -> Result<(), GangwayError> {
    let (mut seen, controller) = notice.read();
    write_frame(out, &Signal::Controller(controller))?;
    while !done.load(Ordering::Relaxed) {
        if let Some((changed, controller)) = notice.wait(seen, LOOK) {
            seen = changed;
            write_frame(out, &Signal::Controller(controller))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::controller::{Control, Kind};
    use pixelgischt::game::Input;
    use std::sync::mpsc;

    fn start() -> (TcpStream, mpsc::Receiver<Call>, Arc<Notice>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (send, events) = mpsc::channel();
        let terms = Terms {
            displays: vec!["hall".to_string(), "foyer".to_string()],
            rate: 30,
        };
        let notice = Arc::new(Notice::new());
        let posted = Arc::clone(&notice);
        thread::spawn(move || listen(listener, terms, posted, send));
        (TcpStream::connect(addr).unwrap(), events, notice)
    }

    fn turn(player: u32) -> Input {
        Input {
            player,
            control: "turn".into(),
            value: 1.0,
        }
    }

    fn controller(name: &str) -> Controller {
        Controller {
            controls: vec![Control {
                name: name.into(),
                kind: Kind::Button,
                label: String::new(),
                colour: String::new(),
                area: [0.0, 0.0, 100.0, 100.0],
                range: [-1.0, 1.0],
            }],
            ..Controller::default()
        }
    }

    /// Says hello and reads the welcome and the controller posted.
    fn greet(gangway: &mut TcpStream) -> Controller {
        write_frame(gangway, &Hail::Hello { version: VERSION }).unwrap();
        assert_eq!(
            read_frame::<Signal>(gangway).unwrap(),
            Some(Signal::Welcome {
                displays: vec!["hall".into(), "foyer".into()],
                rate: 30,
            })
        );
        match read_frame::<Signal>(gangway).unwrap() {
            Some(Signal::Controller(controller)) => controller,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn tells_the_terms_and_passes_input_on() {
        let (mut gangway, events, _notice) = start();
        assert_eq!(greet(&mut gangway), Controller::default());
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
    fn tells_each_new_controller() {
        let (mut gangway, _events, notice) = start();
        notice.post(controller("turn"));
        assert_eq!(greet(&mut gangway), controller("turn"));
        // The same again is no news; another is.
        notice.post(controller("turn"));
        notice.post(controller("fire"));
        assert_eq!(
            read_frame::<Signal>(&mut gangway).unwrap(),
            Some(Signal::Controller(controller("fire")))
        );
    }

    #[test]
    fn a_notice_waits_for_news() {
        let notice = Notice::new();
        let (seen, posted) = notice.read();
        assert_eq!(posted, Controller::default());
        assert_eq!(notice.wait(seen, Duration::from_millis(10)), None);
        notice.post(controller("turn"));
        assert_eq!(
            notice.wait(seen, Duration::from_millis(10)),
            Some((seen + 1, controller("turn")))
        );
    }

    #[test]
    fn refuses_another_version() {
        let (mut gangway, events, _notice) = start();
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
        let (mut gangway, events, _notice) = start();
        write_frame(&mut gangway, &Hail::Input(turn(1))).unwrap();
        assert_eq!(read_frame::<Signal>(&mut gangway).unwrap(), None);
        assert!(events.try_recv().is_err());
    }

    #[test]
    fn a_second_hello_ends_the_connection() {
        let (mut gangway, _events, _notice) = start();
        greet(&mut gangway);
        write_frame(&mut gangway, &Hail::Hello { version: VERSION }).unwrap();
        assert_eq!(read_frame::<Signal>(&mut gangway).unwrap(), None);
    }
}
