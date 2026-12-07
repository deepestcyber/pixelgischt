use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow};
use clap::Parser;
use pixelgischt::display;
use pixelgischt::protocol::SILENCE;

use captain::bridge::{self, Displays, Pace};
use captain::config::Config;
use captain::crew::{Crew, Station};
use captain::gangway;
use captain::input;
use captain::sailor;

/// Waits between attempts to reach the display.
const RETRY: Duration = Duration::from_secs(1);

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let helm = match config.helm.clone() {
        Some(helm) => helm,
        None => std::env::current_exe()
            .context("finding the captain's own path, to find the helm")?
            .with_file_name("helm"),
    };
    let displays = Displays {
        addresses: config.displays().map_err(|e| anyhow!(e))?,
        survey: |display| display::survey(display).map_err(|e| e.to_string()),
    };
    let (name, address) = config.displays[0].clone();
    let size = query_size(&address);
    let muster = TcpListener::bind(&config.listen)
        .with_context(|| format!("listening for sailors on {}", config.listen))?;
    let players = TcpListener::bind(&config.input)
        .with_context(|| format!("listening for input on {}", config.input))?;
    let gangways = TcpListener::bind(&config.gangway)
        .with_context(|| format!("listening for gangway on {}", config.gangway))?;
    println!(
        "captain: display {name} at {address} is {}x{}; sailors log in at {}; input at {}; \
         gangway at {}",
        size.0, size.1, config.listen, config.input, config.gangway
    );
    let crew = Arc::new(Crew::new(
        Instant::now(),
        Station {
            name,
            display: address,
            size,
        },
    ));
    // Nothing stops the captain yet but ending the process.
    let stop = Arc::new(AtomicBool::new(false));
    {
        let (crew, stop) = (Arc::clone(&crew), Arc::clone(&stop));
        thread::Builder::new()
            .name("muster".into())
            .spawn(move || welcome(muster, &crew, &stop))
            .context("starting the muster thread")?;
    }
    let (send, input) = mpsc::channel();
    {
        let send = send.clone();
        thread::Builder::new()
            .name("input".into())
            .spawn(move || input::listen(players, send))
            .context("starting the input thread")?;
    }
    let names = displays.addresses.keys().cloned().collect();
    thread::Builder::new()
        .name("gangway".into())
        .spawn(move || gangway::listen(gangways, names, send))
        .context("starting the gangway thread")?;
    let launch = bridge::spawn(helm, config.game);
    bridge::command(
        &launch,
        &crew,
        &displays,
        &input,
        Pace::at(config.tick_rate),
        &stop,
    );
    Ok(())
}

/// Serves every sailor that logs in, each in a thread of its own.
fn welcome(muster: TcpListener, crew: &Arc<Crew>, stop: &Arc<AtomicBool>) {
    for stream in muster.incoming() {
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
        let (crew, stop) = (Arc::clone(crew), Arc::clone(stop));
        let spawned = thread::Builder::new()
            .name(format!("sailor-{peer}"))
            .spawn(move || match sailor::serve(stream, &crew, SILENCE, &stop) {
                Ok(()) => println!("captain: sailor {peer} done"),
                Err(e) => eprintln!("captain: sailor {peer}: {e}"),
            });
        if let Err(e) = spawned {
            eprintln!("captain: starting a sailor thread: {e}");
        }
    }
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
