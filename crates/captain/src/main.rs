use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;
use pixelgischt::display;
use pixelgischt::protocol::SILENCE;

use ::gangway::dock::{Dock, DockError};
use captain::bridge::{self, Bridge, Displays, Pace, Soundings};
use captain::config::{Command, Config};
use captain::crew::{Crew, Station};
use captain::gangway::{self, CALLS, Harbour, Notice};
use captain::input;
use captain::key;
use captain::logbook::Logbook;
use captain::position::{self, Given, Position};
use captain::quarters::{Berth, Quarters, Rules};
use captain::sailor;
use captain::sounding;
use captain::stats;
use captain::stowage::{self, Stowage};
use pixelgischt::link::{Captain, Link, LinkError};
use pixelgischt::loader::Loader;
use pixelgischt::login::{pin, write_key, write_pin};
use pixelgischt::manifest::Manifest;
use pixelgischt::quarters::Offering;

/// Waits between attempts to reach the display.
const RETRY: Duration = Duration::from_secs(1);

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let key_path = match config.key.clone() {
        Some(path) => path,
        None => key::default_path_here()?,
    };
    if config.command == Some(Command::Key) {
        let (key, made) = key::load_or_make(&key_path)?;
        if made {
            eprintln!("captain: made a key in {}", key_path.display());
        }
        println!("{}", write_key(&key.public()));
        return Ok(());
    }
    let helm = match config.helm.clone() {
        Some(helm) => helm,
        None => std::env::current_exe()
            .context("finding the captain's own path, to find the helm")?
            .with_file_name("helm"),
    };
    // The key, made at the first start, signs the login to harbour and the
    // certificate sailors take by its pin (ADR 31).
    let (key, made) = key::load_or_make(&key_path)?;
    if made {
        println!("captain: made a key in {}", key_path.display());
    }
    let public = write_key(&key.public());
    let sailors = key.sailors()?;
    println!(
        "captain: our key {public}; sailors pin {}",
        write_pin(&pin(&key.public()))
    );
    let key = Arc::new(key);
    // With harbour, the displays come from there (ADR 32).
    let list = if config.harbour.is_some() {
        Vec::new()
    } else {
        config.displays()?
    };
    let displays = Arc::new(Displays::new(list, |display| {
        display::survey(display).map_err(|e| e.to_string())
    }));
    let stats_file = config.stats.clone();
    let totals = match &stats_file {
        Some(path) => stats::load(path)?,
        None => {
            println!("captain: no file for the sailors' totals; they last as long as the captain");
            Vec::new()
        }
    };
    // With harbour, the games come from there, loaded from GitHub (ADR 30);
    // until they are, there are none and no figurehead.
    let stowage = Arc::new(Stowage::new());
    let mut quarters = if config.harbour.is_some() {
        Quarters::new(None, Vec::new(), Rules::default())
    } else {
        let games = config.games()?;
        let mut berths = Vec::new();
        for (id, dir) in games.offered {
            let manifest =
                Manifest::read(&dir).with_context(|| format!("reading game {}", dir.display()))?;
            let about = manifest
                .about(&dir)
                .with_context(|| format!("reading game {}", dir.display()))?;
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
                about,
            });
        }
        Quarters::new(Some(games.figurehead), berths, Rules::default())
    };
    let listen = config.listen();
    let muster =
        TcpListener::bind(&listen).with_context(|| format!("listening for sailors on {listen}"))?;
    let players = TcpListener::bind(&config.input)
        .with_context(|| format!("listening for input on {}", config.input))?;
    // Stopping the process stops the captain: SIGINT or SIGTERM, below.
    let stop = Arc::new(AtomicBool::new(false));
    // What the captain measures (ADR 34), into a trace when asked for.
    let logbook = Arc::new(match &config.trace {
        Some(path) => {
            let logbook = Logbook::tracing(path)
                .with_context(|| format!("opening the trace {}", path.display()))?;
            println!("captain: tracing to {}", path.display());
            logbook
        }
        None => Logbook::new(),
    });
    let (send, input) = mpsc::sync_channel(CALLS);
    {
        let send = send.clone();
        thread::Builder::new()
            .name("input".into())
            .spawn(move || input::listen(players, send))
            .context("starting the input thread")?;
    }
    let notice = Arc::new(Notice::new());
    if !config
        .input
        .parse::<SocketAddr>()
        .is_ok_and(|a| a.ip().is_loopback())
    {
        eprintln!(
            "captain: the input port {} is plain and takes anyone's input; it is meant for \
             this host only",
            config.input
        );
    }
    if let Some(url) = config.harbour.clone() {
        println!("captain: harbour at {url}");
        let dock = Dock::new(&url, key)?;
        match dock.log_in() {
            Ok(_) => println!("captain: logged in to harbour"),
            Err(DockError::Refused) => eprintln!(
                "captain: harbour does not know our key; an admin registers it with the \
                 installation: {public}"
            ),
            // The dock tries again with every request.
            Err(e) => eprintln!("captain: logging in to harbour: {e}"),
        }
        let position = Arc::new(Position::new());
        {
            let target = position::harbour_address(&url)
                .with_context(|| format!("harbour's URL {url}: not HTTP or HTTPS"))?;
            let given = Given {
                sailors: config.announce.clone(),
                phones: config.announce_phones,
            };
            let port = listen
                .rsplit_once(':')
                .and_then(|(_, port)| port.parse::<u16>().ok())
                .with_context(|| format!("no port in --listen {listen}"))?;
            let look = move || position::find(&given, &target, port);
            let (position, dock, stop) = (Arc::clone(&position), dock.clone(), Arc::clone(&stop));
            let listen = listen.clone();
            thread::Builder::new()
                .name("position".into())
                .spawn(move || position::keep(&position, &look, &listen, &dock, &stop))
                .context("starting the position thread")?;
        }
        {
            let cache = config.cache()?;
            println!("captain: games from GitHub kept in {}", cache.display());
            let (stowage, stop) = (Arc::clone(&stowage), Arc::clone(&stop));
            thread::Builder::new()
                .name("stowage".into())
                .spawn(move || {
                    let loader = Loader::new(cache);
                    let load = |reference: &_| loader.load(reference).map_err(|e| e.to_string());
                    stowage::run(&stowage, &load, stowage::RETRY, &stop);
                })
                .context("starting the stowage thread")?;
        }
        let harbour = Harbour { dock, position };
        gangway::start(
            &harbour,
            &displays,
            &stowage,
            config.tick_rate,
            &notice,
            send,
            &logbook,
            &stop,
        )
        .context("starting gangway")?;
    } else {
        println!("captain: no harbour; players play through the input port only");
    }
    let station = first_station(&displays);
    println!(
        "captain: display {} at {} is {}x{}; sailors log in at {}; input at {}",
        station.name, station.display, station.size.0, station.size.1, listen, config.input
    );
    let crew = Arc::new(Crew::new(Instant::now(), station));
    crew.restore(totals);
    {
        let (crew, logbook, stop) = (Arc::clone(&crew), Arc::clone(&logbook), Arc::clone(&stop));
        // With harbour, every sailor gets the pin from there.
        let tls_only = config.harbour.is_some();
        thread::Builder::new()
            .name("muster".into())
            .spawn(move || welcome(muster, &sailors, tls_only, &crew, &logbook, &stop))
            .context("starting the muster thread")?;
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
        let (crew, notice, logbook, stop) = (
            Arc::clone(&crew),
            Arc::clone(&notice),
            Arc::clone(&logbook),
            Arc::clone(&stop),
        );
        thread::Builder::new()
            .name("stats".into())
            .spawn(move || stats::run(&crew, &notice, &logbook, stats_file.as_deref(), &stop))
            .context("starting the stats thread")?;
    }
    let launch = bridge::spawn(helm);
    let rules = config.soundings();
    let plumb = sounding::line(rules.timeout);
    let bridge = Bridge {
        launch: &launch,
        crew: &crew,
        displays: &displays,
        calls: &input,
        notice: &notice,
        logbook: &logbook,
        pace: Pace::at(config.tick_rate),
        stowage: config.harbour.is_some().then_some(&*stowage),
        soundings: Some(Soundings {
            rules,
            plumb: &plumb,
            sounded: &|_| {},
        }),
        stop: &stop,
    };
    bridge::command(&bridge, &mut quarters);
    Ok(())
}

/// Serves every sailor that logs in, each in a thread of its own; turns
/// away those without TLS when `tls_only`.
fn welcome(
    muster: TcpListener,
    sailors: &Captain,
    tls_only: bool,
    crew: &Arc<Crew>,
    logbook: &Arc<Logbook>,
    stop: &Arc<AtomicBool>,
) {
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
        let (crew, logbook, stop, sailors) = (
            Arc::clone(crew),
            Arc::clone(logbook),
            Arc::clone(stop),
            sailors.clone(),
        );
        let spawned = thread::Builder::new()
            .name(format!("sailor-{peer}"))
            .spawn(move || {
                // The handshake, too, may not take longer than silence.
                let link = stream
                    .set_read_timeout(Some(SILENCE))
                    .and_then(|()| stream.set_write_timeout(Some(SILENCE)))
                    .map_err(LinkError::from)
                    .and_then(|()| Link::from_sailor(stream, &sailors));
                let link = match link {
                    Ok(link) => link,
                    Err(e) => return eprintln!("captain: sailor {peer}: {e}"),
                };
                if tls_only && !link.is_tls() {
                    if let Err(e) = sailor::refuse_plain(link, SILENCE) {
                        eprintln!("captain: sailor {peer}: {e}");
                    }
                    return;
                }
                // Batches may take longer to go out than a sailor's silence.
                let _ = link.socket().set_write_timeout(None);
                let plain = if link.is_tls() { "" } else { ", without TLS" };
                println!("captain: sailor {peer} logs in{plain}");
                match sailor::serve(link, &crew, &logbook, SILENCE, &stop) {
                    Ok(()) => println!("captain: sailor {peer} done"),
                    Err(e) => eprintln!("captain: sailor {peer}: {e}"),
                }
            });
        if let Err(e) = spawned {
            eprintln!("captain: starting a sailor thread: {e}");
        }
    }
}

/// The first display that answers, asked for its size: waits until there
/// is one. Says what it waits for, again only when that changes.
fn first_station(displays: &Displays) -> Station {
    let mut said = String::new();
    loop {
        let waiting = match displays.first() {
            Some(_) => match displays.answering() {
                Ok(station) => return station,
                Err(e) => format!("captain: waiting for a display: {e}"),
            },
            None => "captain: no display yet; an admin enters them in harbour's office".into(),
        };
        if waiting != said {
            eprintln!("{waiting}");
            said = waiting;
        }
        thread::sleep(RETRY);
    }
}
