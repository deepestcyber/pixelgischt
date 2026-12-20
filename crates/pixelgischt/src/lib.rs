//! Shared library of pixelgischt, used by the captain, the helm, gangway and the
//! sailor.

pub mod broadside;
pub mod color;
pub mod controller;
pub mod display;
pub mod game;
pub mod games;
pub mod image;
pub mod join;
pub mod light;
#[cfg(feature = "link")]
pub mod link;
pub mod load;
#[cfg(feature = "loader")]
pub mod loader;
pub mod login;
pub mod manifest;
pub mod motion;
pub mod protocol;
pub mod quarters;
pub mod settings;
pub mod sounding;
pub mod stats;
pub mod telemetry;

pub use broadside::Broadside;
pub use color::Color;
pub use image::{Image, ImageError, test_pattern};
pub use motion::Trajectory;
