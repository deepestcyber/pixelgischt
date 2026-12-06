//! The battery: the sailor's sprites, where they are, their broadsides, and
//! the wakes they leave behind.
//!
//! Placing a sprite somewhere else re-renders its broadside aside, while the
//! old one is still fired; [`publish`](Battery::publish) hands the new set
//! to the [`Fleet`]. Who says where sprites go is not the battery's concern:
//! a test movement ([`crate::mover`]) or the captain
//! ([`crate::captain`]).
//!
//! A sprite that moves or is removed leaves its **wake**: the pixels it no
//! longer covers, sent once in the background colour as a salvo with the next
//! publish (see [`Fleet`]). A pixel once sent stays until something else is
//! drawn over it, so once is enough. Should a wake hit another sprite, that
//! one is drawn again in its next round anyway.

use std::mem;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pixelgischt::{Broadside, Color, Image, Poi, poi};
use rand::rngs::Xoshiro256PlusPlus;

use crate::fleet::Fleet;

/// How sprites are rendered: display size, points of interest and the random
/// order.
#[derive(Clone, Debug)]
pub struct Painter {
    pub display: (u32, u32),
    /// Without points of interest, every pixel counts the same.
    pub pois: Vec<Poi>,
    /// How often a pixel of full weight appears per round.
    pub peak: u32,
    pub rng: Xoshiro256PlusPlus,
}

impl Painter {
    fn sprite(&mut self, broadside: &mut Broadside, image: &Image, x: i32, y: i32) {
        broadside.render_weighted(
            image,
            x,
            y,
            self.display,
            &self.pois,
            self.peak,
            &mut self.rng,
        );
    }

    /// Weight of a display pixel, as rendering gives it.
    fn weight(&self, x: u32, y: u32) -> f64 {
        if self.pois.is_empty() {
            1.0
        } else {
            poi::weight(&self.pois, i64::from(x), i64::from(y))
        }
    }
}

/// Re-render times since they were last taken.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderTimes {
    pub count: u32,
    pub total: Duration,
    pub max: Duration,
}

impl RenderTimes {
    fn add(&mut self, took: Duration) {
        self.count += 1;
        self.total += took;
        self.max = self.max.max(took);
    }
}

pub struct Battery {
    painter: Painter,
    /// Colour of the wakes.
    background: Color,
    /// Per sprite: the image it shows.
    images: Vec<Image>,
    /// Per sprite: where it is, `None` once removed.
    at: Vec<Option<(i32, i32)>>,
    /// The broadsides published, one per sprite.
    current: Vec<Arc<Broadside>>,
    /// The broadsides published before those, rendered into again once no
    /// connection holds them any more.
    spares: Vec<Arc<Broadside>>,
    /// Pixels left since the last publish, with the sprite that left them.
    wake: Vec<(usize, u32, u32)>,
    times: RenderTimes,
}

impl Battery {
    /// Renders every sprite where it is placed, as `(image, x, y)`. Wakes
    /// are drawn in `background`.
    pub fn new(
        sprites: Vec<(Image, i32, i32)>,
        mut painter: Painter,
        background: Color,
    ) -> Battery {
        let current = sprites
            .iter()
            .map(|(image, x, y)| {
                let mut broadside = Broadside::new();
                painter.sprite(&mut broadside, image, *x, *y);
                Arc::new(broadside)
            })
            .collect();
        Battery {
            painter,
            background,
            at: sprites.iter().map(|&(_, x, y)| Some((x, y))).collect(),
            spares: sprites.iter().map(|_| Arc::default()).collect(),
            images: sprites.into_iter().map(|(image, _, _)| image).collect(),
            current,
            wake: Vec::new(),
            times: RenderTimes::default(),
        }
    }

    /// Adds a sprite showing `image` at `x`, `y` and renders it; returns its index. Like
    /// [`place`](Battery::place), it is fired only after
    /// [`publish`](Battery::publish).
    pub fn add(&mut self, image: Image, x: i32, y: i32) -> usize {
        let mut broadside = Broadside::new();
        let started = Instant::now();
        self.painter.sprite(&mut broadside, &image, x, y);
        self.times.add(started.elapsed());
        self.images.push(image);
        self.at.push(Some((x, y)));
        self.current.push(Arc::new(broadside));
        self.spares.push(Arc::default());
        self.images.len() - 1
    }

    pub fn len(&self) -> usize {
        self.images.len()
    }

    pub fn is_empty(&self) -> bool {
        self.images.is_empty()
    }

    /// The image of sprite `index` and where it is, `None` once removed.
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn sprite(&self, index: usize) -> (&Image, Option<(i32, i32)>) {
        (&self.images[index], self.at[index])
    }

    /// The current broadsides, one per sprite.
    pub fn broadsides(&self) -> Vec<Arc<Broadside>> {
        self.current.clone()
    }

    /// Puts sprite `index` at `x`, `y` and re-renders it, unless it is there
    /// already. What it no longer covers joins the wake. Returns whether it
    /// moved. Nothing is fired differently until
    /// [`publish`](Battery::publish).
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn place(&mut self, index: usize, x: i32, y: i32) -> bool {
        let old = self.at[index];
        if old == Some((x, y)) {
            return false;
        }
        self.at[index] = Some((x, y));
        self.leave(index, old);
        let mut next = self.spare(index);
        let broadside = Arc::get_mut(&mut next).expect("a spare has no other owner");
        let started = Instant::now();
        self.painter.sprite(broadside, &self.images[index], x, y);
        self.times.add(started.elapsed());
        self.put(index, next);
        true
    }

    /// Makes sprite `index` show `image` at `x`, `y` and re-renders it,
    /// whether it was there or removed. What the old image covered and the
    /// new one does not joins the wake.
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn show(&mut self, index: usize, image: Image, x: i32, y: i32) {
        // All of the old image leaves; what the new one covers again is
        // sorted out when publishing.
        let old = self.at[index].take();
        self.leave(index, old);
        self.images[index] = image;
        self.at[index] = Some((x, y));
        let mut next = self.spare(index);
        let broadside = Arc::get_mut(&mut next).expect("a spare has no other owner");
        let started = Instant::now();
        self.painter.sprite(broadside, &self.images[index], x, y);
        self.times.add(started.elapsed());
        self.put(index, next);
    }

    /// Takes sprite `index` off the display: all of it joins the wake.
    /// Returns whether it was there. [`place`](Battery::place) brings it
    /// back.
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn remove(&mut self, index: usize) -> bool {
        let Some(old) = self.at[index].take() else {
            return false;
        };
        self.leave(index, Some(old));
        let mut next = self.spare(index);
        let broadside = Arc::get_mut(&mut next).expect("a spare has no other owner");
        broadside.render_lines([], &mut self.painter.rng);
        self.put(index, next);
        true
    }

    /// Hands the current broadsides to the fleet, with the wake since the
    /// last publish as a salvo.
    pub fn publish(&mut self, fleet: &Fleet) {
        let (images, at, color) = (&self.images, &self.at, self.background);
        // A pixel left and covered again since stays the sprite's.
        let lines: Vec<(u32, u32, Color)> = self
            .wake
            .drain(..)
            .filter(|&(i, x, y)| !covers(&images[i], at[i], x, y))
            .map(|(_, x, y)| (x, y, color))
            .collect();
        let salvo = (!lines.is_empty()).then(|| {
            let mut salvo = Broadside::new();
            salvo.render_lines(lines, &mut self.painter.rng);
            Arc::new(salvo)
        });
        fleet.store(self.current.clone(), salvo);
    }

    /// Re-render times since the last call.
    pub fn take_times(&mut self) -> RenderTimes {
        mem::take(&mut self.times)
    }

    /// Sprite `index` was at `old` and is now where `self.at` says: the
    /// pixels it no longer covers join the wake.
    fn leave(&mut self, index: usize, old: Option<(i32, i32)>) {
        let Some((ox, oy)) = old else {
            return;
        };
        let image = &self.images[index];
        let at = self.at[index];
        let (width, height) = self.painter.display;
        for (sx, sy, _) in image.drawn() {
            let x = i64::from(ox) + i64::from(sx);
            let y = i64::from(oy) + i64::from(sy);
            let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y)) else {
                continue;
            };
            if x >= width || y >= height || covers(image, at, x, y) {
                continue;
            }
            // A pixel never sent needs no clearing.
            if self.painter.weight(x, y) > 0.0 {
                self.wake.push((index, x, y));
            }
        }
    }

    /// The spare broadside of `slot` to render into, or a new one if a
    /// connection still fires the spare.
    fn spare(&mut self, slot: usize) -> Arc<Broadside> {
        let mut next = mem::take(&mut self.spares[slot]);
        if Arc::get_mut(&mut next).is_none() {
            next = Arc::default();
        }
        next
    }

    /// Makes `next` the current broadside of `slot`, keeping the old one as
    /// spare.
    fn put(&mut self, slot: usize, next: Arc<Broadside>) {
        self.spares[slot] = mem::replace(&mut self.current[slot], next);
    }
}

/// Whether `image` at `at` draws the display pixel `x`, `y`.
fn covers(image: &Image, at: Option<(i32, i32)>, x: u32, y: u32) -> bool {
    let Some((ax, ay)) = at else {
        return false;
    };
    let sx = i64::from(x) - i64::from(ax);
    let sy = i64::from(y) - i64::from(ay);
    match (u32::try_from(sx), u32::try_from(sy)) {
        (Ok(sx), Ok(sy)) if sx < image.width() && sy < image.height() => {
            image.get(sx, sy).is_some()
        }
        _ => false,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rand::SeedableRng;
    use std::collections::HashMap;

    pub(crate) fn solid(width: u32, height: u32) -> Image {
        Image::new(
            width,
            height,
            vec![Some(Color::from_u32(0x123456)); (width * height) as usize],
        )
        .unwrap()
    }

    fn painter(pois: Vec<Poi>, peak: u32) -> Painter {
        Painter {
            display: (20, 10),
            pois,
            peak,
            rng: Xoshiro256PlusPlus::seed_from_u64(1),
        }
    }

    /// A 2x2 sprite at 0,0 and a 3x3 one at 5,5, on a 20x10 display.
    pub(crate) fn battery() -> Battery {
        Battery::new(
            vec![(solid(2, 2), 0, 0), (solid(3, 3), 5, 5)],
            painter(Vec::new(), 1),
            Color::BLACK,
        )
    }

    /// The pixels a broadside draws, with how often each appears.
    fn pixels(broadside: &Broadside) -> HashMap<(u32, u32, String), usize> {
        let mut counts = HashMap::new();
        for line in std::str::from_utf8(broadside.bytes()).unwrap().lines() {
            let f: Vec<&str> = line.split(' ').collect();
            let key = (
                f[1].parse().unwrap(),
                f[2].parse().unwrap(),
                f[3].to_string(),
            );
            *counts.entry(key).or_default() += 1;
        }
        counts
    }

    /// The display columns a broadside draws on.
    pub(crate) fn columns(broadside: &Broadside) -> Vec<u32> {
        let mut xs: Vec<u32> = pixels(broadside).keys().map(|k| k.0).collect();
        xs.sort_unstable();
        xs.dedup();
        xs
    }

    /// Publishes and returns the salvo's pixels, each once and black, sorted.
    pub(crate) fn salvo(battery: &mut Battery, fleet: &Fleet) -> Vec<(u32, u32)> {
        let since = fleet.generation();
        battery.publish(fleet);
        let (_, _, salvos) = fleet.load_since(since);
        let mut xy = Vec::new();
        for salvo in salvos {
            for ((x, y, color), n) in pixels(&salvo) {
                assert_eq!((color.as_str(), n), ("000000", 1));
                xy.push((x, y));
            }
        }
        xy.sort_unstable();
        xy
    }

    #[test]
    fn renders_every_sprite_where_placed() {
        let battery = battery();
        assert_eq!(battery.len(), 2);
        let broadsides = battery.broadsides();
        assert_eq!(columns(&broadsides[0]), [0, 1]);
        assert_eq!(columns(&broadsides[1]), [5, 6, 7]);
        assert_eq!(battery.sprite(1).1, Some((5, 5)));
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
    fn added_sprites_are_fired_after_publishing() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        assert_eq!(battery.add(solid(1, 1), 10, 2), 2);
        assert_eq!(battery.len(), 3);
        assert_eq!(battery.sprite(2).1, Some((10, 2)));
        assert_eq!(fleet.load().1.len(), 2);
        // Leaves no wake: nothing was there before.
        assert_eq!(salvo(&mut battery, &fleet), []);
        let (_, broadsides) = fleet.load();
        assert_eq!(columns(&broadsides[2]), [10]);
        // Moves and leaves its wake like the others.
        assert!(battery.place(2, 11, 2));
        assert_eq!(salvo(&mut battery, &fleet), [(10, 2)]);
        assert_eq!(battery.take_times().count, 2);
    }

    #[test]
    fn showing_another_image_clears_what_it_no_longer_covers() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        // The 2x2 sprite at 0,0 becomes a 1x2 one, one to the right.
        battery.show(0, solid(1, 2), 1, 0);
        assert_eq!(battery.sprite(0).0.width(), 1);
        assert_eq!(salvo(&mut battery, &fleet), [(0, 0), (0, 1)]);
        assert_eq!(columns(&fleet.load().1[0]), [1]);
        // A removed sprite shown again leaves nothing.
        battery.remove(0);
        salvo(&mut battery, &fleet);
        battery.show(0, solid(2, 2), 5, 0);
        assert_eq!(salvo(&mut battery, &fleet), []);
        assert_eq!(battery.sprite(0).1, Some((5, 0)));
        assert_eq!(battery.take_times().count, 2);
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

    #[test]
    fn a_moved_sprite_sends_what_it_left_once() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        battery.place(0, 1, 0);
        // The 2x2 sprite moved right by one: its old left column.
        assert_eq!(salvo(&mut battery, &fleet), [(0, 0), (0, 1)]);
        // Nothing left since: no salvo.
        assert_eq!(salvo(&mut battery, &fleet), []);
    }

    #[test]
    fn moves_between_publishes_add_up() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        battery.place(0, 2, 0);
        battery.place(0, 4, 0);
        battery.place(1, 5, 6);
        let left = salvo(&mut battery, &fleet);
        assert_eq!(left.len(), 8 + 3);
        // Moving back before publishing: covered again, not sent.
        battery.place(0, 6, 0);
        battery.place(0, 4, 0);
        assert_eq!(
            salvo(&mut battery, &fleet),
            [(6, 0), (6, 1), (7, 0), (7, 1)]
        );
    }

    #[test]
    fn removing_sends_all_of_a_sprite() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        assert!(battery.remove(0));
        assert!(!battery.remove(0));
        assert_eq!(battery.sprite(0).1, None);
        assert_eq!(
            salvo(&mut battery, &fleet),
            [(0, 0), (0, 1), (1, 0), (1, 1)]
        );
        assert!(fleet.load().1[0].is_empty());
        // Placed again, it is drawn and leaves nothing.
        assert!(battery.place(0, 0, 0));
        assert_eq!(salvo(&mut battery, &fleet), []);
        assert_eq!(columns(&fleet.load().1[0]), [0, 1]);
    }

    #[test]
    fn pixels_outside_the_display_or_never_sent_leave_no_wake() {
        // Half off the display at the left.
        let mut battery = Battery::new(
            vec![(solid(4, 1), -2, 0)],
            painter(Vec::new(), 1),
            Color::BLACK,
        );
        let fleet = Fleet::new(battery.broadsides());
        battery.place(0, 10, 0);
        assert_eq!(salvo(&mut battery, &fleet), [(0, 0), (1, 0)]);
        // A point of interest whose radius reaches only x 0..=1.
        let poi = Poi::new(0, 0, 5.0, 1.0).unwrap();
        let mut battery = Battery::new(
            vec![(solid(4, 1), 0, 0)],
            painter(vec![poi], 4),
            Color::BLACK,
        );
        battery.place(0, 10, 0);
        assert_eq!(salvo(&mut battery, &fleet), [(0, 0), (1, 0)]);
    }
}
