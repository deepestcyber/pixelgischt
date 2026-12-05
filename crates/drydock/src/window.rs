//! The native window that shows the canvas live, for humans.

use std::time::{Duration, Instant};

use minifb::{Key, Scale, ScaleMode, Window, WindowOptions};

use crate::canvas::Canvas;
use crate::stats::Stats;

/// How often the statistics in the title are refreshed.
const TITLE_REFRESH: Duration = Duration::from_secs(1);

/// Frames per second the window redraws at.
pub const FPS: usize = 60;

/// Opens a window showing the canvas and redraws it until the window is
/// closed or Escape is pressed. The title shows `title` and the latest
/// statistics.
pub fn run(canvas: &Canvas, title: &str, stats: &Stats) -> Result<(), minifb::Error> {
    let width = canvas.width() as usize;
    let height = canvas.height() as usize;
    let mut window = Window::new(
        title,
        width,
        height,
        WindowOptions {
            resize: true,
            scale: Scale::FitScreen,
            scale_mode: ScaleMode::AspectRatioStretch,
            ..WindowOptions::default()
        },
    )?;
    window.set_target_fps(FPS);
    let mut frame = Vec::with_capacity(width * height);
    let mut title_refreshed = Instant::now();
    while window.is_open() && !window.is_key_down(Key::Escape) {
        if title_refreshed.elapsed() >= TITLE_REFRESH {
            window.set_title(&format!("{title} - {}", stats.latest().summary()));
            title_refreshed = Instant::now();
        }
        canvas.snapshot_into(&mut frame);
        window.update_with_buffer(&frame, width, height)?;
    }
    Ok(())
}
