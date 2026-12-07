use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

use anyhow::{Context, anyhow};
use clap::Parser;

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
    // Named by the captain; harbour learns them from gangway.
    let displays = Arc::new(Mutex::new(Vec::new()));
    let (send, hails) = mpsc::channel();
    {
        let (addr, displays, stop) = (
            config.captain.clone(),
            Arc::clone(&displays),
            Arc::clone(&stop),
        );
        thread::Builder::new()
            .name("captain".into())
            .spawn(move || gangway::captain::run(&addr, &hails, &displays, &stop))
            .context("starting the captain thread")?;
    }
    let dock = Dock::new(&config.harbour, &token);
    dock::run(&dock, config.ip, &displays, &send, &stop);
    Ok(())
}
