//! The pieces of an end-to-end run, in process: drydock as display, the
//! captain with a game in a helm thread, and sailors.

// Test code throughout, but `allow-unwrap-in-tests` only covers `#[test]`
// functions, and not every test file uses every piece.
#![allow(clippy::unwrap_used, dead_code)]

use std::io::{self, BufReader};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use captain::bridge::{self, Bridge, Call, Displays, Helm, Pace, Soundings};
use captain::crew::{Crew, Station};
use captain::gangway::Notice;
use captain::logbook::Logbook;
use captain::quarters::{Quarters, Rules};
use captain::sailor::serve;
use captain::sounding::{self, Sounding};
use drydock::canvas::Canvas;
use drydock::server;
use drydock::stats::{Report, Stats};
use pixelgischt::Color;
use pixelgischt::link::Link;
use pixelgischt::protocol::{ProtocolError, SILENCE};
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;
use sailor::battery::{Battery, Painter};
use sailor::captain::{CaptainError, Leave, Logs, Orders, login, obey, ping};
use sailor::clock::Clock;
use sailor::fleet::Fleet;
use sailor::output::{self, Aim, Tally};
use sailor::watch::Lateness;

pub fn game(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../games")
        .join(name)
}

pub struct Display {
    pub addr: String,
    pub canvas: Arc<Canvas>,
    pub stats: Arc<Stats>,
}

impl Display {
    pub fn new(size: (u32, u32)) -> Display {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let canvas = Arc::new(Canvas::new(size.0, size.1).unwrap());
        let stats = Stats::new(0);
        let (shared, counted) = (Arc::clone(&canvas), Arc::clone(&stats));
        thread::spawn(move || server::serve(listener, shared, counted, None));
        Display {
            addr,
            canvas,
            stats,
        }
    }

    /// The colours, row by row.
    pub fn picture(&self) -> Vec<u32> {
        let (width, height) = (self.canvas.width(), self.canvas.height());
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| self.canvas.get(x, y).map_or(0, |p| p.to_u32()))
            .collect()
    }

    /// Pixels neither black nor never drawn.
    pub fn lit(&self) -> usize {
        let black = Color::BLACK.to_u32();
        self.picture()
            .iter()
            .filter(|&&p| p != black && p != 0)
            .count()
    }

    /// Polls until `holds`, for at most ten seconds.
    pub fn wait_until(&self, what: &str, holds: impl Fn(&Display) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while !holds(self) {
            assert!(Instant::now() < deadline, "{what} never happened");
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// The statistics once every connection is closed.
    pub fn closed(&self) -> Report {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let report = self.stats.sample(Duration::ZERO);
            if report.connections.is_empty() {
                return report;
            }
            assert!(Instant::now() < deadline, "connections never closed");
            thread::sleep(Duration::from_millis(10));
        }
    }
}

/// Helms as threads, over pipes: the same as the process, without the need
/// to build it first.
pub fn helms(dir: &Path) -> io::Result<Helm> {
    {
        let (from_captain, to) = io::pipe()?;
        let (from, mut to_captain) = io::pipe()?;
        let dir = dir.to_path_buf();
        thread::spawn(move || {
            let mut input = BufReader::new(from_captain);
            let _ = helm::run::run(&dir, &mut input, &mut to_captain, Default::default());
        });
        Ok(Helm {
            to: Box::new(to),
            from: Box::new(from),
            end: Box::new(|| {}),
        })
    }
}

pub struct Captain {
    pub addr: SocketAddr,
    pub crew: Arc<Crew>,
    pub input: mpsc::Sender<Call>,
    stop: Arc<AtomicBool>,
    commanding: JoinHandle<()>,
    serving: Arc<std::sync::Mutex<Vec<JoinHandle<()>>>>,
}

impl Captain {
    /// The captain running `game` for `display`, taking any number of
    /// sailors, at 100 ticks a second.
    pub fn new(game: PathBuf, display: &Display, size: (u32, u32)) -> Captain {
        Captain::with_pace(game, display, size, Pace::at(100))
    }

    pub fn with_pace(game: PathBuf, display: &Display, size: (u32, u32), pace: Pace) -> Captain {
        Captain::with_displays(game, &[("drydock", display)], size, pace)
    }

    /// The captain running `game` with several `displays` by name, the
    /// first of `size` and the one the crew draws on at first.
    pub fn with_displays(
        game: PathBuf,
        displays: &[(&str, &Display)],
        size: (u32, u32),
        pace: Pace,
    ) -> Captain {
        Captain::start(game, displays, size, pace, None)
    }

    /// The captain running `game` for `display`, taking soundings by
    /// `rules` (ADR 36); the soundings taken, as they come.
    pub fn sounding(
        game: PathBuf,
        display: &Display,
        size: (u32, u32),
        rules: sounding::Rules,
    ) -> (Captain, Arc<std::sync::Mutex<Vec<Sounding>>>) {
        let taken = Arc::new(std::sync::Mutex::new(Vec::new()));
        let captain = Captain::start(
            game,
            &[("drydock", display)],
            size,
            Pace::at(100),
            Some((rules, Arc::clone(&taken))),
        );
        (captain, taken)
    }

    fn start(
        game: PathBuf,
        displays: &[(&str, &Display)],
        size: (u32, u32),
        pace: Pace,
        soundings: Option<(sounding::Rules, Arc<std::sync::Mutex<Vec<Sounding>>>)>,
    ) -> Captain {
        let (name, display) = displays[0];
        let addresses = displays
            .iter()
            .map(|(name, display)| (name.to_string(), display.addr.clone()))
            .collect();
        let muster = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = muster.local_addr().unwrap();
        let station = Station {
            name: name.into(),
            display: display.addr.clone(),
            size,
        };
        let crew = Arc::new(Crew::new(Instant::now(), station));
        let stop = Arc::new(AtomicBool::new(false));
        let serving = Arc::new(std::sync::Mutex::new(Vec::new()));
        {
            let (crew, stop, serving) =
                (Arc::clone(&crew), Arc::clone(&stop), Arc::clone(&serving));
            // Left blocked in `accept` when the test ends.
            thread::spawn(move || {
                for stream in muster.incoming() {
                    let stream = stream.unwrap();
                    let (crew, stop) = (Arc::clone(&crew), Arc::clone(&stop));
                    let handle = thread::spawn(move || {
                        // A sailor shut down by the test ends with an error.
                        let _ = serve(
                            Link::plain(stream),
                            &crew,
                            &Logbook::new(),
                            SILENCE,
                            &|| true,
                            &stop,
                        );
                    });
                    serving.lock().unwrap().push(handle);
                }
            });
        }
        let (input, received) = mpsc::channel();
        let commanding = {
            let (crew, stop) = (Arc::clone(&crew), Arc::clone(&stop));
            thread::spawn(move || {
                let displays = Displays::new(addresses, |display| {
                    pixelgischt::display::survey(display).map_err(|e| e.to_string())
                });
                let notice = Notice::new();
                let logbook = Logbook::new();
                let plumb = sounding::line(Duration::from_secs(5));
                let sounded = |s: &Sounding| {
                    if let Some((_, taken)) = &soundings {
                        taken.lock().unwrap().push(s.clone());
                    }
                };
                let bridge = Bridge {
                    launch: &helms,
                    crew: &crew,
                    displays: &displays,
                    calls: &received,
                    notice: &notice,
                    logbook: &logbook,
                    pace,
                    stowage: None,
                    reread: None,
                    signal: None,
                    ensign: None,
                    soundings: soundings.as_ref().map(|(rules, _)| Soundings {
                        rules: *rules,
                        plumb: &plumb,
                        sounded: &sounded,
                    }),
                    stop: &stop,
                };
                // The game alone, as the figurehead.
                let mut quarters = Quarters::new(Some(game), vec![], Rules::default());
                bridge::command(&bridge, &mut quarters);
            })
        };
        Captain {
            addr,
            crew,
            input,
            stop,
            commanding,
            serving,
        }
    }

    /// A captain without a game, for `display` of `size`: it takes sailors,
    /// and the test orders the crew itself.
    pub fn idle(display: &Display, size: (u32, u32)) -> Captain {
        let muster = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = muster.local_addr().unwrap();
        let station = Station {
            name: "drydock".into(),
            display: display.addr.clone(),
            size,
        };
        let crew = Arc::new(Crew::new(Instant::now(), station));
        let stop = Arc::new(AtomicBool::new(false));
        let serving = Arc::new(std::sync::Mutex::new(Vec::new()));
        {
            let (crew, stop, serving) =
                (Arc::clone(&crew), Arc::clone(&stop), Arc::clone(&serving));
            thread::spawn(move || {
                for stream in muster.incoming() {
                    let stream = stream.unwrap();
                    let (crew, stop) = (Arc::clone(&crew), Arc::clone(&stop));
                    let handle = thread::spawn(move || {
                        let _ = serve(
                            Link::plain(stream),
                            &crew,
                            &Logbook::new(),
                            SILENCE,
                            &|| true,
                            &stop,
                        );
                    });
                    serving.lock().unwrap().push(handle);
                }
            });
        }
        let (input, _) = mpsc::channel();
        Captain {
            addr,
            crew,
            input,
            stop,
            commanding: thread::spawn(|| {}),
            serving,
        }
    }

    /// Waits until `n` sailors are logged in.
    pub fn wait_for_sailors(&self, n: usize) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while self.crew.sailors() != n {
            assert!(
                Instant::now() < deadline,
                "{} sailors, not {n}",
                self.crew.sailors()
            );
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// Stops the game and the sailors' connections.
    pub fn stop(self) {
        self.stop.store(true, Ordering::Relaxed);
        self.commanding.join().unwrap();
        for handle in self.serving.lock().unwrap().drain(..) {
            handle.join().unwrap();
        }
    }
}

const PACE: sailor::captain::Pace = sailor::captain::Pace {
    silence: SILENCE,
    frame: Duration::from_millis(5),
};

pub struct Sailor {
    stream: TcpStream,
    stop: Arc<AtomicBool>,
    obeying: JoinHandle<Result<Leave, CaptainError>>,
    connection: JoinHandle<()>,
    pinging: JoinHandle<Result<(), ProtocolError>>,
}

impl Sailor {
    /// A sailor with `seed` following the captain at `captain`.
    pub fn new(captain: SocketAddr, seed: u64) -> Sailor {
        let stream = TcpStream::connect(captain).unwrap();
        stream.set_nodelay(true).unwrap();
        let station = login(&mut &stream, &mut &stream, seed, "deck", "").unwrap();
        let painter = Painter {
            display: station.size,
            rng: Xoshiro256PlusPlus::seed_from_u64(seed),
        };
        let mut battery = Battery::new(Vec::new(), painter, Color::BLACK);
        let fleet = Arc::new(Fleet::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let tally = Arc::new(Tally::new());
        let connection = {
            let (fleet, tally, stop) = (Arc::clone(&fleet), Arc::clone(&tally), Arc::clone(&stop));
            let aim = Aim::new(&fleet, 0, 1);
            let display = station.display.clone();
            thread::spawn(move || {
                output::run_connection(&display, 0, &fleet, aim, None, &tally, &stop)
            })
        };
        let clock = Instant::now();
        let lateness = Arc::new(Lateness::new());
        let pinging = {
            let (mut out, stop) = (stream.try_clone().unwrap(), Arc::clone(&stop));
            let (lateness, fleet) = (Arc::clone(&lateness), Arc::clone(&fleet));
            thread::spawn(move || {
                let logs = Logs {
                    tally: &tally,
                    lateness: &lateness,
                    fleet: &fleet,
                };
                ping(&mut out, clock, &logs, &stop)
            })
        };
        let obeying = {
            let stream = stream.try_clone().unwrap();
            thread::spawn(move || {
                obey(
                    &mut BufReader::new(&stream),
                    || {
                        let _ = stream.shutdown(Shutdown::Both);
                    },
                    &mut Orders::default(),
                    &mut battery,
                    &fleet,
                    &mut Clock::new(clock),
                    &lateness,
                    PACE,
                )
            })
        };
        Sailor {
            stream,
            stop,
            obeying,
            connection,
            pinging,
        }
    }

    /// Waits for the sailor to end after its captain closed; returns how
    /// it ended.
    pub fn finish(self) -> Result<Leave, CaptainError> {
        let obeyed = self.obeying.join().unwrap();
        self.stop.store(true, Ordering::Relaxed);
        self.connection.join().unwrap();
        // The ping thread ends at stop or at a failed write.
        let _ = self.pinging.join().unwrap();
        obeyed
    }

    /// Ends the sailor at once, as a sailor that crashes: the connection to
    /// the captain closes and so does the one to the display.
    pub fn sink(self) {
        let _ = self.stream.shutdown(Shutdown::Both);
        let _ = self.finish();
    }
}
