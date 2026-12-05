use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;

use anyhow::Context;
use clap::Parser;
use pixelgischt::Color;
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;

use sailor::battery::{Battery, Painter};
use sailor::config::Config;
use sailor::fleet::Fleet;
use sailor::mover::{self, Mover};
use sailor::output::{self, Aim, MAX_BACKOFF, MIN_BACKOFF};
use sailor::{display, load};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let mut sprites = Vec::with_capacity(config.sprites.len());
    for placement in &config.sprites {
        let sprite = load::load_png(&placement.path)
            .with_context(|| format!("loading sprite {}", placement.path.display()))?;
        sprites.push((sprite, placement.x, placement.y));
    }

    // The first connection asks for the size and then streams too.
    let (first, size) = connect_and_query(&config.display);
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
    // Wakes in black, until the captain delivers a background.
    let battery = Battery::new(sprites, painter, Color::BLACK);
    let broadsides = battery.broadsides();
    let pixels: usize = broadsides.iter().map(|b| b.pixel_count()).sum();
    println!(
        "sailor: display {} is {}x{}; {} sprite(s), {pixels} lines per round, \
         {} point(s) of interest, {} connection(s), seed {seed}",
        config.display,
        size.0,
        size.1,
        battery.len(),
        config.pois.len(),
        config.connections
    );

    let fleet = Arc::new(Fleet::new(broadsides));
    let stop = Arc::new(AtomicBool::new(false));
    let count = config.connections as usize;
    let mut first = Some(first);
    let mut handles = Vec::with_capacity(count + 1);
    for index in 0..count {
        let aim = Aim::new(&fleet, index, count);
        let (display, fleet, stop) = (
            config.display.clone(),
            Arc::clone(&fleet),
            Arc::clone(&stop),
        );
        let open = first.take();
        let handle = thread::Builder::new()
            .name(format!("connection-{index}"))
            .spawn(move || output::run_connection(&display, index, &fleet, aim, open, &stop))
            .context("starting a connection thread")?;
        handles.push(handle);
    }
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
    // Connections end only when stopped, which nothing does yet.
    for handle in handles {
        handle
            .join()
            .map_err(|_| anyhow::anyhow!("a thread panicked"))?;
    }
    Ok(())
}

/// Connects and asks for the display size, retrying until it works.
fn connect_and_query(addr: &str) -> (std::net::TcpStream, (u32, u32)) {
    let mut backoff = MIN_BACKOFF;
    loop {
        let result = display::connect(addr)
            .map_err(anyhow::Error::from)
            .and_then(|mut stream| {
                let size = display::query_size(&mut stream)?;
                Ok((stream, size))
            });
        match result {
            Ok(ok) => return ok,
            Err(e) => eprintln!("sailor: asking {addr} for its size: {e:#}"),
        }
        thread::sleep(backoff);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}
