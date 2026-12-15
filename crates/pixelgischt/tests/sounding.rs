//! The captain's reads against drydock, which answers `PX x y` as a real
//! display does (ADR 36, plan 0013 part 3).

use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

use drydock::canvas::{Canvas, Color};
use drydock::fog::{FogArea, FogWriter};
use drydock::server;
use drydock::stats::Stats;
use pixelgischt::display;
use pixelgischt::sounding::{SAMPLE_TIMEOUT, pick, sample};

const RED: u32 = 0xff0000;

/// drydock on a free port with a canvas of 200 x 100, the rectangle at
/// 20, 10 of 100 x 50 painted red; a connection to it.
fn drydock() -> (Arc<Canvas>, TcpStream) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("in the test");
    let addr = listener.local_addr().expect("in the test").to_string();
    let canvas = Arc::new(Canvas::new(200, 100).expect("in the test"));
    for y in 10..60 {
        for x in 20..120 {
            canvas.set(x, y, Color::from_u32(RED));
        }
    }
    let shared = Arc::clone(&canvas);
    thread::spawn(move || server::serve(listener, shared, Stats::new(0), None));
    (canvas, display::connect(&addr).expect("in the test"))
}

#[test]
fn all_ours_and_none_ours() {
    let (_canvas, mut stream) = drydock();
    let inside = pick(20, 10, 100, 50, 400, 1);
    let found = sample(&mut stream, &inside, RED, SAMPLE_TIMEOUT).unwrap();
    assert_eq!((found.read, found.ours), (400, 400));
    // Beside it, nothing is ours.
    let beside = pick(130, 10, 60, 50, 400, 2);
    let found = sample(&mut stream, &beside, RED, SAMPLE_TIMEOUT).unwrap();
    assert_eq!((found.read, found.ours), (400, 0));
}

#[test]
fn fog_takes_its_share() {
    let (canvas, mut stream) = drydock();
    // As many fog pixels as the rectangle has, at random: about 1/e of it
    // stays untouched.
    let area = FogArea {
        x: 20,
        y: 10,
        width: 100,
        height: 50,
        density: 1.0,
    };
    FogWriter::new(area, 9).draw(&canvas, 5000, 0.0);
    let found = sample(
        &mut stream,
        &pick(20, 10, 100, 50, 1000, 3),
        RED,
        SAMPLE_TIMEOUT,
    )
    .unwrap();
    assert_eq!(found.read, 1000);
    let expected = (-1.0f64).exp();
    assert!((found.share() - expected).abs() < 0.06, "{}", found.share());
}
