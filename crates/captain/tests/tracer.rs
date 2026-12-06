//! The tracer game end to end, in process: drydock as display, the captain
//! with the game in a helm, and one sailor following it.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::io::{self, BufReader};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use captain::bridge::{self, Helm, Pace};
use captain::crew::Crew;
use captain::sailor::{Station, serve};
use drydock::canvas::Canvas;
use drydock::server;
use drydock::stats::Stats;
use pixelgischt::Color;
use pixelgischt::protocol::SILENCE;
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;
use sailor::battery::{Battery, Painter};
use sailor::captain::{Orders, login, obey, ping};
use sailor::clock::Clock;
use sailor::fleet::Fleet;
use sailor::output::{self, Aim};

const PACE: sailor::captain::Pace = sailor::captain::Pace {
    silence: SILENCE,
    frame: Duration::from_millis(5),
};

const SIZE: (u32, u32) = (64, 48);

fn tracer() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games/tracer")
}

/// Helms as threads, over pipes: the same as the process, without the need
/// to build it first.
fn helms(dir: PathBuf) -> impl Fn() -> io::Result<Helm> {
    move || {
        let (from_captain, to) = io::pipe()?;
        let (from, mut to_captain) = io::pipe()?;
        let dir = dir.clone();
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

/// Polls `canvas` until `what` holds for it.
fn wait_until(canvas: &Canvas, what: &str, holds: impl Fn(&Canvas) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !holds(canvas) {
        assert!(Instant::now() < deadline, "{what} never happened");
        thread::sleep(Duration::from_millis(1));
    }
}

/// The colours on `canvas`, row by row.
fn picture(canvas: &Canvas) -> Vec<u32> {
    (0..SIZE.1)
        .flat_map(|y| (0..SIZE.0).map(move |x| (x, y)))
        .map(|(x, y)| canvas.get(x, y).map_or(0, |p| p.to_u32()))
        .collect()
}

#[test]
fn the_tracer_crosses_the_display_through_a_sailor() {
    // The display.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let display = listener.local_addr().unwrap().to_string();
    let canvas = Arc::new(Canvas::new(SIZE.0, SIZE.1).unwrap());
    let stats = Stats::new(0);
    let (shared, counted) = (Arc::clone(&canvas), Arc::clone(&stats));
    thread::spawn(move || server::serve(listener, shared, counted, None));

    // The captain, running the tracer, for one sailor.
    let harbour = TcpListener::bind("127.0.0.1:0").unwrap();
    let captain_addr = harbour.local_addr().unwrap();
    let crew = Arc::new(Crew::new(Instant::now()));
    let station = Station {
        display: display.clone(),
        size: SIZE,
        silence: SILENCE,
    };
    let stop_captain = Arc::new(AtomicBool::new(false));
    let serving = {
        let (crew, stop) = (Arc::clone(&crew), Arc::clone(&stop_captain));
        thread::spawn(move || {
            let (stream, _) = harbour.accept().unwrap();
            serve(stream, &station, &crew, &stop).unwrap();
        })
    };
    let (_send, input) = mpsc::channel();
    let commanding = {
        let (crew, stop) = (Arc::clone(&crew), Arc::clone(&stop_captain));
        thread::spawn(move || {
            bridge::command(&helms(tracer()), &crew, SIZE, &input, Pace::at(100), &stop);
        })
    };

    // The sailor logs in and follows.
    let stream = TcpStream::connect(captain_addr).unwrap();
    let station = login(&mut &stream, &mut &stream, 1).unwrap();
    assert_eq!(station.display, display);
    assert_eq!(station.size, SIZE);
    let painter = Painter {
        display: station.size,
        pois: Vec::new(),
        peak: 1,
        rng: Xoshiro256PlusPlus::seed_from_u64(1),
    };
    let mut battery = Battery::new(Vec::new(), painter, Color::BLACK);
    let fleet = Arc::new(Fleet::new(Vec::new()));
    let stop_sailor = Arc::new(AtomicBool::new(false));
    let connection = {
        let (fleet, stop) = (Arc::clone(&fleet), Arc::clone(&stop_sailor));
        let aim = Aim::new(&fleet, 0, 1);
        thread::spawn(move || output::run_connection(&display, 0, &fleet, aim, None, &stop))
    };
    let sailor_clock = Instant::now();
    let pinging = {
        let (mut out, stop) = (stream.try_clone().unwrap(), Arc::clone(&stop_sailor));
        thread::spawn(move || ping(&mut out, sailor_clock, &stop))
    };
    let obeying = {
        let fleet = Arc::clone(&fleet);
        thread::spawn(move || {
            obey(
                &mut BufReader::new(&stream),
                || {
                    let _ = stream.shutdown(Shutdown::Both);
                },
                &mut Orders::default(),
                &mut battery,
                &fleet,
                &mut Clock::new(sailor_clock),
                PACE,
            )
        })
    };

    // The pattern shows up, and moves on.
    let black = Color::BLACK.to_u32();
    wait_until(&canvas, "the pattern", |c| {
        picture(c).iter().any(|&p| p != black && p != 0)
    });
    let first = picture(&canvas);
    wait_until(&canvas, "a move", |c| picture(c) != first);

    // The captain closes; the sailor stops obeying without error.
    stop_captain.store(true, Ordering::Relaxed);
    commanding.join().unwrap();
    serving.join().unwrap();
    obeying.join().unwrap().unwrap();
    stop_sailor.store(true, Ordering::Relaxed);
    connection.join().unwrap();
    // The captain is gone; the ping thread ends at stop or at a failed write.
    let _ = pinging.join().unwrap();

    // Only whole, valid lines reached the display.
    let deadline = Instant::now() + Duration::from_secs(10);
    let report = loop {
        let report = stats.sample(Duration::ZERO);
        if report.connections.is_empty() {
            break report;
        }
        assert!(Instant::now() < deadline, "connections never closed");
        thread::sleep(Duration::from_millis(10));
    };
    assert!(report.counts.pixels > 0);
    assert_eq!(report.counts.invalid, 0, "invalid lines");
    assert_eq!(report.counts.overlong, 0, "overlong lines");
}
