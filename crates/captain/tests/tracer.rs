//! The tracer end to end, in process: drydock as display, the captain, and
//! one sailor following it.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::io::BufReader;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use captain::tracer::Tracer;
use drydock::canvas::Canvas;
use drydock::server;
use drydock::stats::Stats;
use pixelgischt::Color;
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;
use sailor::battery::{Battery, Painter};
use sailor::captain::{login, obey};
use sailor::fleet::Fleet;
use sailor::output::{self, Aim};

const SIZE: (u32, u32) = (64, 48);

/// Polls `canvas` at `x`, `y` until it shows `color`.
fn wait_for(canvas: &Canvas, x: u32, y: u32, color: Color, what: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while canvas.get(x, y).map(|p| p.to_u32()) != Some(color.to_u32()) {
        assert!(Instant::now() < deadline, "{what} never showed");
        thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn the_captain_moves_a_sprite_through_a_sailor() {
    // The display.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let display = listener.local_addr().unwrap().to_string();
    let canvas = Arc::new(Canvas::new(SIZE.0, SIZE.1).unwrap());
    let stats = Stats::new(0);
    let (shared, counted) = (Arc::clone(&canvas), Arc::clone(&stats));
    thread::spawn(move || server::serve(listener, shared, counted, None));

    // The captain, for one sailor.
    let harbour = TcpListener::bind("127.0.0.1:0").unwrap();
    let captain_addr = harbour.local_addr().unwrap();
    let tracer = Tracer {
        display: display.clone(),
        size: SIZE,
        speed: 10,
        tick: Duration::from_millis(5),
    };
    let sprite = tracer.sprite();
    let start = tracer.position(&sprite, Duration::ZERO);
    let stop_captain = Arc::new(AtomicBool::new(false));
    let stop = Arc::clone(&stop_captain);
    let captain_thread = thread::spawn(move || {
        let (stream, _) = harbour.accept().unwrap();
        tracer.command(stream, &stop).unwrap();
    });

    // The sailor logs in and follows.
    let stream = TcpStream::connect(captain_addr).unwrap();
    let mut writer = stream.try_clone().unwrap();
    let mut reader = BufReader::new(stream);
    let station = login(&mut reader, &mut writer).unwrap();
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
    let obeying = {
        let fleet = Arc::clone(&fleet);
        thread::spawn(move || obey(&mut reader, &mut battery, &fleet))
    };

    // The sprite's top-left pixel shows where it starts, for the 100 ms it
    // stays there at 10 px/s; once the sprite has moved on, its wake turns
    // that place black again.
    let (x, y) = (start.0 as u32, start.1 as u32);
    let corner = sprite.get(0, 0).unwrap();
    wait_for(&canvas, x, y, corner, "the sprite");
    wait_for(&canvas, x, y, Color::BLACK, "the wake");

    // The captain closes; the sailor stops obeying without error.
    stop_captain.store(true, Ordering::Relaxed);
    captain_thread.join().unwrap();
    obeying.join().unwrap().unwrap();
    stop_sailor.store(true, Ordering::Relaxed);
    connection.join().unwrap();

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
