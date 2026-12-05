//! Shared library of pixelgischt, used by the captain and the sailor.

pub mod color;
pub mod sprite;

pub use color::Color;
pub use sprite::{Sprite, SpriteError};
