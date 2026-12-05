//! Shared library of pixelgischt, used by the captain and the sailor.

pub mod broadside;
pub mod color;
pub mod sprite;

pub use broadside::Broadside;
pub use color::Color;
pub use sprite::{Sprite, SpriteError};
