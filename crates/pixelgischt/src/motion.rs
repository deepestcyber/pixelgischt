//! How sprites move: a trajectory from a point at a time on with a velocity
//! (`docs/protocol.md`). The sailors draw by it, and games ask it where their
//! sprites are, so both see the same.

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
}
