//! A test movement until the captain says where sprites go: every sprite
//! moves at one velocity, bouncing at the display's edges, placed on the
//! [`Battery`] frame by frame.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::battery::Battery;
use crate::fleet::Fleet;

/// How often [`run`] reports how long re-renders take.
const REPORT: Duration = Duration::from_secs(5);

/// Where a sprite's top-left corner may go on one axis so that the sprite
/// stays on the display; for a sprite bigger than the display, so that it
/// covers it.
pub fn range(sprite: u32, display: u32) -> (i32, i32) {
    let free = i64::from(display) - i64::from(sprite);
    let free = free.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    (free.min(0), free.max(0))
}

/// The position on one axis after `seconds` at `velocity` pixels per second
/// from `start`, bouncing between `lo` and `hi`. Without velocity the sprite
/// stays at `start`, even outside the range; with one, a start outside is
/// folded into it.
pub fn bounce(start: i32, velocity: f64, seconds: f64, (lo, hi): (i32, i32)) -> i32 {
    if velocity == 0.0 {
        return start;
    }
    let span = f64::from(hi) - f64::from(lo);
    if span <= 0.0 {
        return lo;
    }
    let travelled = f64::from(start) - f64::from(lo) + velocity * seconds;
    let folded = travelled.rem_euclid(2.0 * span);
    let offset = if folded > span {
        2.0 * span - folded
    } else {
        folded
    };
    // Within lo..=hi, so it fits an i32.
    lo + offset.floor() as i32
}

/// The sprites of a battery, moving.
pub struct Mover {
    battery: Battery,
    velocity: (f64, f64),
    /// Per sprite: where it started and where it may go on each axis.
    starts: Vec<(i32, i32)>,
    ranges: Vec<((i32, i32), (i32, i32))>,
}

impl Mover {
    pub fn new(battery: Battery, velocity: (f64, f64), display: (u32, u32)) -> Mover {
        let (starts, ranges) = (0..battery.len())
            .map(|i| {
                let (image, start) = battery.sprite(i);
                let ranges = (
                    range(image.width(), display.0),
                    range(image.height(), display.1),
                );
                // A removed sprite would start at the origin; the test
                // movement never removes one.
                (start.unwrap_or_default(), ranges)
            })
            .unzip();
        Mover {
            battery,
            velocity,
            starts,
            ranges,
        }
    }

    /// Places the sprites where they are `seconds` after the start and
    /// publishes them if any moved. Returns how many moved.
    pub fn step(&mut self, seconds: f64, fleet: &Fleet) -> usize {
        let mut moved = 0;
        for (i, (&start, &ranges)) in self.starts.iter().zip(&self.ranges).enumerate() {
            let x = bounce(start.0, self.velocity.0, seconds, ranges.0);
            let y = bounce(start.1, self.velocity.1, seconds, ranges.1);
            if self.battery.place(i, x, y) {
                moved += 1;
            }
        }
        if moved > 0 {
            self.battery.publish(fleet);
        }
        moved
    }
}

/// Steps `mover` `frame_rate` times a second until `stop` is set, reporting
/// re-render times every few seconds.
pub fn run(mut mover: Mover, fleet: &Fleet, frame_rate: u32, stop: &AtomicBool) {
    let start = Instant::now();
    let frame = Duration::from_secs(1) / frame_rate.max(1);
    let mut next = start;
    let mut report = start + REPORT;
    while !stop.load(Ordering::Relaxed) {
        mover.step(start.elapsed().as_secs_f64(), fleet);
        let now = Instant::now();
        if now >= report {
            let times = mover.battery.take_times();
            if times.count > 0 {
                crate::note!(
                    "sailor: {} re-render(s) in {} s, {:.2} ms on average, {:.2} ms at most",
                    times.count,
                    REPORT.as_secs(),
                    (times.total / times.count).as_secs_f64() * 1e3,
                    times.max.as_secs_f64() * 1e3,
                );
            }
            report = now + REPORT;
        }
        next += frame;
        match next.checked_duration_since(Instant::now()) {
            Some(wait) => thread::sleep(wait),
            // Behind: no catching up, the next frame starts now.
            None => next = Instant::now(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery::tests::{battery, columns};

    #[test]
    fn range_keeps_the_sprite_on_the_display() {
        assert_eq!(range(10, 100), (0, 90));
        assert_eq!(range(100, 100), (0, 0));
        // Bigger than the display: it covers it.
        assert_eq!(range(150, 100), (-50, 0));
    }

    #[test]
    fn bounces_between_the_edges() {
        let r = (0, 10);
        assert_eq!(bounce(0, 4.0, 0.0, r), 0);
        assert_eq!(bounce(0, 4.0, 1.0, r), 4);
        assert_eq!(bounce(0, 4.0, 2.5, r), 10);
        assert_eq!(bounce(0, 4.0, 3.0, r), 8);
        assert_eq!(bounce(0, 4.0, 5.0, r), 0);
        assert_eq!(bounce(0, 4.0, 6.0, r), 4);
        // Moving the other way first.
        assert_eq!(bounce(5, -2.0, 1.0, r), 3);
        assert_eq!(bounce(5, -2.0, 4.0, r), 3);
    }

    #[test]
    fn bounce_edge_cases() {
        // Without velocity, a start outside the range stays.
        assert_eq!(bounce(-30, 0.0, 99.0, (0, 10)), -30);
        // With velocity, it is folded in.
        assert_eq!(bounce(-3, 1.0, 0.0, (0, 10)), 3);
        // No room to move.
        assert_eq!(bounce(7, 5.0, 3.0, (0, 0)), 0);
        // A negative range, for a sprite bigger than the display.
        assert_eq!(bounce(0, -10.0, 2.0, (-50, 0)), -20);
        // Long runs stay in range.
        let at = bounce(0, 1000.0, 1e9, (0, 1920));
        assert!((0..=1920).contains(&at));
    }

    fn mover(velocity: (f64, f64)) -> Mover {
        Mover::new(battery(), velocity, (20, 10))
    }

    #[test]
    fn moved_sprites_are_published() {
        let mut mover = mover((2.0, 0.0));
        let fleet = Fleet::new(mover.battery.broadsides());
        let before = fleet.generation();
        assert_eq!(mover.step(1.0, &fleet), 2);
        assert_ne!(fleet.generation(), before);
        let (_, broadsides) = fleet.load();
        assert_eq!(columns(&broadsides[0]), [2, 3]);
        assert_eq!(columns(&broadsides[1]), [7, 8, 9]);
    }

    #[test]
    fn sprites_that_did_not_move_are_left_alone() {
        let mut mover = mover((0.0, 0.0));
        let fleet = Fleet::new(mover.battery.broadsides());
        let before = fleet.generation();
        assert_eq!(mover.step(10.0, &fleet), 0);
        assert_eq!(fleet.generation(), before);
        // Less than a pixel yet.
        let mut slow = self::mover((0.5, 0.0));
        let fleet = Fleet::new(slow.battery.broadsides());
        assert_eq!(slow.step(1.0, &fleet), 0);
        assert_eq!(slow.step(2.0, &fleet), 2);
    }

    #[test]
    fn run_moves_until_stopped() {
        let mover = mover((100.0, 0.0));
        let fleet = Fleet::new(mover.battery.broadsides());
        let before = fleet.generation();
        let stop = AtomicBool::new(false);
        // Stopped once it moved a few times, or after long even for a busy
        // machine.
        thread::scope(|scope| {
            scope.spawn(|| {
                let deadline = Instant::now() + Duration::from_secs(10);
                while fleet.generation() <= before + 2 && Instant::now() < deadline {
                    thread::sleep(Duration::from_millis(10));
                }
                stop.store(true, Ordering::Relaxed);
            });
            run(mover, &fleet, 100, &stop);
        });
        assert!(fleet.generation() > before + 2);
    }
}
