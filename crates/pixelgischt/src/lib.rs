//! Shared library of pixelgischt, used by the captain and the sailor.

pub mod broadside;
pub mod color;
pub mod display;
pub mod image;
pub mod poi;
pub mod protocol;

pub use broadside::Broadside;
pub use color::Color;
pub use image::{Image, ImageError, test_pattern};
pub use poi::{Poi, PoiError};
