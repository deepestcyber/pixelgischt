//! shipyard (ADR 42): starts all a game author needs to play their games
//! in development with phones, with one command. drydock with fog, the
//! captain in dev mode with the game directories given and sailors, as
//! child processes of the binaries beside it; it prints where the phones
//! play, with a QR code, and stops them all on Ctrl+C or when one ends.
//! It is not for running installations, and keeps nothing between runs.

pub mod config;
pub mod fleet;
pub mod qr;
pub mod run;
