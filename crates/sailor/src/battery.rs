//! The battery: the sailor's sprites, where they are, and their broadsides.
//!
//! Placing a sprite somewhere else re-renders its broadside aside, while the
//! old one is still fired; [`publish`](Battery::publish) hands the new set
//! to the [`Fleet`]. Who says where sprites go is not the battery's concern:
//! for now a test movement ([`crate::mover`]), later the captain.

use std::mem;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pixelgischt::{Broadside, Sprite};

use crate::fleet::Fleet;

/// Renders a sprite at a display position into a broadside.
pub trait Render: FnMut(&mut Broadside, &Sprite, i32, i32) {}
impl<F: FnMut(&mut Broadside, &Sprite, i32, i32)> Render for F {}

/// Re-render times since they were last taken.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderTimes {
    pub count: u32,
    pub total: Duration,
    pub max: Duration,
}

pub struct Battery<R: Render> {
    sprites: Vec<Sprite>,
    at: Vec<(i32, i32)>,
    render: R,
    /// The broadsides published, one per sprite.
    current: Vec<Arc<Broadside>>,
    /// The broadsides published before those, rendered into again once no
    /// connection holds them any more.
    spares: Vec<Arc<Broadside>>,
    times: RenderTimes,
}

impl<R: Render> Battery<R> {
    /// Renders every sprite where it is placed, as `(sprite, x, y)`.
    pub fn new(sprites: Vec<(Sprite, i32, i32)>, mut render: R) -> Battery<R> {
        let current = sprites
            .iter()
            .map(|(sprite, x, y)| {
                let mut broadside = Broadside::new();
                render(&mut broadside, sprite, *x, *y);
                Arc::new(broadside)
            })
            .collect();
        let spares = sprites.iter().map(|_| Arc::default()).collect();
        let at = sprites.iter().map(|&(_, x, y)| (x, y)).collect();
        Battery {
            sprites: sprites.into_iter().map(|(sprite, _, _)| sprite).collect(),
            at,
            render,
            current,
            spares,
            times: RenderTimes::default(),
        }
    }

    pub fn len(&self) -> usize {
        self.sprites.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sprites.is_empty()
    }

    /// Sprite `index` and its position.
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn sprite(&self, index: usize) -> (&Sprite, (i32, i32)) {
        (&self.sprites[index], self.at[index])
    }

    /// The current broadsides, one per sprite.
    pub fn broadsides(&self) -> Vec<Arc<Broadside>> {
        self.current.clone()
    }

    /// Puts sprite `index` at `x`, `y` and re-renders it, unless it is there
    /// already. Returns whether it moved. Nothing is fired differently until
    /// [`publish`](Battery::publish).
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn place(&mut self, index: usize, x: i32, y: i32) -> bool {
        if self.at[index] == (x, y) {
            return false;
        }
        self.at[index] = (x, y);
        let mut next = mem::take(&mut self.spares[index]);
        if Arc::get_mut(&mut next).is_none() {
            // A connection still fires it.
            next = Arc::default();
        }
        let broadside = Arc::get_mut(&mut next).expect("a new Arc has no other owner");
        let started = Instant::now();
        (self.render)(broadside, &self.sprites[index], x, y);
        let took = started.elapsed();
        self.times.count += 1;
        self.times.total += took;
        self.times.max = self.times.max.max(took);
        self.spares[index] = mem::replace(&mut self.current[index], next);
        true
    }

    /// Hands the current broadsides to the fleet.
    pub fn publish(&self, fleet: &Fleet) {
        fleet.store(self.current.clone());
    }

    /// Re-render times since the last call.
    pub fn take_times(&mut self) -> RenderTimes {
        mem::take(&mut self.times)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use pixelgischt::Color;
    use rand::SeedableRng;
    use rand::rngs::Xoshiro256PlusPlus;

    pub(crate) fn solid(width: u32, height: u32) -> Sprite {
        Sprite::new(
            width,
            height,
            vec![Some(Color::from_u32(0x123456)); (width * height) as usize],
        )
        .unwrap()
    }

    /// A 2x2 sprite at 0,0 and a 3x3 one at 5,5, on a 20x10 display.
    pub(crate) fn battery() -> Battery<impl Render> {
        let mut rng = Xoshiro256PlusPlus::seed_from_u64(1);
        Battery::new(
            vec![(solid(2, 2), 0, 0), (solid(3, 3), 5, 5)],
            move |b: &mut Broadside, s: &Sprite, x, y| b.render(s, x, y, (20, 10), &mut rng),
        )
    }

    /// The display columns a broadside draws on.
    pub(crate) fn columns(broadside: &Broadside) -> Vec<u32> {
        let text = std::str::from_utf8(broadside.bytes()).unwrap();
        let mut xs: Vec<u32> = text
            .lines()
            .map(|l| l.split(' ').nth(1).unwrap().parse().unwrap())
            .collect();
        xs.sort_unstable();
        xs.dedup();
        xs
    }

    #[test]
    fn renders_every_sprite_where_placed() {
        let battery = battery();
        assert_eq!(battery.len(), 2);
        let broadsides = battery.broadsides();
        assert_eq!(columns(&broadsides[0]), [0, 1]);
        assert_eq!(columns(&broadsides[1]), [5, 6, 7]);
        assert_eq!(battery.sprite(1).1, (5, 5));
    }

    #[test]
    fn placing_re_renders_and_publishing_stores() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let before = fleet.generation();
        assert!(battery.place(0, 4, 0));
        // Not fired until published.
        assert_eq!(fleet.generation(), before);
        battery.publish(&fleet);
        let (generation, broadsides) = fleet.load();
        assert_ne!(generation, before);
        assert_eq!(columns(&broadsides[0]), [4, 5]);
        assert_eq!(columns(&broadsides[1]), [5, 6, 7]);
        assert_eq!(battery.take_times().count, 1);
        assert_eq!(battery.take_times(), RenderTimes::default());
    }

    #[test]
    fn placing_where_it_is_does_nothing() {
        let mut battery = battery();
        let before = Arc::as_ptr(&battery.broadsides()[1]);
        assert!(!battery.place(1, 5, 5));
        assert_eq!(Arc::as_ptr(&battery.broadsides()[1]), before);
        assert_eq!(battery.take_times().count, 0);
    }

    #[test]
    fn broadsides_are_reused_once_no_connection_fires_them() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let first = Arc::as_ptr(&battery.current[0]);
        battery.place(0, 1, 0);
        battery.publish(&fleet);
        battery.place(0, 2, 0);
        battery.publish(&fleet);
        // Nobody held the first broadside any more: it was rendered into.
        assert_eq!(Arc::as_ptr(&battery.current[0]), first);
        // A connection still holding one gets it left alone.
        let (_, held) = fleet.load();
        let held_ptr = Arc::as_ptr(&held[0]);
        battery.place(0, 3, 0);
        battery.publish(&fleet);
        battery.place(0, 4, 0);
        battery.publish(&fleet);
        assert_ne!(Arc::as_ptr(&battery.current[0]), held_ptr);
        assert_eq!(columns(&held[0]), [2, 3]);
    }
}
