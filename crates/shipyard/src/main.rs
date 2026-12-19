use std::process::ExitCode;
use std::sync::mpsc;

use clap::Parser;

use shipyard::config::Config;
use shipyard::fleet::{self, Event, Fleet};
use shipyard::run::{self, Ended};

fn main() -> ExitCode {
    let config = Config::parse();
    let own = match std::env::current_exe() {
        Ok(own) => own,
        Err(e) => {
            eprintln!("shipyard: finding its own path, to find the others: {e}");
            return ExitCode::FAILURE;
        }
    };
    // Before the first child, so all are bound.
    if let Err(e) = fleet::bind() {
        eprintln!("shipyard: binding the children to it: {e}");
        return ExitCode::FAILURE;
    }
    let (send, events) = mpsc::channel();
    {
        // Ctrl+C reaches the children in the terminal too; shipyard waits
        // for them a little.
        let send = send.clone();
        if let Err(e) = ctrlc::set_handler(move || {
            let _ = send.send(Event::Stop);
        }) {
            eprintln!("shipyard: setting the handler for Ctrl+C: {e}");
            return ExitCode::FAILURE;
        }
    }
    let mut fleet = Fleet::new(send);
    match run::run(&config, &own, &mut fleet, &events, &mut std::io::stdout()) {
        Ok(Ended::Stopped) => ExitCode::SUCCESS,
        Ok(Ended::Child(_)) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("shipyard: {e}");
            ExitCode::FAILURE
        }
    }
}
