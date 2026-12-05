use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;

use anyhow::Context;
use clap::Parser;
use pixelgischt::Broadside;
use rand::SeedableRng;
use rand::rngs::Xoshiro256PlusPlus;

use sailor::config::Config;
use sailor::output::{self, MAX_BACKOFF, MIN_BACKOFF};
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
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(seed);
    let broadsides: Vec<Broadside> = sprites
        .iter()
        .map(|(sprite, x, y)| {
            let mut broadside = Broadside::new();
            if config.pois.is_empty() {
                broadside.render(sprite, *x, *y, size, &mut rng);
            } else {
                broadside.render_weighted(
                    sprite,
                    *x,
                    *y,
                    size,
                    &config.pois,
                    config.poi_peak,
                    &mut rng,
                );
            }
            broadside
        })
        .collect();
    let pixels: usize = broadsides.iter().map(Broadside::pixel_count).sum();
    println!(
        "sailor: display {} is {}x{}; {} sprite(s), {pixels} lines per round, \
         {} point(s) of interest, {} connection(s), seed {seed}",
        config.display,
        size.0,
        size.1,
        broadsides.len(),
        config.pois.len(),
        config.connections
    );

    let broadsides = Arc::new(broadsides);
    let stop = Arc::new(AtomicBool::new(false));
    let count = config.connections as usize;
    let mut first = Some(first);
    let mut handles = Vec::with_capacity(count);
    for index in 0..count {
        let start = output::start_position(&broadsides, index, count);
        let (display, broadsides, stop) = (
            config.display.clone(),
            Arc::clone(&broadsides),
            Arc::clone(&stop),
        );
        let open = first.take();
        let handle = thread::Builder::new()
            .name(format!("connection-{index}"))
            .spawn(move || output::run_connection(&display, index, &broadsides, start, open, &stop))
            .context("starting a connection thread")?;
        handles.push(handle);
    }
    // Connections end only when stopped, which nothing does yet.
    for handle in handles {
        handle
            .join()
            .map_err(|_| anyhow::anyhow!("a connection thread panicked"))?;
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
