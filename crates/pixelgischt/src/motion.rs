//! How sprites move: a trajectory from a point at a time on with a velocity
//! (`docs/protocol.md`). The sailors draw by it, and games ask it where their
//! sprites are, so both see the same. And how they animate: the frame at a
//! time, which the sailors draw and the captain counts.

use crate::protocol::End;

/// Where a sprite is at time `t` and how fast it moves on, in pixels per
/// second.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trajectory {
    pub x: i32,
    pub y: i32,
    pub vx: f32,
    pub vy: f32,
    pub t: u64,
}

impl Trajectory {
    /// The top-left corner at `now`, in whole pixels.
    pub fn at(&self, now: u64) -> (i32, i32) {
        // Microseconds from t, negative before it.
        let since = (i128::from(now) - i128::from(self.t)) as f64 / 1e6;
        // Casts from float saturate: far off the display stays far off.
        let axis = |start: i32, v: f32| (f64::from(start) + f64::from(v) * since).floor() as i32;
        (axis(self.x, self.vx), axis(self.y, self.vy))
    }
}

/// An animation: from frame 0 at `t`, `fps` frames a second, then `end`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Animation {
    pub t: u64,
    pub fps: f32,
    pub end: End,
}

impl Animation {
    /// The frame at `now` of an image with `frames` frames, `None` once an
    /// animation ending in [`End::Remove`] is over.
    pub fn frame(&self, now: u64, frames: u32) -> Option<u32> {
        let since = now.saturating_sub(self.t) as f64 / 1e6;
        let step = (since * f64::from(self.fps)).floor();
        let last = frames.saturating_sub(1);
        if step <= f64::from(last) {
            // Within 0..=last, so it fits.
            return Some(step as u32);
        }
        match self.end {
            End::Remove => None,
            End::Hold => Some(last),
            End::Loop => Some((step % f64::from(frames.max(1))) as u32),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trajectories() {
        let still = Trajectory {
            x: 5,
            y: -3,
            vx: 0.0,
            vy: 0.0,
            t: 1_000_000,
        };
        assert_eq!(still.at(0), (5, -3));
        assert_eq!(still.at(9_000_000), (5, -3));
        let moving = Trajectory {
            vx: 10.0,
            vy: -2.5,
            ..still
        };
        assert_eq!(moving.at(1_000_000), (5, -3));
        assert_eq!(moving.at(1_500_000), (10, -5));
        // Before t it was further back; whole pixels round down.
        assert_eq!(moving.at(950_000), (4, -3));
        let fast = Trajectory {
            vx: f32::MAX,
            ..still
        };
        assert_eq!(fast.at(u64::MAX).0, i32::MAX);
        assert_eq!(fast.at(0).0, i32::MIN);
    }

    #[test]
    fn animations() {
        let at = |end| Animation {
            t: 1_000_000,
            fps: 10.0,
            end,
        };
        let remove = at(End::Remove);
        assert_eq!(remove.frame(0, 3), Some(0));
        assert_eq!(remove.frame(1_000_000, 3), Some(0));
        assert_eq!(remove.frame(1_150_000, 3), Some(1));
        assert_eq!(remove.frame(1_299_999, 3), Some(2));
        assert_eq!(remove.frame(1_300_000, 3), None);
        assert_eq!(at(End::Hold).frame(9_000_000, 3), Some(2));
        assert_eq!(at(End::Loop).frame(1_300_000, 3), Some(0));
        assert_eq!(at(End::Loop).frame(1_450_000, 3), Some(1));
        // A single frame.
        assert_eq!(at(End::Loop).frame(1_450_000, 1), Some(0));
    }
}
