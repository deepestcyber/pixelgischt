//! Loading sprites from PNG files, the sailor's test source until the captain
//! delivers sprites.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Seek};
use std::path::Path;

use pixelgischt::{Sprite, SpriteError};

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    // The cause is the error's source; error chains print it once.
    #[error("opening the file")]
    Open(#[from] io::Error),
    #[error("decoding the PNG")]
    Decode(#[from] png::DecodingError),
    #[error("PNG decoded to {0:?} at {1:?}, expected 8 bits per channel")]
    Format(png::ColorType, png::BitDepth),
    #[error(transparent)]
    Sprite(#[from] SpriteError),
}

/// Loads a sprite from a PNG file.
pub fn load_png(path: &Path) -> Result<Sprite, LoadError> {
    read_png(BufReader::new(File::open(path)?))
}

/// Reads a sprite from PNG data. Every PNG colour type and bit depth is
/// accepted; pixels below 50 % opacity become transparent.
pub fn read_png<R: BufRead + Seek>(reader: R) -> Result<Sprite, LoadError> {
    let mut decoder = png::Decoder::new(reader);
    // Palette to RGB(A), 16 to 8 bits, low bit depths to 8 bits.
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info()?;
    let mut buf = vec![0; reader.output_buffer_size().unwrap_or(0)];
    let info = reader.next_frame(&mut buf)?;
    let data = &buf[..info.buffer_size()];
    if info.bit_depth != png::BitDepth::Eight {
        return Err(LoadError::Format(info.color_type, info.bit_depth));
    }
    let rgba: Vec<u8> = match info.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|&[r, g, b]| [r, g, b, 255])
            .collect(),
        png::ColorType::GrayscaleAlpha => data
            .as_chunks::<2>()
            .0
            .iter()
            .flat_map(|&[l, a]| [l, l, l, a])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&l| [l, l, l, 255]).collect(),
        other => return Err(LoadError::Format(other, info.bit_depth)),
    };
    Ok(Sprite::from_rgba(info.width, info.height, &rgba)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::Color;
    use std::io::Cursor;

    fn encode(
        width: u32,
        height: u32,
        color: png::ColorType,
        depth: png::BitDepth,
        palette: Option<&[u8]>,
        trns: Option<&[u8]>,
        data: &[u8],
    ) -> Vec<u8> {
        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, width, height);
            encoder.set_color(color);
            encoder.set_depth(depth);
            if let Some(palette) = palette {
                encoder.set_palette(palette.to_vec());
            }
            if let Some(trns) = trns {
                encoder.set_trns(trns.to_vec());
            }
            let mut writer = encoder.write_header().unwrap();
            writer.write_image_data(data).unwrap();
        }
        out
    }

    fn read(bytes: Vec<u8>) -> Sprite {
        read_png(Cursor::new(bytes)).unwrap()
    }

    const RED: Color = Color::from_rgb(255, 0, 0);

    #[test]
    fn rgba_with_alpha_threshold() {
        let data = [255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 127];
        let sprite = read(encode(
            3,
            1,
            png::ColorType::Rgba,
            png::BitDepth::Eight,
            None,
            None,
            &data,
        ));
        assert_eq!((sprite.width(), sprite.height()), (3, 1));
        assert_eq!(sprite.get(0, 0), Some(RED));
        assert_eq!(sprite.get(1, 0), Some(Color::from_rgb(0, 255, 0)));
        assert_eq!(sprite.get(2, 0), None);
    }

    #[test]
    fn rgb_is_fully_drawn() {
        let data = [255, 0, 0, 1, 2, 3];
        let sprite = read(encode(
            1,
            2,
            png::ColorType::Rgb,
            png::BitDepth::Eight,
            None,
            None,
            &data,
        ));
        assert_eq!(sprite.get(0, 0), Some(RED));
        assert_eq!(sprite.get(0, 1), Some(Color::from_rgb(1, 2, 3)));
    }

    #[test]
    fn grayscale_and_grayscale_alpha() {
        let gray = read(encode(
            2,
            1,
            png::ColorType::Grayscale,
            png::BitDepth::Eight,
            None,
            None,
            &[0x40, 0xff],
        ));
        assert_eq!(gray.get(0, 0), Some(Color::from_u32(0x404040)));
        assert_eq!(gray.get(1, 0), Some(Color::from_u32(0xffffff)));
        let data = [0x80, 255, 0x80, 0];
        let ga = read(encode(
            2,
            1,
            png::ColorType::GrayscaleAlpha,
            png::BitDepth::Eight,
            None,
            None,
            &data,
        ));
        assert_eq!(ga.get(0, 0), Some(Color::from_u32(0x808080)));
        assert_eq!(ga.get(1, 0), None);
    }

    #[test]
    fn indexed_with_transparency() {
        // Palette: 0 red, 1 blue; tRNS makes entry 1 transparent.
        let palette = [255, 0, 0, 0, 0, 255];
        let sprite = read(encode(
            2,
            1,
            png::ColorType::Indexed,
            png::BitDepth::Eight,
            Some(&palette),
            Some(&[255, 0]),
            &[0, 1],
        ));
        assert_eq!(sprite.get(0, 0), Some(RED));
        assert_eq!(sprite.get(1, 0), None);
    }

    #[test]
    fn sixteen_bit_is_reduced_to_eight() {
        let data = [0xff, 0xff, 0x00, 0x00, 0x12, 0x34];
        let sprite = read(encode(
            1,
            1,
            png::ColorType::Rgb,
            png::BitDepth::Sixteen,
            None,
            None,
            &data,
        ));
        assert_eq!(sprite.get(0, 0), Some(Color::from_rgb(0xff, 0x00, 0x12)));
    }

    #[test]
    fn not_a_png_is_an_error() {
        assert!(matches!(
            read_png(Cursor::new(b"GIF89a".to_vec())),
            Err(LoadError::Decode(_))
        ));
    }

    #[test]
    fn missing_file_is_an_error() {
        assert!(matches!(
            load_png(Path::new("/nonexistent/sprite.png")),
            Err(LoadError::Open(_))
        ));
    }
}
