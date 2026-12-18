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
//! longer covers, sent once as a salvo with the next publish (see
//! [`Fleet`]), in the colour of the world beneath (ADR 26) where there is
//! one, else in the background colour. A pixel once sent stays until something else is
//! drawn over it, so once is enough. A pixel another sprite covers is left
//! out of the wake: that sprite sends it.
//!
//! A sprite **left behind** (ADR 41) leaves no wake: its pixels go out once
//! with the next publish, in its own colours, and stay until something
//! else is drawn over them. Where a live sprite covers them, that sprite
//! sends the pixel, as with a wake.
//!
//! Where sprites overlap, only the topmost sends a pixel (ADR 12): each is
//! rendered without what sprites of a higher [rank](Battery::rank) cover.
//! When a sprite changes, those below it that it covered or covers now are
//! rendered again with the next publish.
//!
//! Next to the sprites, the battery fires the light: what lanterns light
//! of the world (ADR 26), rendered by [`crate::world`] into
//! [`light`](Battery::light).

use std::borrow::Cow;
use std::collections::HashMap;
use std::mem;
use std::sync::Arc;
use std::time::{Duration, Instant};

use pixelgischt::{Broadside, Color, Image};
use rand::rngs::Xoshiro256PlusPlus;

use crate::fleet::Fleet;

/// How sprites are rendered: display size and the random order.
#[derive(Clone, Debug)]
pub struct Painter {
    pub display: (u32, u32),
    pub rng: Xoshiro256PlusPlus,
}

impl Painter {
    fn sprite(&mut self, broadside: &mut Broadside, image: &Image, x: i32, y: i32) {
        broadside.render(image, x, y, self.display, &mut self.rng);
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
    /// Per sprite: its rank; of overlapping sprites the highest is seen,
    /// of equal ranks the later sprite.
    ranks: Vec<u64>,
    /// Per sprite: whether to render it again with the next publish, as what
    /// covers it changed.
    dirty: Vec<bool>,
    /// Pixels left since the last publish, with the sprite that left them.
    wake: Vec<(usize, u32, u32)>,
    /// Pixels of sprites left behind since the last publish, in their
    /// colours, the later over the earlier.
    behind: HashMap<(u32, u32), Color>,
    /// What the lanterns light, and its spare.
    light: Arc<Broadside>,
    light_spare: Arc<Broadside>,
    times: RenderTimes,
}

/// The display area an image at a place may draw on: left, top, right and
/// bottom, the last two exclusive.
type Area = (i64, i64, i64, i64);

fn area(image: &Image, at: Option<(i32, i32)>) -> Option<Area> {
    let (x, y) = at?;
    let (x, y) = (i64::from(x), i64::from(y));
    Some((
        x,
        y,
        x + i64::from(image.width()),
        y + i64::from(image.height()),
    ))
}

fn overlap(a: Area, b: Area) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

impl Battery {
    /// Renders every sprite where it is placed, as `(image, x, y)`. Wakes
    /// are drawn in `background`.
    pub fn new(sprites: Vec<(Image, i32, i32)>, painter: Painter, background: Color) -> Battery {
        let count = sprites.len();
        let mut battery = Battery {
            painter,
            background,
            at: sprites.iter().map(|&(_, x, y)| Some((x, y))).collect(),
            spares: vec![Arc::default(); count],
            images: sprites.into_iter().map(|(image, _, _)| image).collect(),
            current: vec![Arc::default(); count],
            ranks: vec![0; count],
            dirty: vec![false; count],
            wake: Vec::new(),
            behind: HashMap::new(),
            light: Arc::default(),
            light_spare: Arc::default(),
            times: RenderTimes::default(),
        };
        for index in 0..count {
            battery.render(index);
        }
        battery.times = RenderTimes::default();
        battery
    }

    /// Adds a sprite showing `image` at `x`, `y` and renders it, with rank 0;
    /// returns its index. Like [`place`](Battery::place), it is fired only
    /// after [`publish`](Battery::publish).
    pub fn add(&mut self, image: Image, x: i32, y: i32) -> usize {
        self.add_ranked(image, x, y, 0)
    }

    /// Like [`add`](Battery::add), with rank `rank`.
    pub fn add_ranked(&mut self, image: Image, x: i32, y: i32, rank: u64) -> usize {
        self.images.push(image);
        self.at.push(Some((x, y)));
        self.current.push(Arc::default());
        self.spares.push(Arc::default());
        self.ranks.push(rank);
        self.dirty.push(false);
        let index = self.images.len() - 1;
        self.render(index);
        self.shade(index, area(&self.images[index], self.at[index]));
        index
    }

    /// Gives sprite `index` the rank `rank`: of overlapping sprites, the one
    /// with the highest rank is seen. Takes effect with the next publish.
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn rank(&mut self, index: usize, rank: u64) {
        if self.ranks[index] == rank {
            return;
        }
        self.ranks[index] = rank;
        self.dirty[index] = true;
        // Whatever it overlaps may gain or lose pixels.
        if let Some(mine) = area(&self.images[index], self.at[index]) {
            for other in 0..self.images.len() {
                if area(&self.images[other], self.at[other]).is_some_and(|a| overlap(a, mine)) {
                    self.dirty[other] = true;
                }
            }
        }
    }

    /// The rank of sprite `index`.
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn rank_of(&self, index: usize) -> u64 {
        self.ranks[index]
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

    /// The current broadsides, one per sprite, then the light, if any.
    pub fn broadsides(&self) -> Vec<Arc<Broadside>> {
        let mut broadsides = self.current.clone();
        if !self.light.is_empty() {
            broadsides.push(Arc::clone(&self.light));
        }
        broadsides
    }

    /// Renders the light anew: `render` gets the broadside to render into,
    /// the random order, the display's size and what the sprites cover.
    /// Fired after the next publish.
    pub fn light(
        &mut self,
        render: impl FnOnce(&mut Broadside, &mut Xoshiro256PlusPlus, (u32, u32), &Cover<'_>),
    ) {
        let started = Instant::now();
        let mut next = mem::take(&mut self.light_spare);
        if Arc::get_mut(&mut next).is_none() {
            next = Arc::default();
        }
        let broadside = Arc::get_mut(&mut next).expect("a spare has no other owner");
        let cover = Cover {
            images: &self.images,
            at: &self.at,
        };
        render(
            broadside,
            &mut self.painter.rng,
            self.painter.display,
            &cover,
        );
        self.light_spare = mem::replace(&mut self.light, next);
        self.times.add(started.elapsed());
    }

    /// The light as rendered last.
    pub fn lit(&self) -> &Broadside {
        &self.light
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
        self.render(index);
        let image = &self.images[index];
        let (before, after) = (area(image, old), area(image, self.at[index]));
        self.shade(index, before);
        self.shade(index, after);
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
        let before = area(&self.images[index], old);
        self.images[index] = image;
        self.at[index] = Some((x, y));
        self.render(index);
        self.shade(index, before);
        self.shade(index, area(&self.images[index], self.at[index]));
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
        self.render(index);
        self.shade(index, area(&self.images[index], Some(old)));
        true
    }

    /// Leaves sprite `index` behind where it is (ADR 41): all of it goes
    /// out once with the next publish, in its own colours, and none of it
    /// joins the wake. Returns whether it was there.
    /// [`place`](Battery::place) brings it back.
    ///
    /// # Panics
    ///
    /// If there is no sprite `index`.
    pub fn leave_behind(&mut self, index: usize) -> bool {
        let Some((ox, oy)) = self.at[index].take() else {
            return false;
        };
        let (width, height) = self.painter.display;
        for (sx, sy, color) in self.images[index].drawn() {
            let x = i64::from(ox) + i64::from(sx);
            let y = i64::from(oy) + i64::from(sy);
            if let (Ok(x), Ok(y)) = (u32::try_from(x), u32::try_from(y))
                && x < width
                && y < height
            {
                self.behind.insert((x, y), color);
            }
        }
        self.render(index);
        self.shade(index, area(&self.images[index], Some((ox, oy))));
        true
    }

    /// Hands the current broadsides to the fleet, with the wake since the
    /// last publish as a salvo in the background colour, and the pixels of
    /// sprites left behind in theirs.
    pub fn publish(&mut self, fleet: &Fleet) {
        self.publish_over(fleet, |_, _| None);
    }

    /// As [`publish`](Battery::publish), over a world: a wake pixel takes
    /// `world`'s colour there, and the background colour only where it has
    /// none.
    pub fn publish_over(&mut self, fleet: &Fleet, world: impl Fn(u32, u32) -> Option<Color>) {
        for index in 0..self.images.len() {
            if self.dirty[index] {
                self.render(index);
            }
        }
        let (images, at, color) = (&self.images, &self.at, self.background);
        let covered = |x, y| {
            images
                .iter()
                .zip(at)
                .any(|(image, &at)| covers(image, at, x, y))
        };
        let behind = mem::take(&mut self.behind);
        // A pixel left and covered since, by this sprite or another, is that
        // sprite's to send; one a sprite left behind covers is that one's.
        let mut lines: Vec<(u32, u32, Color)> = self
            .wake
            .drain(..)
            .filter(|&(_, x, y)| !covered(x, y) && !behind.contains_key(&(x, y)))
            .map(|(_, x, y)| (x, y, world(x, y).unwrap_or(color)))
            .collect();
        lines.extend(
            behind
                .into_iter()
                .filter(|&((x, y), _)| !covered(x, y))
                .map(|((x, y), color)| (x, y, color)),
        );
        let salvo = (!lines.is_empty()).then(|| {
            let mut salvo = Broadside::new();
            salvo.render_lines(lines, &mut self.painter.rng);
            Arc::new(salvo)
        });
        fleet.store(self.broadsides(), salvo);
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
            self.wake.push((index, x, y));
        }
    }

    /// Renders sprite `index` where it is, without what sprites above it
    /// cover; empty once removed.
    fn render(&mut self, index: usize) {
        self.dirty[index] = false;
        let mut next = self.spare(index);
        let broadside = Arc::get_mut(&mut next).expect("a spare has no other owner");
        match self.at[index] {
            Some((x, y)) => {
                let started = Instant::now();
                let visible = visible(&self.images, &self.at, &self.ranks, index);
                self.painter.sprite(broadside, &visible, x, y);
                self.times.add(started.elapsed());
            }
            None => broadside.render_lines([], &mut self.painter.rng),
        }
        self.put(index, next);
    }

    /// Sprite `index` covered `area` or covers it now: the sprites below it
    /// there are rendered again with the next publish.
    fn shade(&mut self, index: usize, area: Option<Area>) {
        let Some(changed) = area else {
            return;
        };
        for other in 0..self.images.len() {
            if other != index
                && !above(&self.ranks, other, index)
                && self::area(&self.images[other], self.at[other])
                    .is_some_and(|a| overlap(a, changed))
            {
                self.dirty[other] = true;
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

/// What the battery's sprites cover of the display.
pub struct Cover<'a> {
    images: &'a [Image],
    at: &'a [Option<(i32, i32)>],
}

impl<'a> Cover<'a> {
    /// The sprites on the display, each with where it is.
    pub fn sprites(&self) -> impl Iterator<Item = (&'a Image, i32, i32)> + use<'a> {
        self.images
            .iter()
            .zip(self.at)
            .filter_map(|(image, at)| at.map(|(x, y)| (image, x, y)))
    }
}

/// Whether sprite `other` lies above sprite `index`, by `ranks`.
fn above(ranks: &[u64], other: usize, index: usize) -> bool {
    (ranks[other], other) > (ranks[index], index)
}

/// The image of sprite `index` without the pixels sprites above it cover,
/// for sprites showing `images` at `at` with `ranks`.
fn visible<'a>(
    images: &'a [Image],
    at: &[Option<(i32, i32)>],
    ranks: &[u64],
    index: usize,
) -> Cow<'a, Image> {
    let image = &images[index];
    let Some(mine) = area(image, at[index]) else {
        return Cow::Borrowed(image);
    };
    let covering: Vec<usize> = (0..images.len())
        .filter(|&other| other != index && above(ranks, other, index))
        .filter(|&other| area(&images[other], at[other]).is_some_and(|a| overlap(a, mine)))
        .collect();
    if covering.is_empty() {
        return Cow::Borrowed(image);
    }
    let pixels = (0..image.height())
        .flat_map(|sy| (0..image.width()).map(move |sx| (sx, sy)))
        .map(|(sx, sy)| {
            let color = image.get(sx, sy)?;
            let (x, y) = (mine.0 + i64::from(sx), mine.1 + i64::from(sy));
            let hidden = match (u32::try_from(x), u32::try_from(y)) {
                (Ok(x), Ok(y)) => covering
                    .iter()
                    .any(|&other| covers(&images[other], at[other], x, y)),
                // Off the display: nothing to send anyway.
                _ => false,
            };
            (!hidden).then_some(color)
        })
        .collect();
    Cow::Owned(
        Image::new(image.width(), image.height(), pixels).expect("the same size as the image"),
    )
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

    fn painter() -> Painter {
        Painter {
            display: (20, 10),
            rng: Xoshiro256PlusPlus::seed_from_u64(1),
        }
    }

    /// A 2x2 sprite at 0,0 and a 3x3 one at 5,5, on a 20x10 display.
    pub(crate) fn battery() -> Battery {
        Battery::new(
            vec![(solid(2, 2), 0, 0), (solid(3, 3), 5, 5)],
            painter(),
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
    fn a_wake_takes_the_world_beneath_where_there_is_one() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        // Off the 2x2 sprite at 0,0 and the 3x3 at 5,5: the first moves
        // onto the second's corner, which keeps that pixel covered.
        battery.place(0, 4, 4);
        battery.remove(1);
        let since = fleet.generation();
        // The world has a colour in the top rows only.
        battery.publish_over(&fleet, |_, y| (y < 1).then(|| Color::from_u32(0xff0000)));
        let (_, _, salvos) = fleet.load_since(since);
        let mut colors: HashMap<(u32, u32), String> = HashMap::new();
        for salvo in salvos {
            for ((x, y, color), n) in pixels(&salvo) {
                assert_eq!(n, 1);
                colors.insert((x, y), color);
            }
        }
        assert_eq!(colors[&(0, 0)], "ff0000");
        assert_eq!(colors[&(1, 0)], "ff0000");
        assert_eq!(colors[&(0, 1)], "000000");
        assert_eq!(colors[&(7, 7)], "000000");
        // Covered by the moved sprite again: that sprite sends it.
        assert!(!colors.contains_key(&(5, 5)));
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
    fn pixels_outside_the_display_leave_no_wake() {
        // Half off the display at the left.
        let mut battery = Battery::new(vec![(solid(4, 1), -2, 0)], painter(), Color::BLACK);
        let fleet = Fleet::new(battery.broadsides());
        battery.place(0, 10, 0);
        assert_eq!(salvo(&mut battery, &fleet), [(0, 0), (1, 0)]);
    }

    /// Publishes and returns the salvos' pixels with their colours, each
    /// sent once.
    fn salvo_colours(battery: &mut Battery, fleet: &Fleet) -> Vec<(u32, u32, String)> {
        let since = fleet.generation();
        battery.publish(fleet);
        let (_, _, salvos) = fleet.load_since(since);
        let mut lines = Vec::new();
        for salvo in salvos {
            for (line, n) in pixels(&salvo) {
                assert_eq!(n, 1, "{line:?} once");
                lines.push(line);
            }
        }
        lines.sort_unstable();
        lines
    }

    #[test]
    fn a_sprite_left_behind_is_sent_once_in_its_colours_without_a_wake() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        assert!(battery.leave_behind(0));
        let colour = "123456".to_string();
        assert_eq!(
            salvo_colours(&mut battery, &fleet),
            [
                (0, 0, colour.clone()),
                (0, 1, colour.clone()),
                (1, 0, colour.clone()),
                (1, 1, colour)
            ]
        );
        // Not fired any more, and nothing left to send.
        assert!(battery.broadsides()[0].is_empty());
        assert_eq!(battery.sprite(0).1, None);
        assert!(salvo_colours(&mut battery, &fleet).is_empty());
        // Gone already: nothing to leave.
        assert!(!battery.leave_behind(0));
        // Brought back, it moves and leaves its wake as before.
        battery.place(0, 10, 0);
        salvo_colours(&mut battery, &fleet);
        battery.place(0, 12, 0);
        assert_eq!(
            salvo(&mut battery, &fleet),
            [(10, 0), (10, 1), (11, 0), (11, 1)]
        );
    }

    #[test]
    fn what_is_left_behind_stays_on_the_display_and_under_the_sprites() {
        let red = Image::new(2, 1, vec![Some(Color::from_u32(0xff0000)); 2]).unwrap();
        // Half off the display at the left; a sprite moving off 3,0 and 4,0;
        // a sprite covering 9,0 and the one to leave there.
        let mut battery = Battery::new(
            vec![
                (solid(4, 1), -2, 0),
                (solid(2, 1), 3, 0),
                (red.clone(), 4, 0),
                (solid(1, 1), 9, 0),
                (red, 8, 0),
            ],
            painter(),
            Color::BLACK,
        );
        battery.rank(3, 1);
        let fleet = Fleet::new(battery.broadsides());
        battery.leave_behind(0);
        battery.place(1, 3, 5);
        battery.leave_behind(2);
        battery.leave_behind(4);
        let (red, solid, black) = ("ff0000", "123456", "000000");
        let line = |x, y, c: &str| (x, y, c.to_string());
        assert_eq!(
            salvo_colours(&mut battery, &fleet),
            [
                // Only what lies on the display.
                line(0, 0, solid),
                line(1, 0, solid),
                // The wake at 3,0; at 4,0 what was left behind.
                line(3, 0, black),
                line(4, 0, red),
                line(5, 0, red),
                // 9,0 stays the covering sprite's.
                line(8, 0, red),
            ]
        );
        // The covering sprite still sends 9,0.
        assert_eq!(drawn(&battery.broadsides()[3]), [(9, 0)]);
    }

    #[test]
    fn a_sprite_below_one_left_behind_sends_what_it_covered() {
        let (mut battery, fleet) = overlapping();
        assert!(!drawn(&battery.broadsides()[0]).contains(&(2, 0)));
        battery.leave_behind(1);
        salvo_colours(&mut battery, &fleet);
        assert_eq!(drawn(&battery.broadsides()[0]), [(0, 0), (1, 0), (2, 0)]);
    }

    /// The display pixels a broadside draws.
    fn drawn(broadside: &Broadside) -> Vec<(u32, u32)> {
        let mut xy: Vec<(u32, u32)> = pixels(broadside).keys().map(|k| (k.0, k.1)).collect();
        xy.sort_unstable();
        xy
    }

    /// Two 3x1 sprites on a 20x10 display: `low` at 0,0 and `high` at 2,0,
    /// overlapping at 2,0.
    fn overlapping() -> (Battery, Fleet) {
        let battery = Battery::new(
            vec![(solid(3, 1), 0, 0), (solid(3, 1), 2, 0)],
            painter(),
            Color::BLACK,
        );
        let fleet = Fleet::new(battery.broadsides());
        (battery, fleet)
    }

    #[test]
    fn only_the_topmost_sprite_sends_a_pixel() {
        let (mut battery, fleet) = overlapping();
        // The same rank: the later slot is on top.
        let broadsides = battery.broadsides();
        assert_eq!(drawn(&broadsides[0]), [(0, 0), (1, 0)]);
        assert_eq!(drawn(&broadsides[1]), [(2, 0), (3, 0), (4, 0)]);
        // Ranked higher, the first is on top.
        battery.rank(0, 1);
        assert_eq!(salvo(&mut battery, &fleet), []);
        let (_, broadsides) = fleet.load();
        assert_eq!(drawn(&broadsides[0]), [(0, 0), (1, 0), (2, 0)]);
        assert_eq!(drawn(&broadsides[1]), [(3, 0), (4, 0)]);
        assert_eq!(battery.rank_of(0), 1);
    }

    #[test]
    fn a_sprite_moving_off_another_gives_back_what_it_covered() {
        let (mut battery, fleet) = overlapping();
        battery.place(1, 6, 0);
        // The pixel it covered is the lower sprite's again: no wake there.
        assert_eq!(salvo(&mut battery, &fleet), [(3, 0), (4, 0)]);
        let (_, broadsides) = fleet.load();
        assert_eq!(drawn(&broadsides[0]), [(0, 0), (1, 0), (2, 0)]);
        // Moving onto it, the lower sprite gives up what is covered.
        battery.place(1, 1, 0);
        assert_eq!(salvo(&mut battery, &fleet), [(6, 0), (7, 0), (8, 0)]);
        let (_, broadsides) = fleet.load();
        assert_eq!(drawn(&broadsides[0]), [(0, 0)]);
        assert_eq!(drawn(&broadsides[1]), [(1, 0), (2, 0), (3, 0)]);
    }

    #[test]
    fn a_lower_sprite_moving_under_another_stays_below() {
        let (mut battery, fleet) = overlapping();
        battery.place(0, 3, 0);
        assert_eq!(salvo(&mut battery, &fleet), [(0, 0), (1, 0)]);
        let (_, broadsides) = fleet.load();
        assert_eq!(drawn(&broadsides[0]), [(5, 0)]);
        assert_eq!(drawn(&broadsides[1]), [(2, 0), (3, 0), (4, 0)]);
    }

    #[test]
    fn removing_or_changing_the_top_sprite_uncovers_the_lower() {
        let (mut battery, fleet) = overlapping();
        // A narrower image no longer covers 2,0.
        let mut narrow = solid(3, 1)
            .drawn()
            .map(|(_, _, c)| Some(c))
            .collect::<Vec<_>>();
        narrow[0] = None;
        battery.show(1, Image::new(3, 1, narrow).unwrap(), 2, 0);
        assert_eq!(salvo(&mut battery, &fleet), []);
        assert_eq!(drawn(&fleet.load().1[0]), [(0, 0), (1, 0), (2, 0)]);
        battery.show(1, solid(3, 1), 2, 0);
        salvo(&mut battery, &fleet);
        assert_eq!(drawn(&fleet.load().1[0]), [(0, 0), (1, 0)]);
        battery.remove(1);
        assert_eq!(salvo(&mut battery, &fleet), [(3, 0), (4, 0)]);
        assert_eq!(drawn(&fleet.load().1[0]), [(0, 0), (1, 0), (2, 0)]);
    }

    #[test]
    fn sprites_far_apart_are_not_rendered_again() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        battery.take_times();
        battery.place(1, 10, 5);
        battery.rank(1, 7);
        salvo(&mut battery, &fleet);
        // The moved sprite twice (placed, then ranked), the other not at all.
        assert_eq!(battery.take_times().count, 2);
    }
}
