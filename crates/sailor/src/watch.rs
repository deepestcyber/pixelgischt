//! The sailor's watch (ADR 34): whether it keeps up. It notes how late it
//! carries out the captain's batches, by the captain's clock, and works
//! out how long a round of its broadsides takes at the rate it writes;
//! both go to the captain with each tally, as [`Watch`].

use std::sync::{Mutex, MutexGuard};

use pixelgischt::protocol::Watch;

use crate::fleet::Fleet;

/// The most batches a report keeps the lateness of; the captain does not
/// send them faster.
const MAX_BATCHES: usize = 2000;

/// How late the batches since the last report were, in milliseconds.
#[derive(Debug, Default)]
pub struct Lateness {
    late: Mutex<Vec<f32>>,
}

impl Lateness {
    pub fn new() -> Lateness {
        Lateness::default()
    }

    /// A batch stamped `t` was carried out at `now`, both on the captain's
    /// clock in microseconds.
    pub fn batch(&self, t: u64, now: u64) {
        let mut late = self.lock();
        if late.len() < MAX_BATCHES {
            #[allow(clippy::cast_precision_loss)]
            // Why: milliseconds of lateness need no more than an f32 holds.
            late.push(now.saturating_sub(t) as f32 / 1000.0);
        }
    }

    /// What was measured since the last report, with the round of the
    /// broadsides in `fleet` at `rate` bytes a second; the counters start
    /// anew.
    pub fn report(&self, fleet: &Fleet, rate: f64) -> Watch {
        let mut late = std::mem::take(&mut *self.lock());
        late.sort_by(f32::total_cmp);
        let (late_median, late_max) = match late.len() {
            0 => (0.0, 0.0),
            n => (late[n / 2], late[n - 1]),
        };
        Watch {
            batches: u32::try_from(late.len()).expect("at most MAX_BATCHES"),
            late_median,
            late_max,
            round: round(fleet, rate),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<f32>> {
        self.late.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// How long a round of the broadsides in `fleet` takes at `rate` bytes a
/// second, in milliseconds; none at no rate.
fn round(fleet: &Fleet, rate: f64) -> Option<f32> {
    if rate <= 0.0 || !rate.is_finite() {
        return None;
    }
    let (_, broadsides) = fleet.load();
    let bytes: usize = broadsides.iter().map(|b| b.bytes().len()).sum();
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    // Why: the bytes of a round and its milliseconds fit an f64 and an f32.
    let ms = (bytes as f64 / rate * 1000.0) as f32;
    Some(ms)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::{Color, Image};
    use rand::SeedableRng;
    use rand::rngs::Xoshiro256PlusPlus;
    use std::sync::Arc;

    /// A fleet of one broadside of a 10x10 square.
    fn fleet() -> Fleet {
        let image = Image::new(10, 10, vec![Some(Color::from_u32(0xabcdef)); 100]).unwrap();
        let mut broadside = pixelgischt::Broadside::new();
        broadside.render(
            &image,
            0,
            0,
            (100, 100),
            &mut Xoshiro256PlusPlus::seed_from_u64(1),
        );
        Fleet::new(vec![Arc::new(broadside)])
    }

    #[test]
    fn late_batches_are_measured_by_the_captains_clock() {
        let lateness = Lateness::new();
        for (t, now) in [
            (1_000_000, 1_003_000),
            (2_000_000, 2_010_000),
            (3_000_000, 3_005_000),
        ] {
            lateness.batch(t, now);
        }
        // A batch from the captain's future counts as on time.
        lateness.batch(5_000_000, 4_000_000);
        let watch = lateness.report(&Fleet::new(vec![]), 0.0);
        assert_eq!(watch.batches, 4);
        assert!((watch.late_median - 5.0).abs() < 0.01, "{watch:?}");
        assert!((watch.late_max - 10.0).abs() < 0.01, "{watch:?}");
        assert_eq!(watch.round, None);
        // Anew.
        assert_eq!(lateness.report(&Fleet::new(vec![]), 0.0), Watch::default());
    }

    #[test]
    fn a_round_lasts_its_bytes_at_the_rate() {
        let fleet = fleet();
        let (_, broadsides) = fleet.load();
        let bytes: usize = broadsides.iter().map(|b| b.bytes().len()).sum();
        let watch = Lateness::new().report(&fleet, bytes as f64 / 2.0);
        assert!((watch.round.unwrap() - 2000.0).abs() < 0.5, "{watch:?}");
        assert_eq!(Lateness::new().report(&fleet, f64::NAN).round, None);
    }

    #[test]
    fn a_flood_of_batches_stays_bounded() {
        let lateness = Lateness::new();
        for i in 0..(MAX_BATCHES as u64 * 2) {
            lateness.batch(i, i);
        }
        assert_eq!(
            lateness.report(&Fleet::new(vec![]), 0.0).batches as usize,
            MAX_BATCHES
        );
    }
}
