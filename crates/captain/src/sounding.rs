//! The captain's soundings of the display (ADR 36): the crew draws a
//! rectangle of one colour, and the captain reads a sample of it back on a
//! connection of its own; from the shares that were ours it finds the
//! reach, the most pixels the crew keeps at the threshold. Only while
//! nothing is played; games stay blind.
//!
//! The sizes double in area from one tile to the whole display. The share
//! falls as the rectangle grows, so a binary search over the sizes finds
//! the two next to each other where it falls under the threshold: 4 steps
//! of the 14 sizes of a display of 1920 × 1080.
//!
//! The rectangle is one sprite of an image of one colour, sent as a
//! `Fill`, so that even one the size of the display costs a few bytes and
//! the sailors one sprite; it keeps the display's proportions, in whole
//! tiles, in the middle. Its colour changes between two from step to
//! step, so that what is left of the step before does not count.

use std::fmt;
use std::io;
use std::net::TcpStream;
use std::time::Duration;

use pixelgischt::display;
use pixelgischt::protocol::Order;
use pixelgischt::sounding::{Sample, SampleError, pick, sample};
use pixelgischt::telemetry;
pub use pixelgischt::telemetry::Reach;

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
    /// How long the crew stays the same after a sailor joined or left
    /// before a sounding is due.
    pub calm: Duration,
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
            calm: Duration::from_secs(10),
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
/// rectangle comes, in `colour`, as one sprite from `t` on.
pub fn orders(rect: Rect, colour: u32, t: u64) -> Vec<Order> {
    vec![
        Order::Clear,
        Order::Fill {
            id: 1,
            width: rect.width,
            height: rect.height,
            colour,
        },
        Order::Place {
            sprite: 1,
            image: 1,
            frame: 0,
            layer: 0,
            x: rect.x as i32,
            y: rect.y as i32,
            vx: 0.0,
            vy: 0.0,
            t,
            dark: false,
        },
    ]
}

/// A step of a sounding: the rectangle and the share of it that was ours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Step {
    pub rect: Rect,
    pub share: f64,
}

/// A binary search over the sizes for where the share falls under the
/// threshold.
#[derive(Clone, Debug)]
pub struct Search {
    rects: Vec<Rect>,
    threshold: f64,
    /// The largest size at or above the threshold, -1 for none yet, and
    /// the smallest under it, `rects.len()` for none yet.
    above: isize,
    under: isize,
    steps: Vec<Step>,
}

impl Search {
    pub fn new(rects: Vec<Rect>, threshold: f64) -> Search {
        let under = rects.len() as isize;
        Search {
            rects,
            threshold,
            above: -1,
            under,
            steps: Vec::new(),
        }
    }

    /// The size to draw next, none once found.
    pub fn next(&self) -> Option<Rect> {
        (self.under - self.above > 1).then(|| self.rects[self.middle()])
    }

    fn middle(&self) -> usize {
        ((self.above + self.under) / 2) as usize
    }

    /// The share of the size [`next`](Search::next) gave.
    pub fn found(&mut self, share: f64) {
        let middle = self.middle();
        self.steps.push(Step {
            rect: self.rects[middle],
            share,
        });
        if share >= self.threshold {
            self.above = middle as isize;
        } else {
            self.under = middle as isize;
        }
    }

    /// The steps taken, by size.
    pub fn steps(&self) -> Vec<Step> {
        let mut steps = self.steps.clone();
        steps.sort_by_key(|s| s.rect.area());
        steps
    }
}

/// The reach from the steps, by size, as a [`Search`] leaves them: where
/// the share first falls under `threshold`, by interpolation between the
/// step before and that one; none without steps.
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
    /// The display's pixels.
    pub pixels: u64,
}

impl Sounding {
    /// Of `display` of `pixels` without sailors: nothing is drawn, nothing
    /// measured, the reach is [`Reach::Empty`].
    pub fn empty(display: String, threshold: f64, pixels: u64) -> Sounding {
        Sounding {
            display,
            threshold,
            steps: Vec::new(),
            reach: Some(Reach::Empty),
            pixels,
        }
    }

    /// As the telemetry has it, taken `age` seconds ago.
    pub fn telemetry(&self, age: u64) -> telemetry::Sounding {
        telemetry::Sounding {
            display: self.display.clone(),
            age,
            threshold: self.threshold as f32,
            steps: self
                .steps
                .iter()
                .take(telemetry::MAX_STEPS)
                .map(|s| telemetry::Step {
                    pixels: s.rect.area(),
                    share: s.share as f32,
                })
                .collect(),
            reach: self.reach,
            pixels: self.pixels,
        }
    }
}

impl fmt::Display for Sounding {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let percent = |share: f64| (share * 100.0).round();
        write!(f, "sounding of display {}:", self.display)?;
        for step in &self.steps {
            write!(f, " {} px {}%,", step.rect.area(), percent(step.share))?;
        }
        let threshold = percent(self.threshold);
        let of =
            |n| telemetry::percent(n, self.pixels).map_or_else(String::new, |p| format!(" ({p}%)"));
        match self.reach {
            Some(Reach::Less(n)) => write!(f, " reach under {n} px{} at {threshold}%", of(n)),
            Some(Reach::About(n)) => write!(f, " reach about {n} px{} at {threshold}%", of(n)),
            Some(Reach::All(n)) => write!(f, " reach all {n} px{} at {threshold}%", of(n)),
            Some(Reach::Empty) => write!(f, " no sailors, reach 0 px"),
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
    fn a_step_clears_and_draws_the_rectangle_as_one_sprite() {
        let rect = Rect {
            x: 8,
            y: 4,
            width: 1920,
            height: 1072,
        };
        let told = orders(rect, 0x123456, 99);
        assert_eq!(
            told,
            [
                Order::Clear,
                Order::Fill {
                    id: 1,
                    width: 1920,
                    height: 1072,
                    colour: 0x123456,
                },
                Order::Place {
                    sprite: 1,
                    image: 1,
                    frame: 0,
                    layer: 0,
                    x: 8,
                    y: 4,
                    vx: 0.0,
                    vy: 0.0,
                    t: 99,
                    dark: false,
                },
            ]
        );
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

    /// Searches the sizes of a display of 1920 × 1080 whose share is
    /// `share(area)`; the areas drawn, in order, and the steps.
    fn search(share: impl Fn(u64) -> f64) -> (Vec<u64>, Vec<Step>) {
        let mut search = Search::new(sizes(1920, 1080), 0.35);
        let mut drawn = Vec::new();
        while let Some(rect) = search.next() {
            drawn.push(rect.area());
            search.found(share(rect.area()));
        }
        (drawn, search.steps())
    }

    #[test]
    fn a_binary_search_finds_the_sizes_around_the_threshold() {
        let rects = sizes(1920, 1080);
        assert_eq!(rects.len(), 14);
        // Crossing between each pair of sizes, and at both ends: 4 steps
        // or fewer, the two sizes around the threshold among them.
        for crossing in 0..=rects.len() {
            let ours = |area: u64| {
                if rects.iter().position(|r| r.area() == area).unwrap() < crossing {
                    0.9
                } else {
                    0.1
                }
            };
            let (drawn, steps) = search(ours);
            assert!(drawn.len() <= 4, "{crossing}: {drawn:?}");
            let areas: Vec<_> = steps.iter().map(|s| s.rect.area()).collect();
            assert!(areas.is_sorted(), "{areas:?}");
            let reach = reach(&steps, 0.35).unwrap();
            match crossing {
                0 => assert_eq!(reach, Reach::Less(rects[0].area())),
                n if n == rects.len() => {
                    assert_eq!(reach, Reach::All(rects[n - 1].area()))
                }
                n => {
                    let (from, to) = (rects[n - 1].area(), rects[n].area());
                    assert!(
                        matches!(reach, Reach::About(r) if r > from && r < to),
                        "{crossing}: {reach:?}"
                    );
                }
            }
        }
        // As the whole drawn by one sailor against fog: the share falls
        // smoothly; 0.35 at 100 000 pixels.
        let (drawn, steps) = search(|area| (35_000.0 / area as f64).min(1.0));
        assert_eq!(drawn.len(), 4, "{drawn:?}");
        let Some(Reach::About(found)) = reach(&steps, 0.35) else {
            panic!("{steps:?}");
        };
        assert!((80_000..130_000).contains(&found), "{found}");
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
    fn a_sounding_goes_to_the_telemetry() {
        let sounding = Sounding {
            display: "hall".into(),
            threshold: 0.35,
            steps: vec![step(256, 1.0), step(512, 0.25)],
            reach: Some(Reach::About(400)),
            pixels: 1600,
        };
        let told = sounding.telemetry(7);
        assert_eq!(
            told,
            telemetry::Sounding {
                display: "hall".into(),
                age: 7,
                threshold: 0.35,
                steps: vec![
                    telemetry::Step {
                        pixels: 256,
                        share: 1.0
                    },
                    telemetry::Step {
                        pixels: 512,
                        share: 0.25
                    },
                ],
                reach: Some(Reach::About(400)),
                pixels: 1600,
            }
        );
        let sent = telemetry::Telemetry {
            sounding: Some(told),
            ..telemetry::Telemetry::default()
        };
        assert_eq!(sent.check(), Ok(()));
    }

    #[test]
    fn a_sounding_tells_its_steps_and_reach() {
        let sounding = Sounding {
            display: "hall".into(),
            threshold: 0.35,
            steps: vec![step(256, 0.98), step(512, 0.3)],
            reach: Some(Reach::About(470)),
            pixels: 2000,
        };
        assert_eq!(
            sounding.to_string(),
            "sounding of display hall: 256 px 98%, 512 px 30%, reach about 470 px (24%) at 35%"
        );
        // Without the display's size, no share.
        let sizeless = Sounding {
            pixels: 0,
            ..sounding
        };
        assert!(sizeless.to_string().ends_with("reach about 470 px at 35%"));
    }

    #[test]
    fn an_empty_sounding_says_so() {
        let empty = Sounding::empty("hall".into(), 0.35, 2000);
        assert_eq!(
            empty.to_string(),
            "sounding of display hall: no sailors, reach 0 px"
        );
        let telemetry = empty.telemetry(3);
        assert!(telemetry.steps.is_empty());
        assert_eq!(telemetry.reach, Some(Reach::Empty));
    }
}
