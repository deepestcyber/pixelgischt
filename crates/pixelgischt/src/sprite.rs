//! Sprites: rectangular images that games place on the display.
//!
//! A sprite is drawn exactly as it is, pixel for pixel; nothing in
//! pixelgischt scales it.

use crate::color::Color;

/// Lowest alpha (of 255) at which a pixel is drawn: 50 % opacity. Pixelflut
/// has no alpha, so partly transparent pixels are either drawn or not.
pub const ALPHA_THRESHOLD: u8 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpriteError {
    #[error("width and height must be at least 1")]
    Empty,
    #[error("expected {expected} pixel values for the size, got {actual}")]
    Length { expected: usize, actual: usize },
}

/// A rectangular image whose pixels are either a colour or transparent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sprite {
    width: u32,
    height: u32,
    /// Row by row; `None` is transparent.
    pixels: Vec<Option<Color>>,
}

impl Sprite {
    /// A sprite from its pixels, row by row.
    pub fn new(width: u32, height: u32, pixels: Vec<Option<Color>>) -> Result<Sprite, SpriteError> {
        let expected = area(width, height)?;
        if pixels.len() != expected {
            return Err(SpriteError::Length {
                expected,
                actual: pixels.len(),
            });
        }
        Ok(Sprite {
            width,
            height,
            pixels,
        })
    }

    /// A sprite from 8-bit RGBA bytes, row by row. Pixels below
    /// [`ALPHA_THRESHOLD`] are transparent; the others are drawn opaque.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Sprite, SpriteError> {
        let expected = area(width, height)?;
        if rgba.len() != expected * 4 {
            return Err(SpriteError::Length {
                expected: expected * 4,
                actual: rgba.len(),
            });
        }
        let pixels = rgba
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&[r, g, b, a]| (a >= ALPHA_THRESHOLD).then(|| Color::from_rgb(r, g, b)))
            .collect();
        Ok(Sprite {
            width,
            height,
            pixels,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The colour at a position, or `None` if transparent or outside.
    pub fn get(&self, x: u32, y: u32) -> Option<Color> {
        if x < self.width && y < self.height {
            self.pixels[y as usize * self.width as usize + x as usize]
        } else {
            None
        }
    }

    /// The drawn (not transparent) pixels as `(x, y, colour)`, row by row.
    pub fn drawn(&self) -> impl Iterator<Item = (u32, u32, Color)> + '_ {
        let width = self.width as usize;
        self.pixels.iter().enumerate().filter_map(move |(i, p)| {
            // Both fit in u32: `i` is below width * height, each a u32.
            p.map(|c| ((i % width) as u32, (i / width) as u32, c))
        })
    }

    /// How many pixels are drawn.
    pub fn drawn_count(&self) -> usize {
        self.pixels.iter().filter(|p| p.is_some()).count()
    }
}

fn area(width: u32, height: u32) -> Result<usize, SpriteError> {
    if width == 0 || height == 0 {
        return Err(SpriteError::Empty);
    }
    Ok(width as usize * height as usize)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: Color = Color::from_rgb(255, 0, 0);
    const BLUE: Color = Color::from_rgb(0, 0, 255);

    #[test]
    fn new_keeps_size_and_pixels() {
        let sprite = Sprite::new(2, 1, vec![Some(RED), None]).unwrap();
        assert_eq!((sprite.width(), sprite.height()), (2, 1));
        assert_eq!(sprite.get(0, 0), Some(RED));
        assert_eq!(sprite.get(1, 0), None);
    }

    #[test]
    fn new_refuses_empty_sizes_and_wrong_lengths() {
        assert_eq!(Sprite::new(0, 1, vec![]), Err(SpriteError::Empty));
        assert_eq!(Sprite::new(1, 0, vec![]), Err(SpriteError::Empty));
        assert_eq!(
            Sprite::new(2, 2, vec![None; 3]),
            Err(SpriteError::Length {
                expected: 4,
                actual: 3
            })
        );
    }

    #[test]
    fn get_outside_is_none() {
        let sprite = Sprite::new(1, 1, vec![Some(RED)]).unwrap();
        assert_eq!(sprite.get(1, 0), None);
        assert_eq!(sprite.get(0, 1), None);
        assert_eq!(sprite.get(u32::MAX, u32::MAX), None);
    }

    #[test]
    fn from_rgba_draws_from_half_opacity_up() {
        let rgba = [
            255, 0, 0, 255, // opaque
            0, 0, 255, 128, // exactly 50 %: drawn, opaque
            0, 255, 0, 127, // just below: transparent
            9, 9, 9, 0, // fully transparent
        ];
        let sprite = Sprite::from_rgba(2, 2, &rgba).unwrap();
        assert_eq!(sprite.get(0, 0), Some(RED));
        assert_eq!(sprite.get(1, 0), Some(BLUE));
        assert_eq!(sprite.get(0, 1), None);
        assert_eq!(sprite.get(1, 1), None);
    }

    #[test]
    fn from_rgba_refuses_wrong_lengths() {
        assert_eq!(
            Sprite::from_rgba(1, 1, &[0, 0, 0]),
            Err(SpriteError::Length {
                expected: 4,
                actual: 3
            })
        );
        assert_eq!(Sprite::from_rgba(0, 1, &[]), Err(SpriteError::Empty));
    }

    #[test]
    fn drawn_lists_opaque_pixels_row_by_row() {
        let sprite = Sprite::new(
            3,
            2,
            vec![None, Some(RED), None, Some(BLUE), None, Some(RED)],
        )
        .unwrap();
        let drawn: Vec<_> = sprite.drawn().collect();
        assert_eq!(drawn, [(1, 0, RED), (0, 1, BLUE), (2, 1, RED)]);
        assert_eq!(sprite.drawn_count(), 3);
    }

    #[test]
    fn fully_transparent_sprite_draws_nothing() {
        let sprite = Sprite::new(4, 4, vec![None; 16]).unwrap();
        assert_eq!(sprite.drawn().count(), 0);
        assert_eq!(sprite.drawn_count(), 0);
    }
}
