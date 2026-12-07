use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc;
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
        "gangway: display {} at {}; phones reach us at {}; captain at {}",
        config.display, config.harbour, config.ip, config.captain
    );
    // Nothing stops gangway yet but ending the process.
    let stop = Arc::new(AtomicBool::new(false));
    let (send, input) = mpsc::channel();
    {
        let (addr, stop) = (config.captain.clone(), Arc::clone(&stop));
        thread::Builder::new()
            .name("captain".into())
            .spawn(move || gangway::captain::run(&addr, &input, &stop))
            .context("starting the captain thread")?;
    }
    let dock = Dock::new(&config.harbour, &config.display, &token);
    dock::run(&dock, config.ip, &send, &stop);
    Ok(())
}
