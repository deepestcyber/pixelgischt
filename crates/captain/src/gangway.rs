//! The link to gangway (ADR 18): gangway logs in over TCP, learns the
//! displays' names, the tick rate, the state of play, the controller of the
//! game running and what the game set on it (ADR 22), and passes on what
//! the players do and ask for on their phones.

use std::io::{BufReader, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use pixelgischt::controller::{Change, Controller, Picture, Rig};
use pixelgischt::gangway::{Hail, Signal, VERSION};
use pixelgischt::protocol::{ProtocolError, read_frame, write_frame};
use pixelgischt::quarters::Status;
use pixelgischt::stats::Stats;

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

/// The controller of the game running and what the game set on it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Posted {
    /// Counts the games posted.
    pub game: u64,
    /// Counts the changes, games included.
    pub version: u64,
    pub controller: Arc<Controller>,
    pub pictures: Arc<Vec<Picture>>,
    pub rig: Rig,
    /// The state of play.
    pub status: Arc<Status>,
    /// The sailors' statistics.
    pub stats: Arc<Stats>,
}

/// The controller of the game running and what the game set on it, posted
/// by the bridge for gangway.
#[derive(Debug, Default)]
pub struct Notice {
    posted: Mutex<Posted>,
    changed: Condvar,
}

impl Notice {
    pub fn new() -> Notice {
        Notice::default()
    }

    /// Posts the controller of a game that starts, with the images the
    /// phones may show; nothing is set on it yet.
    pub fn post(&self, controller: Controller, pictures: Vec<Picture>) {
        let mut posted = self.lock();
        posted.game += 1;
        posted.version += 1;
        posted.controller = Arc::new(controller);
        posted.pictures = Arc::new(pictures);
        posted.rig = Rig::default();
        self.changed.notify_all();
    }

    /// Posts what the game changed on the controller.
    pub fn change(&self, changes: &[Change]) {
        if changes.is_empty() {
            return;
        }
        let mut posted = self.lock();
        let before = posted.rig.clone();
        for change in changes {
            posted.rig.apply(change);
        }
        if posted.rig != before {
            posted.version += 1;
            self.changed.notify_all();
        }
    }

    /// Posts the state of play.
    pub fn status(&self, status: Status) {
        let mut posted = self.lock();
        if *posted.status != status {
            posted.status = Arc::new(status);
            posted.version += 1;
            self.changed.notify_all();
        }
    }

    /// Posts the sailors' statistics.
    pub fn stats(&self, stats: Stats) {
        let mut posted = self.lock();
        if *posted.stats != stats {
            posted.stats = Arc::new(stats);
            posted.version += 1;
            self.changed.notify_all();
        }
    }

    /// What is posted.
    pub fn read(&self) -> Posted {
        self.lock().clone()
    }

    /// Waits at most `timeout` for a change after version `seen`; what is
    /// posted, if something changed.
    pub fn wait(&self, seen: u64, timeout: Duration) -> Option<Posted> {
        let posted = self.lock();
        let (posted, _) = self
            .changed
            .wait_timeout_while(posted, timeout, |p| p.version == seen)
            .unwrap_or_else(|e| e.into_inner());
        (posted.version != seen).then(|| posted.clone())
    }

    fn lock(&self) -> MutexGuard<'_, Posted> {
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
            Hail::Aboard {
                player,
                display,
                name,
            } => Call::Aboard {
                player,
                display,
                name,
            },
            Hail::Request { player, request } => Call::Request { player, request },
            Hail::Hello { .. } => return Err(GangwayError::NoHello),
        };
        // The captain is going: nothing to play for.
        if input.send(call).is_err() {
            return Ok(());
        }
    }
    Ok(())
}

/// Sends the state of play, the controller posted and what is set on it,
/// and the statistics if there are any yet, then every change, until
/// `done`: a new controller when a game starts, all that is set whenever it
/// changes, the state of play and the statistics whenever they change.
fn tell(out: &mut impl Write, notice: &Notice, done: &AtomicBool) -> Result<(), GangwayError> {
    let mut told = notice.read();
    write_frame(out, &Signal::Status((*told.status).clone()))?;
    write_frame(out, &controller(&told))?;
    write_frame(out, &Signal::Rig(told.rig.clone()))?;
    if *told.stats != Stats::default() {
        write_frame(out, &Signal::Stats((*told.stats).clone()))?;
    }
    while !done.load(Ordering::Relaxed) {
        let Some(posted) = notice.wait(told.version, LOOK) else {
            continue;
        };
        if posted.status != told.status {
            write_frame(out, &Signal::Status((*posted.status).clone()))?;
        }
        if posted.game != told.game {
            write_frame(out, &controller(&posted))?;
            write_frame(out, &Signal::Rig(posted.rig.clone()))?;
        } else if posted.rig != told.rig {
            write_frame(out, &Signal::Rig(posted.rig.clone()))?;
        }
        if posted.stats != told.stats {
            write_frame(out, &Signal::Stats((*posted.stats).clone()))?;
        }
        told = posted;
    }
    Ok(())
}

fn controller(posted: &Posted) -> Signal {
    Signal::Controller {
        controller: (*posted.controller).clone(),
        pictures: (*posted.pictures).clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::controller::{Control, Kind, Layout, Setting, Value};
    use pixelgischt::game::Input;
    use pixelgischt::quarters::{Phase, Request};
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
            layouts: vec![Layout {
                name: "main".into(),
                controls: vec![Control {
                    name: name.into(),
                    kind: Kind::Button,
                    label: String::new(),
                    colour: String::new(),
                    area: [0.0, 0.0, 100.0, 100.0],
                    range: [-1.0, 1.0],
                    spring: false,
                }],
                ..Layout::default()
            }],
        }
    }

    fn picture() -> Picture {
        Picture {
            name: "ship".into(),
            frames: 1,
            png: vec![1, 2, 3],
        }
    }

    fn hull(value: f32) -> Change {
        Change::Set {
            player: None,
            control: "hull".into(),
            setting: Setting {
                value: Some(Value::Number(value)),
                ..Setting::default()
            },
        }
    }

    fn rig(changes: &[Change]) -> Rig {
        let mut rig = Rig::default();
        for change in changes {
            rig.apply(change);
        }
        rig
    }

    fn next(gangway: &mut TcpStream) -> Signal {
        read_frame::<Signal>(gangway).unwrap().expect("a signal")
    }

    /// Says hello and reads the welcome, the state of play, the controller
    /// posted and what is set on it.
    fn greet(gangway: &mut TcpStream) -> (Controller, Rig) {
        write_frame(gangway, &Hail::Hello { version: VERSION }).unwrap();
        assert_eq!(
            read_frame::<Signal>(gangway).unwrap(),
            Some(Signal::Welcome {
                displays: vec!["hall".into(), "foyer".into()],
                rate: 30,
            })
        );
        assert!(matches!(next(gangway), Signal::Status(_)));
        let controller = match next(gangway) {
            Signal::Controller { controller, .. } => controller,
            other => panic!("{other:?}"),
        };
        match next(gangway) {
            Signal::Rig(rig) => (controller, rig),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn tells_the_terms_and_passes_input_on() {
        let (mut gangway, events, _notice) = start();
        assert_eq!(greet(&mut gangway), (Controller::default(), Rig::default()));
        let aboard = Hail::Aboard {
            player: 1,
            display: "foyer".into(),
            name: "Anna".into(),
        };
        write_frame(&mut gangway, &aboard).unwrap();
        let request = Hail::Request {
            player: 1,
            request: Request::Join,
        };
        write_frame(&mut gangway, &request).unwrap();
        write_frame(&mut gangway, &Hail::Input(turn(1))).unwrap();
        write_frame(&mut gangway, &Hail::Input(turn(2))).unwrap();
        let wait = Duration::from_secs(5);
        assert_eq!(
            events.recv_timeout(wait).unwrap(),
            Call::Aboard {
                player: 1,
                display: "foyer".into(),
                name: "Anna".into(),
            }
        );
        assert_eq!(
            events.recv_timeout(wait).unwrap(),
            Call::Request {
                player: 1,
                request: Request::Join
            }
        );
        assert_eq!(events.recv_timeout(wait).unwrap(), Call::Input(turn(1)));
        assert_eq!(events.recv_timeout(wait).unwrap(), Call::Input(turn(2)));
    }

    #[test]
    fn tells_each_new_controller_and_what_is_set_on_it() {
        let (mut gangway, _events, notice) = start();
        notice.post(controller("turn"), vec![picture()]);
        notice.change(&[hull(0.5)]);
        assert_eq!(greet(&mut gangway), (controller("turn"), rig(&[hull(0.5)])));
        // Nothing new is no news.
        notice.change(&[]);
        notice.change(&[hull(0.5)]);
        notice.change(&[hull(0.25)]);
        assert_eq!(next(&mut gangway), Signal::Rig(rig(&[hull(0.25)])));
        // Another game: its controller and an empty rig.
        notice.post(controller("fire"), vec![]);
        assert_eq!(
            next(&mut gangway),
            Signal::Controller {
                controller: controller("fire"),
                pictures: vec![]
            }
        );
        assert_eq!(next(&mut gangway), Signal::Rig(Rig::default()));
    }

    #[test]
    fn the_pictures_go_with_the_controller() {
        let (mut gangway, _events, notice) = start();
        notice.post(controller("turn"), vec![picture()]);
        write_frame(&mut gangway, &Hail::Hello { version: VERSION }).unwrap();
        next(&mut gangway);
        next(&mut gangway);
        assert_eq!(
            next(&mut gangway),
            Signal::Controller {
                controller: controller("turn"),
                pictures: vec![picture()]
            }
        );
    }

    #[test]
    fn tells_the_state_of_play_when_it_changes() {
        let (mut gangway, _events, notice) = start();
        greet(&mut gangway);
        let status = |phase| Status {
            display: "hall".into(),
            games: vec![],
            phase,
            queue: vec![],
        };
        // The same again is no news.
        notice.status(Status::default());
        let running = status(Phase::Running {
            game: "race".into(),
            display: "hall".into(),
            seats: vec![],
            waiting: vec![],
        });
        notice.status(running.clone());
        assert_eq!(next(&mut gangway), Signal::Status(running));
        notice.post(controller("fire"), vec![]);
        assert!(matches!(next(&mut gangway), Signal::Controller { .. }));
    }

    #[test]
    fn tells_the_statistics_when_they_change() {
        let stats = |display: &str| Stats {
            display: display.into(),
            ..Stats::default()
        };
        let (mut gangway, _events, notice) = start();
        greet(&mut gangway);
        // The same again is no news.
        notice.stats(Stats::default());
        notice.stats(stats("hall"));
        assert_eq!(next(&mut gangway), Signal::Stats(stats("hall")));
        notice.stats(stats("hall"));
        notice.stats(stats("foyer"));
        assert_eq!(next(&mut gangway), Signal::Stats(stats("foyer")));
        // A gangway that logs in later gets them after the rest.
        let (mut later, _events, notice) = start();
        notice.stats(stats("hall"));
        greet(&mut later);
        assert_eq!(next(&mut later), Signal::Stats(stats("hall")));
    }

    #[test]
    fn a_notice_waits_for_news() {
        let notice = Notice::new();
        let posted = notice.read();
        assert_eq!(*posted.controller, Controller::default());
        assert_eq!(notice.wait(posted.version, Duration::from_millis(10)), None);
        notice.post(controller("turn"), vec![]);
        let news = notice
            .wait(posted.version, Duration::from_millis(10))
            .unwrap();
        assert_eq!(news.game, posted.game + 1);
        assert_eq!(*news.controller, controller("turn"));
        notice.change(&[hull(1.0)]);
        let more = notice
            .wait(news.version, Duration::from_millis(10))
            .unwrap();
        assert_eq!(more.game, news.game);
        assert_eq!(more.rig, rig(&[hull(1.0)]));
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
