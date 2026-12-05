use std::io::BufReader;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};

use anyhow::Context;
use clap::Parser;
use pixelgischt::{Color, display};
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;

use sailor::battery::{Battery, Painter};
use sailor::captain::{self, Station};
use sailor::config::Config;
use sailor::fleet::Fleet;
use sailor::load;
use sailor::mover::{self, Mover};
use sailor::output::{self, Aim, MAX_BACKOFF, MIN_BACKOFF};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    match config.captain.clone() {
        Some(captain) => follow(&config, &captain),
        None => standalone(&config),
    }
}

/// Draws the sprites given on the command line, moving them if asked.
fn standalone(config: &Config) -> anyhow::Result<()> {
    let display = config
        .display
        .clone()
        .context("--display is needed without --captain")?;
    let mut sprites = Vec::with_capacity(config.sprites.len());
    for placement in &config.sprites {
        let sprite = load::load_png(&placement.path)
            .with_context(|| format!("loading sprite {}", placement.path.display()))?;
        sprites.push((sprite, placement.x, placement.y));
    }

    // The first connection asks for the size and then streams too.
    let (first, size) = connect_and_query(&display);
    let (painter, seed) = painter(config, size);
    // Wakes in black, until the captain delivers a background.
    let battery = Battery::new(sprites, painter, Color::BLACK);
    let broadsides = battery.broadsides();
    let pixels: usize = broadsides.iter().map(|b| b.pixel_count()).sum();
    println!(
        "sailor: display {display} is {}x{}; {} sprite(s), {pixels} lines per round, \
         {} point(s) of interest, {} connection(s), seed {seed}",
        size.0,
        size.1,
        battery.len(),
        config.pois.len(),
        config.connections
    );

    let fleet = Arc::new(Fleet::new(broadsides));
    let stop = Arc::new(AtomicBool::new(false));
    let mut handles = connections(config, &display, &fleet, &stop, Some(first))?;
    if let Some(velocity) = config.velocity {
        let mover = Mover::new(battery, velocity, size);
        let (fleet, stop) = (Arc::clone(&fleet), Arc::clone(&stop));
        let frame_rate = config.frame_rate;
        let handle = thread::Builder::new()
            .name("mover".into())
            .spawn(move || mover::run(mover, &fleet, frame_rate, &stop))
            .context("starting the mover thread")?;
        handles.push(handle);
    }
    // Connections end only when stopped, which nothing does here.
    join(handles)
}

/// Logs in to the captain and draws what it orders, until it closes the
/// connection.
fn follow(config: &Config, captain: &str) -> anyhow::Result<()> {
    let (mut reader, station) = log_in(captain);
    let Station { display, size } = station;
    let (painter, seed) = painter(config, size);
    let mut battery = Battery::new(Vec::new(), painter, Color::BLACK);
    println!(
        "sailor: following captain {captain}; display {display} is {}x{}; \
         {} connection(s), seed {seed}",
        size.0, size.1, config.connections
    );
    let fleet = Arc::new(Fleet::new(Vec::new()));
    let stop = Arc::new(AtomicBool::new(false));
    let handles = connections(config, &display, &fleet, &stop, None)?;
    let obeyed = captain::obey(&mut reader, &mut battery, &fleet);
    stop.store(true, Ordering::Relaxed);
    join(handles)?;
    obeyed.context("following the captain")?;
    println!("sailor: the captain closed the connection");
    Ok(())
}

/// The painter for a display of `size`, and the seed of its random order.
fn painter(config: &Config, size: (u32, u32)) -> (Painter, u64) {
    let seed = config.seed.unwrap_or_else(rand::random);
    // Without points of interest, every pixel once.
    let peak = if config.pois.is_empty() {
        1
    } else {
        config.poi_peak
    };
    let painter = Painter {
        display: size,
        pois: config.pois.clone(),
        peak,
        rng: Xoshiro256PlusPlus::seed_from_u64(seed),
    };
    (painter, seed)
}

/// Starts the connections to the display, the first on `first` if given.
fn connections(
    config: &Config,
    display: &str,
    fleet: &Arc<Fleet>,
    stop: &Arc<AtomicBool>,
    mut first: Option<TcpStream>,
) -> anyhow::Result<Vec<JoinHandle<()>>> {
    let count = config.connections as usize;
    let mut handles = Vec::with_capacity(count + 1);
    for index in 0..count {
        let aim = Aim::new(fleet, index, count);
        let (display, fleet, stop) = (display.to_string(), Arc::clone(fleet), Arc::clone(stop));
        let open = first.take();
        let handle = thread::Builder::new()
            .name(format!("connection-{index}"))
            .spawn(move || output::run_connection(&display, index, &fleet, aim, open, &stop))
            .context("starting a connection thread")?;
        handles.push(handle);
    }
    Ok(handles)
}

fn join(handles: Vec<JoinHandle<()>>) -> anyhow::Result<()> {
    for handle in handles {
        handle
            .join()
            .map_err(|_| anyhow::anyhow!("a thread panicked"))?;
    }
    Ok(())
}

/// Connects and asks for the display size, retrying until it works.
fn connect_and_query(addr: &str) -> (TcpStream, (u32, u32)) {
    retry(addr, "asking for its size", |addr| {
        let mut stream = display::connect(addr)?;
        let size = display::query_size(&mut stream)?;
        Ok((stream, size))
    })
}

/// Connects to the captain and logs in, retrying until it works.
/// The reader is kept: it may hold the orders that came after the login.
fn log_in(addr: &str) -> (BufReader<TcpStream>, Station) {
    retry(addr, "logging in", |addr| {
        let stream = TcpStream::connect(addr)?;
        let mut writer = stream.try_clone()?;
        let mut reader = BufReader::new(stream);
        let station = captain::login(&mut reader, &mut writer)?;
        Ok((reader, station))
    })
}

fn retry<T>(addr: &str, what: &str, mut attempt: impl FnMut(&str) -> anyhow::Result<T>) -> T {
    let mut backoff = MIN_BACKOFF;
    loop {
        match attempt(addr) {
            Ok(ok) => return ok,
            Err(e) => eprintln!("sailor: {what} at {addr}: {e:#}"),
        }
        thread::sleep(backoff);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}
