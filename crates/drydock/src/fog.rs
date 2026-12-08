//! Simulated contention: fog writers that overwrite random pixels on the
//! canvas, as the other clients of a real Pixelflut display would.
//!
//! Each fog area has a density: how often, on average, every pixel in it is
//! overwritten per second. Areas may overlap; their densities add up.
//!
//! A pixel takes the colour of a calm two-dimensional gradient over the
//! whole canvas, red across and green down, through which slow waves roll:
//! what the fog leaves looks like a picture, not like noise, and does not
//! tire the eyes.

use std::fmt;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rand::rngs::Xoshiro256PlusPlus;
use rand::{RngExt, SeedableRng};

use crate::canvas::{Canvas, Color};

/// How often a fog writer wakes up to draw what is due.
const TICK: Duration = Duration::from_millis(5);

/// Most work a writer catches up on after falling behind, so a writer that
/// cannot keep up does not pile up an ever-growing backlog.
const MAX_BACKLOG: Duration = Duration::from_millis(100);

/// Where a fog area lies, as given on the command line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Region {
    Whole,
    Rect {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
    },
}

/// A fog area as given on the command line: `DENSITY` for the whole canvas,
/// or `X,Y,WIDTH,HEIGHT,DENSITY`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogSpec {
    pub region: Region,
    pub density: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum SpecError {
    #[error("expected DENSITY or X,Y,WIDTH,HEIGHT,DENSITY")]
    Shape,
    #[error("X, Y, WIDTH and HEIGHT must be whole numbers")]
    Number,
    #[error("DENSITY must be a number greater than 0")]
    Density,
    #[error("WIDTH and HEIGHT must be at least 1")]
    Empty,
}

impl FromStr for FogSpec {
    type Err = SpecError;

    fn from_str(value: &str) -> Result<FogSpec, SpecError> {
        let fields: Vec<&str> = value.split(',').map(str::trim).collect();
        let (region, density) = match fields.as_slice() {
            [density] => (Region::Whole, *density),
            [x, y, width, height, density] => {
                let number = |s: &str| s.parse::<u32>().map_err(|_| SpecError::Number);
                let region = Region::Rect {
                    x: number(x)?,
                    y: number(y)?,
                    width: number(width)?,
                    height: number(height)?,
                };
                (region, *density)
            }
            _ => return Err(SpecError::Shape),
        };
        if let Region::Rect { width, height, .. } = region
            && (width == 0 || height == 0)
        {
            return Err(SpecError::Empty);
        }
        let density: f64 = density.parse().map_err(|_| SpecError::Density)?;
        if !(density.is_finite() && density > 0.0) {
            return Err(SpecError::Density);
        }
        Ok(FogSpec { region, density })
    }
}

impl fmt::Display for FogSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.region {
            Region::Whole => write!(f, "{}", self.density),
            Region::Rect {
                x,
                y,
                width,
                height,
            } => write!(f, "{x},{y},{width},{height},{}", self.density),
        }
    }
}

/// A fog area placed on a canvas of known size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogArea {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
    pub density: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("fog area reaches beyond the {width}x{height} canvas")]
pub struct OutsideCanvas {
    pub width: u32,
    pub height: u32,
}

impl FogSpec {
    /// Places the area on a canvas; it must lie fully inside.
    pub fn resolve(&self, canvas_width: u32, canvas_height: u32) -> Result<FogArea, OutsideCanvas> {
        let (x, y, width, height) = match self.region {
            Region::Whole => (0, 0, canvas_width, canvas_height),
            Region::Rect {
                x,
                y,
                width,
                height,
            } => (x, y, width, height),
        };
        let fits =
            |start: u32, len: u32, max: u32| start.checked_add(len).is_some_and(|end| end <= max);
        if !(fits(x, width, canvas_width) && fits(y, height, canvas_height)) {
            return Err(OutsideCanvas {
                width: canvas_width,
                height: canvas_height,
            });
        }
        Ok(FogArea {
            x,
            y,
            width,
            height,
            density: self.density,
        })
    }
}

impl FogArea {
    /// Pixels per second this area draws.
    pub fn rate(&self) -> f64 {
        self.density * f64::from(self.width) * f64::from(self.height)
    }
}

/// How bright the gradient is at most: the game's sprites stay the
/// brightest on the canvas.
const BRIGHTNESS: f64 = 0.6;

/// The fog's colour at `x`, `y` on a canvas of `width` x `height`, `t`
/// seconds after it started: red grows across, green down, blue against
/// both; two waves, a few seconds long, roll across them.
pub fn shade(x: u32, y: u32, width: u32, height: u32, t: f64) -> Color {
    use std::f64::consts::TAU;
    let u = f64::from(x) / f64::from(width.max(1));
    let v = f64::from(y) / f64::from(height.max(1));
    let wave = 0.10 * (TAU * (1.5 * u + 1.0 * v) - 0.7 * t).sin()
        + 0.06 * (TAU * (2.0 * v - 0.8 * u) + 0.45 * t).sin();
    let channel = |c: f64| ((c + wave).clamp(0.0, 1.0) * BRIGHTNESS * 255.0).round() as u8;
    Color::from_rgb(channel(u), channel(v), channel(1.0 - (u + v) / 2.0))
}

/// Draws random pixels into one area, in the colour of the gradient there.
///
/// The sequence of pixels is fixed by the seed. When they land is not, and
/// with it their colour: that depends on timing, as do the clients drawing
/// in between.
pub struct FogWriter {
    area: FogArea,
    rng: Xoshiro256PlusPlus,
}

impl FogWriter {
    pub fn new(area: FogArea, seed: u64) -> FogWriter {
        FogWriter {
            area,
            rng: Xoshiro256PlusPlus::seed_from_u64(seed),
        }
    }

    /// Draws `count` pixels, `t` seconds after the fog started.
    pub fn draw(&mut self, canvas: &Canvas, count: u64, t: f64) {
        let area = self.area;
        let (width, height) = (canvas.width(), canvas.height());
        for _ in 0..count {
            let x = area.x + self.rng.random_range(0..area.width);
            let y = area.y + self.rng.random_range(0..area.height);
            canvas.set(x, y, shade(x, y, width, height, t));
        }
    }

    /// Draws at the area's rate forever, keeping the running total of drawn
    /// pixels in `drawn`.
    pub fn run(mut self, canvas: &Canvas, drawn: &AtomicU64) {
        let mut pacer = Pacer::new(self.area.rate());
        let start = Instant::now();
        let mut last = start;
        let mut total = 0;
        loop {
            thread::sleep(TICK);
            let now = Instant::now();
            let due = pacer.due(now - last);
            last = now;
            self.draw(canvas, due, (now - start).as_secs_f64());
            total += due;
            drawn.store(total, Ordering::Relaxed);
        }
    }
}

/// Turns elapsed time into a whole number of pixels due at a given rate.
///
/// Works from the running totals rather than adding up fractions per call,
/// so rounding errors do not accumulate.
#[derive(Debug)]
pub struct Pacer {
    rate: f64,
    elapsed: Duration,
    emitted: u64,
}

impl Pacer {
    pub fn new(rate: f64) -> Pacer {
        Pacer {
            rate,
            elapsed: Duration::ZERO,
            emitted: 0,
        }
    }

    /// Pixels due for `elapsed`, counting at most [`MAX_BACKLOG`] of it.
    pub fn due(&mut self, elapsed: Duration) -> u64 {
        self.elapsed += elapsed.min(MAX_BACKLOG);
        // Finite and non-negative; `as` saturates in the impossible case.
        let target = (self.rate * self.elapsed.as_secs_f64()).floor() as u64;
        let due = target.saturating_sub(self.emitted);
        self.emitted = self.emitted.max(target);
        due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(s: &str) -> Result<FogSpec, SpecError> {
        s.parse()
    }

    #[test]
    fn parses_whole_canvas_and_rectangle() {
        assert_eq!(
            spec("0.5"),
            Ok(FogSpec {
                region: Region::Whole,
                density: 0.5
            })
        );
        assert_eq!(
            spec("10, 20, 300, 400, 12"),
            Ok(FogSpec {
                region: Region::Rect {
                    x: 10,
                    y: 20,
                    width: 300,
                    height: 400
                },
                density: 12.0
            })
        );
    }

    #[test]
    fn display_round_trips() {
        for s in ["0.5", "10,20,300,400,12"] {
            assert_eq!(spec(s).unwrap().to_string(), s);
        }
    }

    #[test]
    fn bad_specs() {
        assert_eq!(spec(""), Err(SpecError::Density));
        assert_eq!(spec("1,2,3"), Err(SpecError::Shape));
        assert_eq!(spec("1,2,3,4,5,6"), Err(SpecError::Shape));
        assert_eq!(spec("-1,2,3,4,5"), Err(SpecError::Number));
        assert_eq!(spec("a,2,3,4,5"), Err(SpecError::Number));
        assert_eq!(spec("1,2,0,4,5"), Err(SpecError::Empty));
        assert_eq!(spec("1,2,3,0,5"), Err(SpecError::Empty));
        for density in ["0", "-1", "abc", "inf", "NaN"] {
            assert_eq!(spec(density), Err(SpecError::Density), "{density}");
        }
    }

    #[test]
    fn resolve_whole_covers_the_canvas() {
        let area = spec("2").unwrap().resolve(640, 480).unwrap();
        assert_eq!((area.x, area.y, area.width, area.height), (0, 0, 640, 480));
        assert_eq!(area.rate(), 2.0 * 640.0 * 480.0);
    }

    #[test]
    fn resolve_accepts_a_rectangle_touching_the_edges() {
        let area = spec("600,400,40,80,1").unwrap().resolve(640, 480).unwrap();
        assert_eq!(
            (area.x, area.y, area.width, area.height),
            (600, 400, 40, 80)
        );
    }

    #[test]
    fn resolve_refuses_a_rectangle_beyond_the_canvas() {
        for s in [
            "600,0,41,1,1",
            "0,400,1,81,1",
            "640,0,1,1,1",
            "4294967295,0,2,1,1",
        ] {
            assert_eq!(
                spec(s).unwrap().resolve(640, 480),
                Err(OutsideCanvas {
                    width: 640,
                    height: 480
                }),
                "{s}"
            );
        }
    }

    fn pixels(canvas: &Canvas) -> Vec<u32> {
        let mut buf = Vec::new();
        canvas.snapshot_into(&mut buf);
        buf
    }

    #[test]
    fn draws_only_inside_its_area() {
        let canvas = Canvas::new(10, 10).unwrap();
        let area = spec("2,3,4,5,1").unwrap().resolve(10, 10).unwrap();
        FogWriter::new(area, 7).draw(&canvas, 10_000, 0.0);
        for y in 0..10 {
            for x in 0..10 {
                let inside = (2..6).contains(&x) && (3..8).contains(&y);
                let black = canvas.get(x, y) == Some(Color::BLACK);
                // 10 000 draws on 20 pixels leave none black, in practice.
                assert_eq!(black, !inside, "({x}, {y})");
            }
        }
    }

    #[test]
    fn same_seed_draws_the_same_pixels() {
        let area = spec("1").unwrap().resolve(32, 32).unwrap();
        let a = Canvas::new(32, 32).unwrap();
        let b = Canvas::new(32, 32).unwrap();
        FogWriter::new(area, 42).draw(&a, 500, 0.0);
        FogWriter::new(area, 42).draw(&b, 500, 0.0);
        assert_eq!(pixels(&a), pixels(&b));
    }

    #[test]
    fn different_seeds_draw_different_pixels() {
        let area = spec("1").unwrap().resolve(32, 32).unwrap();
        let a = Canvas::new(32, 32).unwrap();
        let b = Canvas::new(32, 32).unwrap();
        FogWriter::new(area, 1).draw(&a, 500, 0.0);
        FogWriter::new(area, 2).draw(&b, 500, 0.0);
        assert_ne!(pixels(&a), pixels(&b));
    }

    #[test]
    fn pixels_take_the_gradient_there() {
        let canvas = Canvas::new(32, 32).unwrap();
        let area = spec("1").unwrap().resolve(32, 32).unwrap();
        FogWriter::new(area, 3).draw(&canvas, 5_000, 2.5);
        for y in 0..32 {
            for x in 0..32 {
                let color = canvas.get(x, y).unwrap();
                assert!(
                    color == Color::BLACK || color == shade(x, y, 32, 32, 2.5),
                    "({x}, {y})"
                );
            }
        }
    }

    #[test]
    fn the_gradient_is_calm_dim_and_rolls_slowly() {
        let (w, h) = (400, 300);
        // Red across, green down.
        let (r0, g0, _) = shade(20, 20, w, h, 0.0).to_rgb();
        let (r1, _, _) = shade(380, 20, w, h, 0.0).to_rgb();
        let (_, g1, _) = shade(20, 280, w, h, 0.0).to_rgb();
        assert!(r1 > r0 + 60 && g1 > g0 + 60, "{r0} {r1} {g0} {g1}");
        // Neighbours differ little: a gradient, not noise.
        for (x, y) in [(0, 0), (100, 50), (250, 299), (399, 150)] {
            let a = shade(x, y, w, h, 1.0).to_rgb();
            let b = shade((x + 1).min(w - 1), (y + 1).min(h - 1), w, h, 1.0).to_rgb();
            for (p, q) in [(a.0, b.0), (a.1, b.1), (a.2, b.2)] {
                assert!(p.abs_diff(q) <= 3, "{a:?} {b:?}");
            }
        }
        // Never brighter than BRIGHTNESS, and nowhere black: where red and
        // green are low, blue is high.
        let most = (BRIGHTNESS * 255.0).round() as u8;
        for t in [0.0, 1.0, 7.3] {
            for (x, y) in [(0, 0), (399, 299), (200, 150), (0, 299)] {
                let (r, g, b) = shade(x, y, w, h, t).to_rgb();
                assert!(r <= most && g <= most && b <= most);
                assert!(r.max(g).max(b) >= 40, "{r} {g} {b}");
            }
        }
        // It changes over time, slowly: a tenth of a second moves a pixel
        // by a few steps at most, a few seconds by more.
        let (x, y) = (200, 150);
        let a = shade(x, y, w, h, 3.0).to_rgb();
        let b = shade(x, y, w, h, 3.1).to_rgb();
        let c = shade(x, y, w, h, 6.0).to_rgb();
        assert!(a.0.abs_diff(b.0) <= 5, "{a:?} {b:?}");
        assert_ne!(a, c);
    }

    #[test]
    fn pacer_gives_rate_times_elapsed() {
        let mut pacer = Pacer::new(1000.0);
        assert_eq!(pacer.due(Duration::from_millis(10)), 10);
        assert_eq!(pacer.due(Duration::from_millis(50)), 50);
    }

    #[test]
    fn pacer_carries_fractions() {
        let mut pacer = Pacer::new(1.0);
        let total: u64 = (0..30).map(|_| pacer.due(Duration::from_millis(100))).sum();
        assert_eq!(total, 3);
    }

    #[test]
    fn pacer_caps_the_backlog() {
        let mut pacer = Pacer::new(1000.0);
        assert_eq!(pacer.due(Duration::from_secs(60)), 100);
    }
}
