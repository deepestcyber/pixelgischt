//! Screenshots of the canvas as PNG files, so agents can see it.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::canvas::Canvas;

/// File name of the screenshot that interval mode keeps overwriting.
pub const LATEST: &str = "latest.png";

#[derive(Debug, thiserror::Error)]
pub enum ScreenshotError {
    #[error("writing the file: {0}")]
    Io(#[from] io::Error),
    #[error("encoding the PNG: {0}")]
    Encode(#[from] png::EncodingError),
}

/// Writes screenshots of a canvas into one directory.
///
/// Every file appears complete or not at all: it is written under a
/// temporary name and then renamed, so a reader never sees half a PNG.
#[derive(Debug)]
pub struct Screenshots {
    dir: PathBuf,
    sequence: AtomicU64,
}

impl Screenshots {
    /// Creates the directory if needed. Paths handed out are absolute.
    pub fn new(dir: &Path) -> io::Result<Screenshots> {
        fs::create_dir_all(dir)?;
        Ok(Screenshots {
            dir: fs::canonicalize(dir)?,
            sequence: AtomicU64::new(0),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Writes a screenshot under a new, unique name and returns its path.
    pub fn take(&self, canvas: &Canvas) -> Result<PathBuf, ScreenshotError> {
        let millis = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_millis());
        let sequence = self.sequence.fetch_add(1, Ordering::Relaxed);
        self.write(canvas, &format!("screenshot-{millis}-{sequence}.png"))
    }

    /// Writes a screenshot as [`LATEST`], replacing the previous one, and
    /// returns its path.
    pub fn take_latest(&self, canvas: &Canvas) -> Result<PathBuf, ScreenshotError> {
        self.write(canvas, LATEST)
    }

    fn write(&self, canvas: &Canvas, name: &str) -> Result<PathBuf, ScreenshotError> {
        let path = self.dir.join(name);
        let temporary = self.dir.join(format!(".{name}.tmp"));
        let mut pixels = Vec::new();
        canvas.snapshot_into(&mut pixels);
        let result = File::create(&temporary)
            .map_err(ScreenshotError::from)
            .and_then(|file| {
                let mut out = BufWriter::new(file);
                encode(canvas.width(), canvas.height(), &pixels, &mut out)?;
                out.flush()?;
                Ok(())
            })
            .and_then(|()| Ok(fs::rename(&temporary, &path)?));
        if result.is_err() {
            // Best effort: the error that matters is the one returned.
            let _ = fs::remove_file(&temporary);
        }
        result.map(|()| path)
    }
}

/// Encodes `0x00RRGGBB` pixels, row by row, as an 8-bit RGB PNG.
pub fn encode(
    width: u32,
    height: u32,
    pixels: &[u32],
    out: impl Write,
) -> Result<(), png::EncodingError> {
    let mut encoder = png::Encoder::new(out, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    let rgb: Vec<u8> = pixels
        .iter()
        .flat_map(|p| {
            let [_, r, g, b] = p.to_be_bytes();
            [r, g, b]
        })
        .collect();
    writer.write_image_data(&rgb)?;
    writer.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::Color;
    use std::io::Cursor;

    /// Decodes a PNG into its size and `0x00RRGGBB` pixels.
    fn decode(bytes: &[u8]) -> (u32, u32, Vec<u32>) {
        let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgb);
        assert_eq!(info.bit_depth, png::BitDepth::Eight);
        let pixels = buf[..info.buffer_size()]
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&[r, g, b]| u32::from_be_bytes([0, r, g, b]))
            .collect();
        (info.width, info.height, pixels)
    }

    fn temp_dir(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("drydock-test-{}-{test}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn sample_canvas() -> Canvas {
        let canvas = Canvas::new(3, 2).unwrap();
        canvas.set(0, 0, Color::from_u32(0xff0000));
        canvas.set(1, 0, Color::from_u32(0x00ff00));
        canvas.set(2, 1, Color::from_u32(0x0000ff));
        canvas
    }

    const SAMPLE: [u32; 6] = [0xff0000, 0x00ff00, 0, 0, 0, 0x0000ff];

    #[test]
    fn encode_round_trips_pixels() {
        let pixels = [0x123456, 0xabcdef, 0x000000, 0xffffff];
        let mut bytes = Vec::new();
        encode(2, 2, &pixels, &mut bytes).unwrap();
        assert_eq!(decode(&bytes), (2, 2, pixels.to_vec()));
    }

    #[test]
    fn take_writes_the_canvas_under_unique_absolute_paths() {
        let dir = temp_dir("take");
        let shots = Screenshots::new(&dir).unwrap();
        let canvas = sample_canvas();
        let first = shots.take(&canvas).unwrap();
        let second = shots.take(&canvas).unwrap();
        assert_ne!(first, second);
        assert!(first.is_absolute());
        assert_eq!(first.extension().unwrap(), "png");
        assert_eq!(decode(&fs::read(&first).unwrap()), (3, 2, SAMPLE.to_vec()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn take_latest_replaces_the_previous_file() {
        let dir = temp_dir("latest");
        let shots = Screenshots::new(&dir).unwrap();
        let canvas = sample_canvas();
        let path = shots.take_latest(&canvas).unwrap();
        assert_eq!(path.file_name().unwrap(), LATEST);
        canvas.set(2, 0, Color::from_u32(0x808080));
        assert_eq!(shots.take_latest(&canvas).unwrap(), path);
        let (_, _, pixels) = decode(&fs::read(&path).unwrap());
        assert_eq!(pixels[2], 0x808080);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn leaves_no_temporary_files() {
        let dir = temp_dir("tmp");
        let shots = Screenshots::new(&dir).unwrap();
        let canvas = sample_canvas();
        shots.take(&canvas).unwrap();
        shots.take_latest(&canvas).unwrap();
        let names: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.iter().all(|n| !n.starts_with('.')), "{names:?}");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn creates_a_missing_directory() {
        let dir = temp_dir("nested").join("a").join("b");
        let shots = Screenshots::new(&dir).unwrap();
        assert!(shots.dir().is_dir());
        fs::remove_dir_all(dir.parent().unwrap().parent().unwrap()).unwrap();
    }

    #[test]
    fn a_failed_write_is_an_error() {
        let dir = temp_dir("gone");
        let shots = Screenshots::new(&dir).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert!(matches!(
            shots.take(&sample_canvas()),
            Err(ScreenshotError::Io(_))
        ));
    }
}
