//! The tracer (plan 0003, part 1): each sailor that logs in gets the display,
//! one test image and one sprite showing it, which then moves back and forth
//! across the display.
//!
//! The orders are the tracer's protocol, [`pixelgischt::orders`].

use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::Image;
use pixelgischt::orders::{self, HELLO, Order};

/// How often the test sprite moves.
pub const TICK: Duration = Duration::from_millis(50);

/// Edge length of the test image, at most; smaller on small displays.
const SPRITE_SIZE: u32 = 64;

const IMAGE_ID: u32 = 1;
const SPRITE_ID: u32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum TracerError {
    #[error("talking to the sailor: {0}")]
    Io(#[from] io::Error),
    #[error("the sailor did not say hello")]
    NoHello,
}

/// What every sailor is told.
#[derive(Clone, Debug)]
pub struct Tracer {
    pub display: String,
    pub size: (u32, u32),
    /// Pixels per second.
    pub speed: u32,
    pub tick: Duration,
}

impl Tracer {
    /// The test image for this display.
    pub fn image(&self) -> Image {
        let edge = |side: u32| SPRITE_SIZE.min(side / 4).max(1);
        orders::test_pattern(edge(self.size.0), edge(self.size.1))
    }

    /// Where the sprite is after `elapsed`: moving right from the left edge,
    /// back at the right edge, and so on, vertically centred.
    pub fn position(&self, image: &Image, elapsed: Duration) -> (i32, i32) {
        let span = u64::from(self.size.0.saturating_sub(image.width()));
        let y = self.size.1.saturating_sub(image.height()) / 2;
        let y = i32::try_from(y).expect("display height fits i32");
        if span == 0 {
            return (0, y);
        }
        let travelled = elapsed.as_millis() * u128::from(self.speed) / 1000;
        let along = u64::try_from(travelled % u128::from(2 * span)).expect("below 2 × span");
        let x = if along <= span {
            along
        } else {
            2 * span - along
        };
        (i32::try_from(x).expect("display width fits i32"), y)
    }

    /// Serves one sailor until `stop` is set or the sailor goes.
    pub fn command(&self, stream: TcpStream, stop: &AtomicBool) -> Result<(), TracerError> {
        let mut reader = BufReader::new(stream.try_clone()?);
        let mut line = String::new();
        reader.read_line(&mut line)?;
        if line.trim_end() != HELLO {
            return Err(TracerError::NoHello);
        }
        let mut out = io::BufWriter::new(stream);
        let image = self.image();
        send(
            &mut out,
            &Order::Display {
                address: self.display.clone(),
                width: self.size.0,
                height: self.size.1,
            },
        )?;
        send(
            &mut out,
            &Order::Image {
                id: IMAGE_ID,
                image: image.clone(),
            },
        )?;
        let start = Instant::now();
        let mut at = None;
        while !stop.load(Ordering::Relaxed) {
            let next = self.position(&image, start.elapsed());
            if at != Some(next) {
                at = Some(next);
                send(
                    &mut out,
                    &Order::Place {
                        sprite: SPRITE_ID,
                        image: IMAGE_ID,
                        x: next.0,
                        y: next.1,
                    },
                )?;
                send(&mut out, &Order::Publish)?;
                out.flush()?;
            }
            thread::sleep(self.tick);
        }
        Ok(())
    }
}

fn send(out: &mut impl Write, order: &Order) -> io::Result<()> {
    out.write_all(order.to_line().as_bytes())?;
    out.write_all(b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tracer(width: u32, height: u32, speed: u32) -> Tracer {
        Tracer {
            display: "wall:1337".into(),
            size: (width, height),
            speed,
            tick: Duration::from_millis(1),
        }
    }

    #[test]
    fn the_image_fits_the_display() {
        assert_eq!(tracer(1920, 1080, 0).image().width(), 64);
        let small = tracer(64, 48, 0).image();
        assert_eq!((small.width(), small.height()), (16, 12));
        assert_eq!(tracer(2, 2, 0).image().width(), 1);
    }

    #[test]
    fn moves_back_and_forth() {
        let t = tracer(110, 50, 100);
        let image = t.image(); // 27 × 12: span 83, y 19
        let at = |ms| t.position(&image, Duration::from_millis(ms)).0;
        assert_eq!(t.position(&image, Duration::ZERO), (0, 19));
        assert_eq!(at(500), 50);
        assert_eq!(at(830), 83);
        assert_eq!(at(1000), 66);
        assert_eq!(at(1660), 0);
        assert_eq!(at(1700), 4);
    }

    #[test]
    fn stands_still_without_speed_or_room() {
        let t = tracer(100, 50, 0);
        assert_eq!(t.position(&t.image(), Duration::from_secs(5)).0, 0);
        let t = tracer(1, 1, 100);
        assert_eq!(t.position(&t.image(), Duration::from_secs(5)), (0, 0));
    }
}
