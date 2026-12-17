//! The sailor: writes sprites to a Pixelflut display.
//!
//! See `docs/development/0002-sailor-completed.md`.

/// Writes a line to standard output, and carries on when nobody reads it
/// any more, as when the terminal the sailor was started in is gone:
/// `println!` would panic then (ADR 39).
#[macro_export]
macro_rules! note {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}

/// Writes a line to standard error, as [`note!`] to standard output.
#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

pub mod battery;
pub mod bearing;
pub mod captain;
pub mod clock;
pub mod config;
pub mod fleet;
pub mod keep;
pub mod mover;
pub mod orders;
pub mod output;
pub mod watch;
pub mod world;
