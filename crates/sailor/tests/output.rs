//! The sailor's output loop against drydock's Pixelflut server, in process.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::io::Read;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use drydock::canvas::Canvas;
use drydock::server;
use drydock::stats::Stats;
use pixelgischt::{Broadside, Color, Sprite};
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;
use sailor::battery::{Battery, Painter};
use sailor::display;
use sailor::fleet::Fleet;
use sailor::output::{self, Aim};

const SIZE: (u32, u32) = (64, 48);

/// A sprite with a different colour in every pixel, so each pixel shows
/// whether it arrived.
fn sprite(width: u32, height: u32) -> Sprite {
    let pixels = (0..width * height)
        .map(|i| Some(Color::from_u32(0x10_0000 + i)))
        .collect();
    Sprite::new(width, height, pixels).unwrap()
}

fn drydock(listener: TcpListener, max_per_host: Option<usize>) -> Arc<Canvas> {
    let canvas = Arc::new(Canvas::new(SIZE.0, SIZE.1).unwrap());
    let shared = Arc::clone(&canvas);
    thread::spawn(move || server::serve(listener, shared, Stats::new(0), max_per_host));
    canvas
}

struct Sailor {
    fleet: Arc<Fleet>,
    stop: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
}

impl Sailor {
    fn start(addr: SocketAddr, broadsides: Vec<Arc<Broadside>>, connections: usize) -> Sailor {
        let fleet = Arc::new(Fleet::new(broadsides));
        let stop = Arc::new(AtomicBool::new(false));
        let handles = (0..connections)
            .map(|i| {
                let aim = Aim::new(&fleet, i, connections);
                let (fleet, stop) = (Arc::clone(&fleet), Arc::clone(&stop));
                let display = addr.to_string();
                thread::spawn(move || output::run_connection(&display, i, &fleet, aim, None, &stop))
            })
            .collect();
        Sailor {
            fleet,
            stop,
            handles,
        }
    }
}

impl Drop for Sailor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        for handle in self.handles.drain(..) {
            handle.join().unwrap();
        }
    }
}

fn render(sprite: &Sprite, x: i32, y: i32) -> Arc<Broadside> {
    let mut broadside = Broadside::new();
    broadside.render(
        sprite,
        x,
        y,
        SIZE,
        &mut Xoshiro256PlusPlus::seed_from_u64(1),
    );
    Arc::new(broadside)
}

/// Waits until every pixel of `sprite` at `x`, `y` shows on the canvas.
fn wait_for(canvas: &Canvas, sprite: &Sprite, x: u32, y: u32) {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let missing = sprite
            .drawn()
            .filter(|&(sx, sy, c)| {
                canvas.get(x + sx, y + sy).map(|p| p.to_u32()) != Some(c.to_u32())
            })
            .count();
        if missing == 0 {
            return;
        }
        assert!(Instant::now() < deadline, "{missing} pixels never arrived");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn asks_the_display_for_its_size() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    drydock(listener, None);
    let mut stream = display::connect(&addr.to_string()).unwrap();
    assert_eq!(display::query_size(&mut stream).unwrap(), SIZE);
}

#[test]
fn one_connection_draws_every_pixel() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let canvas = drydock(listener, None);
    let ship = sprite(20, 10);
    let _sailor = Sailor::start(addr, vec![render(&ship, 5, 7)], 1);
    wait_for(&canvas, &ship, 5, 7);
}

#[test]
fn several_sprites_and_connections() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let canvas = drydock(listener, None);
    let (a, b) = (sprite(16, 16), sprite(8, 30));
    let _sailor = Sailor::start(addr, vec![render(&a, 0, 0), render(&b, 40, 10)], 4);
    wait_for(&canvas, &a, 0, 0);
    wait_for(&canvas, &b, 40, 10);
}

#[test]
fn refused_connections_lose_no_pixels() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    // One connection per host: of three, two are refused over and over.
    let canvas = drydock(listener, Some(1));
    let ship = sprite(30, 20);
    let _sailor = Sailor::start(addr, vec![render(&ship, 10, 10)], 3);
    wait_for(&canvas, &ship, 10, 10);
}

#[test]
fn reconnects_after_the_display_drops_the_connection() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let canvas = Arc::new(Canvas::new(SIZE.0, SIZE.1).unwrap());
    let shared = Arc::clone(&canvas);
    thread::spawn(move || {
        // The first connection is dropped mid-stream, without drawing.
        let (mut first, _) = listener.accept().unwrap();
        let mut buf = [0; 100];
        first.read_exact(&mut buf).unwrap();
        drop(first);
        server::serve(listener, shared, Stats::new(0), None);
    });
    let ship = sprite(10, 10);
    let _sailor = Sailor::start(addr, vec![render(&ship, 0, 0)], 1);
    wait_for(&canvas, &ship, 0, 0);
}

#[test]
fn a_moved_sprite_shows_at_its_new_place() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let canvas = drydock(listener, None);
    let ship = sprite(10, 10);
    let sailor = Sailor::start(addr, vec![render(&ship, 0, 0)], 2);
    wait_for(&canvas, &ship, 0, 0);
    sailor.fleet.store(vec![render(&ship, 30, 20)], None);
    wait_for(&canvas, &ship, 30, 20);
}

#[test]
fn a_moved_sprite_leaves_no_trail() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let canvas = drydock(listener, None);
    let ship = sprite(10, 10);
    let painter = Painter {
        display: SIZE,
        pois: Vec::new(),
        peak: 1,
        rng: Xoshiro256PlusPlus::seed_from_u64(1),
    };
    let mut battery = Battery::new(vec![(ship.clone(), 0, 0)], painter, Color::BLACK);
    let sailor = Sailor::start(addr, battery.broadsides(), 3);
    wait_for(&canvas, &ship, 0, 0);
    battery.place(0, 30, 20);
    battery.publish(&sailor.fleet);
    wait_for(&canvas, &ship, 30, 20);
    // Every connection fired the wake after its old pixels: all black.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let left = (0..10)
            .flat_map(|y| (0..10).map(move |x| (x, y)))
            .filter(|&(x, y)| canvas.get(x, y).map(|c| c.to_u32()) != Some(0))
            .count();
        if left == 0 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "{left} pixels of the trail stayed"
        );
        thread::sleep(Duration::from_millis(10));
    }
}
