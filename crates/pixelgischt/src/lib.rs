//! Shared library of pixelgischt, used by the captain and the sailor.

pub mod broadside;
pub mod color;
pub mod display;
pub mod orders;
pub mod poi;
pub mod sprite;

pub use broadside::Broadside;
pub use color::Color;
pub use poi::{Poi, PoiError};
pub use sprite::{Sprite, SpriteError};
