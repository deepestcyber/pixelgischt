use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;
use pixelgischt::display;
use pixelgischt::protocol::SILENCE;

use captain::config::Config;
use captain::tracer::{TICK, Tracer};

/// Waits between attempts to reach the display.
const RETRY: Duration = Duration::from_secs(1);

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let size = query_size(&config.display);
    let listener = TcpListener::bind(&config.listen)
        .with_context(|| format!("listening for sailors on {}", config.listen))?;
    println!(
        "captain: display {} is {}x{}; sailors log in at {}",
        config.display, size.0, size.1, config.listen
    );
    let tracer = Arc::new(Tracer {
        display: config.display.clone(),
        size,
        speed: config.speed,
        tick: TICK,
        clock: Instant::now(),
        silence: SILENCE,
    });
    // Nothing stops the captain yet but ending the process.
    let stop = Arc::new(AtomicBool::new(false));
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(e) => {
                eprintln!("captain: accepting a sailor: {e}");
                continue;
            }
        };
        let peer = stream
            .peer_addr()
            .map_or_else(|_| "?".to_string(), |a| a.to_string());
        println!("captain: sailor {peer} logs in");
        let (tracer, stop) = (Arc::clone(&tracer), Arc::clone(&stop));
        thread::Builder::new()
            .name(format!("sailor-{peer}"))
            .spawn(move || match tracer.command(stream, &stop) {
                Ok(()) => println!("captain: sailor {peer} done"),
                Err(e) => eprintln!("captain: sailor {peer}: {e}"),
            })
            .context("starting a sailor thread")?;
    }
    Ok(())
}

/// Asks the display for its size, retrying until it answers.
fn query_size(addr: &str) -> (u32, u32) {
    loop {
        let result = display::connect(addr)
            .map_err(anyhow::Error::from)
            .and_then(|mut stream| Ok(display::query_size(&mut stream)?));
        match result {
            Ok(size) => return size,
            Err(e) => eprintln!("captain: asking {addr} for its size: {e:#}"),
        }
        thread::sleep(RETRY);
    }
}
