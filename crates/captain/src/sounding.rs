//! The captain's soundings of the display (ADR 36): the crew draws a
//! rectangle of one colour, growing step by step, and the captain reads a
//! sample of it back on a connection of its own; from the shares that
//! were ours it finds the reach, the most pixels the crew keeps at the
//! threshold. Only while nothing is played; games stay blind.
//!
//! The rectangle is made of sprites of a tile each, so that even one the
//! size of the display goes to the sailors as one small image; it keeps
//! the display's proportions, in whole tiles, in the middle. Its colour
//! changes between two from step to step, so that what is left of the
//! step before does not count.

use std::fmt;
use std::io;
use std::net::TcpStream;
use std::time::Duration;

use pixelgischt::display;
use pixelgischt::protocol::Order;
use pixelgischt::sounding::{Sample, SampleError, pick, sample};

use crate::crew::Station;

/// A tile's side in pixels.
pub const TILE: u32 = 16;

/// The rectangle's two colours, `0xRRGGBB`, one step the one, the next the
/// other: plain enough to read back, odd enough that no other client is
/// likely to draw them.
pub const COLOURS: [u32; 2] = [0xe8247b, 0x24e8b0];

/// How a sounding goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rules {
    /// The share of a sprite's pixels that must be ours for people to
    /// recognise it, 0 to 1 (plan 0013 part 2: 0.35).
    pub threshold: f64,
    /// From one sounding to the next; none to take none.
    pub every: Option<Duration>,
    /// How long each step is drawn before it is read.
    pub settle: Duration,
    /// Pixels read in each step.
    pub samples: usize,
    /// How long a sample may take.
    pub timeout: Duration,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            threshold: 0.35,
            every: Some(Duration::from_secs(15 * 60)),
            settle: Duration::from_secs(2),
            samples: 400,
            timeout: pixelgischt::sounding::SAMPLE_TIMEOUT,
        }
    }
}

/// A rectangle on the display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn area(&self) -> u64 {
        u64::from(self.width) * u64::from(self.height)
    }
}

/// The rectangles of a sounding of a display of `width` × `height`, the
/// area doubling from one tile to the whole display in whole tiles,
/// each in the middle and as near the display's proportions as whole tiles
/// allow. A display smaller than a tile has itself as its one rectangle.
pub fn sizes(width: u32, height: u32) -> Vec<Rect> {
    let (most_across, most_down) = (width / TILE, height / TILE);
    if most_across == 0 || most_down == 0 {
        return vec![Rect {
            x: 0,
            y: 0,
            width,
            height,
        }];
    }
    let aspect = f64::from(width) / f64::from(height);
    let all = u64::from(most_across) * u64::from(most_down);
    let mut rects: Vec<Rect> = Vec::new();
    let mut tiles = 1u64;
    loop {
        let wanted = tiles.min(all) as f64;
        let across = ((wanted * aspect).sqrt().round() as u32).clamp(1, most_across);
        let down = ((wanted / f64::from(across)).round() as u32).clamp(1, most_down);
        let rect = Rect {
            x: (width - across * TILE) / 2,
            y: (height - down * TILE) / 2,
            width: across * TILE,
            height: down * TILE,
        };
        if rects.last().is_none_or(|last| rect.area() > last.area()) {
            rects.push(rect);
        }
        if tiles >= all {
            break;
        }
        tiles *= 2;
    }
    // The last one is the whole display in whole tiles.
    let whole = Rect {
        x: (width - most_across * TILE) / 2,
        y: (height - most_down * TILE) / 2,
        width: most_across * TILE,
        height: most_down * TILE,
    };
    if rects.last() != Some(&whole) {
        rects.retain(|r| r.area() < whole.area());
        rects.push(whole);
    }
    rects
}

/// What the crew is told for a step: whatever was drawn goes, and the
/// rectangle comes, in `colour`, as sprites of a tile from `t` on.
pub fn orders(rect: Rect, colour: u32, t: u64) -> Vec<Order> {
    let (tile_w, tile_h) = (TILE.min(rect.width), TILE.min(rect.height));
    let [_, r, g, b] = colour.to_be_bytes();
    let pixels = [r, g, b, 255].repeat((tile_w * tile_h) as usize);
    let mut orders = vec![
        Order::Clear,
        Order::Image {
            id: 1,
            width: tile_w,
            height: tile_h,
            frames: 1,
            pixels,
        },
    ];
    let mut sprite = 0;
    for row in 0..rect.height / tile_h {
        for column in 0..rect.width / tile_w {
            sprite += 1;
            orders.push(Order::Place {
                sprite,
                image: 1,
                frame: 0,
                layer: 0,
                x: (rect.x + column * tile_w) as i32,
                y: (rect.y + row * tile_h) as i32,
                vx: 0.0,
                vy: 0.0,
                t,
                dark: false,
            });
        }
    }
    orders
}

/// A step of a sounding: the rectangle and the share of it that was ours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub rect: Rect,
    pub share: f64,
}

/// The most pixels the crew keeps at the threshold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// Fewer than the smallest rectangle's.
    Less(u64),
    /// About this many, between two steps.
    About(u64),
    /// The whole display, this many: no step fell under the threshold.
    All(u64),
}

/// The reach from the steps, in the order taken: where the share first
/// falls under `threshold`, by interpolation between the step before and
/// that one; none without steps.
pub fn reach(steps: &[Step], threshold: f64) -> Option<Reach> {
    let last = steps.last()?;
    let Some(under) = steps.iter().position(|s| s.share < threshold) else {
        return Some(Reach::All(last.rect.area()));
    };
    if under == 0 {
        return Some(Reach::Less(steps[0].rect.area()));
    }
    let (a, b) = (steps[under - 1], steps[under]);
    let (from, to) = (a.rect.area() as f64, b.rect.area() as f64);
    let along = (a.share - threshold) / (a.share - b.share);
    Some(Reach::About((from + along * (to - from)).round() as u64))
}

/// A sounding taken.
#[derive(Clone, Debug, PartialEq)]
pub struct Sounding {
    /// The display's name.
    pub display: String,
    pub threshold: f64,
    pub steps: Vec<Step>,
    pub reach: Option<Reach>,
}

impl fmt::Display for Sounding {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let percent = |share: f64| (share * 100.0).round();
        write!(f, "sounding of display {}:", self.display)?;
        for step in &self.steps {
            write!(f, " {} px {}%,", step.rect.area(), percent(step.share))?;
        }
        let threshold = percent(self.threshold);
        match self.reach {
            Some(Reach::Less(n)) => write!(f, " reach under {n} px at {threshold}%"),
            Some(Reach::About(n)) => write!(f, " reach about {n} px at {threshold}%"),
            Some(Reach::All(n)) => write!(f, " reach all {n} px at {threshold}%"),
            None => write!(f, " no reach"),
        }
    }
}

/// Reads samples of a rectangle back from the display.
pub trait Lead {
    /// Of `count` pixels of `rect`, chosen from `seed`, how many have
    /// `colour`.
    fn sample(
        &mut self,
        rect: Rect,
        colour: u32,
        count: usize,
        seed: u64,
    ) -> Result<Sample, SampleError>;
}

/// Opens a lead to the crew's display.
pub type Plumb = dyn Fn(&Station) -> io::Result<Box<dyn Lead>>;

/// A lead on a connection of the captain's own to the display.
pub struct Line {
    stream: TcpStream,
    timeout: Duration,
}

impl Lead for Line {
    fn sample(
        &mut self,
        rect: Rect,
        colour: u32,
        count: usize,
        seed: u64,
    ) -> Result<Sample, SampleError> {
        let pixels = pick(rect.x, rect.y, rect.width, rect.height, count, seed);
        sample(&mut self.stream, &pixels, colour, self.timeout)
    }
}

/// Opens [`Line`]s to the display the crew draws on, each sample given
/// `timeout`.
pub fn line(timeout: Duration) -> impl Fn(&Station) -> io::Result<Box<dyn Lead>> {
    move |station| {
        let stream = display::connect(&station.display)?;
        stream.set_nodelay(true)?;
        Ok(Box::new(Line { stream, timeout }) as Box<dyn Lead>)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rectangles_double_in_the_middle_up_to_the_whole_display() {
        let rects = sizes(1920, 1080);
        assert_eq!(rects[0].area(), u64::from(TILE * TILE));
        for pair in rects.windows(2) {
            let ratio = pair[1].area() as f64 / pair[0].area() as f64;
            assert!(ratio > 1.0 && ratio < 3.0, "{pair:?}");
        }
        for r in &rects {
            assert_eq!((r.width % TILE, r.height % TILE), (0, 0));
            assert!(r.x + r.width <= 1920 && r.y + r.height <= 1080, "{r:?}");
            // In the middle, within a tile.
            assert!((i64::from(r.x) * 2 + i64::from(r.width) - 1920).abs() <= i64::from(TILE));
            assert!((i64::from(r.y) * 2 + i64::from(r.height) - 1080).abs() <= i64::from(TILE));
        }
        assert_eq!(
            *rects.last().unwrap(),
            Rect {
                x: 0,
                y: 4,
                width: 1920,
                height: 1072
            }
        );
        // As the display: wider than high, from a few tiles on.
        assert!(rects[4].width > rects[4].height, "{:?}", rects[4]);
        // A display of few tiles and one smaller than a tile.
        assert_eq!(sizes(40, 20).len(), 2);
        assert_eq!(
            sizes(10, 30),
            [Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 30
            }]
        );
    }

    #[test]
    fn a_step_clears_and_draws_the_rectangle_in_tiles() {
        let rect = Rect {
            x: 8,
            y: 4,
            width: 48,
            height: 32,
        };
        let told = orders(rect, 0x123456, 99);
        assert_eq!(told[0], Order::Clear);
        let Order::Image {
            id: 1,
            width: 16,
            height: 16,
            frames: 1,
            pixels,
        } = &told[1]
        else {
            panic!("{:?}", told[1]);
        };
        assert_eq!(pixels.len(), 16 * 16 * 4);
        assert_eq!(pixels[..4], [0x12, 0x34, 0x56, 255]);
        let places: Vec<_> = told[2..]
            .iter()
            .map(|o| match o {
                Order::Place {
                    sprite,
                    x,
                    y,
                    t,
                    dark,
                    ..
                } => (*sprite, *x, *y, *t, *dark),
                other => panic!("{other:?}"),
            })
            .collect();
        assert_eq!(places.len(), 6);
        assert_eq!(places[0], (1, 8, 4, 99, false));
        assert_eq!(places[5], (6, 40, 20, 99, false));
        // A rectangle smaller than a tile is one sprite of itself.
        let small = orders(
            Rect {
                x: 0,
                y: 0,
                width: 10,
                height: 6,
            },
            0,
            0,
        );
        assert!(matches!(
            small[1],
            Order::Image {
                width: 10,
                height: 6,
                ..
            }
        ));
        assert_eq!(small.len(), 3);
    }

    fn step(area: u32, share: f64) -> Step {
        Step {
            rect: Rect {
                x: 0,
                y: 0,
                width: area,
                height: 1,
            },
            share,
        }
    }

    #[test]
    fn the_reach_lies_where_the_share_falls_under_the_threshold() {
        let steps = [step(100, 0.9), step(200, 0.6), step(400, 0.2)];
        // Half way from 0.6 to 0.2 is 0.4: half way from 200 to 400.
        assert_eq!(reach(&steps, 0.4), Some(Reach::About(300)));
        assert_eq!(reach(&steps, 0.6), Some(Reach::About(200)));
        assert_eq!(reach(&steps, 0.95), Some(Reach::Less(100)));
        assert_eq!(reach(&steps, 0.1), Some(Reach::All(400)));
        assert_eq!(reach(&[], 0.35), None);
    }

    #[test]
    fn a_sounding_tells_its_steps_and_reach() {
        let sounding = Sounding {
            display: "hall".into(),
            threshold: 0.35,
            steps: vec![step(256, 0.98), step(512, 0.3)],
            reach: Some(Reach::About(470)),
        };
        assert_eq!(
            sounding.to_string(),
            "sounding of display hall: 256 px 98%, 512 px 30%, reach about 470 px at 35%"
        );
    }
}
