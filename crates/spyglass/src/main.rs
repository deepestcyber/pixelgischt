use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;

use anyhow::Context;
use clap::Parser;

use spyglass::config::Config;
use spyglass::{Log, Side, watch};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let listener = TcpListener::bind(&config.listen)
        .with_context(|| format!("listening for sailors on {}", config.listen))?;
    eprintln!(
        "spyglass: sailors log in at {}, watching captain {}",
        config.listen, config.captain
    );
    let log = Arc::new(Log::new(io::stdout()));
    for (connection, sailor) in (1..).zip(listener.incoming()) {
        let sailor = match sailor {
            Ok(sailor) => sailor,
            Err(e) => {
                eprintln!("spyglass: accepting a sailor: {e}");
                continue;
            }
        };
        let peer = sailor
            .peer_addr()
            .map_or_else(|_| "?".to_string(), |a| a.to_string());
        // A sailor the captain cannot take is turned away, as the captain
        // would by not answering.
        let captain = match TcpStream::connect(&config.captain) {
            Ok(captain) => captain,
            Err(e) => {
                log.line(connection, Side::Captain, &format!("unreachable: {e}"));
                continue;
            }
        };
        log.line(connection, Side::Sailor, &format!("{peer} logs in"));
        let log = Arc::clone(&log);
        thread::Builder::new()
            .name(format!("connection-{connection}"))
            .spawn(move || watch(&sailor, &captain, connection, &log))
            .context("starting a connection thread")?;
    }
    Ok(())
}
