//! gangway in the captain (ADR 31): the phones' threads read the state of
//! play, the controller of the game running and what the game set on it
//! (ADR 22) from gangway's board, which mirrors the bridge's notice, and
//! hand what the players do and ask for to the bridge through a bounded
//! channel.

use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, TrySendError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use gangway::board::Board;
use gangway::dock::{self, Dock, Phones};
use gangway::{Deck, Hail, Handed};
use pixelgischt::controller::{Change, Controller, Picture, Rig};
use pixelgischt::display::Listing;
use pixelgischt::games::Games;
use pixelgischt::quarters::{About, Status};
use pixelgischt::stats::{Numbers, Stats, Voyage};
use pixelgischt::telemetry::Telemetry;

use crate::bridge::{Call, Displays};
use crate::ensign::Ensign;
use crate::logbook::Logbook;
use crate::position::Position;
use crate::stowage::Stowage;

/// How often the mirror looks whether it is to stop.
const LOOK: Duration = Duration::from_millis(100);

/// The most calls waiting for the bridge, from the phones and the input
/// port together. The bridge takes them all each tick; when it falls this
/// far behind, the phones' input is dropped.
pub const CALLS: usize = 4096;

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
    /// The game's ticks a second, at which the phones' state becomes input.
    pub rate: u32,
    /// The state of play.
    pub status: Arc<Status>,
    /// What the games say of themselves, by their ids (ADR 35).
    pub about: Arc<Vec<(String, About)>>,
    /// The sailors' statistics.
    pub stats: Arc<Stats>,
    /// The latest of what the captain measured (ADR 34).
    pub telemetry: Arc<Telemetry>,
    /// The latest games played, for the statistics (ADR 43); nothing the
    /// phones wait for.
    pub voyages: Arc<Vec<Voyage>>,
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
    pub fn post(&self, controller: Controller, pictures: Vec<Picture>, rate: u32) {
        let mut posted = self.lock();
        posted.rate = rate;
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

    /// Posts the latest games played, for the statistics; the phones are
    /// not woken for them.
    pub fn voyages(&self, voyages: Vec<Voyage>) {
        let mut posted = self.lock();
        if *posted.voyages != voyages {
            posted.voyages = Arc::new(voyages);
        }
    }

    /// Posts what the games say of themselves.
    pub fn about(&self, about: Vec<(String, About)>) {
        let mut posted = self.lock();
        if *posted.about != about {
            posted.about = Arc::new(about);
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

    /// Posts the latest of what the captain measured.
    pub fn telemetry(&self, telemetry: Telemetry) {
        let mut posted = self.lock();
        if *posted.telemetry != telemetry {
            posted.telemetry = Arc::new(telemetry);
            posted.version += 1;
            self.changed.notify_all();
        }
    }

    /// The crew's numbers of the latest telemetry (ADR 37), for the game
    /// (ADR 41).
    pub fn numbers(&self) -> Numbers {
        self.lock().telemetry.numbers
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

/// Hands the phones' hails to the bridge on `calls`. Input that finds the
/// channel full is dropped: it would be stale by the time the bridge took
/// it. A player coming aboard or asking for something waits for room.
/// What gangway measured goes into `logbook`.
pub fn deck(calls: SyncSender<Call>, logbook: Arc<Logbook>) -> Deck {
    Arc::new(move |hail| match hail {
        Hail::Input(input) => match calls.try_send(Call::Input(input)) {
            Ok(()) => Handed::Taken,
            Err(TrySendError::Full(_)) => Handed::Dropped,
            Err(TrySendError::Disconnected(_)) => Handed::Gone,
        },
        Hail::Telemetry(sample) => {
            logbook.phone(&sample);
            Handed::Taken
        }
        Hail::Aboard {
            player,
            display,
            name,
        } => {
            logbook.aboard(player, &name);
            calls
                .send(Call::Aboard {
                    player,
                    display,
                    name,
                })
                .is_ok()
                .into()
        }
        Hail::Request { player, request } => {
            calls.send(Call::Request { player, request }).is_ok().into()
        }
    })
}

/// Posts on `board` what is posted on `notice`, and every change, until
/// `stop` is set: a new controller when a game starts, what is set on it
/// whenever it changes, the state of play and the statistics whenever they
/// change.
pub fn mirror(notice: &Notice, board: &Board, stop: &AtomicBool) {
    let mut told = notice.read();
    board.status((*told.status).clone());
    board.about((*told.about).clone());
    if told.rate > 0 {
        board.welcome(told.rate);
    }
    board.post((*told.controller).clone(), (*told.pictures).clone());
    board.rig(told.rig.clone());
    if *told.stats != Stats::default() {
        board.stats((*told.stats).clone());
    }
    if *told.telemetry != Telemetry::default() {
        board.telemetry((*told.telemetry).clone());
    }
    while !stop.load(Ordering::Relaxed) {
        let Some(posted) = notice.wait(told.version, LOOK) else {
            continue;
        };
        if posted.status != told.status {
            board.status((*posted.status).clone());
        }
        if posted.about != told.about {
            board.about((*posted.about).clone());
        }
        if posted.game != told.game {
            board.welcome(posted.rate);
            board.post((*posted.controller).clone(), (*posted.pictures).clone());
        }
        if posted.game != told.game || posted.rig != told.rig {
            board.rig(posted.rig.clone());
        }
        if posted.stats != told.stats {
            board.stats((*posted.stats).clone());
        }
        if posted.telemetry != told.telemetry {
            board.telemetry((*posted.telemetry).clone());
        }
        told = posted;
    }
}

/// The list of displays from harbour goes to the bridge's `displays`, and
/// with the generator's template to `ensign`.
pub fn chart(displays: &Displays, ensign: &Ensign, listing: Listing) {
    let names: Vec<_> = listing
        .displays
        .iter()
        .map(|d| format!("{} at {}", d.name, d.address))
        .collect();
    if names.is_empty() {
        println!("captain: harbour lists no display; an admin enters them in the office");
    } else {
        println!("captain: harbour lists the displays {}", names.join(", "));
    }
    ensign.chart(
        listing.displays.iter().map(|d| d.name.clone()).collect(),
        &listing.join.template,
    );
    ensign.set_rotate(listing.join.rotate);
    displays.set(
        listing
            .displays
            .into_iter()
            .map(|d| (d.name, d.address))
            .collect(),
    );
}

/// harbour lists `games` (ADR 30): they go to `stowage` to be loaded.
pub fn stow(stowage: &Stowage, games: Games) {
    let names: Vec<_> = games.games.iter().map(|g| g.name.as_str()).collect();
    if names.is_empty() {
        println!("captain: harbour lists no game; an admin enters them in the office");
    } else {
        println!("captain: harbour lists the games {}", names.join(", "));
    }
    match &games.figurehead {
        Some(figurehead) => println!("captain: harbour's figurehead is {}", figurehead.name),
        None => println!("captain: harbour names no figurehead"),
    }
    stowage.list(games);
}

/// harbour, logged in to with the captain's key, and where the phones
/// find gangway.
#[derive(Clone)]
pub struct Harbour {
    /// harbour, as gangway talks to it; its clones share the session.
    pub dock: Dock,
    /// Where the captain is: the phones send to its address for them, the
    /// host candidate of each answer.
    pub position: Arc<Position>,
}

/// Where what harbour lists goes, first and on each change.
#[derive(Clone)]
pub struct Lists {
    /// The displays, for the bridge.
    pub displays: Arc<Displays>,
    /// The displays with the generator's template, for their join codes.
    pub ensign: Arc<Ensign>,
    /// The games, to be loaded.
    pub stowage: Arc<Stowage>,
}

/// Starts gangway in the captain: the mirror of `notice`, the statistics
/// for harbour, and the dock, which serves the phones at the
/// installation's displays and hands what they do to `calls`. What harbour
/// lists goes to `lists`. The phones turn their state into input at the
/// tick rate of the game that plays, as `notice` says. Runs until `stop`
/// is set. The phones gangway holds, counted.
pub fn start(
    harbour: &Harbour,
    lists: &Lists,
    notice: &Arc<Notice>,
    calls: SyncSender<Call>,
    logbook: &Arc<Logbook>,
    stop: &Arc<AtomicBool>,
) -> io::Result<Arc<Phones>> {
    let board = Arc::new(Board::new());
    let phones = Arc::clone(board.phones());
    {
        let (notice, board, stop) = (Arc::clone(notice), Arc::clone(&board), Arc::clone(stop));
        thread::Builder::new()
            .name("mirror".into())
            .spawn(move || mirror(&notice, &board, &stop))?;
    }
    // A dev route takes no statistics: the captain's machine is no
    // installation (ADR 42).
    if !harbour.dock.dev_mode() {
        let dock = harbour.dock.clone();
        let (board, stop) = (Arc::clone(&board), Arc::clone(stop));
        thread::Builder::new()
            .name("report".into())
            .spawn(move || dock::report(&dock, &board, dock::STATS_INTERVAL, &stop))?;
    }
    {
        let dock = harbour.dock.clone();
        let (position, deck, stop) = (
            Arc::clone(&harbour.position),
            deck(calls, Arc::clone(logbook)),
            Arc::clone(stop),
        );
        let (displays, ensign) = (Arc::clone(&lists.displays), Arc::clone(&lists.ensign));
        let listed = move |listing: Listing| chart(&displays, &ensign, listing);
        let stowage = Arc::clone(&lists.stowage);
        let offered = move |games: Games| stow(&stowage, games);
        let ip = move || position.phones();
        thread::Builder::new()
            .name("dock".into())
            .spawn(move || dock::run(&dock, &ip, &board, &deck, &listed, &offered, &stop))?;
    }
    Ok(phones)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gangway::board::View;
    use pixelgischt::controller::{Control, Kind, Layout, Setting, Value};
    use pixelgischt::game::Input;
    use pixelgischt::quarters::{Phase, Request};
    use std::sync::mpsc;
    use std::time::Instant;

    #[test]
    fn harbours_list_goes_to_the_displays_and_the_ensign() {
        use pixelgischt::display::{Listed, Listing};
        use pixelgischt::join::JoinCodes;
        let displays = Displays::new(Vec::new(), |_| Err("none".into()));
        let ensign = Ensign::new("https://harbour.example", None);
        let display = |name: &str| Listed {
            name: name.into(),
            address: format!("{name}:1337"),
            title: name.into(),
            description: String::new(),
        };
        chart(
            &displays,
            &ensign,
            Listing {
                displays: vec![display("hall"), display("foyer")],
                join: JoinCodes {
                    template: "https://qr.example/{url}".into(),
                    rotate: 5,
                },
                version: "1".into(),
            },
        );
        assert_eq!(displays.names(), ["hall", "foyer"]);
        assert_eq!(ensign.rotate(), Duration::from_secs(5));
        ensign.sized("foyer", (640, 360));
        let due = ensign.due(Instant::now());
        assert_eq!(due.len(), 1);
        assert_eq!(
            due[0].url,
            "https://qr.example/https%3A%2F%2Fharbour.example%2Fd%2Ffoyer"
        );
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

    /// What player 1 sees of `hull`.
    fn hull_of(board: &Board) -> Option<Setting> {
        let View { settings, .. } = board.view(1, false);
        settings.get("hull").cloned()
    }

    /// A notice mirrored onto a board, until the returned flag is set.
    fn mirrored() -> (Arc<Notice>, Arc<Board>, Arc<AtomicBool>) {
        let (notice, board, stop) = (
            Arc::new(Notice::new()),
            Arc::new(Board::new()),
            Arc::new(AtomicBool::new(false)),
        );
        {
            let (notice, board, stop) =
                (Arc::clone(&notice), Arc::clone(&board), Arc::clone(&stop));
            thread::spawn(move || mirror(&notice, &board, &stop));
        }
        (notice, board, stop)
    }

    /// Waits until `seen` holds of `board`.
    fn until(board: &Board, seen: impl Fn(&Board) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !seen(board) {
            assert!(Instant::now() < deadline, "the board never showed it");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn the_board_takes_each_games_tick_rate() {
        let (notice, board, stop) = mirrored();
        notice.post(controller("turn"), vec![], 10);
        until(&board, |b| b.rate() == 10);
        notice.post(controller("fire"), vec![], 60);
        until(&board, |b| b.rate() == 60);
        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn the_board_mirrors_each_new_controller_and_what_is_set_on_it() {
        let (notice, board, stop) = mirrored();
        notice.post(controller("turn"), vec![picture()], 30);
        notice.change(&[hull(0.5)]);
        until(&board, |b| {
            *b.game().controller == controller("turn") && hull_of(b).is_some()
        });
        assert_eq!(*board.game().pictures, vec![picture()]);
        assert_eq!(
            hull_of(&board).and_then(|s| s.value),
            Some(Value::Number(0.5))
        );
        notice.change(&[hull(0.25)]);
        until(&board, |b| {
            hull_of(b).and_then(|s| s.value) == Some(Value::Number(0.25))
        });
        // Another game: its controller and nothing set.
        let before = board.game().n;
        notice.post(controller("fire"), vec![], 30);
        until(&board, |b| b.game().n == before + 1);
        assert_eq!(*board.game().controller, controller("fire"));
        assert_eq!(hull_of(&board), None);
        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn the_board_mirrors_what_the_games_say_of_themselves() {
        let notice = Arc::new(Notice::new());
        let race = |description: &str| {
            vec![(
                "race".to_string(),
                About {
                    description: description.into(),
                    ..About::default()
                },
            )]
        };
        // Posted before the mirror starts, and after.
        notice.about(race("Round the buoys."));
        let (board, stop) = (Arc::new(Board::new()), Arc::new(AtomicBool::new(false)));
        {
            let (notice, board, stop) =
                (Arc::clone(&notice), Arc::clone(&board), Arc::clone(&stop));
            thread::spawn(move || mirror(&notice, &board, &stop));
        }
        until(&board, |b| *b.game().about == race("Round the buoys."));
        let version = notice.read().version;
        // The same again is no news.
        notice.about(race("Round the buoys."));
        assert_eq!(notice.read().version, version);
        notice.about(race("Twice round."));
        until(&board, |b| *b.game().about == race("Twice round."));
        // A new game keeps it.
        notice.post(controller("turn"), vec![], 30);
        until(&board, |b| *b.game().controller == controller("turn"));
        assert_eq!(*board.game().about, race("Twice round."));
        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn what_was_posted_before_the_mirror_started_is_on_the_board() {
        let notice = Arc::new(Notice::new());
        notice.post(controller("turn"), vec![], 30);
        notice.change(&[hull(1.0)]);
        let board = Board::new();
        let stop = AtomicBool::new(true);
        mirror(&notice, &board, &stop);
        assert_eq!(*board.game().controller, controller("turn"));
        assert_eq!(
            hull_of(&board).and_then(|s| s.value),
            Some(Value::Number(1.0))
        );
        assert_eq!(board.latest_stats(), (0, None));
    }

    #[test]
    fn the_board_mirrors_the_state_of_play_the_statistics_and_the_telemetry() {
        let (notice, board, stop) = mirrored();
        let running = Status {
            display: "hall".into(),
            games: vec![],
            phase: Phase::Running {
                game: "race".into(),
                display: "hall".into(),
                seats: vec![],
                waiting: vec![],
            },
            queue: vec![],
            ..Status::default()
        };
        notice.status(running.clone());
        until(&board, |b| *b.game().status == running);
        let stats = Stats {
            display: "hall".into(),
            ..Stats::default()
        };
        notice.stats(stats.clone());
        until(&board, |b| b.latest_stats().1.is_some());
        assert_eq!(board.latest_stats().1.as_deref(), Some(&stats));
        // And what the captain measured.
        let telemetry = Telemetry {
            game_loop: Some(pixelgischt::telemetry::LoopSample {
                ticks: 30,
                ..Default::default()
            }),
            ..Telemetry::default()
        };
        notice.telemetry(telemetry.clone());
        until(&board, |b| b.latest_telemetry().1.is_some());
        assert_eq!(board.latest_telemetry().1.as_deref(), Some(&telemetry));
        // The same again is no news.
        let (n, _) = board.latest_telemetry();
        notice.telemetry(telemetry);
        notice.status(Status::default());
        until(&board, |b| *b.game().status == Status::default());
        assert_eq!(board.latest_telemetry().0, n);
        stop.store(true, Ordering::Relaxed);
    }

    #[test]
    fn the_deck_hands_hails_to_the_bridge() {
        let (calls, bridge) = mpsc::sync_channel(CALLS);
        let trace = std::env::temp_dir().join(format!("captain-deck-{}", std::process::id()));
        let _ = std::fs::remove_file(&trace);
        let deck = deck(calls, Arc::new(Logbook::tracing(&trace).unwrap()));
        assert_eq!(
            deck(Hail::Aboard {
                player: 1,
                display: "foyer".into(),
                name: "Anna".into(),
            }),
            Handed::Taken
        );
        assert_eq!(
            deck(Hail::Request {
                player: 1,
                request: Request::Join,
            }),
            Handed::Taken
        );
        assert_eq!(deck(Hail::Input(turn(1))), Handed::Taken);
        assert_eq!(
            deck(Hail::Telemetry(gangway::meter::Sample {
                player: 1,
                received: 60,
                ..gangway::meter::Sample::default()
            })),
            Handed::Taken
        );
        // What gangway measured goes into the trace, not to the bridge.
        let line = std::fs::read_to_string(&trace).unwrap();
        assert!(
            line.contains(r#""kind":"phone","player":1,"received":60"#),
            "{line}"
        );
        let _ = std::fs::remove_file(&trace);
        assert_eq!(
            bridge.try_iter().collect::<Vec<_>>(),
            [
                Call::Aboard {
                    player: 1,
                    display: "foyer".into(),
                    name: "Anna".into(),
                },
                Call::Request {
                    player: 1,
                    request: Request::Join,
                },
                Call::Input(turn(1)),
            ]
        );
        drop(bridge);
        assert_eq!(deck(Hail::Input(turn(1))), Handed::Gone);
        assert_eq!(
            deck(Hail::Request {
                player: 1,
                request: Request::Leave,
            }),
            Handed::Gone
        );
    }

    #[test]
    fn input_that_finds_the_bridge_behind_is_dropped_and_requests_wait() {
        let (calls, bridge) = mpsc::sync_channel(2);
        let deck = deck(calls, Arc::new(Logbook::new()));
        for player in 1..=2 {
            assert_eq!(deck(Hail::Input(turn(player))), Handed::Taken);
        }
        // No room: dropped, and gangway learns of it.
        assert_eq!(deck(Hail::Input(turn(3))), Handed::Dropped);
        let waiting = {
            let deck = Arc::clone(&deck);
            thread::spawn(move || {
                deck(Hail::Request {
                    player: 1,
                    request: Request::Start,
                })
            })
        };
        thread::sleep(Duration::from_millis(50));
        assert!(!waiting.is_finished(), "the request did not wait for room");
        let taken: Vec<Call> = (0..3)
            .map(|_| bridge.recv_timeout(Duration::from_secs(5)).unwrap())
            .collect();
        assert_eq!(waiting.join().unwrap(), Handed::Taken);
        assert_eq!(
            taken,
            [
                Call::Input(turn(1)),
                Call::Input(turn(2)),
                Call::Request {
                    player: 1,
                    request: Request::Start,
                },
            ]
        );
    }

    #[test]
    fn a_notice_waits_for_news() {
        let notice = Notice::new();
        let posted = notice.read();
        assert_eq!(*posted.controller, Controller::default());
        assert_eq!(notice.wait(posted.version, Duration::from_millis(10)), None);
        notice.post(controller("turn"), vec![], 30);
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
        let mut rig = Rig::default();
        rig.apply(&hull(1.0));
        assert_eq!(more.rig, rig);
    }
}
