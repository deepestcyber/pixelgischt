use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::thread;

use anyhow::{Context, anyhow};
use clap::Parser;

use gangway::board::Board;
use gangway::config::{self, Config};
use gangway::dock::{self, Dock};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let token = std::env::var(config::TOKEN_VARIABLE)
        .map_err(|_| anyhow!("set {}", config::TOKEN_VARIABLE))?;
    println!(
        "gangway: harbour at {}; phones reach us at {}; captain at {}",
        config.harbour, config.ip, config.captain
    );
    // Nothing stops gangway yet but ending the process.
    let stop = Arc::new(AtomicBool::new(false));
    // What the captain says: its displays, which harbour learns from
    // gangway, its tick rate and the controller of the game.
    let board = Arc::new(Board::new());
    let (send, hails) = mpsc::channel();
    {
        let (addr, board, stop) = (
            config.captain.clone(),
            Arc::clone(&board),
            Arc::clone(&stop),
        );
        thread::Builder::new()
            .name("captain".into())
            .spawn(move || gangway::captain::run(&addr, &hails, &board, &stop))
            .context("starting the captain thread")?;
    }
    {
        let (dock, board, stop) = (
            Dock::new(&config.harbour, &token),
            Arc::clone(&board),
            Arc::clone(&stop),
        );
        thread::Builder::new()
            .name("stats".into())
            .spawn(move || dock::report(&dock, &board, dock::STATS_INTERVAL, &stop))
            .context("starting the stats thread")?;
    }
    let dock = Dock::new(&config.harbour, &token);
    dock::run(&dock, config.ip, &board, &send, &stop);
    Ok(())
}
