//! Shared library of pixelgischt, used by the captain, the helm, gangway and the
//! sailor.

pub mod broadside;
pub mod color;
pub mod controller;
pub mod display;
pub mod game;
pub mod gangway;
pub mod image;
pub mod load;
pub mod motion;
pub mod poi;
pub mod protocol;
pub mod quarters;
pub mod stats;

pub use broadside::Broadside;
pub use color::Color;
pub use image::{Image, ImageError, test_pattern};
pub use motion::Trajectory;
pub use poi::{Poi, PoiError};
