//! The in-memory canvas that Pixelflut clients and noise writers draw on.

use std::sync::atomic::{AtomicU32, Ordering};

/// Largest accepted width and height, in pixels.
///
/// Bounds memory use: a canvas of `MAX_SIDE` x `MAX_SIDE` takes 256 MiB.
pub const MAX_SIDE: u32 = 8192;

/// A colour as `0x00RRGGBB`, the pixel format of the window buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(u32);

impl Color {
    pub const BLACK: Color = Color(0);

    pub const fn from_rgb(r: u8, g: u8, b: u8) -> Color {
        Color(((r as u32) << 16) | ((g as u32) << 8) | b as u32)
    }

    /// A colour from `0x00RRGGBB`; the top byte is ignored.
    pub const fn from_u32(rgb: u32) -> Color {
        Color(rgb & 0x00FF_FFFF)
    }

    pub const fn to_rgb(self) -> (u8, u8, u8) {
        ((self.0 >> 16) as u8, (self.0 >> 8) as u8, self.0 as u8)
    }

    /// The colour as `0x00RRGGBB`.
    pub const fn to_u32(self) -> u32 {
        self.0
    }
}

/// Why a canvas size was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SizeError {
    #[error("width and height must be at least 1")]
    Zero,
    #[error("width and height must be at most {}", MAX_SIDE)]
    TooLarge,
}

/// A fixed-size canvas, starting black.
///
/// Every method takes `&self`: many threads (one per client connection, plus
/// the noise writers) draw on one canvas at the same time without locking.
/// Each pixel is updated atomically on its own; there is no ordering between
/// pixels, as on a real Pixelflut display.
pub struct Canvas {
    width: u32,
    height: u32,
    pixels: Box<[AtomicU32]>,
}

impl Canvas {
    pub fn new(width: u32, height: u32) -> Result<Canvas, SizeError> {
        if width == 0 || height == 0 {
            return Err(SizeError::Zero);
        }
        if width > MAX_SIDE || height > MAX_SIDE {
            return Err(SizeError::TooLarge);
        }
        let len = width as usize * height as usize;
        let pixels = (0..len).map(|_| AtomicU32::new(Color::BLACK.0)).collect();
        Ok(Canvas {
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

    /// Sets a pixel. Returns `false`, changing nothing, when the coordinates
    /// lie outside the canvas.
    pub fn set(&self, x: u32, y: u32, color: Color) -> bool {
        match self.index(x, y) {
            Some(i) => {
                self.pixels[i].store(color.0, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// The colour of a pixel, or `None` outside the canvas.
    pub fn get(&self, x: u32, y: u32) -> Option<Color> {
        self.index(x, y)
            .map(|i| Color(self.pixels[i].load(Ordering::Relaxed)))
    }

    /// Copies all pixels, row by row, as `0x00RRGGBB` into `buf`, replacing
    /// its contents. Reusing `buf` avoids an allocation per frame.
    pub fn snapshot_into(&self, buf: &mut Vec<u32>) {
        buf.clear();
        buf.extend(self.pixels.iter().map(|p| p.load(Ordering::Relaxed)));
    }

    fn index(&self, x: u32, y: u32) -> Option<usize> {
        (x < self.width && y < self.height).then(|| y as usize * self.width as usize + x as usize)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    #[test]
    fn color_round_trips_rgb() {
        let c = Color::from_rgb(0x12, 0x34, 0x56);
        assert_eq!(c.to_u32(), 0x0012_3456);
        assert_eq!(c.to_rgb(), (0x12, 0x34, 0x56));
    }

    #[test]
    fn color_from_u32_ignores_the_top_byte() {
        assert_eq!(Color::from_u32(0xAB12_3456).to_u32(), 0x0012_3456);
    }

    #[test]
    fn new_canvas_has_its_size_and_is_black() {
        let canvas = Canvas::new(3, 2).unwrap();
        assert_eq!((canvas.width(), canvas.height()), (3, 2));
        for y in 0..2 {
            for x in 0..3 {
                assert_eq!(canvas.get(x, y), Some(Color::BLACK));
            }
        }
    }

    #[test]
    fn zero_width_or_height_is_refused() {
        assert_eq!(Canvas::new(0, 5).err(), Some(SizeError::Zero));
        assert_eq!(Canvas::new(5, 0).err(), Some(SizeError::Zero));
    }

    #[test]
    fn size_errors_explain_the_limits() {
        assert_eq!(
            SizeError::Zero.to_string(),
            "width and height must be at least 1"
        );
        assert_eq!(
            SizeError::TooLarge.to_string(),
            "width and height must be at most 8192"
        );
    }

    #[test]
    fn sides_up_to_max_are_accepted_and_beyond_are_refused() {
        assert!(Canvas::new(MAX_SIDE, 1).is_ok());
        assert!(Canvas::new(1, MAX_SIDE).is_ok());
        assert_eq!(
            Canvas::new(MAX_SIDE + 1, 1).err(),
            Some(SizeError::TooLarge)
        );
        assert_eq!(
            Canvas::new(1, MAX_SIDE + 1).err(),
            Some(SizeError::TooLarge)
        );
    }

    #[test]
    fn set_pixel_is_read_back_and_touches_no_other_pixel() {
        let canvas = Canvas::new(3, 2).unwrap();
        let red = Color::from_rgb(255, 0, 0);
        assert!(canvas.set(2, 1, red));
        assert_eq!(canvas.get(2, 1), Some(red));
        let mut buf = Vec::new();
        canvas.snapshot_into(&mut buf);
        assert_eq!(buf, vec![0, 0, 0, 0, 0, red.to_u32()]);
    }

    #[test]
    fn corners_are_inside() {
        let canvas = Canvas::new(4, 3).unwrap();
        let c = Color::from_rgb(1, 2, 3);
        for (x, y) in [(0, 0), (3, 0), (0, 2), (3, 2)] {
            assert!(canvas.set(x, y, c), "({x}, {y})");
            assert_eq!(canvas.get(x, y), Some(c));
        }
    }

    #[test]
    fn outside_coordinates_change_nothing() {
        let canvas = Canvas::new(4, 3).unwrap();
        let c = Color::from_rgb(9, 9, 9);
        for (x, y) in [(4, 0), (0, 3), (4, 3), (u32::MAX, 0), (0, u32::MAX)] {
            assert!(!canvas.set(x, y, c), "({x}, {y})");
            assert_eq!(canvas.get(x, y), None);
        }
        let mut buf = Vec::new();
        canvas.snapshot_into(&mut buf);
        assert!(buf.iter().all(|&p| p == 0));
    }

    #[test]
    fn snapshot_is_row_major() {
        let canvas = Canvas::new(2, 2).unwrap();
        canvas.set(1, 0, Color::from_rgb(0, 0, 1));
        canvas.set(0, 1, Color::from_rgb(0, 0, 2));
        let mut buf = Vec::new();
        canvas.snapshot_into(&mut buf);
        assert_eq!(buf, vec![0, 1, 2, 0]);
    }

    #[test]
    fn snapshot_replaces_previous_buffer_contents() {
        let canvas = Canvas::new(2, 1).unwrap();
        let mut buf = vec![7; 10];
        canvas.snapshot_into(&mut buf);
        assert_eq!(buf, vec![0, 0]);
    }

    #[test]
    fn many_threads_draw_at_once() {
        const THREADS: u32 = 8;
        const SIDE: u32 = 64;
        let canvas = Arc::new(Canvas::new(SIDE, SIDE).unwrap());
        let handles: Vec<_> = (0..THREADS)
            .map(|t| {
                let canvas = Arc::clone(&canvas);
                thread::spawn(move || {
                    // Each thread owns every THREADS-th row.
                    for y in (t..SIDE).step_by(THREADS as usize) {
                        for x in 0..SIDE {
                            canvas.set(x, y, Color::from_rgb(t as u8 + 1, 0, 0));
                        }
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        for y in 0..SIDE {
            let want = Color::from_rgb((y % THREADS) as u8 + 1, 0, 0);
            for x in 0..SIDE {
                assert_eq!(canvas.get(x, y), Some(want), "({x}, {y})");
            }
        }
    }
}
