use std::collections::BTreeSet;
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;
use pixelgischt::display;

use ::gangway::dock::{Dock, DockError};
use captain::bridge::{self, Bridge, Displays, Pace, Soundings};
use captain::config::{Command, Config};
use captain::crew::{Crew, Station};
use captain::ensign::{self, Ensign};
use captain::gangway::{self, CALLS, Harbour, Lists, Notice};
use captain::input;
use captain::key;
use captain::local;
use captain::logbook::Logbook;
use captain::muster;
use captain::places::{self, Os};
use captain::position::{self, Found, Given, Position};
use captain::quarters::{Quarters, Rules};
use captain::signal::Signal;
use captain::sounding;
use captain::stats;
use captain::stowage::{self, Stowage};
use pixelgischt::loader::Loader;
use pixelgischt::login::{pin, write_key, write_pin};

/// Waits between attempts to reach the display.
const RETRY: Duration = Duration::from_secs(1);

fn main() -> anyhow::Result<()> {
    let config = Config::parse().settled().unwrap_or_else(|refused| {
        use clap::CommandFactory;
        Config::command()
            .error(clap::error::ErrorKind::ArgumentConflict, refused)
            .exit()
    });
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
            .with_file_name(format!("helm{}", std::env::consts::EXE_SUFFIX)),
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
    // In dev mode, the phones play at the first display.
    let first = list
        .first()
        .map(|(name, _)| name.clone())
        .unwrap_or_default();
    let displays = Arc::new(Displays::new(list, |display| {
        display::survey(display).map_err(|e| e.to_string())
    }));
    // With harbour, the games come from there, loaded from GitHub (ADR 30);
    // until they are, there are none and no figurehead.
    let stowage = Arc::new(Stowage::new());
    let local = match config.harbour {
        Some(_) => None,
        None => Some(config.games()?),
    };
    let mut quarters = match &local {
        None => Quarters::new(None, Vec::new(), Rules::default()),
        Some(games) => {
            let berths = local::read(games).map_err(anyhow::Error::msg)?;
            for berth in &berths {
                println!(
                    "captain: offering {}: {}",
                    berth.offering.id, berth.offering.name
                );
            }
            Quarters::new(Some(games.figurehead.clone()), berths, Rules::default())
        }
    };
    // In dev mode, the games are read anew as they change (ADR 42), and
    // the phones may restart them.
    let reread = match (&config.dev, &local) {
        (Some(_), Some(games)) => {
            quarters.allow_restarts();
            let games = games.clone();
            Some(move || local::read(&games).map(|berths| (Some(games.figurehead.clone()), berths)))
        }
        _ => None,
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
    // A captain in dev mode closes its dev route as it ends, and shows its
    // QR code on the display while no phone is there.
    let mut route: Option<Dock> = None;
    let signal = Arc::new(Signal::new());
    // The displays' join codes for the figurehead (ADR 45), with harbour or
    // a dev route.
    let mut ensign: Option<Arc<Ensign>> = None;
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
            let limit = config.cache_limit();
            match limit {
                Some(limit) => println!(
                    "captain: games from GitHub kept in {}, {} MiB at most",
                    cache.display(),
                    limit >> 20
                ),
                None => println!("captain: games from GitHub kept in {}", cache.display()),
            }
            let (stowage, stop) = (Arc::clone(&stowage), Arc::clone(&stop));
            thread::Builder::new()
                .name("stowage".into())
                .spawn(move || {
                    let loader = Loader::new(cache);
                    let load = |reference: &_| loader.load(reference).map_err(|e| e.to_string());
                    let trim = |dirs: &BTreeSet<PathBuf>| {
                        if let Some(limit) = limit {
                            stowage::trim(&loader, limit, dirs);
                        }
                    };
                    stowage::run(&stowage, &load, &trim, stowage::Pace::default(), &stop);
                })
                .context("starting the stowage thread")?;
        }
        // Each display's join code from the generator harbour names (ADR 45),
        // kept across restarts where there is a place for it.
        let kept = places::state(Os::HERE, &places::env).map(|dir| dir.join("join"));
        let flags = Arc::new(Ensign::new(&url, kept));
        displays.sizes_to(Arc::clone(&flags));
        {
            let (flags, stop) = (Arc::clone(&flags), Arc::clone(&stop));
            thread::Builder::new()
                .name("ensign".into())
                .spawn(move || flags.run(&ensign::fetcher(), &stop))
                .context("starting the ensign thread")?;
        }
        let harbour = Harbour { dock, position };
        let lists = Lists {
            displays: Arc::clone(&displays),
            ensign: Arc::clone(&flags),
            stowage: Arc::clone(&stowage),
        };
        ensign = Some(flags);
        gangway::start(&harbour, &lists, &notice, send, &logbook, &stop)
            .context("starting gangway")?;
    } else if let Some(url) = config.dev.clone() {
        println!("captain: dev mode, the phones through a dev route on {url}");
        // A dev route has no generator: its codes are plain ones, of the
        // route's page.
        let flags = Arc::new(Ensign::new(&url, None));
        let (shown, routed) = (Arc::clone(&signal), Arc::clone(&flags));
        let dock = Dock::dev(&url, &first, move |page| {
            // shipyard reads this line for the QR code (ADR 42).
            println!("captain: phones play at {page}");
            shown.page(page);
            routed.route(page);
        })?;
        if let Err(e) = dock.open_route() {
            // The dock tries again with every request.
            eprintln!("captain: opening a dev route: {e}");
        }
        let position = Arc::new(Position::new());
        {
            let target = position::harbour_address(&url)
                .with_context(|| format!("harbour's URL {url}: not HTTP or HTTPS"))?;
            let (sailors, given) = (listen.clone(), config.announce_phones);
            // Sailors on this host; phones where the route to harbour
            // leaves it.
            let look = move || {
                let phones = match given {
                    Some(phones) => phones,
                    None => position::route_to(&target)?,
                };
                Ok(Found {
                    sailors: sailors.clone(),
                    phones,
                })
            };
            let (position, dock, stop) = (Arc::clone(&position), dock.clone(), Arc::clone(&stop));
            let listen = listen.clone();
            thread::Builder::new()
                .name("position".into())
                .spawn(move || position::keep(&position, &look, &listen, &dock, &stop))
                .context("starting the position thread")?;
        }
        route = Some(dock.clone());
        displays.sizes_to(Arc::clone(&flags));
        let harbour = Harbour { dock, position };
        let lists = Lists {
            displays: Arc::clone(&displays),
            ensign: Arc::clone(&flags),
            stowage: Arc::clone(&stowage),
        };
        ensign = Some(flags);
        let phones = gangway::start(&harbour, &lists, &notice, send, &logbook, &stop)
            .context("starting gangway")?;
        signal.watch(phones);
    } else {
        println!("captain: no harbour; players play through the input port only");
    }
    let station = first_station(&displays);
    println!(
        "captain: display {} at {} is {}x{}; sailors log in at {}; input at {}",
        station.name, station.display, station.size.0, station.size.1, listen, config.input
    );
    let crew = Arc::new(Crew::new(Instant::now(), station));
    {
        let (crew, logbook, stop) = (Arc::clone(&crew), Arc::clone(&logbook), Arc::clone(&stop));
        // With harbour, every sailor gets the pin from there.
        let tls_only = config.harbour.is_some();
        thread::Builder::new()
            .name("muster".into())
            .spawn(move || {
                muster::welcome(
                    muster,
                    &sailors,
                    tls_only,
                    &crew,
                    &logbook,
                    &stop,
                    muster::Limits::default(),
                )
            })
            .context("starting the muster thread")?;
    }
    {
        ctrlc::set_handler(move || {
            if let Some(dock) = &route
                && let Err(e) = dock.close_route()
            {
                eprintln!("captain: closing the dev route: {e}");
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
        // harbour tells this start's counts from the next one's by it
        // (ADR 43).
        let sailing = stats::sailing();
        println!("captain: sailing {sailing}");
        thread::Builder::new()
            .name("stats".into())
            .spawn(move || stats::run(&crew, &notice, &logbook, &sailing, &stop))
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
        pace: Pace::of_each_game(),
        stowage: config.harbour.is_some().then_some(&*stowage),
        reread: reread.as_ref().map(|r| r as &bridge::Reread),
        signal: config.dev.is_some().then_some(&*signal),
        ensign: ensign.as_deref(),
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
