//! Light (ADR 26): lanterns light the world, and the light at a pixel says
//! how often a sailor sends it in a round.
//!
//! A lantern's light falls off as a normal distribution with distance, and
//! lanterns add up. There is no radius: far out the light is merely too dim
//! to matter, below [`DIM`], and is not computed.

/// Light below this, in copies per round, is not worth computing.
pub const DIM: f64 = 1e-3;

/// A lantern where it is now, in display coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lantern {
    pub x: i32,
    pub y: i32,
    /// The spread of the normal distribution, in pixels, greater than 0.
    pub spread: f64,
    /// Copies per round of a pixel right at the lantern, at least 0.
    pub strength: f64,
}

impl Lantern {
    /// The light this lantern gives at display pixel `x`, `y`.
    pub fn light(&self, x: i64, y: i64) -> f64 {
        let dx = (x - i64::from(self.x)) as f64;
        let dy = (y - i64::from(self.y)) as f64;
        self.strength * (-(dx * dx + dy * dy) / (2.0 * self.spread * self.spread)).exp()
    }

    /// How far out its light stays at [`DIM`] or above, in pixels; 0 for a
    /// lantern too weak to light anything.
    pub fn reach(&self) -> f64 {
        if self.strength <= DIM {
            return 0.0;
        }
        self.spread * (2.0 * (self.strength / DIM).ln()).sqrt()
    }

    /// The display area its light reaches, clipped to a display of `size`:
    /// left, top, right and bottom, the last two exclusive; `None` when it
    /// reaches no pixel of it.
    pub fn area(&self, (width, height): (u32, u32)) -> Option<(u32, u32, u32, u32)> {
        let reach = self.reach();
        if reach <= 0.0 {
            return None;
        }
        let clip = |v: f64, max: u32| v.clamp(0.0, f64::from(max)) as u32;
        let (x, y) = (f64::from(self.x), f64::from(self.y));
        let area = (
            clip((x - reach).floor(), width),
            clip((y - reach).floor(), height),
            clip((x + reach).ceil() + 1.0, width),
            clip((y + reach).ceil() + 1.0, height),
        );
        (area.0 < area.2 && area.1 < area.3).then_some(area)
    }
}

/// The light of all `lanterns` at display pixel `x`, `y`.
pub fn light(lanterns: &[Lantern], x: i64, y: i64) -> f64 {
    lanterns.iter().map(|l| l.light(x, y)).sum()
}

/// The light of several lanterns over a rectangle of the display, as
/// [`light`] gives it, but cheaper per pixel.
///
/// The normal distribution splits into a factor per column and one per row,
/// `exp(-(dx² + dy²)/2σ²) = exp(-dx²/2σ²) · exp(-dy²/2σ²)`, so
/// [`fill`](Light::fill) computes those once per lantern, column and row,
/// and [`get`](Light::get) multiplies two of them per lantern. Filling again
/// reuses the buffers.
#[derive(Clone, Debug, Default)]
pub struct Light {
    width: usize,
    height: usize,
    strengths: Vec<f64>,
    /// Per lantern, then per column (or row): `exp(-d²/2σ²)`.
    columns: Vec<f64>,
    rows: Vec<f64>,
}

impl Light {
    pub fn new() -> Light {
        Light::default()
    }

    /// Prepares the light of `lanterns` over the `width` x `height` pixels
    /// whose top-left corner is at `x`, `y` on the display.
    pub fn fill(&mut self, lanterns: &[Lantern], x: u32, y: u32, width: u32, height: u32) {
        self.width = width as usize;
        self.height = height as usize;
        self.strengths.clear();
        self.strengths.extend(lanterns.iter().map(|l| l.strength));
        fill_axis(&mut self.columns, lanterns, x, width, |l| l.x);
        fill_axis(&mut self.rows, lanterns, y, height, |l| l.y);
    }

    /// The light at `sx`, `sy` within the rectangle.
    ///
    /// # Panics
    ///
    /// If `sx` or `sy` lies outside the rectangle given to the last
    /// [`fill`](Light::fill).
    pub fn get(&self, sx: u32, sy: u32) -> f64 {
        let (sx, sy) = (sx as usize, sy as usize);
        assert!(
            sx < self.width && sy < self.height,
            "pixel outside the light"
        );
        self.strengths
            .iter()
            .enumerate()
            .map(|(i, s)| s * self.columns[i * self.width + sx] * self.rows[i * self.height + sy])
            .sum()
    }
}

/// Fills `axis` with one factor per lantern and coordinate, for the `len`
/// coordinates from `start` on, against each lantern's coordinate `at`.
fn fill_axis(
    axis: &mut Vec<f64>,
    lanterns: &[Lantern],
    start: u32,
    len: u32,
    at: impl Fn(&Lantern) -> i32,
) {
    axis.clear();
    for l in lanterns {
        let scale = -1.0 / (2.0 * l.spread * l.spread);
        axis.extend((0..i64::from(len)).map(|i| {
            let d = (i64::from(start) + i - i64::from(at(l))) as f64;
            (d * d * scale).exp()
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lantern(x: i32, y: i32, spread: f64, strength: f64) -> Lantern {
        Lantern {
            x,
            y,
            spread,
            strength,
        }
    }

    #[test]
    fn light_is_the_strength_at_the_lantern_and_falls_off() {
        let l = lantern(10, 20, 5.0, 4.0);
        assert_eq!(l.light(10, 20), 4.0);
        // One spread away: e^(-1/2) of it.
        assert!((l.light(15, 20) - 4.0 * (-0.5f64).exp()).abs() < 1e-12);
        assert!(l.light(20, 20) < l.light(15, 20));
        // Far out, dim but never nothing.
        assert!(l.light(10, 60) > 0.0);
    }

    #[test]
    fn lanterns_add_up() {
        let a = lantern(0, 0, 3.0, 2.0);
        let b = lantern(4, 0, 3.0, 1.0);
        assert!((light(&[a, b], 2, 0) - (a.light(2, 0) + b.light(2, 0))).abs() < 1e-12);
        assert_eq!(light(&[], 2, 0), 0.0);
    }

    #[test]
    fn the_reach_ends_where_the_light_is_dim() {
        let l = lantern(100, 100, 10.0, 4.0);
        let reach = l.reach();
        let at_reach = 4.0 * (-reach * reach / (2.0 * 10.0 * 10.0)).exp();
        assert!((at_reach - DIM).abs() < 1e-12, "{at_reach}");
        assert!(l.light(100 + reach.ceil() as i64, 100) < DIM);
        assert!(l.light(100 + reach.floor() as i64, 100) >= DIM);
        assert_eq!(lantern(0, 0, 10.0, DIM / 2.0).reach(), 0.0);
        let (left, top, right, bottom) = l.area((1000, 1000)).unwrap();
        assert!(f64::from(left) <= 100.0 - reach && f64::from(right) >= 100.0 + reach);
        assert_eq!((top, bottom - 100), (left, right - 100));
        // Clipped to the display; none when it lights nothing there.
        assert_eq!(l.area((50, 50)), None);
        assert_eq!(
            lantern(-5, 2, 10.0, 4.0).area((20, 10)),
            Some((0, 0, 20, 10))
        );
        assert_eq!(lantern(0, 0, 10.0, 0.0).area((20, 10)), None);
    }

    #[test]
    fn the_rectangle_matches_the_plain_light() {
        let lanterns = [lantern(3, 4, 2.0, 3.0), lantern(9, 1, 5.0, 1.0)];
        let mut buffer = Light::new();
        buffer.fill(&lanterns, 2, 1, 10, 6);
        for sy in 0..6 {
            for sx in 0..10 {
                let plain = light(&lanterns, i64::from(2 + sx), i64::from(1 + sy));
                assert!((buffer.get(sx, sy) - plain).abs() < 1e-12, "{sx},{sy}");
            }
        }
        // Filling again reuses the buffers.
        buffer.fill(&lanterns[..1], 0, 0, 2, 2);
        assert!((buffer.get(1, 1) - lanterns[0].light(1, 1)).abs() < 1e-12);
    }

    #[test]
    #[should_panic(expected = "outside the light")]
    fn pixels_outside_the_rectangle_panic() {
        let mut buffer = Light::new();
        buffer.fill(&[lantern(0, 0, 1.0, 1.0)], 0, 0, 2, 2);
        buffer.get(2, 0);
    }
}
