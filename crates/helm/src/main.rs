//! The helm: runs one game for the captain, which starts it with the game's
//! directory and talks to it over standard input and output (ADR 13).

use std::io::{self, BufReader, BufWriter};
use std::path::PathBuf;
use std::process::ExitCode;

use helm::game::Budget;
use helm::run::{HelmError, run};

fn main() -> ExitCode {
    let mut args = std::env::args_os().skip(1);
    let (Some(dir), None) = (args.next(), args.next()) else {
        eprintln!("usage: helm GAME-DIRECTORY (started by the captain)");
        return ExitCode::from(2);
    };
    let dir = PathBuf::from(dir);
    let mut input = BufReader::new(io::stdin().lock());
    let mut out = BufWriter::new(io::stdout().lock());
    match run(&dir, &mut input, &mut out, Budget::default()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(HelmError::Failed(reason)) => {
            eprintln!("helm: the game failed: {reason}");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("helm: {e}");
            ExitCode::FAILURE
        }
    }
}
