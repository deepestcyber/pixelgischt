//! gangway: holds the players' phones for a captain (ADR 18). It fetches
//! their WebRTC offers from harbour, answers them, keeps the data channels,
//! and hands what the players do to the captain.
//!
//! See `docs/development/0005-gangway-active.md`.

pub mod board;
pub mod captain;
pub mod config;
pub mod dock;
pub mod link;
pub mod phone;
