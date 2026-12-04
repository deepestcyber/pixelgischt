//! The native window that shows the canvas live, for humans.

use minifb::{Key, Scale, ScaleMode, Window, WindowOptions};

use crate::canvas::Canvas;

/// Frames per second the window redraws at.
pub const FPS: usize = 60;

/// Opens a window showing the canvas and redraws it until the window is
/// closed or Escape is pressed.
pub fn run(canvas: &Canvas, title: &str) -> Result<(), minifb::Error> {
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
    while window.is_open() && !window.is_key_down(Key::Escape) {
        canvas.snapshot_into(&mut frame);
        window.update_with_buffer(&frame, width, height)?;
    }
    Ok(())
}
