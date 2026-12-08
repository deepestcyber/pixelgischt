use std::io::{BufReader, BufWriter};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;
use pixelgischt::protocol::SILENCE;
use pixelgischt::{Color, display};
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;

use pixelgischt::load;
use sailor::battery::{Battery, Painter};
use sailor::captain::{self, Leave, Orders, Pace, Station};
use sailor::clock::Clock;
use sailor::config::Config;
use sailor::fleet::Fleet;
use sailor::mover::{self, Mover};
use sailor::output::{self, Aim, MAX_BACKOFF, MIN_BACKOFF, Tally};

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
        let image = load::load_png(&placement.path)
            .with_context(|| format!("loading image {}", placement.path.display()))?;
        sprites.push((image, placement.x, placement.y));
    }

    // The first connection asks for the size and then streams too.
    let (first, size) = connect_and_query(&display);
    let (painter, seed) = painter(config, size, config.seed.unwrap_or_else(rand::random));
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
    let tally = Arc::new(Tally::new());
    let mut handles = connections(config, &display, &fleet, &tally, &stop, Some(first))?;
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

/// Logs in to the captain and draws what it orders. When the captain goes,
/// takes its sprites off the display and logs in again. When the crew
/// moves, does the same at once, on the new display.
fn follow(config: &Config, captain: &str) -> anyhow::Result<()> {
    let seed = config.seed.unwrap_or_else(rand::random);
    // What the sailor wrote, over all displays and stays.
    let tally = Arc::new(Tally::new());
    let mut crew: Option<Crew> = None;
    loop {
        let clock = Instant::now();
        let (stream, station) = log_in(captain, seed, &config.name);
        // The connections to the display stay while it stays the same, so
        // they can still clear what an earlier captain had drawn.
        if crew.as_ref().is_none_or(|crew| crew.station != station) {
            if let Some(old) = crew.take() {
                old.disband()?;
            }
            crew = Some(Crew::muster(config, station, seed, &tally)?);
        }
        let crew = crew.as_mut().expect("mustered above");
        println!(
            "sailor: following captain {captain} as {}; display {} is {}x{}; \
             {} connection(s), seed {seed}",
            config.name,
            crew.station.display,
            crew.station.size.0,
            crew.station.size.1,
            config.connections
        );
        let left = crew.serve(&stream, clock);
        crew.orders.abandon(&mut crew.battery);
        crew.battery.publish(&crew.fleet);
        match left {
            Ok(Leave::Closed) => println!("sailor: the captain closed the connection"),
            // Logging in again brings the new display, at once.
            Ok(Leave::Moved(station)) => {
                println!("sailor: the crew moves to display {}", station.display);
                continue;
            }
            Err(e) => eprintln!("sailor: {e:#}"),
        }
        thread::sleep(MIN_BACKOFF);
    }
}

/// The sailor's side of a display: battery, fleet and the connections that
/// fire it, kept from one captain to the next.
struct Crew {
    station: Station,
    battery: Battery,
    fleet: Arc<Fleet>,
    orders: Orders,
    tally: Arc<Tally>,
    /// Sprites drawn anew per second, as they move or animate.
    frame_rate: u32,
    stop: Arc<AtomicBool>,
    handles: Vec<JoinHandle<()>>,
}

impl Crew {
    /// Starts the connections to the display at `station`, with nothing to
    /// draw yet.
    fn muster(
        config: &Config,
        station: Station,
        seed: u64,
        tally: &Arc<Tally>,
    ) -> anyhow::Result<Crew> {
        let (painter, _) = painter(config, station.size, seed);
        let battery = Battery::new(Vec::new(), painter, Color::BLACK);
        let fleet = Arc::new(Fleet::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let handles = connections(config, &station.display, &fleet, tally, &stop, None)?;
        Ok(Crew {
            station,
            battery,
            fleet,
            orders: Orders::default(),
            tally: Arc::clone(tally),
            frame_rate: config.frame_rate,
            stop,
            handles,
        })
    }

    /// One stay with the captain on `stream`: pings it and carries out its
    /// orders until it closes the connection or falls silent.
    fn serve(&mut self, stream: &TcpStream, clock: Instant) -> anyhow::Result<Leave> {
        let stop = Arc::new(AtomicBool::new(false));
        let mut out = BufWriter::new(stream.try_clone().context("cloning the connection")?);
        let (pinging, tally) = (Arc::clone(&stop), Arc::clone(&self.tally));
        let pinger = thread::Builder::new()
            .name("ping".into())
            .spawn(move || {
                if let Err(e) = captain::ping(&mut out, clock, &tally, &pinging) {
                    eprintln!("sailor: pinging the captain: {e}");
                }
            })
            .context("starting the ping thread")?;
        stream
            .set_read_timeout(Some(SILENCE))
            .context("setting a read timeout")?;
        let pace = Pace {
            silence: SILENCE,
            frame: Duration::from_secs(1) / self.frame_rate,
        };
        let obeyed = captain::obey(
            &mut BufReader::new(stream),
            // Ends the reading of orders, and the ping thread's writes too.
            || {
                let _ = stream.shutdown(Shutdown::Both);
            },
            &mut self.orders,
            &mut self.battery,
            &self.fleet,
            &mut Clock::new(clock),
            pace,
        );
        stop.store(true, Ordering::Relaxed);
        join(vec![pinger])?;
        obeyed.context("following the captain")
    }

    /// Stops the connections to the display.
    fn disband(self) -> anyhow::Result<()> {
        self.stop.store(true, Ordering::Relaxed);
        join(self.handles)
    }
}

/// The painter for a display of `size`, with `seed` for its random order or
/// one of its own, and that seed.
fn painter(config: &Config, size: (u32, u32), seed: u64) -> (Painter, u64) {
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
    tally: &Arc<Tally>,
    stop: &Arc<AtomicBool>,
    mut first: Option<TcpStream>,
) -> anyhow::Result<Vec<JoinHandle<()>>> {
    let count = config.connections as usize;
    let mut handles = Vec::with_capacity(count + 1);
    for index in 0..count {
        let aim = Aim::new(fleet, index, count);
        let (display, fleet, tally, stop) = (
            display.to_string(),
            Arc::clone(fleet),
            Arc::clone(tally),
            Arc::clone(stop),
        );
        let open = first.take();
        let handle = thread::Builder::new()
            .name(format!("connection-{index}"))
            .spawn(move || {
                output::run_connection(&display, index, &fleet, aim, open, &tally, &stop)
            })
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

/// Connects to the captain and logs in as `name`, retrying until it works.
fn log_in(addr: &str, seed: u64, name: &str) -> (TcpStream, Station) {
    retry(addr, "logging in", |addr| {
        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(SILENCE))?;
        // Pings and orders go out at once, not held back to fill a packet.
        stream.set_nodelay(true)?;
        let station = captain::login(&mut &stream, &mut &stream, seed, name)?;
        Ok((stream, station))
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
