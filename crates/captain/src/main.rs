use std::net::TcpListener;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;
use pixelgischt::display;
use pixelgischt::protocol::SILENCE;

use captain::bridge::{self, Bridge, Displays, Pace};
use captain::config::Config;
use captain::crew::{Crew, Station};
use captain::gangway::{self, Notice, Terms};
use captain::input;
use captain::quarters::{Berth, Quarters, Rules};
use captain::sailor;
use captain::stats;
use helm::manifest::Manifest;
use pixelgischt::quarters::Offering;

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
    let list = config.displays()?;
    let stats_file = config.stats()?;
    let totals = match &stats_file {
        Some(path) => stats::load(path)?,
        None => {
            println!("captain: no file for the sailors' totals; they last as long as the captain");
            Vec::new()
        }
    };
    let games = config.games()?;
    let mut berths = Vec::new();
    for (id, dir) in games.offered {
        let manifest =
            Manifest::read(&dir).with_context(|| format!("reading game {}", dir.display()))?;
        println!("captain: offering {id}: {}", manifest.name);
        let settings = manifest.offered_settings();
        berths.push(Berth {
            offering: Offering {
                id,
                name: manifest.name,
                players: manifest.players,
                late: manifest.late,
                settings,
            },
            dir,
        });
    }
    let operator =
        captain::config::operator(std::env::var(captain::config::OPERATOR_VARIABLE).ok())?;
    if operator.is_none() {
        println!("captain: no operator's token; nobody can end a game");
    }
    let mut quarters =
        Quarters::new(games.figurehead, berths, Rules::default()).with_operator(operator);
    let (name, address) = list[0].clone();
    let displays = Displays {
        addresses: list.into_iter().collect(),
        survey: |display| display::survey(display).map_err(|e| e.to_string()),
    };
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
    crew.restore(totals);
    // Stopping the process stops the captain: SIGINT or SIGTERM, below.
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
    let terms = Terms {
        displays: displays.addresses.keys().cloned().collect(),
        rate: config.tick_rate,
    };
    let notice = Arc::new(Notice::new());
    {
        let notice = Arc::clone(&notice);
        thread::Builder::new()
            .name("gangway".into())
            .spawn(move || gangway::listen(gangways, terms, notice, send))
            .context("starting the gangway thread")?;
    }
    {
        let (crew, stats_file) = (Arc::clone(&crew), stats_file.clone());
        ctrlc::set_handler(move || {
            // The last tallies go to the file before the captain ends.
            if let Some(path) = &stats_file {
                match stats::store_totals(&crew, path) {
                    Ok(()) => println!("captain: totals stored in {}", path.display()),
                    Err(e) => eprintln!("captain: storing the totals in {}: {e}", path.display()),
                }
            }
            std::process::exit(0);
        })
        .context("setting the handler for stopping")?;
    }
    {
        let (crew, notice, stop) = (Arc::clone(&crew), Arc::clone(&notice), Arc::clone(&stop));
        thread::Builder::new()
            .name("stats".into())
            .spawn(move || stats::run(&crew, &notice, stats_file.as_deref(), &stop))
            .context("starting the stats thread")?;
    }
    let launch = bridge::spawn(helm);
    let bridge = Bridge {
        launch: &launch,
        crew: &crew,
        displays: &displays,
        calls: &input,
        notice: &notice,
        pace: Pace::at(config.tick_rate),
        stop: &stop,
    };
    bridge::command(&bridge, &mut quarters);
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
