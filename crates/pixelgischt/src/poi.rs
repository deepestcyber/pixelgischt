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
