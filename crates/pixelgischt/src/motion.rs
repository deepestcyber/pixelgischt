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
    /// animation ending in [`End::Remove`] or [`End::Drop`] is over.
    pub fn frame(&self, now: u64, frames: u32) -> Option<u32> {
        let since = now.saturating_sub(self.t) as f64 / 1e6;
        let step = (since * f64::from(self.fps)).floor();
        let last = frames.saturating_sub(1);
        if step <= f64::from(last) {
            // Within 0..=last, so it fits.
            return Some(step as u32);
        }
        match self.end {
            End::Remove | End::Drop => None,
            End::Hold => Some(last),
            End::Loop => Some((step % f64::from(frames.max(1))) as u32),
        }
    }

    /// When the animation of an image with `frames` frames is past its last
    /// frame: the first time at which [`frame`](Animation::frame) of one
    /// ending in [`End::Remove`] gives `None`; `None` for an `fps` of 0.
    pub fn over(&self, frames: u32) -> Option<u64> {
        if self.fps <= 0.0 {
            return None;
        }
        let gone = |now: u64| {
            Animation {
                end: End::Remove,
                ..*self
            }
            .frame(now, frames)
            .is_none()
        };
        let after = f64::from(frames.max(1)) / f64::from(self.fps) * 1e6;
        let mut over = self.t.saturating_add(after.ceil() as u64);
        // Floating point may land it a microsecond off either way.
        while !gone(over) && over < u64::MAX {
            over += 1;
        }
        while over > self.t && gone(over - 1) {
            over -= 1;
        }
        Some(over)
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
        // Dropped as removed: gone after the last frame.
        assert_eq!(at(End::Drop).frame(1_250_000, 3), Some(2));
        assert_eq!(at(End::Drop).frame(1_300_000, 3), None);
    }

    #[test]
    fn an_animation_is_over_after_its_last_frame() {
        let at = |fps| Animation {
            t: 1_000_000,
            fps,
            end: End::Drop,
        };
        // Three frames at 10 a second: over 0.3 s on.
        assert_eq!(at(10.0).over(3), Some(1_300_000));
        // Whatever the rounding, the microsecond before still shows a frame.
        for fps in [3.0, 7.0, 29.97, 60.0] {
            let over = at(fps).over(5).unwrap();
            assert_eq!(at(fps).frame(over, 5), None, "{fps}");
            assert_eq!(at(fps).frame(over - 1, 5), Some(4), "{fps}");
        }
        assert_eq!(at(0.0).over(3), None);
    }
}
