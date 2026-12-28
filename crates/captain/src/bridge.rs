//! The bridge: runs the games through helms (ADR 13) at a fixed tick rate,
//! gives them the players' input, and hands their orders to the crew.
//!
//! Which game runs, the quartermaster ([`Quarters`]) says: the figurehead
//! while nothing is played, else the game the players opened. When it wants
//! another, the game running ends and its sprites are cleared.
//!
//! A game that fails, does not answer in time, or whose helm ends is over:
//! its sprites are cleared, and after a pause the figurehead starts anew
//! in a new helm. A move to another display ends the game the same way; it
//! starts anew there, with that display's size (ADR 20).
//!
//! The displays may change while the captain runs, when an admin changes
//! them in harbour (ADR 32). A game plays to its end on its display; then,
//! or while only the figurehead runs, the crew moves when its display is
//! gone, to the first display, or when its address changed.
//!
//! While nothing is played, the bridge takes soundings of the display
//! (ADR 36): at start and then every so often, in place of the figurehead,
//! which ends for them and starts anew after. A lobby opened meanwhile
//! ends the sounding.

use std::collections::BTreeMap;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::{Child, Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::game::{Answer, Command, Input};
use pixelgischt::manifest::{Manifest, TICK_RATE};
use pixelgischt::protocol::{Order, ProtocolError, read_frame, write_frame};
use pixelgischt::quarters::{Phase, Request};

use crate::crew::{Crew, Station};
use crate::ensign::Ensign;
use crate::gangway::Notice;
use crate::logbook::Logbook;
use crate::quarters::{Berth, Quarters, Wanted};
use crate::signal::Signal;
use crate::sounding::{self, COLOURS, Plumb, Search, Sounding};
use crate::stowage::{Loaded, Stowage};
use crate::watch::{self, Watch};

/// What reaches the bridge from the players and the operator.
#[derive(Clone, Debug, PartialEq)]
pub enum Call {
    /// A player did something.
    Input(Input),
    /// A player's phone came aboard at the display of this name, with the
    /// name the player gave.
    Aboard {
        player: u32,
        display: String,
        name: String,
    },
    /// A player asks to open, join, start or leave a game.
    Request { player: u32, request: Request },
    /// Move the crew to the display of this name.
    Shift(String),
}

/// Asks a display at `HOST:PORT` for its size: the address that answered,
/// and the size. [`pixelgischt::display::survey`], but in tests.
pub type Survey = fn(&str) -> Result<(SocketAddr, (u32, u32)), String>;

/// The displays the crew can draw on, by name, each at `HOST:PORT`, the
/// first where the crew starts. The list may change while the captain
/// runs.
pub struct Displays {
    inner: Mutex<Charted>,
    survey: Survey,
    /// Told each display's size as it is surveyed, once set.
    ensign: OnceLock<Arc<Ensign>>,
}

#[derive(Default)]
struct Charted {
    /// Name and address, in order.
    list: Vec<(String, String)>,
    /// Counts the changes to the list.
    changes: u64,
    /// The changes the crew's display was checked against.
    checked: u64,
    /// The address each display was last surveyed at.
    surveyed: BTreeMap<String, String>,
}

impl Displays {
    pub fn new(list: Vec<(String, String)>, survey: Survey) -> Displays {
        Displays {
            inner: Mutex::new(Charted {
                list,
                ..Charted::default()
            }),
            survey,
            ensign: OnceLock::new(),
        }
    }

    /// Tells `ensign` each display's size from now on, as it is surveyed.
    pub fn sizes_to(&self, ensign: Arc<Ensign>) {
        let _ = self.ensign.set(ensign);
    }

    fn lock(&self) -> MutexGuard<'_, Charted> {
        // A plain list: still usable after a panic elsewhere.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The list is `list` now.
    pub fn set(&self, list: Vec<(String, String)>) {
        let mut inner = self.lock();
        if inner.list != list {
            inner.list = list;
            inner.changes += 1;
        }
    }

    /// The displays' names, in order.
    pub fn names(&self) -> Vec<String> {
        self.lock()
            .list
            .iter()
            .map(|(name, _)| name.clone())
            .collect()
    }

    /// The first display's name, if there is one.
    pub fn first(&self) -> Option<String> {
        self.lock().list.first().map(|(name, _)| name.clone())
    }

    /// The display called `name`, asked for its size at its address,
    /// resolved now. The sailors get the address that answered.
    pub fn station(&self, name: &str) -> Result<Station, String> {
        let address = self
            .lock()
            .list
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, a)| a.clone())
            .ok_or_else(|| format!("there is no display {name:?}"))?;
        let (answered, size) =
            (self.survey)(&address).map_err(|e| format!("display {name:?} at {address}: {e}"))?;
        self.lock().surveyed.insert(name.to_string(), address);
        if let Some(ensign) = self.ensign.get() {
            ensign.sized(name, size);
        }
        Ok(Station {
            name: name.to_string(),
            display: answered.to_string(),
            size,
        })
    }

    /// The first display that answers, in the order of the list.
    pub fn answering(&self) -> Result<Station, String> {
        let names: Vec<String> = self.lock().list.iter().map(|(n, _)| n.clone()).collect();
        if names.is_empty() {
            return Err("there is no display".into());
        }
        let mut failed = Vec::new();
        for name in &names {
            match self.station(name) {
                Ok(station) => return Ok(station),
                Err(e) => failed.push(e),
            }
        }
        Err(format!("no display answers: {}", failed.join("; ")))
    }

    /// Where the crew at display `here` is to go after the list changed:
    /// to `here` anew when its address changed, or, when `here` is gone, to
    /// the first display that answers; nothing when the list did not change
    /// since the last time, or not for `here`.
    pub fn recheck(&self, here: &str) -> Option<Result<Station, String>> {
        let moved = {
            let mut inner = self.lock();
            if inner.checked == inner.changes {
                return None;
            }
            inner.checked = inner.changes;
            match inner.list.iter().find(|(n, _)| n == here) {
                Some((_, address)) => inner.surveyed.get(here) != Some(address),
                None => false,
            }
        };
        if moved {
            return Some(self.station(here));
        }
        if self.lock().list.iter().any(|(n, _)| n == here) {
            return None;
        }
        Some(
            self.answering()
                .map_err(|e| format!("display {here:?} is gone, and {e}")),
        )
    }
}

/// The pace of the game.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// From one tick to the next; `None` for each game's own tick rate,
    /// from its manifest.
    pub tick: Option<Duration>,
    /// How long the helm may take to load the game.
    pub start: Duration,
    /// How long it may take to answer a tick.
    pub answer: Duration,
    /// The pause before a game that ended starts anew.
    pub restart: Duration,
}

impl Pace {
    /// Each game at the tick rate its manifest says.
    pub fn of_each_game() -> Pace {
        Pace {
            tick: None,
            start: Duration::from_secs(5),
            answer: Duration::from_secs(1),
            restart: Duration::from_secs(2),
        }
    }

    /// Every game at `rate` ticks a second, whatever it says: for tests and
    /// measurements.
    pub fn at(rate: u32) -> Pace {
        Pace {
            tick: Some(Duration::from_secs(1) / rate.max(1)),
            ..Pace::of_each_game()
        }
    }

    /// From one tick to the next of the game in `dir`, and the ticks a
    /// second that makes.
    fn tick_of(&self, dir: Option<&Path>) -> (Duration, u32) {
        let tick = self.tick.unwrap_or_else(|| {
            let rate = dir
                .and_then(|dir| Manifest::read(dir).ok())
                .map_or(TICK_RATE, |m| m.tick_rate());
            Duration::from_secs(1) / rate
        });
        let rate = (Duration::from_secs(1).as_nanos() / tick.as_nanos().max(1)).max(1);
        (tick, u32::try_from(rate).unwrap_or(u32::MAX))
    }
}

/// A helm running, as the bridge talks to it.
pub struct Helm {
    pub to: Box<dyn Write + Send>,
    pub from: Box<dyn Read + Send>,
    /// Ends the helm.
    pub end: Box<dyn FnOnce() + Send>,
}

/// Starts helms for a game's directory.
pub type Launch = dyn Fn(&Path) -> io::Result<Helm>;

/// Starts helms as processes: `helm GAME-DIRECTORY`.
pub fn spawn(helm: PathBuf) -> impl Fn(&Path) -> io::Result<Helm> {
    move |game| {
        let mut child: Child = Process::new(&helm)
            .arg(game)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let to = child.stdin.take().expect("stdin is piped");
        let from = child.stdout.take().expect("stdout is piped");
        Ok(Helm {
            to: Box::new(BufWriter::new(to)),
            from: Box::new(BufReader::new(from)),
            end: Box::new(move || {
                let _ = child.kill();
                let _ = child.wait();
            }),
        })
    }
}

#[derive(Debug, thiserror::Error)]
enum Over {
    #[error("starting the helm: {0}")]
    Launch(io::Error),
    #[error("talking to the helm: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the game failed: {0}")]
    Failed(String),
    #[error("the helm ended")]
    Ended,
    #[error("the game did not answer within {0:?}")]
    Late(Duration),
    #[error("the helm answered out of turn")]
    OutOfTurn,
}

/// How the bridge takes soundings (ADR 36).
pub struct Soundings<'a> {
    pub rules: sounding::Rules,
    /// Opens the connection to read the display back.
    pub plumb: &'a Plumb,
    /// Gets each sounding taken.
    pub sounded: &'a dyn Fn(&Sounding),
}

/// What the bridge works with.
pub struct Bridge<'a> {
    pub launch: &'a Launch,
    pub crew: &'a Crew,
    pub displays: &'a Displays,
    pub calls: &'a Receiver<Call>,
    pub notice: &'a Notice,
    /// Where the watch on the game loop writes (ADR 34).
    pub logbook: &'a Logbook,
    pub pace: Pace,
    /// harbour's games, loaded, if the captain has harbour (ADR 30).
    pub stowage: Option<&'a Stowage>,
    /// In dev mode (ADR 42): reads the figurehead and the games anew from
    /// their directories, when a lobby opens and when a phone restarts.
    pub reread: Option<&'a Reread>,
    /// In dev mode: the dev route's QR code on the display while no phone
    /// is connected (ADR 42).
    pub signal: Option<&'a Signal>,
    /// The displays' join codes, for the figurehead (ADR 45), if the
    /// captain has harbour or a dev route.
    pub ensign: Option<&'a Ensign>,
    /// Soundings, if the captain takes them.
    pub soundings: Option<Soundings<'a>>,
    pub stop: &'a AtomicBool,
}

/// Reads the figurehead and the games on offer: why not, when one does not
/// read.
pub type Reread = dyn Fn() -> Result<(Option<PathBuf>, Vec<Berth>), String> + Sync;

/// Runs the games the quartermaster wants, one after the other, until
/// `stop` is set: helms from `launch`, on the crew's display, with the
/// players' and the operator's `calls`. When the quartermaster wants
/// another of `displays`, or a [`Call::Shift`] asks for one, the game ends,
/// the crew moves and the game starts anew there. The state of play, the
/// controller of each game that starts and what it sets go on `notice`.
pub fn command(bridge: &Bridge, quarters: &mut Quarters) {
    quarters.moved(&bridge.crew.station().name);
    bridge.notice.about(quarters.about());
    let mut n = 0;
    // The first sounding at once, if any.
    let mut due = Due {
        at: bridge
            .soundings
            .as_ref()
            .and_then(|s| s.rules.every)
            .map(|_| Instant::now()),
        changes: bridge.crew.changes().0,
    };
    while !bridge.stop.load(Ordering::Relaxed) {
        let wanted = quarters.wanted();
        if let Some(soundings) = &bridge.soundings
            && sounding_due(bridge, quarters, due)
        {
            let changes = bridge.crew.changes().0;
            // The next display's turn waits for the sounding of this one.
            quarters.hold_turns(true);
            let shift = sound(bridge, quarters, soundings, &mut n);
            quarters.hold_turns(false);
            due = Due {
                at: soundings.rules.every.map(|every| Instant::now() + every),
                changes,
            };
            n += 1;
            bridge.crew.order(n, vec![Order::Clear], &[]);
            if let Some(station) = shift {
                move_crew(bridge, station);
            }
            continue;
        }
        let (shift, failed) = match &wanted {
            Wanted::Hold { .. } => (hold(bridge, quarters, &wanted, due), false),
            Wanted::Figurehead { dir, .. } | Wanted::Game { dir, .. } => {
                let running = |dir: Option<&PathBuf>| {
                    if let Some(stowage) = bridge.stowage {
                        stowage.running(dir.cloned());
                    }
                };
                running(Some(dir));
                let voyaged = voyage(bridge, quarters, &wanted, dir, &mut n, due);
                running(None);
                match voyaged {
                    Ok(shift) => (shift, false),
                    Err(over) => {
                        eprintln!("captain: {over}");
                        quarters.failed(wanted.run(), Instant::now());
                        (None, true)
                    }
                }
            }
        };
        // Whatever the game left goes.
        n += 1;
        bridge.crew.order(n, vec![Order::Clear], &[]);
        if let Some(station) = shift {
            move_crew(bridge, station);
        }
        if failed {
            let until = Instant::now() + bridge.pace.restart;
            while Instant::now() < until && !bridge.stop.load(Ordering::Relaxed) {
                if let Some(station) = hear(bridge, quarters, None, &mut 0) {
                    move_crew(bridge, station);
                }
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

/// Takes a sounding of the crew's display: a binary search over the
/// rectangle's sizes for where the share falls under the threshold, each
/// size drawn for a while and then read back. Ends early, and
/// tells nothing, when the display cannot be read, `stop` is set or
/// something else is wanted; returns the display to move to, if the crew
/// is to move. The caller clears what was drawn. Without sailors nothing
/// is drawn nor read: the reach is empty.
fn sound(
    bridge: &Bridge,
    quarters: &mut Quarters,
    soundings: &Soundings,
    n: &mut u64,
) -> Option<Station> {
    let station = bridge.crew.station();
    let rules = soundings.rules;
    let sailors = u32::try_from(bridge.crew.sailors()).unwrap_or(u32::MAX);
    if sailors == 0 {
        let pixels = pixels(&station);
        let sounding = Sounding::empty(station.name, rules.threshold, pixels);
        tell(bridge, soundings, sounding, Crewed::default());
        return None;
    }
    let began = (sent(bridge.crew), Instant::now());
    let mut lead = match (soundings.plumb)(&station) {
        Ok(lead) => lead,
        Err(e) => {
            eprintln!("captain: no sounding of display {}: {e}", station.name);
            return None;
        }
    };
    let wanted = quarters.wanted();
    let mut search = Search::new(
        sounding::sizes(station.size.0, station.size.1),
        rules.threshold,
    );
    let mut taken = 0;
    while let Some(rect) = search.next() {
        let colour = COLOURS[taken % COLOURS.len()];
        taken += 1;
        *n += 1;
        bridge
            .crew
            .order(*n, sounding::orders(rect, colour, bridge.crew.now()), &[]);
        let until = Instant::now() + rules.settle;
        while Instant::now() < until {
            if bridge.stop.load(Ordering::Relaxed) {
                return None;
            }
            if let Some(station) = hear(bridge, quarters, None, &mut 0) {
                println!("captain: the crew moves; no sounding");
                return Some(station);
            }
            if quarters.wanted() != wanted || !quiet(quarters) {
                println!("captain: a game is wanted; the sounding ends");
                return None;
            }
            thread::sleep(Duration::from_millis(20));
        }
        match lead.sample(rect, colour, rules.samples, *n) {
            Ok(found) => search.found(found.share()),
            Err(e) => {
                eprintln!("captain: no sounding of display {}: {e}", station.name);
                return None;
            }
        }
    }
    let steps = search.steps();
    let sounding = Sounding {
        pixels: pixels(&station),
        display: station.name,
        threshold: rules.threshold,
        reach: sounding::reach(&steps, rules.threshold),
        steps,
    };
    let crewed = Crewed {
        rate: rate(sent(bridge.crew).saturating_sub(began.0), began.1.elapsed()),
        sailors,
    };
    tell(bridge, soundings, sounding, crewed);
    None
}

/// What the crew did while a sounding was taken: the pixels it sent a
/// second and its sailors.
#[derive(Clone, Copy, Debug, Default)]
struct Crewed {
    rate: u64,
    sailors: u32,
}

/// The pixels the crew sent since the captain started, as its sailors
/// counted them.
fn sent(crew: &Crew) -> u64 {
    crew.totals().1.iter().map(|t| t.pixels).sum()
}

/// `pixels` sent over `taken`, a second; none over no time.
fn rate(pixels: u64, taken: Duration) -> u64 {
    let millis = taken.as_millis();
    if millis == 0 {
        return 0;
    }
    u64::try_from(u128::from(pixels) * 1000 / millis).unwrap_or(u64::MAX)
}

/// The pixels of `station`'s display.
fn pixels(station: &Station) -> u64 {
    u64::from(station.size.0) * u64::from(station.size.1)
}

/// Logs a sounding taken and hands it on.
fn tell(bridge: &Bridge, soundings: &Soundings, sounding: Sounding, crewed: Crewed) {
    println!("captain: {sounding}");
    bridge
        .logbook
        .sounding(&sounding, crewed.rate, crewed.sailors);
    (soundings.sounded)(&sounding);
}

/// The quartermaster offers what was `loaded`, and `notice` tells what the
/// games say of themselves; says so when the games on offer change.
fn offer(quarters: &mut Quarters, notice: &Notice, loaded: Loaded) {
    let before = quarters.status().games;
    quarters.allow(loaded.own, loaded.blocked);
    quarters.offer(loaded.figurehead, loaded.berths, Instant::now());
    notice.about(quarters.about());
    let games = quarters.status().games;
    if games != before {
        let names: Vec<_> = games.iter().map(|g| g.name.as_str()).collect();
        if names.is_empty() {
            println!("captain: no games on offer");
        } else {
            println!("captain: offering {}", names.join(", "));
        }
    }
}

fn move_crew(bridge: &Bridge, station: Station) {
    println!(
        "captain: the crew moves to display {} at {}, {}x{}",
        station.name, station.display, station.size.0, station.size.1
    );
    bridge.crew.moved(station);
}

/// Whether nothing is played: no lobby, no game, none over, none waiting.
fn quiet(quarters: &Quarters) -> bool {
    let status = quarters.status();
    status.phase == Phase::Free && status.queue.is_empty()
}

/// When the next sounding is due (ADR 36): at `at`, none if `None`, or
/// earlier, once the crew has changed since it counted `changes` and then
/// stayed the same for the rules' calm.
#[derive(Clone, Copy, Debug)]
struct Due {
    at: Option<Instant>,
    changes: u64,
}

/// Whether a sounding is due and may be taken now.
fn sounding_due(bridge: &Bridge, quarters: &Quarters, due: Due) -> bool {
    let (Some(soundings), Some(at)) = (&bridge.soundings, due.at) else {
        return false;
    };
    let (changes, changed) = bridge.crew.changes();
    let calm = u64::try_from(soundings.rules.calm.as_micros()).unwrap_or(u64::MAX);
    let settled = changes != due.changes && bridge.crew.now().saturating_sub(changed) >= calm;
    (Instant::now() >= at || settled) && quiet(quarters)
}

/// Waits while nothing is to run, until the quartermaster wants something,
/// `stop` is set, a sounding is `due` or the crew is to move:
/// then to where.
fn hold(bridge: &Bridge, quarters: &mut Quarters, wanted: &Wanted, due: Due) -> Option<Station> {
    while !bridge.stop.load(Ordering::Relaxed)
        && quarters.wanted() == *wanted
        && !sounding_due(bridge, quarters, due)
    {
        if let Some(station) = hear(bridge, quarters, None, &mut 0) {
            return Some(station);
        }
        if let Some(signal) = bridge.signal {
            signal.keep(bridge.crew);
        }
        thread::sleep(Duration::from_millis(20));
    }
    None
}

/// Takes the calls waiting and the time that passed: input for the game
/// goes into `input` if given and is dropped otherwise; `heard` counts the
/// calls taken. Posts the state of play. Returns the display to move to,
/// if the quartermaster or a call wants one other than the crew's.
fn hear(
    bridge: &Bridge,
    quarters: &mut Quarters,
    mut input: Option<&mut Vec<Input>>,
    heard: &mut u32,
) -> Option<Station> {
    let mut shift = None;
    if let Some(loaded) = bridge.stowage.and_then(Stowage::take) {
        offer(quarters, bridge.notice, loaded);
    }
    // Games players brought (ADR 40).
    let brought = bridge
        .stowage
        .map(Stowage::take_brought)
        .unwrap_or_default();
    if !brought.is_empty() {
        for b in brought {
            quarters.brought(b.player, &b.reference, b.loaded, Instant::now());
        }
        bridge.notice.about(quarters.about());
    }
    // What the games' cache keeps (ADR 44).
    if let Some(stowage) = bridge.stowage {
        stowage.in_use(quarters.dirs());
    }
    for call in bridge.calls.try_iter() {
        *heard = heard.saturating_add(1);
        let now = Instant::now();
        match call {
            Call::Input(event) => {
                if quarters.input(&event, now)
                    && let Some(input) = input.as_mut()
                {
                    input.push(event);
                }
            }
            Call::Aboard {
                player,
                display,
                name,
            } => {
                println!("captain: player {player} ({name}) is at display {display}");
                quarters.aboard(player, &display, &name);
            }
            Call::Request { player, request } => {
                let asked = format!("{request:?}");
                let opened = match &request {
                    Request::Open(id) => Some(id.clone()),
                    _ => None,
                };
                // In dev mode, the games as their files are now.
                if let Some(reread) = bridge.reread
                    && matches!(request, Request::Open(_) | Request::Restart)
                {
                    match reread() {
                        Ok((figurehead, berths)) => {
                            quarters.offer(figurehead, berths, now);
                            bridge.notice.about(quarters.about());
                        }
                        Err(e) => eprintln!("captain: {e}; the games stay as read before"),
                    }
                }
                match quarters.request(player, request, now) {
                    Ok(()) => {
                        println!("captain: player {player}: {asked}");
                        // A game that follows its branch plays it as it
                        // is now (ADR 30).
                        if let (Some(stowage), Some(id)) = (bridge.stowage, opened) {
                            stowage.refresh(&id);
                        }
                    }
                    Err(e) => println!("captain: player {player}: {asked}: {e}"),
                }
                for (player, reference) in quarters.take_loads() {
                    match bridge.stowage {
                        Some(stowage) => stowage.bring(player, reference),
                        None => quarters.brought(
                            player,
                            &reference.to_string(),
                            Err("this captain loads no games from GitHub".into()),
                            now,
                        ),
                    }
                }
            }
            Call::Shift(name) if name == bridge.crew.station().name => {
                println!("captain: the crew is at display {name} already");
            }
            Call::Shift(name) => match bridge.displays.station(&name) {
                Ok(station) => {
                    quarters.moved(&station.name);
                    shift = Some(station);
                    break;
                }
                Err(e) => eprintln!("captain: not moving: {e}"),
            },
        }
    }
    // While nothing is played, the displays show their join codes in turn
    // (ADR 45), with harbour or a dev route.
    if let Some(ensign) = bridge.ensign {
        quarters.turn_among(bridge.displays.names(), ensign.rotate());
    }
    quarters.tick(Instant::now());
    let here = bridge.crew.station().name;
    // A game plays to its end where it is; else the crew follows a change
    // of its display.
    if shift.is_none() && !matches!(quarters.wanted(), Wanted::Game { .. }) {
        match bridge.displays.recheck(&here) {
            Some(Ok(station)) => {
                quarters.moved(&station.name);
                if station != bridge.crew.station() {
                    shift = Some(station);
                }
            }
            Some(Err(e)) => eprintln!("captain: not moving: {e}"),
            None => {}
        }
    }
    if shift.is_none() && quarters.display() != bridge.crew.station().name {
        match bridge.displays.station(quarters.display()) {
            Ok(station) => shift = Some(station),
            Err(e) => {
                // The game stays where the crew is.
                eprintln!("captain: not moving: {e}");
                quarters.unreached(&here);
            }
        }
    }
    bridge.notice.status(quarters.status());
    bridge.notice.voyages(quarters.voyages());
    shift
}

/// One run of game `dir`, until it is over, `stop` is set, the
/// quartermaster wants another, a sounding is `due` while the
/// figurehead runs, or the crew is to move: then to where. `n` is the tick
/// counter, which goes on across runs.
fn voyage(
    bridge: &Bridge,
    quarters: &mut Quarters,
    wanted: &Wanted,
    dir: &Path,
    n: &mut u64,
    due: Due,
) -> Result<Option<Station>, Over> {
    // Calls from before the game are not for it; a move is.
    if let Some(station) = hear(bridge, quarters, None, &mut 0) {
        return Ok(Some(station));
    }
    let Helm { mut to, from, end } = (bridge.launch)(dir).map_err(Over::Launch)?;
    let (send, answers) = mpsc::channel();
    let mut from = from;
    let reader = thread::spawn(move || {
        loop {
            let read = read_frame::<Answer>(&mut from);
            let ended = !matches!(read, Ok(Some(_)));
            if send.send(read).is_err() || ended {
                return;
            }
        }
    });
    let sailed = sail(bridge, quarters, wanted, &mut to, &answers, n, due);
    drop(to);
    end();
    let _ = reader.join();
    sailed
}

fn sail(
    bridge: &Bridge,
    quarters: &mut Quarters,
    wanted: &Wanted,
    to: &mut impl Write,
    answers: &Receiver<Result<Option<Answer>, ProtocolError>>,
    n: &mut u64,
    due: Due,
) -> Result<Option<Station>, Over> {
    let Bridge {
        crew,
        notice,
        logbook,
        pace,
        ..
    } = *bridge;
    let size = crew.station().size;
    let dir = match wanted {
        Wanted::Figurehead { dir, .. } | Wanted::Game { dir, .. } => Some(dir.as_path()),
        Wanted::Hold { .. } => None,
    };
    let (tick, rate) = pace.tick_of(dir);
    let ask = |to: &mut dyn Write, command: &Command, within: Duration| -> Result<Answer, Over> {
        write_frame(&mut &mut *to, command)?;
        to.flush().map_err(ProtocolError::from)?;
        match answers.recv_timeout(within) {
            Ok(Ok(Some(Answer::Failed { reason }))) => Err(Over::Failed(reason)),
            Ok(Ok(Some(answer))) => Ok(answer),
            Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => Err(Over::Ended),
            Ok(Err(e)) => Err(e.into()),
            Err(RecvTimeoutError::Timeout) => Err(Over::Late(within)),
        }
    };
    // The figurehead: nobody, every setting at its default.
    let (players, settings) = match wanted {
        Wanted::Game {
            players, settings, ..
        } => (players.clone(), settings.clone()),
        _ => Default::default(),
    };
    // The figurehead shows its display's join code.
    let join = match wanted {
        Wanted::Figurehead { .. } => bridge
            .ensign
            .and_then(|ensign| ensign.code(&crew.station().name)),
        _ => None,
    };
    let start = Command::Start {
        width: size.0,
        height: size.1,
        t: crew.now(),
        players,
        settings,
        crew: notice.numbers(),
        join,
    };
    let Answer::Ready {
        name,
        orders,
        weights,
        controller,
        pictures,
        changes,
    } = ask(to, &start, pace.start)?
    else {
        return Err(Over::OutOfTurn);
    };
    println!("captain: the game {name:?} starts");
    // Input from while the game loaded is not for it; a move is. Taken
    // before the game shows, so that input from then on reaches it.
    if let Some(station) = hear(bridge, quarters, None, &mut 0) {
        return Ok(Some(station));
    }
    // Who came and went while it loaded is in its start.
    quarters.take_events();
    notice.post(controller, pictures, rate);
    notice.change(&changes);
    *n += 1;
    crew.order(*n, orders, &weights);
    let mut next = Instant::now() + tick;
    let mut watch = Watch::new(Instant::now());
    while !bridge.stop.load(Ordering::Relaxed) {
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            thread::sleep(wait);
        }
        // Behind: no catching up.
        let (at, missed) = watch::next_tick(next + tick, Instant::now(), tick);
        next = at;
        watch.missed(missed);
        let began = Instant::now();
        let mut input = Vec::new();
        let mut heard = 0;
        if let Some(station) = hear(bridge, quarters, Some(&mut input), &mut heard) {
            return Ok(Some(station));
        }
        if !wanted.same(&quarters.wanted()) {
            return Ok(None);
        }
        // Not during a sounding: it would read the code as fog.
        if let Some(signal) = bridge.signal {
            signal.keep(crew);
        }
        // The figurehead makes way for a sounding.
        if matches!(wanted, Wanted::Figurehead { .. }) && sounding_due(bridge, quarters, due) {
            return Ok(None);
        }
        let events = quarters.take_events();
        *n += 1;
        let tick = Command::Tick {
            n: *n,
            t: crew.now(),
            events,
            input,
            waiting: quarters.waiting(),
            crew: notice.numbers(),
        };
        let asked = Instant::now();
        let answer = ask(to, &tick, pace.answer)?;
        let helm = asked.elapsed();
        match answer {
            Answer::Orders {
                n: answered,
                orders,
                weights,
                changes,
                leaving,
                over,
            } if answered == *n => {
                notice.change(&changes);
                // A tick without orders sends nothing.
                if !orders.is_empty() {
                    crew.order(*n, orders, &weights);
                }
                if !leaving.is_empty() {
                    println!("captain: the game lets players {leaving:?} go");
                    quarters.release(wanted.run(), &leaving, Instant::now());
                }
                if let Some(outcome) = over {
                    quarters.over(wanted.run(), outcome, Instant::now());
                }
            }
            _ => return Err(Over::OutOfTurn),
        }
        watch.tick(began.elapsed(), helm, heard);
        if let Some(sample) = watch.sample(Instant::now()) {
            logbook.game_loop(sample);
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crew::Papers;
    use crate::quarters::{Berth, Rules};
    use pixelgischt::quarters::{About, Offering, Phase, Status};
    use pixelgischt::stats::Numbers;
    use pixelgischt::telemetry::Telemetry;
    use std::sync::Arc;

    /// Stops the bridge when dropped: also when a test fails, so that its
    /// scope ends.
    struct Halt<'a>(&'a AtomicBool);

    impl Drop for Halt<'_> {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    /// Only the figurehead `dir`.
    fn alone(dir: PathBuf) -> Quarters {
        Quarters::new(Some(dir), vec![], Rules::default())
    }

    /// Runs the bridge until `stop` is set.
    fn bridge(
        launch: &Launch,
        crew: &Crew,
        calls: &Receiver<Call>,
        notice: &Notice,
        pace: Pace,
        stop: &AtomicBool,
        quarters: &mut Quarters,
    ) {
        bridge_on(
            &displays(),
            launch,
            crew,
            calls,
            notice,
            pace,
            stop,
            quarters,
        );
    }

    /// The same, on `displays`.
    #[allow(clippy::too_many_arguments)] // What a bridge is made of, plainly.
    fn bridge_on(
        displays: &Displays,
        launch: &Launch,
        crew: &Crew,
        calls: &Receiver<Call>,
        notice: &Notice,
        pace: Pace,
        stop: &AtomicBool,
        quarters: &mut Quarters,
    ) {
        bridge_logged(
            displays,
            launch,
            crew,
            calls,
            notice,
            &Logbook::new(),
            pace,
            stop,
            quarters,
        );
    }

    /// The same, writing to `logbook`.
    #[allow(clippy::too_many_arguments)] // What a bridge is made of, plainly.
    fn bridge_logged(
        displays: &Displays,
        launch: &Launch,
        crew: &Crew,
        calls: &Receiver<Call>,
        notice: &Notice,
        logbook: &Logbook,
        pace: Pace,
        stop: &AtomicBool,
        quarters: &mut Quarters,
    ) {
        let bridge = Bridge {
            launch,
            crew,
            displays,
            calls,
            notice,
            logbook,
            pace,
            stowage: None,
            reread: None,
            signal: None,
            ensign: None,
            soundings: None,
            stop,
        };
        command(&bridge, quarters);
    }

    /// Helms as threads of `helm::run` on the game in `dir`, over pipes.
    fn helms(dir: &Path) -> io::Result<Helm> {
        {
            let (from_captain, to) = io::pipe()?;
            let (from, to_captain) = io::pipe()?;
            let dir = dir.to_path_buf();
            thread::spawn(move || {
                let (mut input, mut out) = (BufReader::new(from_captain), to_captain);
                let _ = helm::run::run(&dir, &mut input, &mut out, Default::default());
            });
            Ok(Helm {
                to: Box::new(to),
                from: Box::new(from),
                end: Box::new(|| {}),
            })
        }
    }

    fn game(name: &str, script: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("captain-bridge-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("pixelgischt.toml"),
            "name = \"Bridge\"\nentry = \"main.luau\"\n[images.dot]\nfile = \"dot.png\"\n",
        )
        .unwrap();
        std::fs::copy(tracer().join("pattern.png"), dir.join("dot.png")).unwrap();
        std::fs::write(dir.join("main.luau"), script).unwrap();
        dir
    }

    fn tracer() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games/tracer")
    }

    fn quick() -> Pace {
        Pace {
            tick: Some(Duration::from_millis(10)),
            start: Duration::from_secs(5),
            // A busy machine's game may be slow to answer; those that are
            // to miss their time set their own.
            answer: Duration::from_secs(2),
            restart: Duration::from_millis(50),
        }
    }

    #[test]
    fn a_game_is_played_at_its_own_tick_rate() {
        let dir = game(
            "rate",
            r#"
            local dot
            return {
                start = function() dot = pg.sprite{image = "dot", x = 1, y = 2} end,
                tick = function() dot:move(1, 0) end,
            }
            "#,
        );
        let manifest = std::fs::read_to_string(dir.join("pixelgischt.toml")).unwrap();
        std::fs::write(
            dir.join("pixelgischt.toml"),
            format!("tick_rate = 5\n{manifest}"),
        )
        .unwrap();
        let crew = Arc::new(Crew::new(Instant::now(), hall()));
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (_send, calls) = mpsc::channel();
        let (notice, stop) = (Arc::new(Notice::new()), Arc::new(AtomicBool::new(false)));
        let handle = {
            let (crew, notice, stop) = (Arc::clone(&crew), Arc::clone(&notice), Arc::clone(&stop));
            thread::spawn(move || {
                let pace = Pace {
                    tick: None,
                    ..quick()
                };
                bridge_on(
                    &displays(),
                    &helms,
                    &crew,
                    &calls,
                    &notice,
                    pace,
                    &stop,
                    &mut alone(dir),
                );
            })
        };
        // The first batch: the game's start.
        next(&batches);
        // When each batch was sent, by the crew's clock: the gaps between
        // them are the game's tick, whenever the test gets to read them. A
        // stall of the machine stretches a gap or two, not the middle one.
        let mut sent = Vec::new();
        while sent.len() < 11 {
            if let Some(&Order::Tick { t, .. }) = next(&batches).last() {
                sent.push(t);
            }
        }
        let mut gaps: Vec<u64> = sent.windows(2).map(|w| w[1] - w[0]).collect();
        gaps.sort_unstable();
        let middle = gaps[gaps.len() / 2];
        // 5 ticks a second: 200 ms, not the 33 ms of the default rate.
        assert!(
            (150_000..=260_000).contains(&middle),
            "{middle} µs between ticks: {gaps:?}"
        );
        // gangway hears the rate with the game.
        assert_eq!(notice.read().rate, 5);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn the_game_sees_the_crews_numbers_as_the_captain_counted_them() {
        let dir = game(
            "numbers",
            r#"
            local dot
            return {
                start = function()
                    dot = pg.sprite{image = "dot", x = pg.crew().sailors}
                end,
                tick = function()
                    local x = dot:position()
                    if x ~= pg.crew().sailors then dot:move(pg.crew().sailors, 0) end
                end,
            }
            "#,
        );
        let crew = Arc::new(Crew::new(Instant::now(), hall()));
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (_send, calls) = mpsc::channel();
        let (notice, stop) = (Arc::new(Notice::new()), Arc::new(AtomicBool::new(false)));
        let counted = |sailors| Telemetry {
            numbers: Numbers {
                sailors,
                ..Numbers::default()
            },
            ..Telemetry::default()
        };
        // Counted before the game starts: its start sees them.
        notice.telemetry(counted(2));
        let handle = {
            let (crew, notice, stop) = (Arc::clone(&crew), Arc::clone(&notice), Arc::clone(&stop));
            thread::spawn(move || {
                bridge_on(
                    &displays(),
                    &helms,
                    &crew,
                    &calls,
                    &notice,
                    quick(),
                    &stop,
                    &mut alone(dir),
                );
            })
        };
        let placed = next(&batches);
        assert!(
            placed
                .iter()
                .any(|o| matches!(o, Order::Place { x: 2, .. })),
            "{placed:?}"
        );
        // Counted anew while it runs: the next tick sees them.
        notice.telemetry(counted(4));
        let moved = next(&batches);
        assert!(
            matches!(moved[..], [Order::Move { x: 4, .. }, Order::Tick { .. }]),
            "the game moves its dot to the new count: {moved:?}"
        );
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    /// A bridge running, with one sailor joined.
    type Running = (
        Arc<Crew>,
        Receiver<crate::crew::Batch>,
        mpsc::Sender<Call>,
        Arc<AtomicBool>,
        thread::JoinHandle<()>,
    );

    /// Addresses and sizes as if resolved and asked: the hall is 100x50 at
    /// 10.0.0.1, also as `hall.lan`, the foyer 30x20 at 10.0.0.2, the attic
    /// 40x20 at fd00::3; the cellar does not answer.
    fn survey(display: &str) -> Result<(SocketAddr, (u32, u32)), String> {
        let at = |a: &str| a.parse().unwrap();
        match display {
            "hall:1" => Ok((at("10.0.0.1:1"), (100, 50))),
            "hall.lan:2" => Ok((at("10.0.0.1:2"), (100, 50))),
            "foyer:1" => Ok((at("10.0.0.2:1"), (30, 20))),
            "attic:1" => Ok((at("[fd00::3]:1"), (40, 20))),
            _ => Err("no answer".into()),
        }
    }

    fn list(displays: &[(&str, &str)]) -> Vec<(String, String)> {
        displays
            .iter()
            .map(|(name, address)| (name.to_string(), address.to_string()))
            .collect()
    }

    fn displays() -> Displays {
        Displays::new(
            list(&[
                ("hall", "hall:1"),
                ("foyer", "foyer:1"),
                ("cellar", "cellar:1"),
            ]),
            survey,
        )
    }

    fn hall() -> Station {
        displays().station("hall").unwrap()
    }

    /// Runs the bridge on `dir` with one sailor joined, at the hall;
    /// returns the crew, the sailor's batches, the call sender, the stop
    /// flag and the thread.
    fn run(dir: PathBuf) -> Running {
        run_on(dir, Arc::new(displays()))
    }

    /// The same, on `displays`, whose first is surveyed for the start.
    fn run_on(dir: PathBuf, displays: Arc<Displays>) -> Running {
        let first = displays.first().unwrap();
        let crew = Arc::new(Crew::new(Instant::now(), displays.station(&first).unwrap()));
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (crew, stop) = (Arc::clone(&crew), Arc::clone(&stop));
            thread::spawn(move || {
                bridge_on(
                    &displays,
                    &helms,
                    &crew,
                    &calls,
                    &Notice::new(),
                    quick(),
                    &stop,
                    &mut alone(dir),
                );
            })
        };
        (crew, batches, send, stop, handle)
    }

    fn input(control: &str, value: f32) -> Call {
        Call::Input(Input {
            player: 1,
            control: control.into(),
            value,
        })
    }

    /// The next batch, within five seconds.
    fn next(batches: &Receiver<crate::crew::Batch>) -> Vec<Order> {
        batches
            .recv_timeout(Duration::from_secs(5))
            .expect("a batch")
            .to_vec()
    }

    #[test]
    fn the_games_orders_reach_the_crew_with_input() {
        let (_crew, batches, send, stop, handle) = run(game(
            "input",
            r#"
            local dot
            return {
                start = function() dot = pg.sprite{image = "dot", x = 1, y = 2} end,
                tick = function(input)
                    for _, e in input do dot:move(e.value, 0) end
                end,
            }
            "#,
        ));
        let first = next(&batches);
        assert!(matches!(first[0], Order::Image { id: 1, .. }));
        assert!(matches!(
            first[1],
            Order::Place {
                sprite: 1,
                x: 1,
                y: 2,
                ..
            }
        ));
        assert!(matches!(first[2], Order::Tick { .. }));
        send.send(input("go", 30.0)).unwrap();
        // Ticks without orders send nothing; the next batch is the move.
        let moved = next(&batches);
        assert!(
            matches!(
                moved[0],
                Order::Move {
                    sprite: 1,
                    x: 30,
                    ..
                }
            ),
            "{moved:?}"
        );
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn a_failing_game_is_cleared_and_starts_anew() {
        let (_crew, batches, _send, stop, handle) = run(game(
            "failing",
            r#"
            local ticks = 0
            return {
                start = function() pg.sprite{image = "dot"} end,
                tick = function()
                    ticks += 1
                    if ticks == 3 then error("sunk") end
                end,
            }
            "#,
        ));
        assert!(matches!(next(&batches)[1], Order::Place { .. }));
        assert_eq!(next(&batches)[0], Order::Clear);
        // Anew.
        assert!(matches!(next(&batches)[1], Order::Place { .. }));
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    /// A helm that loads the game and then never answers.
    fn mute(_: &Path) -> io::Result<Helm> {
        let (from_captain, to) = io::pipe()?;
        let (from, mut to_captain) = io::pipe()?;
        thread::spawn(move || {
            let mut input = BufReader::new(from_captain);
            while let Ok(Some(command)) = read_frame::<Command>(&mut input) {
                if let Command::Start { .. } = command {
                    let ready = Answer::Ready {
                        name: "Mute".into(),
                        orders: vec![],
                        weights: vec![],
                        controller: Default::default(),
                        pictures: vec![],
                        changes: vec![],
                    };
                    write_frame(&mut to_captain, &ready).unwrap();
                }
            }
        });
        Ok(Helm {
            to: Box::new(to),
            from: Box::new(from),
            end: Box::new(|| {}),
        })
    }

    #[test]
    fn a_game_that_does_not_answer_in_time_is_over() {
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (_send, calls) = mpsc::channel();
        let stop = AtomicBool::new(false);
        let pace = Pace {
            answer: Duration::from_millis(50),
            ..quick()
        };
        let started = Instant::now();
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, halt) = (&crew, &stop);
            scope.spawn(move || {
                let mut quarters = alone("mute".into());
                bridge(
                    &mute,
                    crew,
                    &calls,
                    &Notice::new(),
                    pace,
                    halt,
                    &mut quarters,
                );
            });
            // Ready, with nothing in it, sends nothing; then the game is
            // over.
            let cleared = batches.recv_timeout(Duration::from_secs(5));
            stop.store(true, Ordering::Relaxed);
            assert_eq!(cleared.expect("a batch")[0], Order::Clear);
            assert!(started.elapsed() >= pace.answer);
        });
    }

    #[test]
    fn a_game_that_does_not_load_is_tried_again() {
        let (_crew, batches, _send, stop, handle) = run(game("unloadable", "return 1"));
        assert_eq!(next(&batches)[0], Order::Clear);
        assert_eq!(next(&batches)[0], Order::Clear);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn the_tracer_runs_and_turns() {
        let (_crew, batches, send, stop, handle) = run(tracer());
        // Its images first, then the pattern.
        let first = next(&batches);
        let place = first.iter().find(|o| matches!(o, Order::Place { .. }));
        assert!(
            matches!(place, Some(Order::Place { vx, .. }) if *vx > 0.0),
            "{place:?}"
        );
        send.send(input("turn", 1.0)).unwrap();
        let turned = next(&batches);
        assert!(
            matches!(turned[0], Order::Move { vx, vy, .. } if vx < 0.0 && vy < 0.0),
            "{turned:?}"
        );
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    /// Reads from a helm, but slowly: each read waits 15 ms.
    struct Slow(Box<dyn Read + Send>);

    impl Read for Slow {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            thread::sleep(Duration::from_millis(15));
            self.0.read(buf)
        }
    }

    #[test]
    fn the_watch_sees_a_slow_game_fall_behind() {
        let crew = Arc::new(Crew::new(Instant::now(), hall()));
        let _batches = crew.join(1, "deck", Papers::ours()).batches;
        let (_send, calls) = mpsc::channel::<Call>();
        let stop = Arc::new(AtomicBool::new(false));
        let logbook = Arc::new(Logbook::new());
        let handle = {
            let (crew, stop, logbook) =
                (Arc::clone(&crew), Arc::clone(&stop), Arc::clone(&logbook));
            thread::spawn(move || {
                let slow = |dir: &Path| {
                    let helm = helms(dir)?;
                    Ok(Helm {
                        from: Box::new(Slow(helm.from)),
                        ..helm
                    })
                };
                bridge_logged(
                    &displays(),
                    &slow,
                    &crew,
                    &calls,
                    &Notice::new(),
                    &logbook,
                    quick(),
                    &stop,
                    &mut alone(tracer()),
                );
            })
        };
        let _halt = Halt(&stop);
        let deadline = Instant::now() + Duration::from_secs(10);
        let sample = loop {
            if let Some(sample) = logbook.latest().game_loop.filter(|s| s.ticks > 0) {
                break sample;
            }
            assert!(Instant::now() < deadline, "no sample of the game loop");
            thread::sleep(Duration::from_millis(50));
        };
        // Ticks of 10 ms, a helm that takes 15 ms and more to answer.
        let helm = sample.helm.expect("ticks were done");
        assert!(helm.median >= 15.0, "{sample:?}");
        assert!(sample.tick.unwrap().max >= helm.median, "{sample:?}");
        assert!(sample.missed >= sample.ticks, "{sample:?}");
        assert!(sample.ticks < 100, "{sample:?}");
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn while_nothing_is_played_the_crew_takes_the_displays_in_turn() {
        use crate::ensign::Ensign;
        let displays = displays();
        let crew = Crew::new(Instant::now(), displays.station("hall").unwrap());
        let _batches = crew.join(1, "deck", Papers::ours()).batches;
        let (_send, calls) = mpsc::channel();
        let (notice, logbook, stop) = (Notice::new(), Logbook::new(), AtomicBool::new(false));
        // A second each; cellar does not answer.
        let ensign = Ensign::new("https://harbour.example", None);
        ensign.set_rotate(1);
        let mut quarters = alone(shows_join("turns", 10));
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (displays, crew, notice, logbook, ensign, halt) =
                (&displays, &crew, &notice, &logbook, &ensign, &stop);
            scope.spawn(move || {
                let bridge = Bridge {
                    launch: &helms,
                    crew,
                    displays,
                    calls: &calls,
                    notice,
                    logbook,
                    pace: quick(),
                    stowage: None,
                    reread: None,
                    signal: None,
                    ensign: Some(ensign),
                    soundings: None,
                    stop: halt,
                };
                command(&bridge, &mut quarters);
            });
            // Hall, foyer, past the silent cellar to hall, and foyer again.
            let mut seen = vec![crew.station().name];
            let deadline = Instant::now() + Duration::from_secs(20);
            while seen.len() < 4 {
                assert!(Instant::now() < deadline, "only {seen:?}");
                let here = crew.station().name;
                if seen.last() != Some(&here) {
                    seen.push(here);
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(seen, ["hall", "foyer", "hall", "foyer"]);
        });
    }

    #[test]
    fn a_shift_ends_the_game_moves_the_crew_and_starts_it_there() {
        let (crew, batches, send, stop, handle) = run(game(
            "shift",
            r#"
            return {
                start = function()
                    pg.sprite{image = "dot", x = pg.width, y = pg.height}
                end,
                tick = function() end,
            }
            "#,
        ));
        let placed = |batch: &[Order]| match batch[1] {
            Order::Place { x, y, .. } => (x, y),
            _ => panic!("{batch:?}"),
        };
        assert_eq!(placed(&next(&batches)), (100, 50));
        // Unknown, silent or the same display: nothing happens.
        for name in ["attic", "cellar", "hall"] {
            send.send(Call::Shift(name.into())).unwrap();
        }
        send.send(Call::Aboard {
            player: 1,
            display: "foyer".into(),
            name: "Anna".into(),
        })
        .unwrap();
        assert!(batches.recv_timeout(Duration::from_millis(200)).is_err());
        assert_eq!(crew.station().name, "hall");
        send.send(Call::Shift("foyer".into())).unwrap();
        assert_eq!(next(&batches)[0], Order::Clear);
        assert_eq!(
            next(&batches)[..],
            [Order::Moved {
                display: "10.0.0.2:1".into(),
                width: 30,
                height: 20
            }]
        );
        assert_eq!(crew.station(), displays().station("foyer").unwrap());
        // Let go, the sailor logs in again and finds the game anew, at the
        // foyer's size: in the state it gets, or in a batch soon after.
        let again = crew.join(1, "deck", Papers::ours());
        assert_eq!(again.station.name, "foyer");
        let started = if again.state.len() > 1 {
            again.state.to_vec()
        } else {
            next(&again.batches)
        };
        assert_eq!(placed(&started), (30, 20));
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    /// A game whose start sets its bar `hull` for everyone, and whose ticks
    /// set it for player 1.
    fn rigged() -> PathBuf {
        let dir = std::env::temp_dir().join(format!("captain-rigged-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("pixelgischt.toml"),
            "name = \"Rigged\"\nentry = \"main.luau\"\n\
             [[controller.controls]]\nname = \"hull\"\nkind = \"bar\"\narea = [0, 0, 100, 100]\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("main.luau"),
            "return { start = function() pg.set{ hull = 1 } end,\n\
             tick = function() pg.player(1):set{ hull = 0.5 } end }",
        )
        .unwrap();
        dir
    }

    #[test]
    fn the_games_controller_and_changes_are_posted() {
        let crew = Crew::new(Instant::now(), hall());
        let (_send, calls) = mpsc::channel();
        let (notice, stop) = (Notice::new(), AtomicBool::new(false));
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt) = (&crew, &notice, &stop);
            scope.spawn(move || {
                let mut quarters = alone(rigged());
                bridge(&helms, crew, &calls, notice, quick(), halt, &mut quarters);
            });
            // The state of play comes first; then the game.
            let mut posted = notice.read();
            while posted.game == 0 || posted.rig.settings.is_empty() {
                posted = notice
                    .wait(posted.version, Duration::from_secs(5))
                    .expect("a game");
            }
            assert_eq!(posted.controller.layouts[0].controls[0].name, "hull");
            let bar = |v: f32| pixelgischt::controller::Setting {
                value: Some(pixelgischt::controller::Value::Number(v)),
                ..Default::default()
            };
            assert_eq!(posted.rig.settings["hull"], bar(1.0));
            let ticked = notice
                .wait(posted.version, Duration::from_secs(5))
                .expect("a tick's change");
            stop.store(true, Ordering::Relaxed);
            assert_eq!(ticked.status, posted.status);
            assert_eq!(ticked.game, posted.game);
            assert_eq!(ticked.rig.settings_of(1)["hull"], bar(0.5));
            assert_eq!(ticked.rig.settings_of(2)["hull"], bar(1.0));
        });
    }

    /// A game that shows a dot at `x` and logs its players' comings and
    /// goings as its outcome when input `end` comes.
    fn played(name: &str, x: u32) -> PathBuf {
        game(
            name,
            &format!(
                r#"
                local log = {{}}
                return {{
                    start = function()
                        pg.sprite{{image = "dot", x = {x}}}
                        for _, p in pg.players() do table.insert(log, p.name) end
                    end,
                    join = function(p) table.insert(log, "+" .. p.name) end,
                    leave = function(n) table.insert(log, "-" .. n) end,
                    tick = function(input)
                        for _, e in input do
                            if e.control == "end" then pg.over(table.concat(log, " ")) end
                        end
                    end,
                }}
                "#
            ),
        )
    }

    fn request(player: u32, request: Request) -> Call {
        Call::Request { player, request }
    }

    /// The first batch that places a sprite: where.
    fn placed(batches: &Receiver<crate::crew::Batch>) -> u32 {
        loop {
            for order in next(batches) {
                if let Order::Place { x, .. } = order {
                    return x as u32;
                }
            }
        }
    }

    /// A game that draws the join code at x 7 when it has one, else its
    /// dot at x `x`.
    fn shows_join(name: &str, x: u32) -> PathBuf {
        game(
            name,
            &format!(
                r#"
                return {{
                    start = function()
                        if pg.join then
                            assert(pg.join.display == "hall", pg.join.display)
                            assert(pg.join.url == "https://harbour.example/d/hall", pg.join.url)
                            assert(pg.images.join.frames == 1)
                            pg.sprite{{image = "join", x = 7}}
                        else
                            assert(pg.images.join == nil)
                            pg.sprite{{image = "dot", x = {x}}}
                        end
                    end,
                    tick = function() end,
                }}
                "#
            ),
        )
    }

    #[test]
    fn the_figurehead_gets_its_displays_join_code_and_a_game_does_not() {
        use crate::ensign::{Ensign, plain};
        let displays = displays();
        let crew = Crew::new(Instant::now(), displays.station("hall").unwrap());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, logbook, stop) = (Notice::new(), Logbook::new(), AtomicBool::new(false));
        let ensign = Ensign::new("https://harbour.example", None);
        let race = Berth {
            offering: Offering {
                settings: Vec::new(),
                id: "race".into(),
                name: "Race".into(),
                players: [1, 3],
                late: true,
                source: None,
            },
            dir: shows_join("join-race", 20),
            about: About::default(),
        };
        let mut quarters = Quarters::new(
            Some(shows_join("join-figurehead", 10)),
            vec![race],
            Rules::default(),
        );
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (displays, crew, notice, logbook, ensign, halt) =
                (&displays, &crew, &notice, &logbook, &ensign, &stop);
            scope.spawn(move || {
                let bridge = Bridge {
                    launch: &helms,
                    crew,
                    displays,
                    calls: &calls,
                    notice,
                    logbook,
                    pace: quick(),
                    stowage: None,
                    reread: None,
                    signal: None,
                    ensign: Some(ensign),
                    soundings: None,
                    stop: halt,
                };
                command(&bridge, &mut quarters);
            });
            // The figurehead: the plain code of hall's page, as image 2,
            // after the manifest's dot.
            let code = plain("https://harbour.example/d/hall").unwrap();
            let first = next(&batches);
            assert!(
                first.contains(&Order::image(2, std::slice::from_ref(&code)).unwrap()),
                "{first:?}"
            );
            assert!(
                first
                    .iter()
                    .any(|o| matches!(o, Order::Place { image: 2, x: 7, .. })),
                "{first:?}"
            );
            // A game opened from the lobby has none.
            send.send(Call::Aboard {
                player: 1,
                display: "hall".into(),
                name: "Anna".into(),
            })
            .unwrap();
            send.send(request(1, Request::Open("race".into()))).unwrap();
            send.send(request(1, Request::Start)).unwrap();
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 20);
        });
    }

    #[test]
    fn players_open_play_and_end_a_game() {
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop) = (Notice::new(), AtomicBool::new(false));
        let race = Berth {
            offering: Offering {
                settings: Vec::new(),
                id: "race".into(),
                name: "Race".into(),
                players: [1, 3],
                late: true,
                source: None,
            },
            dir: played("race", 20),
            about: About::default(),
        };
        // The outcome shows long enough for the test to see it on a busy
        // machine, and short enough that the figurehead comes back within
        // the wait for a batch.
        let rules = Rules {
            over: Duration::from_secs(2),
            ..Rules::default()
        };
        let mut quarters = Quarters::new(Some(played("figurehead", 10)), vec![race], rules);
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt) = (&crew, &notice, &stop);
            scope.spawn(move || {
                bridge(&helms, crew, &calls, notice, quick(), halt, &mut quarters);
            });
            assert_eq!(placed(&batches), 10);
            send.send(Call::Aboard {
                player: 1,
                display: "hall".into(),
                name: "Anna".into(),
            })
            .unwrap();
            send.send(request(1, Request::Open("race".into()))).unwrap();
            send.send(request(1, Request::Start)).unwrap();
            // The figurehead goes, the race comes.
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 20);
            send.send(request(2, Request::Join)).unwrap();
            // Unseated: not for the game.
            send.send(Call::Input(Input {
                player: 3,
                control: "end".into(),
                value: 1.0,
            }))
            .unwrap();
            send.send(request(2, Request::Leave)).unwrap();
            send.send(Call::Input(Input {
                player: 1,
                control: "end".into(),
                value: 1.0,
            }))
            .unwrap();
            let deadline = Instant::now() + Duration::from_secs(10);
            let over = loop {
                let posted = notice.wait(0, Duration::from_secs(5)).unwrap();
                if let Phase::Over { outcome, .. } = &posted.status.phase {
                    break outcome.clone();
                }
                assert!(
                    Instant::now() < deadline,
                    "the game never showed its outcome"
                );
                thread::sleep(Duration::from_millis(10));
            };
            // Player 3's "end" was dropped; player 1's ended it.
            assert_eq!(over.unwrap().text, "Anna +Player 2 -2");
            // After the outcome shows, the figurehead again, and a rematch
            // for the last player.
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 10);
            assert!(matches!(
                &notice.read().status.phase,
                Phase::Lobby { invited, .. } if *invited == [1]
            ));
            // The game played is posted for the statistics, over.
            let voyages = notice.read().voyages.clone();
            assert_eq!(voyages.len(), 1, "{voyages:?}");
            assert_eq!(voyages[0].ending, Some(pixelgischt::stats::Ending::Over));
            assert!(voyages[0].ended.is_some());
            stop.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    fn the_last_player_leaving_brings_the_figurehead_back_at_once() {
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop) = (Notice::new(), AtomicBool::new(false));
        let race = Berth {
            offering: Offering {
                settings: Vec::new(),
                id: "race".into(),
                name: "Race".into(),
                players: [1, 3],
                late: true,
                source: None,
            },
            dir: played("race", 20),
            about: About::default(),
        };
        // An end that would show far longer than the test waits.
        let rules = Rules {
            over: Duration::from_secs(60),
            ..Rules::default()
        };
        let mut quarters = Quarters::new(Some(played("figurehead", 10)), vec![race], rules);
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt) = (&crew, &notice, &stop);
            scope.spawn(move || {
                bridge(&helms, crew, &calls, notice, quick(), halt, &mut quarters);
            });
            assert_eq!(placed(&batches), 10);
            send.send(Call::Aboard {
                player: 1,
                display: "hall".into(),
                name: "Anna".into(),
            })
            .unwrap();
            send.send(request(1, Request::Open("race".into()))).unwrap();
            send.send(request(1, Request::Start)).unwrap();
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 20);
            send.send(request(1, Request::Leave)).unwrap();
            // The race goes, the figurehead comes, with no end shown.
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 10);
            assert_eq!(notice.read().status.phase, Phase::Free);
            let voyages = notice.read().voyages.clone();
            assert_eq!(voyages.len(), 1, "{voyages:?}");
            assert_eq!(voyages[0].ending, Some(pixelgischt::stats::Ending::Closed));
            stop.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    fn in_dev_mode_the_code_shows_over_the_figurehead_until_a_phone_comes() {
        use crate::signal::{SIGNAL, Signal};
        use gangway::dock::Phones;
        // Room for the code, which a display too small does without.
        let big = Displays::new(list(&[("big", "big:1")]), |_| {
            Ok(("10.0.0.9:1".parse().unwrap(), (640, 360)))
        });
        let crew = Crew::new(Instant::now(), big.station("big").unwrap());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (_send, calls) = mpsc::channel::<Call>();
        let (notice, stop, logbook) = (Notice::new(), AtomicBool::new(false), Logbook::new());
        let mut quarters =
            Quarters::new(Some(played("signal-bow", 10)), Vec::new(), Rules::default());
        let (signal, phones) = (Signal::new(), Phones::new());
        signal.watch(Arc::clone(&phones));
        signal.page("https://h.example/dev/0123456789abcdef");
        // Whether a batch places the code, or takes it away.
        let shows = |orders: &[Order]| {
            orders.iter().find_map(|o| match o {
                Order::Place {
                    sprite: SIGNAL,
                    layer,
                    ..
                } => Some(*layer == u16::MAX),
                Order::Remove { sprite: SIGNAL } => Some(false),
                _ => None,
            })
        };
        let until = |want: bool| loop {
            if shows(&next(&batches)) == Some(want) {
                break;
            }
        };
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, logbook, signal) = (&crew, &notice, &stop, &logbook, &signal);
            scope.spawn(move || {
                let bridge = Bridge {
                    launch: &helms,
                    crew,
                    displays: &big,
                    calls: &calls,
                    notice,
                    logbook,
                    pace: quick(),
                    stowage: None,
                    reread: None,
                    signal: Some(signal),
                    ensign: None,
                    soundings: None,
                    stop: halt,
                };
                command(&bridge, &mut quarters);
            });
            until(true);
            assert!(crew.holds(SIGNAL));
            let held = phones.hold().expect("room for a phone");
            until(false);
            assert!(!crew.holds(SIGNAL));
            drop(held);
            until(true);
            stop.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    fn in_dev_mode_a_lobby_and_a_restart_read_the_game_anew() {
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop, logbook) = (Notice::new(), AtomicBool::new(false), Logbook::new());
        let race = played("dev-race", 20);
        let games = crate::config::Games {
            figurehead: played("dev-bow", 10),
            offered: vec![("race".into(), race.clone())],
        };
        let rename = |name: &str| {
            let manifest = race.join("pixelgischt.toml");
            let text = std::fs::read_to_string(&manifest).unwrap();
            let line = text.lines().next().unwrap().to_string();
            std::fs::write(
                &manifest,
                text.replacen(&line, &format!("name = {name:?}"), 1),
            )
            .unwrap();
        };
        let reread = {
            let games = games.clone();
            move || {
                crate::local::read(&games).map(|berths| (Some(games.figurehead.clone()), berths))
            }
        };
        let mut quarters = Quarters::new(
            Some(games.figurehead.clone()),
            crate::local::read(&games).unwrap(),
            Rules::default(),
        );
        quarters.allow_restarts();
        let named = |notice: &Notice| notice.read().status.games[0].name.clone();
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, logbook) = (&crew, &notice, &stop, &logbook);
            let reread: &Reread = &reread;
            scope.spawn(move || {
                let bridge = Bridge {
                    launch: &helms,
                    crew,
                    displays: &displays(),
                    calls: &calls,
                    notice,
                    logbook,
                    pace: quick(),
                    stowage: None,
                    reread: Some(reread),
                    signal: None,
                    ensign: None,
                    soundings: None,
                    stop: halt,
                };
                command(&bridge, &mut quarters);
            });
            assert_eq!(placed(&batches), 10);
            assert_eq!(named(notice), "Bridge");
            send.send(Call::Aboard {
                player: 1,
                display: "hall".into(),
                name: "Anna".into(),
            })
            .unwrap();
            // Renamed before the lobby opens: the lobby has the new name.
            rename("Renamed");
            send.send(request(1, Request::Open("race".into()))).unwrap();
            send.send(request(1, Request::Start)).unwrap();
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 20);
            assert_eq!(named(notice), "Renamed");
            // The script changed while it plays: a restart plays it as it
            // is now.
            let script = race.join("main.luau");
            let text = std::fs::read_to_string(&script).unwrap();
            std::fs::write(&script, text.replace("x = 20", "x = 30")).unwrap();
            rename("Again");
            send.send(request(1, Request::Restart)).unwrap();
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 30);
            assert_eq!(named(notice), "Again");
            assert!(matches!(notice.read().status.phase, Phase::Running { .. }));
            // A game that no longer reads: offered as read before, but it
            // fails to start, and says why.
            std::fs::write(race.join("pixelgischt.toml"), "not toml [").unwrap();
            send.send(request(1, Request::Restart)).unwrap();
            loop {
                let posted = notice.wait(0, Duration::from_secs(5)).unwrap();
                if matches!(posted.status.phase, Phase::Over { .. }) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(named(notice), "Again");
            stop.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    fn harbours_games_are_offered_once_loaded_and_a_lobby_loads_them_anew() {
        use crate::stowage::{self, Stowage};
        use pixelgischt::games::{Games, Listed};
        use pixelgischt::loader::{Game, Reference};
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop) = (Notice::new(), AtomicBool::new(false));
        let (stowage, displays, logbook) = (Stowage::new(), displays(), Logbook::new());
        // GitHub as the test has it: the bow puts its dot at 10, the race
        // at 20, then at 30 once its branch moved on.
        let loads = Mutex::new(Vec::<String>::new());
        let load = |reference: &Reference| -> Result<Game, String> {
            let text = reference.to_string();
            let mut loads = loads.lock().unwrap();
            loads.push(text.clone());
            let dir = match text.as_str() {
                "anna/bow" => played("stowed-bow", 10),
                _ if loads.len() <= 2 => played("stowed-race", 20),
                _ => {
                    let dir = played("stowed-race-2", 30);
                    let manifest = dir.join("pixelgischt.toml");
                    let text = std::fs::read_to_string(&manifest).unwrap();
                    std::fs::write(&manifest, text.replace("\"Bridge\"", "\"Race 2\"")).unwrap();
                    dir
                }
            };
            let manifest = pixelgischt::manifest::Manifest::read(&dir).unwrap();
            Ok(Game {
                reference: reference.clone(),
                commit: "0".repeat(40),
                dir,
                manifest,
            })
        };
        let listed = |id: i64, reference: &str| Listed {
            id,
            reference: reference.into(),
            name: String::new(),
            players: [1, 1],
        };
        // What each trim of the cache keeps.
        let trims = Mutex::new(Vec::<std::collections::BTreeSet<PathBuf>>::new());
        let trim = |keep: &std::collections::BTreeSet<PathBuf>| {
            trims.lock().unwrap().push(keep.clone());
        };
        // Nothing until harbour's games are loaded.
        let mut quarters = Quarters::new(None, Vec::new(), Rules::default());
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, stowed) = (&crew, &notice, &stop, &stowage);
            let (displays, logbook, load, trim) = (&displays, &logbook, &load, &trim);
            scope.spawn(move || {
                // Each lobby loads anew here, as the test opens one at once.
                let pace = stowage::Pace {
                    refresh: Duration::ZERO,
                    ..stowage::Pace::default()
                };
                stowage::run(stowed, load, trim, pace, halt)
            });
            scope.spawn(move || {
                let bridge = Bridge {
                    launch: &helms,
                    crew,
                    displays,
                    calls: &calls,
                    notice,
                    logbook,
                    pace: quick(),
                    stowage: Some(stowed),
                    reread: None,
                    signal: None,
                    ensign: None,
                    soundings: None,
                    stop: halt,
                };
                command(&bridge, &mut quarters);
            });
            stowage.list(Games {
                version: "1".into(),
                games: vec![listed(5, "anna/race@main")],
                figurehead: Some(listed(6, "anna/bow")),
                ..Games::default()
            });
            // The figurehead comes, the race is on offer by harbour's id.
            assert_eq!(placed(&batches), 10);
            let status = notice.wait(0, Duration::from_secs(5)).unwrap().status;
            assert_eq!(status.games[0].id, "5");
            // What the games say of themselves goes to the phones with
            // them.
            let about: Vec<_> = notice
                .read()
                .about
                .iter()
                .map(|(id, _)| id.clone())
                .collect();
            assert_eq!(about, ["5"]);
            assert_eq!(status.games[0].name, "Bridge");
            send.send(request(1, Request::Open("5".into()))).unwrap();
            // The lobby loads the branch anew; the game started after
            // plays it.
            let until = Instant::now() + Duration::from_secs(5);
            while notice.read().status.games[0].name != "Race 2" {
                assert!(Instant::now() < until, "not loaded anew");
                thread::sleep(Duration::from_millis(10));
            }
            send.send(request(1, Request::Start)).unwrap();
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 30);
            assert_eq!(
                *loads.lock().unwrap(),
                ["anna/race@main", "anna/bow", "anna/race@main"]
            );
            // Loading the branch anew kept the race as it was, which the
            // bridge offered, and the figurehead, which it ran (ADR 44). The
            // stowage trims after it tells what it loaded: waited for.
            let until = Instant::now() + Duration::from_secs(5);
            while trims.lock().unwrap().len() < 3 {
                assert!(Instant::now() < until, "not trimmed after the load");
                thread::sleep(Duration::from_millis(10));
            }
            let trims = trims.lock().unwrap();
            assert_eq!(trims.len(), 3, "{trims:?}");
            let kept: Vec<String> = trims[2]
                .iter()
                .map(|dir| dir.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            for dir in ["stowed-bow", "stowed-race", "stowed-race-2"] {
                assert!(kept.iter().any(|k| k.ends_with(dir)), "{dir}: {kept:?}");
            }
            drop(trims);
            stop.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    fn the_game_starts_with_the_settings_chosen_in_its_lobby() {
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop) = (Notice::new(), AtomicBool::new(false));
        // A game that puts its dot where its setting says.
        let dir = game(
            "set",
            "return { start = function() pg.sprite{image = \"dot\", x = pg.settings.x} end, \
             tick = function() end }",
        );
        let manifest = std::fs::read_to_string(dir.join("pixelgischt.toml")).unwrap()
            + "[settings.x]\nlabel = \"X\"\n\
               choices = [{ value = 20, label = \"Near\" }, { value = 30, label = \"Far\" }]\n";
        std::fs::write(dir.join("pixelgischt.toml"), manifest).unwrap();
        let offered = pixelgischt::manifest::Manifest::read(&dir)
            .unwrap()
            .offered_settings();
        let berth = Berth {
            offering: Offering {
                id: "set".into(),
                name: "Set".into(),
                players: [1, 2],
                late: false,
                settings: offered,
                source: None,
            },
            dir,
            about: About::default(),
        };
        let mut quarters = Quarters::new(
            Some(played("figurehead", 10)),
            vec![berth],
            Rules::default(),
        );
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt) = (&crew, &notice, &stop);
            scope.spawn(move || {
                bridge(&helms, crew, &calls, notice, quick(), halt, &mut quarters);
            });
            assert_eq!(placed(&batches), 10);
            // The opener chooses far, and starts.
            send.send(request(9, Request::Open("set".into()))).unwrap();
            send.send(request(
                9,
                Request::Set {
                    setting: "x".into(),
                    value: "30".into(),
                },
            ))
            .unwrap();
            send.send(request(9, Request::Start)).unwrap();
            assert_eq!(next(&batches)[0], Order::Clear);
            assert_eq!(placed(&batches), 30);
            stop.store(true, Ordering::Relaxed);
        });
    }

    #[test]
    fn opening_a_game_at_another_display_moves_the_crew_there() {
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop) = (Notice::new(), AtomicBool::new(false));
        let race = Berth {
            offering: Offering {
                settings: Vec::new(),
                id: "race".into(),
                name: "Race".into(),
                players: [2, 3],
                late: false,
                source: None,
            },
            dir: played("race-moved", 20),
            about: About::default(),
        };
        let mut quarters = Quarters::new(
            Some(played("figurehead-moved", 10)),
            vec![race],
            Rules::default(),
        );
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt) = (&crew, &notice, &stop);
            scope.spawn(move || {
                bridge(&helms, crew, &calls, notice, quick(), halt, &mut quarters);
            });
            assert_eq!(placed(&batches), 10);
            send.send(Call::Aboard {
                player: 1,
                display: "foyer".into(),
                name: "Anna".into(),
            })
            .unwrap();
            send.send(request(1, Request::Open("race".into()))).unwrap();
            // The figurehead goes from the hall and comes at the foyer.
            assert_eq!(next(&batches)[0], Order::Clear);
            assert!(matches!(
                &next(&batches)[..],
                [Order::Moved { width: 30, .. }]
            ));
            let again = crew.join(1, "deck", Papers::ours());
            assert_eq!(again.station.name, "foyer");
            let status = notice.read().status;
            assert_eq!(status.display, "foyer");
            assert!(matches!(&status.phase, Phase::Lobby { display, .. } if display == "foyer"));
        });
    }

    #[test]
    fn the_display_list_changes_and_the_crew_follows_its_display() {
        let displays = Displays::new(list(&[("hall", "hall:1"), ("foyer", "foyer:1")]), survey);
        assert_eq!(displays.first().as_deref(), Some("hall"));
        let hall = displays.station("hall").unwrap();
        assert_eq!(hall.display, "10.0.0.1:1");
        // Nothing changed: nothing to do.
        assert_eq!(displays.recheck("hall"), None);
        // Another display changed: still nothing for the hall, once.
        displays.set(list(&[("hall", "hall:1"), ("attic", "attic:1")]));
        assert_eq!(displays.recheck("hall"), None);
        // The same list again is no change.
        displays.set(list(&[("hall", "hall:1"), ("attic", "attic:1")]));
        assert_eq!(displays.recheck("hall"), None);
        // The hall's address changed: surveyed anew there.
        displays.set(list(&[("hall", "hall.lan:2"), ("attic", "attic:1")]));
        let moved = displays.recheck("hall").unwrap().unwrap();
        assert_eq!(
            (moved.name.as_str(), moved.display.as_str()),
            ("hall", "10.0.0.1:2")
        );
        assert_eq!(displays.recheck("hall"), None);
        // The hall is gone: to the first display.
        displays.set(list(&[("attic", "attic:1"), ("foyer", "foyer:1")]));
        let moved = displays.recheck("hall").unwrap().unwrap();
        assert_eq!(
            (moved.name.as_str(), moved.display.as_str()),
            ("attic", "[fd00::3]:1")
        );
        // Gone, and the first does not answer: the next that does.
        displays.set(list(&[("cellar", "cellar:1"), ("foyer", "foyer:1")]));
        let moved = displays.recheck("attic").unwrap().unwrap();
        assert_eq!(moved.name, "foyer");
        // None left, or none that answers: the crew stays.
        displays.set(vec![]);
        assert!(displays.recheck("foyer").unwrap().is_err());
        assert_eq!(displays.first(), None);
        displays.set(list(&[("cellar", "cellar:1")]));
        let refused = displays.recheck("foyer").unwrap().unwrap_err();
        assert!(refused.contains("no display answers"), "{refused}");
        assert!(displays.answering().is_err());
        displays.set(list(&[("cellar", "cellar:1"), ("hall", "hall:1")]));
        assert_eq!(displays.answering().unwrap().name, "hall");
        assert!(displays.station("nowhere").is_err());
    }

    #[test]
    fn the_crew_leaves_a_removed_display_only_when_the_game_is_over() {
        let displays = Arc::new(displays());
        let (crew, batches, send, stop, handle) = run_on(tracer(), Arc::clone(&displays));
        assert_eq!(crew.station().name, "hall");
        // While only the figurehead runs, the crew moves at once.
        displays.set(list(&[("foyer", "foyer:1"), ("hall", "hall.lan:2")]));
        let deadline = Instant::now() + Duration::from_secs(5);
        let moved = loop {
            let batch = next(&batches);
            if let Some(Order::Moved { display, .. }) = batch.first() {
                break display.clone();
            }
            assert!(Instant::now() < deadline, "the crew never moved");
        };
        assert_eq!(moved, "10.0.0.1:2");
        assert_eq!(crew.station().display, "10.0.0.1:2");
        displays.set(list(&[("foyer", "foyer:1")]));
        let deadline = Instant::now() + Duration::from_secs(5);
        while crew.station().name != "foyer" {
            assert!(Instant::now() < deadline, "the crew never left the hall");
            thread::sleep(Duration::from_millis(10));
        }
        drop(send);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    /// Reads as if `k` pixels of any rectangle were ours, so that the share
    /// falls as it grows; fails the read numbered `fails`, if any; holds
    /// the first read until `gate` opens, if there is one.
    struct Fake {
        k: f64,
        fails: Option<usize>,
        reads: usize,
        gate: Option<Arc<AtomicBool>>,
    }

    impl sounding::Lead for Fake {
        fn sample(
            &mut self,
            rect: sounding::Rect,
            _colour: u32,
            count: usize,
            _seed: u64,
        ) -> Result<pixelgischt::sounding::Sample, pixelgischt::sounding::SampleError> {
            self.reads += 1;
            if let Some(gate) = self.gate.as_ref().filter(|_| self.reads == 1) {
                let deadline = Instant::now() + Duration::from_secs(10);
                while !gate.load(Ordering::Relaxed) {
                    assert!(Instant::now() < deadline, "the gate never opened");
                    thread::sleep(Duration::from_millis(5));
                }
            }
            if self.fails == Some(self.reads) {
                return Err(pixelgischt::sounding::SampleError::Silent {
                    answered: 0,
                    asked: count,
                });
            }
            let share = (self.k / rect.area() as f64).min(1.0);
            Ok(pixelgischt::sounding::Sample {
                read: count,
                ours: (share * count as f64).round() as usize,
            })
        }
    }

    /// Leads as [`Fake`]s with `k` and `fails`.
    fn fake(
        k: f64,
        fails: Option<usize>,
    ) -> impl Fn(&Station) -> io::Result<Box<dyn sounding::Lead>> {
        move |_| {
            Ok(Box::new(Fake {
                k,
                fails,
                reads: 0,
                gate: None,
            }) as Box<dyn sounding::Lead>)
        }
    }

    /// Leads as [`Fake`]s with `k`, whose first read waits for `gate`.
    fn gated(
        k: f64,
        gate: &Arc<AtomicBool>,
    ) -> impl Fn(&Station) -> io::Result<Box<dyn sounding::Lead>> + use<> {
        let gate = Arc::clone(gate);
        move |_| {
            Ok(Box::new(Fake {
                k,
                fails: None,
                reads: 0,
                gate: Some(Arc::clone(&gate)),
            }) as Box<dyn sounding::Lead>)
        }
    }

    /// Soundings quickly, every `every`.
    fn quickly(every: Duration) -> sounding::Rules {
        sounding::Rules {
            every: Some(every),
            calm: Duration::from_millis(50),
            settle: Duration::from_millis(20),
            samples: 100,
            ..sounding::Rules::default()
        }
    }

    /// Runs the bridge at the hall with soundings by `rules`, read by
    /// `plumb`, until `stop` is set; the soundings taken go into `taken`.
    #[allow(clippy::too_many_arguments)] // What a bridge is made of, plainly.
    fn bridge_sounding(
        crew: &Crew,
        calls: &Receiver<Call>,
        notice: &Notice,
        stop: &AtomicBool,
        quarters: &mut Quarters,
        rules: sounding::Rules,
        plumb: &Plumb,
        taken: &Mutex<Vec<Sounding>>,
    ) {
        let logbook = Logbook::new();
        bridge_sounding_logged(
            crew, calls, notice, stop, quarters, rules, plumb, taken, &logbook,
        );
    }

    #[allow(clippy::too_many_arguments)] // As bridge_sounding, with the logbook.
    fn bridge_sounding_logged(
        crew: &Crew,
        calls: &Receiver<Call>,
        notice: &Notice,
        stop: &AtomicBool,
        quarters: &mut Quarters,
        rules: sounding::Rules,
        plumb: &Plumb,
        taken: &Mutex<Vec<Sounding>>,
        logbook: &Logbook,
    ) {
        let sounded = |s: &Sounding| taken.lock().unwrap().push(s.clone());
        let displays = displays();
        let bridge = Bridge {
            launch: &helms,
            crew,
            displays: &displays,
            calls,
            notice,
            logbook,
            pace: quick(),
            stowage: None,
            reread: None,
            signal: None,
            ensign: None,
            soundings: Some(Soundings {
                rules,
                plumb,
                sounded: &sounded,
            }),
            stop,
        };
        command(&bridge, quarters);
    }

    /// Waits for a batch placing a sprite at `x`.
    fn placed_at(batches: &Receiver<crate::crew::Batch>, x: i32) {
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            assert!(Instant::now() < deadline, "nothing placed at {x}");
            let found = next(batches)
                .iter()
                .any(|o| matches!(o, Order::Place { x: at, .. } if *at == x));
            if found {
                return;
            }
        }
    }

    /// Waits until `holds` holds of the soundings taken.
    fn until_taken(taken: &Mutex<Vec<Sounding>>, holds: impl Fn(&[Sounding]) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !holds(&taken.lock().unwrap()) {
            assert!(Instant::now() < deadline, "{:?}", taken.lock().unwrap());
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_sounding_comes_first_in_place_of_the_figurehead() {
        let crew = Crew::new(Instant::now(), hall());
        let joined = crew.join(1, "deck", Papers::ours());
        let (batches, deck) = (joined.batches, joined.id);
        let logbook = Logbook::new();
        let (_send, calls) = mpsc::channel();
        let (notice, stop, taken) = (
            Notice::new(),
            AtomicBool::new(false),
            Mutex::new(Vec::new()),
        );
        // The sounding's first read waits for the sailor's tally, so that
        // the tally falls within the sounding however slow the machine.
        let tallied = Arc::new(AtomicBool::new(false));
        let plumb = gated(1000.0, &tallied);
        let mut quarters = alone(played("sound-figurehead", 10));
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, taken, plumb, logbook) =
                (&crew, &notice, &stop, &taken, &plumb, &logbook);
            scope.spawn(move || {
                let rules = quickly(Duration::from_secs(60));
                bridge_sounding_logged(
                    crew,
                    &calls,
                    notice,
                    halt,
                    &mut quarters,
                    rules,
                    plumb,
                    taken,
                    logbook,
                );
            });
            // The first step: the middle size, in the first colour.
            let sizes = sounding::sizes(hall().size.0, hall().size.1);
            let areas: Vec<_> = sizes.iter().map(|r| r.area()).collect();
            assert_eq!(areas, [256, 512, 768, 2048, 4608]);
            let first = next(&batches);
            assert_eq!(first[0], Order::Clear);
            assert!(
                matches!(&first[1], &Order::Fill { width, height, colour, .. }
                    if u64::from(width) * u64::from(height) == 768 && colour == COLOURS[0]),
                "{first:?}"
            );
            let sprites = first
                .iter()
                .filter(|o| matches!(o, Order::Place { .. }))
                .count();
            assert_eq!(sprites, 1);
            // What the sailor sends meanwhile is the crew's rate: enough that
            // even a sounding of many seconds counts more than a million a
            // second.
            crew.tally(deck, 100_000_000_000, 2_000_000_000_000);
            tallied.store(true, Ordering::Relaxed);
            // The search: 768 above the threshold, 2048 too (0.49), 4608
            // under (0.22).
            until_taken(taken, |t| t.len() == 1);
            let sounding = taken.lock().unwrap()[0].clone();
            assert_eq!(sounding.display, "hall");
            let steps: Vec<_> = sounding.steps.iter().map(|s| s.rect.area()).collect();
            assert_eq!(steps, [768, 2048, 4608]);
            assert!(
                matches!(sounding.reach, Some(sounding::Reach::About(n)) if n > 2048 && n < 4608),
                "{sounding}"
            );
            let kept = logbook.soundings();
            assert_eq!(kept.len(), 1);
            assert_eq!((kept[0].n, kept[0].sailors), (1, 1));
            // A hundred billion pixels over the sounding's few seconds at most.
            assert!(kept[0].rate > 1_000_000, "{:?}", kept[0]);
            assert_eq!(kept[0].steps.len(), 3);
            // Then the figurehead.
            placed_at(&batches, 10);
            assert_eq!(taken.lock().unwrap().len(), 1);
        });
    }

    #[test]
    fn the_rate_is_the_pixels_over_the_time_taken() {
        assert_eq!(rate(1000, Duration::from_millis(500)), 2000);
        assert_eq!(rate(1000, Duration::from_secs(4)), 250);
        assert_eq!(rate(1000, Duration::ZERO), 0);
        assert_eq!(rate(u64::MAX, Duration::from_millis(1)), u64::MAX);
    }

    #[test]
    fn soundings_come_again_after_their_time_while_the_figurehead_runs() {
        let crew = Crew::new(Instant::now(), hall());
        let _batches = crew.join(1, "deck", Papers::ours()).batches;
        let (_send, calls) = mpsc::channel();
        let (notice, stop, taken) = (
            Notice::new(),
            AtomicBool::new(false),
            Mutex::new(Vec::new()),
        );
        // All ours: every step, up to the whole display.
        let plumb = fake(1e9, None);
        let mut quarters = alone(played("sound-again", 10));
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, taken, plumb) = (&crew, &notice, &stop, &taken, &plumb);
            scope.spawn(move || {
                let rules = quickly(Duration::from_millis(300));
                bridge_sounding(
                    crew,
                    &calls,
                    notice,
                    halt,
                    &mut quarters,
                    rules,
                    plumb,
                    taken,
                );
            });
            until_taken(taken, |t| t.len() >= 2);
            assert_eq!(
                taken.lock().unwrap()[1].reach,
                Some(sounding::Reach::All(4608))
            );
        });
    }

    #[test]
    fn a_display_that_cannot_be_read_gives_no_sounding() {
        for failing in [true, false] {
            let crew = Crew::new(Instant::now(), hall());
            let batches = crew.join(1, "deck", Papers::ours()).batches;
            let (_send, calls) = mpsc::channel();
            let (notice, stop, taken) = (
                Notice::new(),
                AtomicBool::new(false),
                Mutex::new(Vec::new()),
            );
            let mut quarters = alone(played("sound-unread", 10));
            thread::scope(|scope| {
                let _halt = Halt(&stop);
                let (crew, notice, halt, taken) = (&crew, &notice, &stop, &taken);
                scope.spawn(move || {
                    // Unable to connect, or silent at the second read.
                    let no_line = |_: &Station| -> io::Result<Box<dyn sounding::Lead>> {
                        Err(io::Error::other("no line"))
                    };
                    let silent = fake(1000.0, Some(2));
                    let plumb: &Plumb = if failing { &no_line } else { &silent };
                    let rules = quickly(Duration::from_secs(60));
                    bridge_sounding(
                        crew,
                        &calls,
                        notice,
                        halt,
                        &mut quarters,
                        rules,
                        plumb,
                        taken,
                    );
                });
                placed_at(&batches, 10);
                assert!(taken.lock().unwrap().is_empty());
            });
        }
    }

    #[test]
    fn a_lobby_opened_ends_the_sounding() {
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop, taken) = (
            Notice::new(),
            AtomicBool::new(false),
            Mutex::new(Vec::new()),
        );
        let plumb = fake(1000.0, None);
        let race = Berth {
            offering: Offering {
                settings: Vec::new(),
                id: "race".into(),
                name: "Race".into(),
                players: [1, 3],
                late: true,
                source: None,
            },
            dir: played("sound-race", 20),
            about: About::default(),
        };
        let mut quarters = Quarters::new(
            Some(played("sound-lobby", 10)),
            vec![race],
            Rules::default(),
        );
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, taken, plumb) = (&crew, &notice, &stop, &taken, &plumb);
            scope.spawn(move || {
                // Each step long enough for the lobby to come first.
                let rules = sounding::Rules {
                    settle: Duration::from_secs(10),
                    ..quickly(Duration::from_secs(60))
                };
                bridge_sounding(
                    crew,
                    &calls,
                    notice,
                    halt,
                    &mut quarters,
                    rules,
                    plumb,
                    taken,
                );
            });
            assert_eq!(next(&batches)[0], Order::Clear);
            let started = Instant::now();
            send.send(Call::Aboard {
                player: 1,
                display: "hall".into(),
                name: "Anna".into(),
            })
            .unwrap();
            send.send(request(1, Request::Open("race".into()))).unwrap();
            // The figurehead comes back at once, for the lobby gathering.
            placed_at(&batches, 10);
            assert!(started.elapsed() < Duration::from_secs(5));
            assert!(taken.lock().unwrap().is_empty());
        });
    }

    /// Runs the bridge at the hall with soundings by `rules`, every pixel
    /// ours, and `quarters`, while `check` looks on: at the crew, where the
    /// calls go and the soundings taken.
    fn sounding_while(
        rules: sounding::Rules,
        mut quarters: Quarters,
        check: impl FnOnce(&Crew, &mpsc::Sender<Call>, &Mutex<Vec<Sounding>>, &Notice),
    ) {
        let crew = Crew::new(Instant::now(), hall());
        let (send, calls) = mpsc::channel();
        let (notice, stop, taken) = (
            Notice::new(),
            AtomicBool::new(false),
            Mutex::new(Vec::new()),
        );
        let plumb = fake(1e9, None);
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, taken, plumb) = (&crew, &notice, &stop, &taken, &plumb);
            scope.spawn(move || {
                bridge_sounding(
                    crew,
                    &calls,
                    notice,
                    halt,
                    &mut quarters,
                    rules,
                    plumb,
                    taken,
                );
            });
            check(crew, &send, taken, notice);
        });
    }

    #[test]
    fn a_sailor_joining_or_leaving_brings_a_sounding_before_its_time() {
        let quarters = alone(played("sound-joined", 10));
        sounding_while(
            quickly(Duration::from_secs(60)),
            quarters,
            |crew, _, taken, _| {
                // The first, at start.
                until_taken(taken, |t| t.len() == 1);
                let joined = crew.join(1, "deck", Papers::ours());
                until_taken(taken, |t| t.len() == 2);
                crew.leave(joined.id);
                until_taken(taken, |t| t.len() == 3);
                // And no more while the crew stays the same.
                thread::sleep(Duration::from_millis(300));
                assert_eq!(taken.lock().unwrap().len(), 3);
            },
        );
    }

    #[test]
    fn sailors_joining_one_after_another_bring_one_sounding() {
        let quarters = alone(played("sound-one-by-one", 10));
        // Calm far longer than the gaps between the joins, also on a busy
        // machine.
        let calm = Duration::from_millis(1500);
        let rules = sounding::Rules {
            calm,
            ..quickly(Duration::from_secs(60))
        };
        sounding_while(rules, quarters, |crew, _, taken, _| {
            until_taken(taken, |t| t.len() == 1);
            let started = Instant::now();
            let _joined: Vec<_> = (0..5)
                .map(|seed| {
                    thread::sleep(Duration::from_millis(100));
                    crew.join(seed, "deck", Papers::ours())
                })
                .collect();
            until_taken(taken, |t| t.len() == 2);
            // Not before the crew was calm.
            assert!(started.elapsed() >= Duration::from_millis(500) + calm);
            thread::sleep(Duration::from_millis(600));
            assert_eq!(taken.lock().unwrap().len(), 2);
        });
    }

    #[test]
    fn a_change_during_a_lobby_brings_a_sounding_after_it() {
        let race = Berth {
            offering: Offering {
                settings: Vec::new(),
                id: "race".into(),
                name: "Race".into(),
                players: [1, 3],
                late: true,
                source: None,
            },
            dir: played("sound-after-race", 20),
            about: About::default(),
        };
        let quarters = Quarters::new(
            Some(played("sound-after-lobby", 10)),
            vec![race],
            Rules::default(),
        );
        sounding_while(
            quickly(Duration::from_secs(60)),
            quarters,
            |crew, send, taken, notice| {
                until_taken(taken, |t| t.len() == 1);
                send.send(Call::Aboard {
                    player: 1,
                    display: "hall".into(),
                    name: "Anna".into(),
                })
                .unwrap();
                send.send(request(1, Request::Open("race".into()))).unwrap();
                let deadline = Instant::now() + Duration::from_secs(5);
                while !matches!(notice.read().status.phase, Phase::Lobby { .. }) {
                    assert!(Instant::now() < deadline, "no lobby");
                    thread::sleep(Duration::from_millis(5));
                }
                let _joined = crew.join(1, "deck", Papers::ours());
                thread::sleep(Duration::from_millis(400));
                assert_eq!(taken.lock().unwrap().len(), 1, "none during the lobby");
                send.send(request(1, Request::Leave)).unwrap();
                until_taken(taken, |t| t.len() == 2);
            },
        );
    }

    #[test]
    fn without_sailors_the_reach_is_empty_and_nothing_is_read() {
        let quarters = alone(played("sound-empty", 10));
        sounding_while(
            quickly(Duration::from_secs(60)),
            quarters,
            |crew, _, taken, _| {
                until_taken(taken, |t| t.len() == 1);
                let empty = taken.lock().unwrap()[0].clone();
                assert_eq!(empty.reach, Some(sounding::Reach::Empty));
                assert!(empty.steps.is_empty());
                // The first sailor brings a sounding measured.
                let _joined = crew.join(1, "deck", Papers::ours());
                until_taken(taken, |t| t.len() == 2);
                let measured = taken.lock().unwrap()[1].clone();
                assert!(!measured.steps.is_empty());
                assert_eq!(measured.reach, Some(sounding::Reach::All(4608)));
            },
        );
    }

    #[test]
    fn without_sailors_the_display_is_not_read() {
        let crew = Crew::new(Instant::now(), hall());
        let (_send, calls) = mpsc::channel();
        let (notice, stop, taken) = (
            Notice::new(),
            AtomicBool::new(false),
            Mutex::new(Vec::new()),
        );
        let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counted = Arc::clone(&reads);
        let plumb = move |_: &Station| -> io::Result<Box<dyn sounding::Lead>> {
            counted.fetch_add(1, Ordering::Relaxed);
            Err(io::Error::other("not to be read"))
        };
        let mut quarters = alone(played("sound-unread-empty", 10));
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, taken, plumb) = (&crew, &notice, &stop, &taken, &plumb);
            scope.spawn(move || {
                let rules = quickly(Duration::from_millis(100));
                bridge_sounding(
                    crew,
                    &calls,
                    notice,
                    halt,
                    &mut quarters,
                    rules,
                    plumb,
                    taken,
                );
            });
            until_taken(taken, |t| t.len() >= 3);
        });
        assert_eq!(reads.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_brought_game_plays_though_the_cache_is_full() {
        use crate::stowage::{self, Stowage};
        use pixelgischt::games::Games;
        use pixelgischt::loader::{Game, Loader, Reference};
        let crew = Crew::new(Instant::now(), hall());
        let batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop) = (Notice::new(), AtomicBool::new(false));
        let (stowage, displays, logbook) = (Stowage::new(), displays(), Logbook::new());
        let cache =
            std::env::temp_dir().join(format!("captain-bridge-{}-full-cache", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let commit = "a".repeat(40);
        let race = cache.join(format!("games/anna/games/{commit}/race"));
        let old = cache.join(format!("games/bo/old/{}/~", "b".repeat(40)));
        // GitHub as the test has it, into the cache as the loader lays it
        // out: the race draws its dot only on its 50th tick, from a script
        // it requires then.
        let load = |reference: &Reference| -> Result<Game, String> {
            if reference.repo != "games" {
                return Err("not found".into());
            }
            let made = game(
                "full-cache-race",
                r#"
                local ticks = 0
                return {
                    start = function() end,
                    tick = function()
                        ticks += 1
                        if ticks == 50 then require("./later").place() end
                    end,
                }
                "#,
            );
            std::fs::write(
                made.join("later.luau"),
                r#"return { place = function() pg.sprite{image = "dot", x = 20} end }"#,
            )
            .unwrap();
            std::fs::create_dir_all(race.parent().unwrap()).unwrap();
            let _ = std::fs::remove_dir_all(&race);
            std::fs::rename(&made, &race).unwrap();
            let manifest = pixelgischt::manifest::Manifest::read(&race).unwrap();
            Ok(Game {
                reference: reference.clone(),
                commit: commit.clone(),
                dir: race.clone(),
                manifest,
            })
        };
        // The real trimming, with a limit nothing but what is in use fits.
        let loader = Loader::new(cache.clone());
        let trims = std::sync::atomic::AtomicUsize::new(0);
        let trim = |keep: &std::collections::BTreeSet<PathBuf>| {
            stowage::trim(&loader, 1, keep);
            trims.fetch_add(1, Ordering::Relaxed);
        };
        let trimmed = |n: usize| {
            let until = Instant::now() + Duration::from_secs(5);
            while trims.load(Ordering::Relaxed) < n {
                assert!(Instant::now() < until, "no trim {n}");
                thread::sleep(Duration::from_millis(10));
            }
        };
        let mut quarters = Quarters::new(None, Vec::new(), Rules::default());
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, stowed) = (&crew, &notice, &stop, &stowage);
            let (displays, logbook, load, trim) = (&displays, &logbook, &load, &trim);
            scope.spawn(move || stowage::run(stowed, load, trim, stowage::Pace::default(), halt));
            scope.spawn(move || {
                let bridge = Bridge {
                    launch: &helms,
                    crew,
                    displays,
                    calls: &calls,
                    notice,
                    logbook,
                    pace: quick(),
                    stowage: Some(stowed),
                    reread: None,
                    signal: None,
                    ensign: None,
                    soundings: None,
                    stop: halt,
                };
                command(&bridge, &mut quarters);
            });
            // After the trim at the start, the cache fills with a game
            // nobody uses.
            trimmed(1);
            std::fs::create_dir_all(&old).unwrap();
            std::fs::write(old.join("main.luau"), vec![b'-'; 4096]).unwrap();
            stowage.list(Games {
                version: "1".into(),
                own: true,
                ..Games::default()
            });
            let deadline = Instant::now() + Duration::from_secs(5);
            while !notice.read().status.own {
                assert!(Instant::now() < deadline, "never allowed");
                thread::sleep(Duration::from_millis(10));
            }
            send.send(request(1, Request::Bring("anna/games/race@main".into())))
                .unwrap();
            let id = format!("anna/games/race@{commit}");
            let deadline = Instant::now() + Duration::from_secs(5);
            while !matches!(&notice.read().status.phase,
                Phase::Lobby { game, opener: 1, .. } if *game == id)
            {
                assert!(Instant::now() < deadline, "{:?}", notice.read().status);
                thread::sleep(Duration::from_millis(10));
            }
            // The trim after the load took the old game, not the one brought.
            trimmed(2);
            assert!(!old.exists());
            assert!(race.join("main.luau").is_file());
            send.send(request(1, Request::Start)).unwrap();
            assert_eq!(next(&batches)[0], Order::Clear);
            // While it runs, another load trims again; the game running
            // stays, and its script required later is there.
            let before = trims.load(Ordering::Relaxed);
            send.send(request(2, Request::Bring("anna/nothing".into())))
                .unwrap();
            trimmed(before + 1);
            assert_eq!(placed(&batches), 20);
            assert!(race.join("later.luau").is_file());
            stop.store(true, Ordering::Relaxed);
        });
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_player_brings_a_game_and_its_lobby_opens() {
        use crate::stowage::{self, Stowage};
        use pixelgischt::games::Games;
        use pixelgischt::loader::{Game, Reference};
        let crew = Crew::new(Instant::now(), hall());
        let _batches = crew.join(1, "deck", Papers::ours()).batches;
        let (send, calls) = mpsc::channel();
        let (notice, stop) = (Notice::new(), AtomicBool::new(false));
        let (stowage, displays, logbook) = (Stowage::new(), displays(), Logbook::new());
        // GitHub as the test has it: the race is there, nothing else.
        let load = |reference: &Reference| -> Result<Game, String> {
            if reference.repo != "games" {
                return Err("not found".into());
            }
            let dir = played("brought-race", 20);
            let manifest = pixelgischt::manifest::Manifest::read(&dir).unwrap();
            Ok(Game {
                reference: reference.clone(),
                commit: "a".repeat(40),
                dir,
                manifest,
            })
        };
        let mut quarters = Quarters::new(None, Vec::new(), Rules::default());
        thread::scope(|scope| {
            let _halt = Halt(&stop);
            let (crew, notice, halt, stowed) = (&crew, &notice, &stop, &stowage);
            let (displays, logbook, load) = (&displays, &logbook, &load);
            scope
                .spawn(move || stowage::run(stowed, load, &|_| {}, stowage::Pace::default(), halt));
            scope.spawn(move || {
                let bridge = Bridge {
                    launch: &helms,
                    crew,
                    displays,
                    calls: &calls,
                    notice,
                    logbook,
                    pace: quick(),
                    stowage: Some(stowed),
                    reread: None,
                    signal: None,
                    ensign: None,
                    soundings: None,
                    stop: halt,
                };
                command(&bridge, &mut quarters);
            });
            let until = |what: &str, holds: &dyn Fn(&Status) -> bool| {
                let deadline = Instant::now() + Duration::from_secs(5);
                while !holds(&notice.read().status) {
                    assert!(
                        Instant::now() < deadline,
                        "{what}: {:?}",
                        notice.read().status
                    );
                    thread::sleep(Duration::from_millis(10));
                }
            };
            // Not before harbour allows it.
            send.send(request(1, Request::Bring("anna/games/race".into())))
                .unwrap();
            // The player reads why.
            until("refused", &|s: &Status| {
                s.bringing.iter().any(|b| {
                    b.player == 1
                        && b.failed.as_deref() == Some("players bring no games of their own here")
                })
            });
            stowage.list(Games {
                version: "1".into(),
                own: true,
                blocked: vec!["bo".into()],
                ..Games::default()
            });
            until("allowed", &|s: &Status| s.own);
            // A game that is not there says so.
            send.send(request(2, Request::Bring("anna/nothing".into())))
                .unwrap();
            until("not found", &|s: &Status| {
                s.bringing
                    .iter()
                    .any(|b| b.player == 2 && b.failed.as_deref() == Some("not found"))
            });
            // One that is opens its lobby, its id its reference at its
            // commit.
            send.send(request(1, Request::Bring("anna/games/race@main".into())))
                .unwrap();
            let id = format!("anna/games/race@{}", "a".repeat(40));
            until(
                "the lobby",
                &|s: &Status| matches!(&s.phase, Phase::Lobby { game, opener: 1, .. } if *game == id),
            );
            let status = notice.read().status.clone();
            assert_eq!(status.others[0].id, id);
            assert!(notice.read().about.iter().any(|(game, _)| *game == id));
        });
    }
}
