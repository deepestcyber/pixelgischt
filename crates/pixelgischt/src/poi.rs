//! Points of interest: places on the display where a game wants its sprites
//! to be seen best. Pixels near a point of interest are sent more often than
//! pixels far from it; beyond its radius, not at all.

/// A point of interest in display coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Poi {
    pub x: i32,
    pub y: i32,
    /// Spread of the normal distribution, in pixels.
    pub sigma: f64,
    /// Beyond this distance, in pixels, the weight is zero.
    pub radius: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PoiError {
    #[error("SIGMA must be a number greater than 0")]
    Sigma,
    #[error("RADIUS must be a number of at least 0")]
    Radius,
}

impl Poi {
    pub fn new(x: i32, y: i32, sigma: f64, radius: f64) -> Result<Poi, PoiError> {
        if !(sigma.is_finite() && sigma > 0.0) {
            return Err(PoiError::Sigma);
        }
        if !(radius.is_finite() && radius >= 0.0) {
            return Err(PoiError::Radius);
        }
        Ok(Poi {
            x,
            y,
            sigma,
            radius,
        })
    }

    /// Weight of a display pixel: 1 at the point, falling off as a normal
    /// distribution, 0 beyond the radius.
    pub fn weight(&self, x: i64, y: i64) -> f64 {
        let dx = (x - i64::from(self.x)) as f64;
        let dy = (y - i64::from(self.y)) as f64;
        let d2 = dx * dx + dy * dy;
        if d2 > self.radius * self.radius {
            0.0
        } else {
            (-d2 / (2.0 * self.sigma * self.sigma)).exp()
        }
    }
}

/// Weight of a display pixel under several points of interest: the highest
/// of their weights, so overlapping points do not add up.
pub fn weight(pois: &[Poi], x: i64, y: i64) -> f64 {
    pois.iter().map(|p| p.weight(x, y)).fold(0.0, f64::max)
}

/// The weights of every pixel of a rectangle on the display, such as a placed
/// sprite, the same as [`weight`] gives, but cheaper per pixel.
///
/// The normal distribution splits into a factor per column and one per row,
/// `exp(-(dx² + dy²)/2σ²) = exp(-dx²/2σ²) · exp(-dy²/2σ²)`, so
/// [`fill`](Weights::fill) computes those once per point, column and row, and
/// [`get`](Weights::get) multiplies two of them. Filling again reuses the
/// buffers.
#[derive(Clone, Debug, Default)]
pub struct Weights {
    width: usize,
    height: usize,
    /// Per point: the square of its radius.
    radii: Vec<f64>,
    /// Per point, then per column (or row): see [`Axis`].
    columns: Vec<Axis>,
    rows: Vec<Axis>,
}

/// One column's (or row's) part of a point's weight.
#[derive(Clone, Copy, Debug)]
struct Axis {
    /// Squared distance to the point along this axis.
    d2: f64,
    /// `exp(-d2/2σ²)`.
    factor: f64,
}

impl Weights {
    pub fn new() -> Weights {
        Weights::default()
    }

    /// Prepares the weights of the `width` x `height` pixels whose top-left
    /// corner is at `x`, `y` on the display, under `pois`.
    pub fn fill(&mut self, pois: &[Poi], x: i32, y: i32, width: u32, height: u32) {
        self.width = width as usize;
        self.height = height as usize;
        self.radii.clear();
        self.radii.extend(pois.iter().map(|p| p.radius * p.radius));
        fill_axis(&mut self.columns, pois, x, width, |p| p.x);
        fill_axis(&mut self.rows, pois, y, height, |p| p.y);
    }

    /// Weight of the pixel at `sx`, `sy` within the rectangle: the highest of
    /// the points' weights, 0 without points.
    ///
    /// # Panics
    ///
    /// If `sx` or `sy` lies outside the rectangle given to the last
    /// [`fill`](Weights::fill).
    pub fn get(&self, sx: u32, sy: u32) -> f64 {
        let (sx, sy) = (sx as usize, sy as usize);
        assert!(
            sx < self.width && sy < self.height,
            "pixel outside the weights"
        );
        let mut best: f64 = 0.0;
        for (i, &radius2) in self.radii.iter().enumerate() {
            let column = self.columns[i * self.width + sx];
            let row = self.rows[i * self.height + sy];
            if column.d2 + row.d2 <= radius2 {
                best = best.max(column.factor * row.factor);
            }
        }
        best
    }
}

/// Fills `axis` with one entry per point and coordinate, for the `len`
/// coordinates from `start` on, against each point's coordinate `at`.
fn fill_axis(axis: &mut Vec<Axis>, pois: &[Poi], start: i32, len: u32, at: impl Fn(&Poi) -> i32) {
    axis.clear();
    for p in pois {
        let scale = -1.0 / (2.0 * p.sigma * p.sigma);
        axis.extend((0..i64::from(len)).map(|i| {
            let d = (i64::from(start) + i - i64::from(at(p))) as f64;
            let d2 = d * d;
            Axis {
                d2,
                factor: (d2 * scale).exp(),
            }
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn poi(sigma: f64, radius: f64) -> Poi {
        Poi::new(10, 20, sigma, radius).unwrap()
    }

    #[test]
    fn weight_is_one_at_the_point_and_falls_off() {
        let p = poi(5.0, 100.0);
        assert_eq!(p.weight(10, 20), 1.0);
        // One sigma away: e^(-1/2).
        assert!((p.weight(15, 20) - (-0.5f64).exp()).abs() < 1e-12);
        assert!(p.weight(20, 20) < p.weight(15, 20));
        assert!(p.weight(10, 30) < p.weight(10, 25));
    }

    #[test]
    fn weight_is_zero_beyond_the_radius() {
        let p = poi(50.0, 10.0);
        assert!(p.weight(20, 20) > 0.0); // exactly on the radius
        assert_eq!(p.weight(21, 20), 0.0);
        assert_eq!(p.weight(18, 28), 0.0); // 8² + 8² > 10²
    }

    #[test]
    fn radius_zero_keeps_only_the_point() {
        let p = poi(1.0, 0.0);
        assert_eq!(p.weight(10, 20), 1.0);
        assert_eq!(p.weight(11, 20), 0.0);
    }

    #[test]
    fn several_points_take_the_highest_weight() {
        let a = Poi::new(0, 0, 5.0, 50.0).unwrap();
        let b = Poi::new(10, 0, 5.0, 50.0).unwrap();
        assert_eq!(weight(&[a, b], 10, 0), 1.0);
        assert_eq!(weight(&[a, a], 0, 0), 1.0);
        assert_eq!(weight(&[a, b], 5, 0), a.weight(5, 0));
        assert_eq!(weight(&[], 0, 0), 0.0);
    }

    /// Every pixel of a rectangle, from [`Weights`] and from [`weight`].
    fn compare(pois: &[Poi], x: i32, y: i32, width: u32, height: u32) {
        let mut weights = Weights::new();
        weights.fill(pois, x, y, width, height);
        for sy in 0..height {
            for sx in 0..width {
                let (dx, dy) = (i64::from(x) + i64::from(sx), i64::from(y) + i64::from(sy));
                let want = weight(pois, dx, dy);
                let got = weights.get(sx, sy);
                assert!((got - want).abs() < 1e-12, "({sx}, {sy}): {got} != {want}");
                // The radius is exact: no pixel crosses it by rounding.
                assert_eq!(got == 0.0, want == 0.0, "({sx}, {sy})");
            }
        }
    }

    #[test]
    fn weights_match_the_weight_of_every_pixel() {
        let pois = [
            Poi::new(10, 20, 5.0, 10.0).unwrap(),
            Poi::new(30, 25, 12.0, 40.0).unwrap(),
            Poi::new(-5, 0, 2.5, 7.0).unwrap(),
            Poi::new(15, 15, 1.0, 0.0).unwrap(),
        ];
        compare(&pois, 0, 0, 50, 40);
        compare(&pois, -20, -10, 30, 70);
        compare(&pois[..1], 3, 7, 1, 1);
    }

    #[test]
    fn weights_without_points_are_zero() {
        let mut weights = Weights::new();
        weights.fill(&[], 0, 0, 3, 3);
        assert_eq!(weights.get(2, 2), 0.0);
    }

    #[test]
    fn filling_again_replaces_the_weights() {
        let mut weights = Weights::new();
        let near = Poi::new(0, 0, 5.0, 50.0).unwrap();
        let far = Poi::new(1000, 1000, 5.0, 5.0).unwrap();
        weights.fill(&[near, far], 0, 0, 20, 20);
        assert_eq!(weights.get(0, 0), 1.0);
        weights.fill(&[far], 0, 0, 4, 4);
        assert_eq!(weights.get(0, 0), 0.0);
    }

    #[test]
    #[should_panic(expected = "pixel outside the weights")]
    fn a_pixel_outside_the_rectangle_panics() {
        let mut weights = Weights::new();
        weights.fill(&[Poi::new(0, 0, 1.0, 1.0).unwrap()], 0, 0, 4, 4);
        weights.get(4, 0);
    }

    #[test]
    fn invalid_parameters() {
        for sigma in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(Poi::new(0, 0, sigma, 1.0), Err(PoiError::Sigma), "{sigma}");
        }
        for radius in [-1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(
                Poi::new(0, 0, 1.0, radius),
                Err(PoiError::Radius),
                "{radius}"
            );
        }
    }
}
