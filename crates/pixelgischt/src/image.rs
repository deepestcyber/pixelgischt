//! Images: the pictures that sprites show on the display.
//!
//! An image holds its pixels as they are. How a sprite draws it, such as
//! scaled or rotated, is up to the sprite.

use crate::color::Color;

/// Lowest alpha (of 255) at which a pixel is drawn: 50 % opacity. Pixelflut
/// has no alpha, so partly transparent pixels are either drawn or not.
pub const ALPHA_THRESHOLD: u8 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    #[error("width and height must be at least 1")]
    Empty,
    #[error("expected {expected} pixel values for the size, got {actual}")]
    Length { expected: usize, actual: usize },
}

/// A rectangular image whose pixels are either a colour or transparent.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    /// Row by row; `None` is transparent.
    pixels: Vec<Option<Color>>,
}

impl Image {
    /// An image from its pixels, row by row.
    pub fn new(width: u32, height: u32, pixels: Vec<Option<Color>>) -> Result<Image, ImageError> {
        let expected = area(width, height)?;
        if pixels.len() != expected {
            return Err(ImageError::Length {
                expected,
                actual: pixels.len(),
            });
        }
        Ok(Image {
            width,
            height,
            pixels,
        })
    }

    /// An image from 8-bit RGBA bytes, row by row. Pixels below
    /// [`ALPHA_THRESHOLD`] are transparent; the others are drawn opaque.
    pub fn from_rgba(width: u32, height: u32, rgba: &[u8]) -> Result<Image, ImageError> {
        let expected = area(width, height)?;
        if rgba.len() != expected * 4 {
            return Err(ImageError::Length {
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
        Ok(Image {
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

    /// The pixels as 8-bit RGBA bytes, row by row: drawn pixels opaque,
    /// transparent ones all zero. [`from_rgba`](Image::from_rgba) reads
    /// them back.
    pub fn to_rgba(&self) -> Vec<u8> {
        self.pixels
            .iter()
            .flat_map(|p| match p {
                Some(color) => {
                    let (r, g, b) = color.to_rgb();
                    [r, g, b, 255]
                }
                None => [0; 4],
            })
            .collect()
    }
}

/// An image of colour gradients, without holes, for tests and the captain's
/// tracer.
///
/// # Panics
///
/// If `width` or `height` is 0.
pub fn test_pattern(width: u32, height: u32) -> Image {
    let pixels = (0..height)
        .flat_map(|y| {
            (0..width).map(move |x| {
                let r = (x * 255 / width) as u8;
                let g = (y * 255 / height) as u8;
                Some(Color::from_rgb(r, g, 0x80))
            })
        })
        .collect();
    Image::new(width, height, pixels).expect("width and height of at least 1")
}

fn area(width: u32, height: u32) -> Result<usize, ImageError> {
    if width == 0 || height == 0 {
        return Err(ImageError::Empty);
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
        let image = Image::new(2, 1, vec![Some(RED), None]).unwrap();
        assert_eq!((image.width(), image.height()), (2, 1));
        assert_eq!(image.get(0, 0), Some(RED));
        assert_eq!(image.get(1, 0), None);
    }

    #[test]
    fn new_refuses_empty_sizes_and_wrong_lengths() {
        assert_eq!(Image::new(0, 1, vec![]), Err(ImageError::Empty));
        assert_eq!(Image::new(1, 0, vec![]), Err(ImageError::Empty));
        assert_eq!(
            Image::new(2, 2, vec![None; 3]),
            Err(ImageError::Length {
                expected: 4,
                actual: 3
            })
        );
    }

    #[test]
    fn get_outside_is_none() {
        let image = Image::new(1, 1, vec![Some(RED)]).unwrap();
        assert_eq!(image.get(1, 0), None);
        assert_eq!(image.get(0, 1), None);
        assert_eq!(image.get(u32::MAX, u32::MAX), None);
    }

    #[test]
    fn from_rgba_draws_from_half_opacity_up() {
        let rgba = [
            255, 0, 0, 255, // opaque
            0, 0, 255, 128, // exactly 50 %: drawn, opaque
            0, 255, 0, 127, // just below: transparent
            9, 9, 9, 0, // fully transparent
        ];
        let image = Image::from_rgba(2, 2, &rgba).unwrap();
        assert_eq!(image.get(0, 0), Some(RED));
        assert_eq!(image.get(1, 0), Some(BLUE));
        assert_eq!(image.get(0, 1), None);
        assert_eq!(image.get(1, 1), None);
    }

    #[test]
    fn from_rgba_refuses_wrong_lengths() {
        assert_eq!(
            Image::from_rgba(1, 1, &[0, 0, 0]),
            Err(ImageError::Length {
                expected: 4,
                actual: 3
            })
        );
        assert_eq!(Image::from_rgba(0, 1, &[]), Err(ImageError::Empty));
    }

    #[test]
    fn drawn_lists_opaque_pixels_row_by_row() {
        let image = Image::new(
            3,
            2,
            vec![None, Some(RED), None, Some(BLUE), None, Some(RED)],
        )
        .unwrap();
        let drawn: Vec<_> = image.drawn().collect();
        assert_eq!(drawn, [(1, 0, RED), (0, 1, BLUE), (2, 1, RED)]);
        assert_eq!(image.drawn_count(), 3);
    }

    #[test]
    fn rgba_survives_a_round_trip() {
        let image = Image::new(2, 1, vec![None, Some(Color::from_u32(0x123456))]).unwrap();
        let rgba = image.to_rgba();
        assert_eq!(rgba, [0, 0, 0, 0, 0x12, 0x34, 0x56, 255]);
        assert_eq!(Image::from_rgba(2, 1, &rgba), Ok(image));
    }

    #[test]
    fn the_test_pattern_has_no_holes() {
        let image = test_pattern(16, 8);
        assert_eq!(image.drawn_count(), 16 * 8);
        assert_ne!(image.get(0, 0), image.get(15, 7));
    }

    #[test]
    fn fully_transparent_image_draws_nothing() {
        let image = Image::new(4, 4, vec![None; 16]).unwrap();
        assert_eq!(image.drawn().count(), 0);
        assert_eq!(image.drawn_count(), 0);
    }
}
