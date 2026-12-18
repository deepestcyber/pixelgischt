//! What the captain has ordered: its images, its map, its sprites with
//! their trajectories, animations and expiry, and its lanterns
//! (`docs/protocol.md`, ADR 26).
//!
//! Orders change only this state. [`Orders::step`] brings the battery in
//! line with it for a point in time on the captain's clock: where each
//! sprite is, which frame it shows, and which sprites have gone by
//! themselves. The sailor steps once per frame it renders and after each
//! batch.
//!
//! A sprite dropped (ADR 41) is drawn once more where it is at the time of
//! the drop, with the frame it shows then, and left behind in the battery:
//! no wake, no further rounds.
//!
//! Sprites drawn whole go to the battery, each in a slot of its own. Dark
//! sprites and the map are the world: stepping renders what the lanterns
//! light of it into the battery's light, anew when something there
//! changed, and at least every [`REDRAW`], so that dim pixels, rounded at
//! random, come in other places.

use std::collections::{BTreeMap, HashMap};

use pixelgischt::light::{self, Light};
use pixelgischt::motion::Animation;
use pixelgischt::protocol::{self, End, MAX_CELLS, NO_TILE, Order, SILENCE};
use pixelgischt::{Color, Image, Trajectory};

use crate::battery::Battery;
use crate::captain::CaptainError;
use crate::world::{Placed, Scene};

/// The light is rendered anew at least this often, in microseconds. A dim
/// pixel is in a rendering by chance, so it comes about as often as there
/// are renderings; ten a second let the fog, not this interval, decide how
/// far the dim light shows (plan 0006, part 6).
pub const REDRAW: u64 = 100_000;

/// How long a sprite that went by itself is remembered: orders the captain
/// sent before it knew are ignored rather than counted as errors.
const REMEMBERED: u64 = SILENCE.as_micros() as u64;

/// A sprite as the captain ordered it.
#[derive(Clone, Debug)]
struct Sprite {
    image: u32,
    frame: u32,
    layer: u16,
    trajectory: Trajectory,
    animation: Option<Animation>,
    /// When it goes by itself, and how.
    expires: Option<(u64, Going)>,
    /// Its battery slot, once drawn.
    slot: Option<usize>,
    /// What its slot shows: image, frame and position. `None` to draw anew.
    shown: Option<(u32, u32, i32, i32)>,
    /// Part of the world, seen where lanterns light it, not in a slot.
    dark: bool,
}

/// How a sprite goes by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Going {
    /// Its wake is cleared.
    Remove,
    /// It is drawn once more and left behind (ADR 41).
    Drop,
}

/// A lantern as the captain ordered it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Lantern {
    trajectory: Trajectory,
    spread: f32,
    strength: f32,
    /// The sprite it follows, `trajectory` then relative to its top left.
    follow: Option<u32>,
}

/// What the light was last rendered from: the lanterns where they were,
/// and the dark sprites by id, image, frame and position.
#[derive(Clone, Debug, Default, PartialEq)]
struct Seen {
    lanterns: Vec<light::Lantern>,
    dark: Vec<(u32, u32, u32, i32, i32)>,
}

/// The map: a grid of tiles from the display's top left, each a frame of
/// one image, the tile set (ADR 26).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Map {
    pub image: u32,
    pub columns: u32,
    pub rows: u32,
    /// Row by row, each a frame of the tile set or [`NO_TILE`].
    pub cells: Vec<u16>,
}

/// What the captain has sent so far: images by id, the map, and sprites
/// by id.
#[derive(Debug, Default)]
pub struct Orders {
    /// The frames of each image.
    images: HashMap<u32, Vec<Image>>,
    map: Option<Map>,
    sprites: HashMap<u32, Sprite>,
    /// Sprites gone by themselves, with when: orders for them are ignored
    /// for a while.
    gone: HashMap<u32, u64>,
    /// Battery slots of removed sprites, for the next new one.
    free: Vec<usize>,
    lanterns: BTreeMap<u32, Lantern>,
    /// What the light was last rendered from, and when; `None` while there
    /// is no light.
    seen: Option<(Seen, u64)>,
    /// Something the light shows changed since.
    dirty: bool,
    /// A buffer for rendering the light.
    light: Light,
}

impl Orders {
    /// Image `id` is now `frames`, unless a sprite or the map shows a frame
    /// it does not have.
    fn take_image(&mut self, id: u32, frames: Vec<Image>) -> Result<(), CaptainError> {
        let count = frames.len() as u32;
        if let Some(sprite) = self
            .sprites
            .values()
            .find(|s| s.image == id && s.frame >= count)
        {
            return Err(CaptainError::UnknownFrame {
                image: id,
                frame: sprite.frame,
            });
        }
        if let Some(map) = self.map.as_ref().filter(|m| m.image == id)
            && let Some(&tile) = map
                .cells
                .iter()
                .find(|&&t| t != NO_TILE && u32::from(t) >= count)
        {
            return Err(CaptainError::UnknownFrame {
                image: id,
                frame: u32::from(tile),
            });
        }
        self.images.insert(id, frames);
        // Sprites showing an image replaced draw it anew.
        for sprite in self.sprites.values_mut().filter(|s| s.image == id) {
            sprite.shown = None;
        }
        Ok(())
    }

    /// Takes one order of a batch in. Changes reach the battery with the next
    /// [`step`](Orders::step), but for removals. `Pong`, `Tick` and `Moved`
    /// are the caller's and change nothing here.
    pub fn carry_out(&mut self, order: Order, battery: &mut Battery) -> Result<(), CaptainError> {
        if !matches!(
            order,
            Order::Pong { .. } | Order::Tick { .. } | Order::Moved { .. }
        ) {
            self.dirty = true;
        }
        match order {
            Order::Welcome { .. } => return Err(CaptainError::WelcomeAgain),
            Order::Refused { reason } => return Err(CaptainError::Refused(reason)),
            Order::Pong { .. } | Order::Tick { .. } | Order::Moved { .. } => {}
            Order::Clear => self.abandon(battery),
            Order::Image {
                id,
                width,
                height,
                frames,
                pixels,
            } => self.take_image(id, protocol::frames(width, height, frames, &pixels)?)?,
            Order::Fill {
                id,
                width,
                height,
                colour,
            } => self.take_image(id, vec![protocol::fill(width, height, colour)?])?,
            Order::Forget { id } => {
                let mapped = self.map.as_ref().is_some_and(|m| m.image == id);
                if mapped || self.sprites.values().any(|s| s.image == id) {
                    return Err(CaptainError::ImageInUse(id));
                }
                self.images
                    .remove(&id)
                    .ok_or(CaptainError::UnknownImage(id))?;
            }
            Order::Place {
                sprite,
                image,
                frame,
                layer,
                x,
                y,
                vx,
                vy,
                t,
                dark,
            } => {
                self.frame(image, frame)?;
                finite(sprite, &[vx, vy])?;
                let slot = self.sprites.get(&sprite).and_then(|s| s.slot);
                self.gone.remove(&sprite);
                self.sprites.insert(
                    sprite,
                    Sprite {
                        image,
                        frame,
                        layer,
                        trajectory: Trajectory { x, y, vx, vy, t },
                        animation: None,
                        expires: None,
                        slot,
                        shown: None,
                        dark,
                    },
                );
            }
            Order::Move {
                sprite,
                x,
                y,
                vx,
                vy,
                t,
            } => {
                finite(sprite, &[vx, vy])?;
                if let Some(s) = self.sprite(sprite)? {
                    s.trajectory = Trajectory { x, y, vx, vy, t };
                }
            }
            Order::Frame { sprite, frame } => {
                let Some(image) = self.sprite(sprite)?.map(|s| s.image) else {
                    return Ok(());
                };
                self.frame(image, frame)?;
                let s = self.sprites.get_mut(&sprite).expect("known, just looked");
                s.frame = frame;
                s.animation = None;
            }
            Order::Animate {
                sprite,
                t,
                fps,
                end,
            } => {
                if !(fps.is_finite() && fps >= 0.0) {
                    return Err(CaptainError::BadNumber(sprite));
                }
                if let Some(s) = self.sprite(sprite)? {
                    if fps == 0.0 {
                        // Stops on the frame it shows.
                        s.animation = None;
                    } else {
                        s.frame = 0;
                        s.animation = Some(Animation { t, fps, end });
                    }
                }
            }
            Order::Expire { sprite, t } => {
                if let Some(s) = self.sprite(sprite)? {
                    s.expires = Some((t, Going::Remove));
                }
            }
            Order::Drop { sprite, t } => {
                if let Some(s) = self.sprite(sprite)? {
                    s.expires = Some((t, Going::Drop));
                }
            }
            Order::Remove { sprite } => {
                if self.sprite(sprite)?.is_some() {
                    self.take_off(sprite, battery);
                }
            }
            Order::Map {
                image,
                columns,
                rows,
                cells,
            } => {
                let size = (columns as usize).checked_mul(rows as usize);
                if size != Some(cells.len()) || cells.len() > MAX_CELLS {
                    return Err(CaptainError::MapSize {
                        columns,
                        rows,
                        cells: cells.len(),
                    });
                }
                self.frame(image, 0)?;
                for &tile in cells.iter().filter(|&&t| t != NO_TILE) {
                    self.frame(image, u32::from(tile))?;
                }
                self.map = Some(Map {
                    image,
                    columns,
                    rows,
                    cells,
                });
            }
            Order::Tile { column, row, tile } => {
                let map = self.map.as_ref().ok_or(CaptainError::NoMap)?;
                if column >= map.columns || row >= map.rows {
                    return Err(CaptainError::OutsideMap { column, row });
                }
                if tile != NO_TILE {
                    self.frame(map.image, u32::from(tile))?;
                }
                let map = self.map.as_mut().expect("there, just looked");
                let index = row as usize * map.columns as usize + column as usize;
                map.cells[index] = tile;
            }
            Order::Lantern {
                lantern,
                x,
                y,
                vx,
                vy,
                t,
                spread,
                strength,
                follow,
            } => {
                let fits = [vx, vy, spread, strength].iter().all(|v| v.is_finite())
                    && spread > 0.0
                    && strength >= 0.0;
                if !fits {
                    return Err(CaptainError::BadLantern(lantern));
                }
                self.lanterns.insert(
                    lantern,
                    Lantern {
                        trajectory: Trajectory { x, y, vx, vy, t },
                        spread,
                        strength,
                        follow,
                    },
                );
            }
            Order::Douse { lantern } => {
                self.lanterns
                    .remove(&lantern)
                    .ok_or(CaptainError::UnknownLantern(lantern))?;
            }
        }
        Ok(())
    }

    /// The map, if one is laid.
    pub fn map(&self) -> Option<&Map> {
        self.map.as_ref()
    }

    /// The map's colour at display pixel `x`, `y`: of the tile there, `None`
    /// where there is no tile, the tile is transparent or no map is laid.
    pub fn tile_at(&self, x: i64, y: i64) -> Option<Color> {
        tile_at(self.map.as_ref(), &self.images, x, y)
    }

    /// The world's colour at display pixel `x`, `y` at `now` (ADR 26): the
    /// topmost dark sprite's there, else the map's.
    pub fn world_at(&self, now: u64, x: u32, y: u32) -> Option<Color> {
        self.sprites
            .iter()
            .filter(|(_, s)| s.dark)
            .filter_map(|(&id, s)| {
                let (sx, sy) = s.trajectory.at(now);
                let image = &self.images[&s.image][s.frame as usize];
                let color = Placed {
                    image,
                    x: sx,
                    y: sy,
                }
                .get(x, y)?;
                Some((u64::from(s.layer) << 32 | u64::from(id), color))
            })
            .max_by_key(|&(rank, _)| rank)
            .map(|(_, color)| color)
            .or_else(|| self.tile_at(i64::from(x), i64::from(y)))
    }

    /// Brings the battery in line with the orders at `now` on the captain's
    /// clock: sprites gone by themselves are removed, the others drawn
    /// where they are with the frame they show. Returns whether anything
    /// changed.
    pub fn step(&mut self, now: u64, battery: &mut Battery) -> bool {
        self.gone
            .retain(|_, &mut went| now.saturating_sub(went) < REMEMBERED);
        let mut changed = false;
        // Sprites that went, how, when and on which frame.
        let mut ended = Vec::new();
        for (&id, sprite) in &mut self.sprites {
            let frames = self.images[&sprite.image].len() as u32;
            // Its animation over or its time up, whichever came first.
            let over = sprite.animation.and_then(|animation| {
                animation.frame(now, frames).is_none().then(|| {
                    let going = match animation.end {
                        End::Drop => Going::Drop,
                        _ => Going::Remove,
                    };
                    (animation.over(frames).unwrap_or(now), going)
                })
            });
            let expired = sprite.expires.filter(|&(t, _)| t <= now);
            let went = match (over, expired) {
                (Some(a), Some(b)) => Some(if b.0 < a.0 { b } else { a }),
                (a, b) => a.or(b),
            };
            if let Some((at, going)) = went {
                let last = frames.saturating_sub(1);
                let frame = sprite
                    .animation
                    .map_or(sprite.frame, |a| a.frame(at, frames).unwrap_or(last));
                ended.push((id, going, at, frame));
                continue;
            }
            if let Some(animation) = sprite.animation {
                sprite.frame = animation.frame(now, frames).expect("not over, just looked");
            }
            if sprite.dark {
                // Sent with the light: out of its slot, if it had one.
                if let Some(slot) = sprite.slot.take() {
                    battery.remove(slot);
                    self.free.push(slot);
                    sprite.shown = None;
                    changed = true;
                }
                continue;
            }
            let (x, y) = sprite.trajectory.at(now);
            let wanted = (sprite.image, sprite.frame, x, y);
            if sprite.shown == Some(wanted) {
                continue;
            }
            let picture = &self.images[&sprite.image][sprite.frame as usize];
            // Higher layers on top, then higher ids (ADR 12).
            let rank = u64::from(sprite.layer) << 32 | u64::from(id);
            if let Some(slot) = sprite.slot {
                battery.rank(slot, rank);
            }
            match (sprite.slot, sprite.shown) {
                // Same picture, elsewhere.
                (Some(slot), Some((image, frame, _, _)))
                    if (image, frame) == (sprite.image, sprite.frame) =>
                {
                    battery.place(slot, x, y);
                }
                (Some(slot), _) => battery.show(slot, picture.clone(), x, y),
                (None, _) => {
                    sprite.slot = Some(match self.free.pop() {
                        Some(slot) => {
                            battery.rank(slot, rank);
                            battery.show(slot, picture.clone(), x, y);
                            slot
                        }
                        None => battery.add_ranked(picture.clone(), x, y, rank),
                    });
                }
            }
            sprite.shown = Some(wanted);
            changed = true;
        }
        for (id, going, at, frame) in ended {
            match going {
                Going::Remove => self.take_off(id, battery),
                Going::Drop => self.leave_behind(id, at, frame, battery),
            }
            self.gone.insert(id, now);
            changed = true;
        }
        self.light_up(now, changed, battery) || changed
    }

    /// Renders the light anew if what it shows changed, the sprites drawn
    /// whole `moved`, or it is due; returns whether it did.
    fn light_up(&mut self, now: u64, moved: bool, battery: &mut Battery) -> bool {
        let seen = self.seen_at(now);
        let due = match &self.seen {
            None => !seen.lanterns.is_empty(),
            Some((before, at)) => {
                self.dirty || moved || *before != seen || now.saturating_sub(*at) >= REDRAW
            }
        };
        if !due {
            return false;
        }
        self.dirty = false;
        let mut dark: Vec<(u64, Placed<'_>)> = self
            .sprites
            .iter()
            .filter(|(_, s)| s.dark)
            .map(|(&id, s)| {
                let (x, y) = s.trajectory.at(now);
                let image = &self.images[&s.image][s.frame as usize];
                let rank = u64::from(s.layer) << 32 | u64::from(id);
                (rank, Placed { image, x, y })
            })
            .collect();
        // The topmost first (ADR 12).
        dark.sort_unstable_by_key(|&(rank, _)| std::cmp::Reverse(rank));
        let dark: Vec<Placed<'_>> = dark.into_iter().map(|(_, l)| l).collect();
        let light = &mut self.light;
        // The tile set looked up once, not for every pixel.
        let laid = self
            .map
            .as_ref()
            .and_then(|map| Some((map, self.images.get(&map.image)?)));
        let (lanterns, tiles) = (&seen.lanterns, |x: u32, y: u32| {
            let (map, tiles) = laid?;
            tile_in(map, tiles, i64::from(x), i64::from(y))
        });
        battery.light(|broadside, rng, display, cover| {
            let whole: Vec<Placed<'_>> = cover
                .sprites()
                .map(|(image, x, y)| Placed { image, x, y })
                .collect();
            Scene {
                lanterns,
                dark: &dark,
                whole: &whole,
                tiles,
                display,
            }
            .render(broadside, light, rng);
        });
        self.seen = (!seen.lanterns.is_empty()).then_some((seen, now));
        true
    }

    /// The lanterns and dark sprites where they are at `now`. A lantern
    /// following a sprite that is not there gives no light.
    fn seen_at(&self, now: u64) -> Seen {
        let lanterns = self
            .lanterns
            .values()
            .filter_map(|l| {
                let (mut x, mut y) = l.trajectory.at(now);
                if let Some(id) = l.follow {
                    let (sx, sy) = self.sprites.get(&id)?.trajectory.at(now);
                    let t = l.trajectory;
                    (x, y) = (sx.saturating_add(t.x), sy.saturating_add(t.y));
                }
                Some(light::Lantern {
                    x,
                    y,
                    spread: f64::from(l.spread),
                    strength: f64::from(l.strength),
                })
            })
            .collect();
        let dark = self
            .sprites
            .iter()
            .filter(|(_, s)| s.dark)
            .map(|(&id, s)| {
                let (x, y) = s.trajectory.at(now);
                (id, s.image, s.frame, x, y)
            })
            .collect();
        Seen { lanterns, dark }
    }

    /// Takes every sprite off the display and forgets every image, for a
    /// captain that is gone, so the next one starts afresh. The sprites'
    /// pixels join the wake, which goes out with the next publish. Their
    /// battery slots stay, for the next captain's sprites.
    pub fn abandon(&mut self, battery: &mut Battery) {
        let ids: Vec<u32> = self.sprites.keys().copied().collect();
        for id in ids {
            self.take_off(id, battery);
        }
        self.images.clear();
        self.map = None;
        self.lanterns.clear();
        self.dirty = true;
        self.gone.clear();
    }

    /// Sprites the captain has placed and that are still there.
    pub fn len(&self) -> usize {
        self.sprites.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sprites.is_empty()
    }

    /// Removes sprite `id`, freeing its slot.
    fn take_off(&mut self, id: u32, battery: &mut Battery) {
        let sprite = self.sprites.remove(&id).expect("only known sprites go");
        if let Some(slot) = sprite.slot {
            battery.remove(slot);
            self.free.push(slot);
        }
    }

    /// Drops sprite `id` (ADR 41): drawn where it was at `at` with `frame`,
    /// then left behind, its slot freed. A dark sprite goes as removed.
    fn leave_behind(&mut self, id: u32, at: u64, frame: u32, battery: &mut Battery) {
        let sprite = &self.sprites[&id];
        if sprite.dark {
            self.take_off(id, battery);
            return;
        }
        let sprite = self.sprites.remove(&id).expect("only known sprites go");
        let (x, y) = sprite.trajectory.at(at);
        let picture = &self.images[&sprite.image][frame as usize];
        let rank = u64::from(sprite.layer) << 32 | u64::from(id);
        let same = sprite
            .shown
            .is_some_and(|(image, shown, _, _)| (image, shown) == (sprite.image, frame));
        let slot = match sprite.slot.or_else(|| self.free.pop()) {
            Some(slot) => {
                battery.rank(slot, rank);
                if same {
                    battery.place(slot, x, y);
                } else {
                    battery.show(slot, picture.clone(), x, y);
                }
                slot
            }
            None => battery.add_ranked(picture.clone(), x, y, rank),
        };
        battery.leave_behind(slot);
        self.free.push(slot);
    }

    /// Sprite `id`; `None` if it went by itself a moment ago, so orders the
    /// captain sent before it knew are ignored.
    fn sprite(&mut self, id: u32) -> Result<Option<&mut Sprite>, CaptainError> {
        match self.sprites.get_mut(&id) {
            Some(sprite) => Ok(Some(sprite)),
            None if self.gone.contains_key(&id) => Ok(None),
            None => Err(CaptainError::UnknownSprite(id)),
        }
    }

    fn frame(&self, image: u32, frame: u32) -> Result<&Image, CaptainError> {
        self.images
            .get(&image)
            .ok_or(CaptainError::UnknownImage(image))?
            .get(frame as usize)
            .ok_or(CaptainError::UnknownFrame { image, frame })
    }
}

/// The colour of `map` at display pixel `x`, `y`, with the frames of
/// `images`: of the tile there, `None` where there is no tile, the tile is
/// transparent or there is no map.
fn tile_at(map: Option<&Map>, images: &HashMap<u32, Vec<Image>>, x: i64, y: i64) -> Option<Color> {
    let map = map?;
    tile_in(map, images.get(&map.image)?, x, y)
}

/// The colour of `map` at display pixel `x`, `y`, with its tile set
/// `tiles`.
fn tile_in(map: &Map, tiles: &[Image], x: i64, y: i64) -> Option<Color> {
    protocol::tile_at(map.columns, map.rows, &map.cells, tiles, x, y)
}

/// Velocities must be numbers.
fn finite(sprite: u32, values: &[f32]) -> Result<(), CaptainError> {
    if values.iter().all(|v| v.is_finite()) {
        Ok(())
    } else {
        Err(CaptainError::BadNumber(sprite))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery::tests::{battery, salvo, solid};
    use crate::fleet::Fleet;
    use pixelgischt::protocol::{End, ProtocolError};
    use pixelgischt::test_pattern;

    /// The test battery holds two sprites of its own; the captain's start at
    /// this slot.
    const FIRST: usize = 2;

    fn image(id: u32, frames: &[Image]) -> Order {
        Order::image(id, frames).unwrap()
    }

    fn place(sprite: u32, image: u32, x: i32, vx: f32) -> Order {
        Order::Place {
            sprite,
            image,
            frame: 0,
            layer: 0,
            x,
            y: 0,
            vx,
            vy: 0.0,
            t: 0,
            dark: false,
        }
    }

    /// A frame 6 pixels wide, `n` of them drawn.
    fn bar(n: usize) -> Image {
        let mut pixels = solid(6, 1)
            .drawn()
            .map(|(_, _, c)| Some(c))
            .collect::<Vec<_>>();
        pixels[n..].fill(None);
        Image::new(6, 1, pixels).unwrap()
    }

    /// Three frames, told apart by how many pixels they draw.
    fn three() -> Vec<Image> {
        vec![bar(1), bar(2), bar(3)]
    }

    struct Bridge {
        orders: Orders,
        battery: Battery,
    }

    impl Bridge {
        fn new() -> Bridge {
            Bridge {
                orders: Orders::default(),
                battery: battery(),
            }
        }

        fn run(&mut self, order: Order) -> Result<(), CaptainError> {
            self.orders.carry_out(order, &mut self.battery)
        }

        fn step(&mut self, now: u64) -> bool {
            self.orders.step(now, &mut self.battery)
        }

        /// How many pixels what slot `slot` shows draws, and where.
        fn shown(&self, slot: usize) -> (usize, Option<(i32, i32)>) {
            let (image, at) = self.battery.sprite(slot);
            (image.drawn().count(), at)
        }
    }

    #[test]
    fn sprites_follow_their_trajectories() {
        let mut bridge = Bridge::new();
        bridge.run(image(1, &[solid(2, 1)])).unwrap();
        bridge.run(place(5, 1, 3, 4.0)).unwrap();
        // Nothing drawn before the step.
        assert_eq!(bridge.battery.len(), FIRST);
        assert!(bridge.step(0));
        assert_eq!(bridge.shown(FIRST), (2, Some((3, 0))));
        assert!(!bridge.step(0));
        // A quarter of a pixel: still there.
        assert!(!bridge.step(60_000));
        assert!(bridge.step(1_000_000));
        assert_eq!(bridge.shown(FIRST).1, Some((7, 0)));
        bridge
            .run(Order::Move {
                sprite: 5,
                x: 0,
                y: 2,
                vx: 0.0,
                vy: 0.0,
                t: 1_000_000,
            })
            .unwrap();
        assert!(bridge.step(2_000_000));
        assert_eq!(bridge.shown(FIRST).1, Some((0, 2)));
        assert_eq!(bridge.orders.len(), 1);
    }

    #[test]
    fn frames_and_animations() {
        let mut bridge = Bridge::new();
        bridge.run(image(1, &three())).unwrap();
        bridge.run(place(5, 1, 0, 0.0)).unwrap();
        bridge.step(0);
        assert_eq!(bridge.shown(FIRST).0, 1);
        bridge
            .run(Order::Frame {
                sprite: 5,
                frame: 2,
            })
            .unwrap();
        bridge.step(0);
        assert_eq!(bridge.shown(FIRST).0, 3);
        let animate = |t, fps, end| Order::Animate {
            sprite: 5,
            t,
            fps,
            end,
        };
        bridge.run(animate(1_000_000, 10.0, End::Hold)).unwrap();
        // From frame 0, also before it starts.
        bridge.step(500_000);
        assert_eq!(bridge.shown(FIRST).0, 1);
        bridge.step(1_100_000);
        assert_eq!(bridge.shown(FIRST).0, 2);
        bridge.step(5_000_000);
        assert_eq!(bridge.shown(FIRST).0, 3);
        // A frame of its own ends the animation.
        bridge.run(animate(5_000_000, 10.0, End::Loop)).unwrap();
        bridge.step(5_100_000);
        assert_eq!(bridge.shown(FIRST).0, 2);
        bridge
            .run(Order::Frame {
                sprite: 5,
                frame: 0,
            })
            .unwrap();
        bridge.step(9_000_000);
        assert_eq!(bridge.shown(FIRST).0, 1);
        // So does a rate of 0, on the frame it shows.
        bridge.run(animate(9_000_000, 10.0, End::Loop)).unwrap();
        bridge.step(9_150_000);
        bridge.run(animate(0, 0.0, End::Loop)).unwrap();
        bridge.step(20_000_000);
        assert_eq!(bridge.shown(FIRST).0, 2);
    }

    #[test]
    fn sprites_that_go_by_themselves_are_ignored_for_a_while() {
        let mut bridge = Bridge::new();
        bridge.run(image(1, &three())).unwrap();
        // One at a time, so 5 takes the first slot and 6 the next.
        bridge.run(place(5, 1, 0, 0.0)).unwrap();
        bridge.step(0);
        bridge.run(place(6, 1, 9, 0.0)).unwrap();
        bridge.step(0);
        bridge
            .run(Order::Animate {
                sprite: 5,
                t: 0,
                fps: 10.0,
                end: End::Remove,
            })
            .unwrap();
        bridge
            .run(Order::Expire {
                sprite: 6,
                t: 200_000,
            })
            .unwrap();
        bridge.step(0);
        assert_eq!(bridge.orders.len(), 2);
        assert!(bridge.step(250_000));
        assert_eq!((bridge.orders.len(), bridge.shown(FIRST + 1).1), (1, None));
        assert!(bridge.step(300_000));
        assert!(bridge.orders.is_empty());
        assert_eq!(bridge.shown(FIRST).1, None);
        // The captain did not know yet.
        let late = [
            Order::Move {
                sprite: 5,
                x: 1,
                y: 1,
                vx: 0.0,
                vy: 0.0,
                t: 0,
            },
            Order::Frame {
                sprite: 6,
                frame: 1,
            },
            Order::Expire { sprite: 6, t: 0 },
            Order::Remove { sprite: 5 },
        ];
        for order in late {
            bridge.run(order).unwrap();
        }
        assert!(bridge.orders.is_empty());
        // Placed again, it is back.
        bridge.run(place(6, 1, 4, 0.0)).unwrap();
        bridge.step(400_000);
        assert_eq!(bridge.orders.len(), 1);
        // Long after, orders for it are errors again.
        bridge.step(300_000 + REMEMBERED);
        assert!(matches!(
            bridge.run(Order::Remove { sprite: 5 }),
            Err(CaptainError::UnknownSprite(5))
        ));
    }

    /// The pixels of a salvo at `y` 0, by `x`, all in the test colour.
    fn row(salvo: &HashMap<(u32, u32), u32>) -> Vec<u32> {
        let mut xs: Vec<u32> = salvo
            .iter()
            .map(|(&(x, y), &colour)| {
                assert_eq!((y, colour), (0, 0x123456), "{x}");
                x
            })
            .collect();
        xs.sort_unstable();
        xs
    }

    #[test]
    fn a_dropped_sprite_is_drawn_once_more_and_left_without_a_wake() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &[solid(2, 1)])).unwrap();
        bridge.run(place(5, 1, 3, 10.0)).unwrap();
        published(&mut bridge, &fleet, 0);
        bridge
            .run(Order::Drop {
                sprite: 5,
                t: 500_000,
            })
            .unwrap();
        // Until then it moves as before, leaving its wake.
        assert_eq!(published(&mut bridge, &fleet, 400_000).len(), 2);
        assert_eq!(bridge.shown(FIRST).1, Some((7, 0)));
        // Stepped after the drop: where it was at the drop, at 8, 9; 7, where
        // it was shown last, is its wake.
        let mut salvo = published(&mut bridge, &fleet, 900_000);
        assert_eq!(salvo.remove(&(7, 0)), Some(0));
        assert_eq!(row(&salvo), [8, 9]);
        assert!(bridge.orders.is_empty());
        assert_eq!(bridge.shown(FIRST).1, None);
        assert!(bridge.battery.broadsides()[FIRST].is_empty());
        // Nothing more is sent for it.
        assert!(published(&mut bridge, &fleet, 1_000_000).is_empty());
        // Its slot goes to the next sprite.
        bridge.run(place(6, 1, 12, 0.0)).unwrap();
        published(&mut bridge, &fleet, 1_000_000);
        assert_eq!(bridge.shown(FIRST).1, Some((12, 0)));
    }

    #[test]
    fn a_sprite_dropped_as_it_is_placed_is_drawn_once() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &[solid(3, 1)])).unwrap();
        bridge.run(place(5, 1, 10, 0.0)).unwrap();
        bridge.run(Order::Drop { sprite: 5, t: 0 }).unwrap();
        assert_eq!(row(&published(&mut bridge, &fleet, 0)), [10, 11, 12]);
        assert!(bridge.orders.is_empty());
        assert!(published(&mut bridge, &fleet, 100).is_empty());
    }

    #[test]
    fn an_animation_ending_in_a_drop_leaves_its_last_frame() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &three())).unwrap();
        bridge.run(place(5, 1, 10, 10.0)).unwrap();
        bridge
            .run(Order::Animate {
                sprite: 5,
                t: 0,
                fps: 10.0,
                end: End::Drop,
            })
            .unwrap();
        published(&mut bridge, &fleet, 0);
        // Over at 0.3 s, at 13, on the frame of three pixels; stepped long
        // after, it stays there.
        let mut salvo = published(&mut bridge, &fleet, 2_000_000);
        // Shown last at 10 on its first frame.
        assert_eq!(salvo.remove(&(10, 0)), Some(0));
        assert_eq!(row(&salvo), [13, 14, 15]);
        assert!(bridge.orders.is_empty());
    }

    #[test]
    fn the_earlier_of_a_drop_and_an_animations_end_counts() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &three())).unwrap();
        bridge.run(place(5, 1, 10, 0.0)).unwrap();
        bridge.run(place(6, 1, 2, 0.0)).unwrap();
        for sprite in [5, 6] {
            bridge
                .run(Order::Animate {
                    sprite,
                    t: 0,
                    fps: 10.0,
                    end: End::Remove,
                })
                .unwrap();
        }
        // 5 dropped before its end, on its second frame; 6 removed at its
        // end before the drop.
        bridge
            .run(Order::Drop {
                sprite: 5,
                t: 150_000,
            })
            .unwrap();
        bridge
            .run(Order::Drop {
                sprite: 6,
                t: 900_000,
            })
            .unwrap();
        published(&mut bridge, &fleet, 0);
        let salvo = published(&mut bridge, &fleet, 2_000_000);
        // 6 leaves the wake of its first frame, shown last, in black.
        assert_eq!(salvo[&(2, 0)], 0);
        assert_eq!(salvo.get(&(3, 0)), None);
        assert_eq!(salvo[&(10, 0)], 0x123456);
        assert_eq!(salvo[&(11, 0)], 0x123456);
        assert_eq!(salvo.len(), 3);
    }

    #[test]
    fn a_later_expiry_or_drop_replaces_the_earlier() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &[solid(1, 1)])).unwrap();
        bridge.run(place(5, 1, 10, 0.0)).unwrap();
        bridge.run(place(6, 1, 12, 0.0)).unwrap();
        bridge.run(Order::Drop { sprite: 5, t: 10 }).unwrap();
        bridge.run(Order::Expire { sprite: 5, t: 10 }).unwrap();
        bridge.run(Order::Expire { sprite: 6, t: 10 }).unwrap();
        bridge.run(Order::Drop { sprite: 6, t: 10 }).unwrap();
        published(&mut bridge, &fleet, 0);
        let salvo = published(&mut bridge, &fleet, 10);
        // 5 is removed, 6 left behind.
        assert_eq!(salvo[&(10, 0)], 0);
        assert_eq!(salvo[&(12, 0)], 0x123456);
        // Placed again, nothing is due any more.
        bridge.run(place(7, 1, 14, 0.0)).unwrap();
        bridge.run(Order::Drop { sprite: 7, t: 20 }).unwrap();
        bridge.run(place(7, 1, 14, 0.0)).unwrap();
        bridge.step(30);
        assert_eq!(bridge.orders.len(), 1);
    }

    #[test]
    fn a_dark_sprite_dropped_goes_as_removed() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &[solid(2, 1)])).unwrap();
        bridge.run(dark_place(5, 1, 10, 0.0)).unwrap();
        bridge.run(Order::Drop { sprite: 5, t: 0 }).unwrap();
        assert!(published(&mut bridge, &fleet, 0).is_empty());
        assert!(bridge.orders.is_empty());
    }

    #[test]
    fn orders_for_a_dropped_sprite_are_ignored_for_a_while() {
        let mut bridge = Bridge::new();
        bridge.run(image(1, &[solid(1, 1)])).unwrap();
        bridge.run(place(5, 1, 10, 0.0)).unwrap();
        bridge.run(Order::Drop { sprite: 5, t: 0 }).unwrap();
        bridge.step(0);
        for order in [
            Order::Frame {
                sprite: 5,
                frame: 0,
            },
            Order::Drop { sprite: 5, t: 0 },
            Order::Remove { sprite: 5 },
        ] {
            bridge.run(order).unwrap();
        }
        bridge.step(REMEMBERED);
        assert!(matches!(
            bridge.run(Order::Drop { sprite: 5, t: 0 }),
            Err(CaptainError::UnknownSprite(5))
        ));
    }

    #[test]
    fn placing_again_clears_expiry_and_animation() {
        let mut bridge = Bridge::new();
        bridge.run(image(1, &three())).unwrap();
        bridge.run(place(5, 1, 0, 0.0)).unwrap();
        bridge.run(Order::Expire { sprite: 5, t: 100 }).unwrap();
        bridge
            .run(Order::Animate {
                sprite: 5,
                t: 0,
                fps: 10.0,
                end: End::Loop,
            })
            .unwrap();
        bridge.run(place(5, 1, 2, 0.0)).unwrap();
        bridge.step(150_000);
        assert_eq!(bridge.shown(FIRST), (1, Some((2, 0))));
        assert_eq!(bridge.orders.len(), 1);
        // A later Expire replaces an earlier one.
        bridge
            .run(Order::Expire {
                sprite: 5,
                t: 200_000,
            })
            .unwrap();
        bridge
            .run(Order::Expire {
                sprite: 5,
                t: 900_000,
            })
            .unwrap();
        bridge.step(500_000);
        assert_eq!(bridge.orders.len(), 1);
        bridge.step(900_000);
        assert!(bridge.orders.is_empty());
    }

    /// A tile set of 2×2 tiles: frame 0 red, frame 1 blue with a
    /// transparent top left.
    fn tiles(id: u32) -> Order {
        let red = Some(Color::from_u32(0xff0000));
        let blue = Some(Color::from_u32(0x0000ff));
        let a = Image::new(2, 2, vec![red; 4]).unwrap();
        let b = Image::new(2, 2, vec![None, blue, blue, blue]).unwrap();
        image(id, &[a, b])
    }

    fn map(columns: u32, rows: u32, cells: Vec<u16>) -> Order {
        Order::Map {
            image: 3,
            columns,
            rows,
            cells,
        }
    }

    #[test]
    fn holds_the_map_and_its_colours() {
        let mut bridge = Bridge::new();
        bridge.run(tiles(3)).unwrap();
        bridge.run(map(3, 2, vec![0, 1, NO_TILE, 1, 0, 0])).unwrap();
        let at = |bridge: &Bridge, x, y| bridge.orders.tile_at(x, y).map(|c| c.to_u32());
        assert_eq!(at(&bridge, 0, 0), Some(0xff0000));
        assert_eq!(at(&bridge, 1, 1), Some(0xff0000));
        // Tile 1 at column 1: transparent at its top left.
        assert_eq!(at(&bridge, 2, 0), None);
        assert_eq!(at(&bridge, 3, 0), Some(0x0000ff));
        // No tile, outside the map, off the display.
        assert_eq!(at(&bridge, 4, 1), None);
        assert_eq!(at(&bridge, 6, 0), None);
        assert_eq!(at(&bridge, 0, 4), None);
        assert_eq!(at(&bridge, -1, 0), None);
        bridge
            .run(Order::Tile {
                column: 2,
                row: 0,
                tile: 0,
            })
            .unwrap();
        assert_eq!(at(&bridge, 4, 1), Some(0xff0000));
        assert_eq!(bridge.orders.map().unwrap().cells, [0, 1, 0, 1, 0, 0]);
        // A new map replaces it; Clear takes it away.
        bridge.run(map(1, 1, vec![1])).unwrap();
        assert_eq!(at(&bridge, 0, 0), None);
        assert_eq!(at(&bridge, 1, 1), Some(0x0000ff));
        bridge.orders.abandon(&mut bridge.battery);
        assert_eq!(bridge.orders.map(), None);
    }

    #[test]
    fn maps_that_do_not_fit_are_errors() {
        let mut bridge = Bridge::new();
        let tile = |column, row, tile| Order::Tile { column, row, tile };
        assert!(matches!(
            bridge.run(tile(0, 0, 0)),
            Err(CaptainError::NoMap)
        ));
        assert!(matches!(
            bridge.run(map(1, 1, vec![0])),
            Err(CaptainError::UnknownImage(3))
        ));
        bridge.run(tiles(3)).unwrap();
        assert!(matches!(
            bridge.run(map(2, 2, vec![0; 3])),
            Err(CaptainError::MapSize { cells: 3, .. })
        ));
        assert!(matches!(
            bridge.run(map(u32::MAX, u32::MAX, vec![])),
            Err(CaptainError::MapSize { .. })
        ));
        assert!(matches!(
            bridge.run(map(1, 1, vec![2])),
            Err(CaptainError::UnknownFrame { image: 3, frame: 2 })
        ));
        bridge.run(map(2, 1, vec![0, 1])).unwrap();
        assert!(matches!(
            bridge.run(tile(2, 0, 0)),
            Err(CaptainError::OutsideMap { column: 2, row: 0 })
        ));
        assert!(matches!(
            bridge.run(tile(0, 1, 0)),
            Err(CaptainError::OutsideMap { .. })
        ));
        assert!(matches!(
            bridge.run(tile(0, 0, 5)),
            Err(CaptainError::UnknownFrame { frame: 5, .. })
        ));
        bridge.run(tile(0, 0, NO_TILE)).unwrap();
        // The tile set stays while the map shows it, with all its frames.
        assert!(matches!(
            bridge.run(Order::Forget { id: 3 }),
            Err(CaptainError::ImageInUse(3))
        ));
        assert!(matches!(
            bridge.run(image(3, &[solid(2, 2)])),
            Err(CaptainError::UnknownFrame { image: 3, frame: 1 })
        ));
        bridge.run(tiles(3)).unwrap();
    }

    fn lantern(lantern: u32, x: i32, y: i32, strength: f32, follow: Option<u32>) -> Order {
        Order::Lantern {
            lantern,
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            t: 0,
            spread: 3.0,
            strength,
            follow,
        }
    }

    /// `place`, dark.
    fn dark_place(sprite: u32, image: u32, x: i32, vx: f32) -> Order {
        let mut order = place(sprite, image, x, vx);
        if let Order::Place { dark, .. } = &mut order {
            *dark = true;
        }
        order
    }

    /// A lantern order with velocity, spread or strength changed.
    fn with(mut order: Order, change: impl FnOnce(&mut f32, &mut f32, &mut f32)) -> Order {
        if let Order::Lantern {
            vx,
            spread,
            strength,
            ..
        } = &mut order
        {
            change(vx, spread, strength);
        }
        order
    }

    /// The pixels the light sends, each with its colour.
    fn lit(bridge: &Bridge) -> HashMap<(u32, u32), u32> {
        std::str::from_utf8(bridge.battery.lit().bytes())
            .unwrap()
            .lines()
            .map(|line| {
                let f: Vec<&str> = line.split(' ').collect();
                let xy = (f[1].parse().unwrap(), f[2].parse().unwrap());
                (xy, u32::from_str_radix(f[3], 16).unwrap())
            })
            .collect()
    }

    /// A map of red tiles over all of the 20×10 display of the test
    /// battery, which has whole sprites at 0,0 (2×2) and 5,5 (3×3).
    fn red_map(bridge: &mut Bridge) {
        bridge.run(tiles(3)).unwrap();
        bridge.run(map(10, 5, vec![0; 50])).unwrap();
    }

    #[test]
    fn lanterns_light_the_map_and_dark_sprites() {
        let mut bridge = Bridge::new();
        red_map(&mut bridge);
        assert!(!bridge.step(0));
        assert!(bridge.battery.lit().is_empty());
        bridge.run(lantern(1, 15, 2, 3.0, None)).unwrap();
        assert!(bridge.step(0));
        let shown = lit(&bridge);
        assert_eq!(shown[&(15, 2)], 0xff0000);
        // The whole sprites send their own pixels; far out, nothing.
        assert!(shown.keys().all(|&(x, _)| x >= 5));
        assert!(!shown.contains_key(&(0, 0)));
        // A dark sprite shows over the map, not in a slot of its own.
        let slots = bridge.battery.len();
        bridge.run(image(1, &[solid(2, 2)])).unwrap();
        bridge.run(dark_place(9, 1, 14, 0.0)).unwrap();
        assert!(bridge.step(0));
        assert_eq!(bridge.battery.len(), slots);
        let shown = lit(&bridge);
        assert_eq!(shown[&(14, 0)], 0x123456);
        assert_eq!(shown[&(16, 0)], 0xff0000);
        // Nothing changed and not due: no new light.
        assert!(!bridge.step(REDRAW - 1));
        assert!(bridge.step(REDRAW));
        // Doused, the light goes; the display keeps what was sent.
        bridge.run(Order::Douse { lantern: 1 }).unwrap();
        assert!(bridge.step(REDRAW));
        assert!(bridge.battery.lit().is_empty());
        assert!(!bridge.step(3 * REDRAW));
    }

    #[test]
    fn a_lantern_follows_its_sprite_and_moves_by_itself() {
        let mut bridge = Bridge::new();
        red_map(&mut bridge);
        bridge.run(image(1, &[solid(1, 1)])).unwrap();
        // Following sprite 9, one pixel right of its top left.
        bridge.run(lantern(1, 1, 0, 3.0, Some(9))).unwrap();
        bridge.step(0);
        // No sprite 9 yet: no light.
        assert!(bridge.battery.lit().is_empty());
        bridge.run(dark_place(9, 1, 12, 5.0)).unwrap();
        bridge.step(0);
        assert!(lit(&bridge).contains_key(&(13, 0)));
        // A second later, the sprite is 5 pixels on, and so is the light.
        assert!(bridge.step(1_000_000));
        let shown = lit(&bridge);
        assert_eq!(shown[&(17, 0)], 0x123456);
        assert!(shown.contains_key(&(18, 0)));
        assert!(!shown.contains_key(&(5, 0)));
        // A lantern on its own moves by its velocity.
        bridge
            .run(with(lantern(2, 18, 9, 3.0, None), |vx, _, _| *vx = -5.0))
            .unwrap();
        bridge.run(Order::Remove { sprite: 9 }).unwrap();
        bridge.step(2_000_000);
        let shown = lit(&bridge);
        assert!(shown.contains_key(&(8, 9)), "{shown:?}");
    }

    #[test]
    fn lanterns_that_do_not_fit_are_errors() {
        let mut bridge = Bridge::new();
        for bad in [
            with(lantern(1, 0, 0, 1.0, None), |_, spread, _| *spread = 0.0),
            lantern(1, 0, 0, -1.0, None),
            lantern(1, 0, 0, f32::NAN, None),
            with(lantern(1, 0, 0, 1.0, None), |vx, _, _| *vx = f32::INFINITY),
        ] {
            assert!(matches!(bridge.run(bad), Err(CaptainError::BadLantern(1))));
        }
        assert!(matches!(
            bridge.run(Order::Douse { lantern: 4 }),
            Err(CaptainError::UnknownLantern(4))
        ));
        // Abandoned, the lanterns go with everything else.
        bridge.run(lantern(4, 0, 0, 1.0, None)).unwrap();
        bridge.orders.abandon(&mut bridge.battery);
        assert!(matches!(
            bridge.run(Order::Douse { lantern: 4 }),
            Err(CaptainError::UnknownLantern(4))
        ));
    }

    /// Steps to `now`, publishes over the world and returns the salvo's
    /// pixels with their colours.
    fn published(bridge: &mut Bridge, fleet: &Fleet, now: u64) -> HashMap<(u32, u32), u32> {
        bridge.step(now);
        let since = fleet.generation();
        let Bridge { orders, battery } = bridge;
        battery.publish_over(fleet, |x, y| orders.world_at(now, x, y));
        let (_, _, salvos) = fleet.load_since(since);
        let mut wake = HashMap::new();
        for salvo in salvos {
            for line in std::str::from_utf8(salvo.bytes()).unwrap().lines() {
                let f: Vec<&str> = line.split(' ').collect();
                let xy = (f[1].parse().unwrap(), f[2].parse().unwrap());
                let color = u32::from_str_radix(f[3], 16).unwrap();
                assert_eq!(wake.insert(xy, color), None, "each pixel once");
            }
        }
        wake
    }

    #[test]
    fn whole_sprites_leave_the_world_behind() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        // Red tiles on the left half of the display only.
        bridge.run(tiles(3)).unwrap();
        bridge.run(map(5, 5, vec![0; 25])).unwrap();
        let green = Image::new(2, 2, vec![Some(Color::from_u32(0x00ff00)); 4]).unwrap();
        bridge.run(image(1, &[solid(2, 2)])).unwrap();
        bridge.run(image(2, &[green])).unwrap();
        // A dark sprite at 9,0 and a whole one over it at 8,0, on a higher
        // layer; another whole one off the map at 14,0.
        bridge.run(dark_place(9, 2, 9, 0.0)).unwrap();
        let mut over = place(8, 1, 8, 0.0);
        if let Order::Place { layer, .. } = &mut over {
            *layer = 1;
        }
        bridge.run(over).unwrap();
        bridge.run(place(7, 1, 14, 0.0)).unwrap();
        published(&mut bridge, &fleet, 0);
        for (sprite, x) in [(8, 12), (7, 16)] {
            bridge
                .run(Order::Move {
                    sprite,
                    x,
                    y: 6,
                    vx: 0.0,
                    vy: 0.0,
                    t: 0,
                })
                .unwrap();
        }
        let wake = published(&mut bridge, &fleet, 1);
        // On the map, the tile; where the dark sprite is, the dark sprite.
        assert_eq!(wake[&(8, 0)], 0xff0000);
        assert_eq!(wake[&(8, 1)], 0xff0000);
        assert_eq!(wake[&(9, 0)], 0x00ff00);
        assert_eq!(wake[&(9, 1)], 0x00ff00);
        // Off the map, the background.
        assert_eq!(wake[&(14, 0)], 0);
        assert_eq!(wake[&(15, 1)], 0);
        assert_eq!(wake.len(), 8);
        // Once the world is gone, wakes are drawn in the background.
        bridge.run(Order::Clear).unwrap();
        let wake = published(&mut bridge, &fleet, 2);
        assert!(!wake.is_empty());
        assert!(wake.values().all(|&c| c == 0));
    }

    #[test]
    fn a_sprite_placed_again_as_dark_leaves_its_slot() {
        let mut bridge = Bridge::new();
        bridge.run(image(1, &[solid(1, 1)])).unwrap();
        bridge.run(place(9, 1, 12, 0.0)).unwrap();
        bridge.step(0);
        let slots = bridge.battery.len();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(dark_place(9, 1, 12, 0.0)).unwrap();
        assert!(bridge.step(0));
        // Its pixel goes as a wake, its slot is free for the next.
        assert_eq!(salvo(&mut bridge.battery, &fleet), [(12, 0)]);
        bridge.run(place(10, 1, 3, 0.0)).unwrap();
        bridge.step(0);
        assert_eq!(bridge.battery.len(), slots);
    }

    #[test]
    fn higher_layers_then_higher_ids_are_on_top() {
        let mut bridge = Bridge::new();
        bridge.run(image(1, &[solid(3, 1)])).unwrap();
        let on = |layer| Order::Place {
            sprite: 5,
            image: 1,
            frame: 0,
            layer,
            x: 0,
            y: 0,
            vx: 0.0,
            vy: 0.0,
            t: 0,
            dark: false,
        };
        bridge.run(on(1)).unwrap();
        bridge.run(place(6, 1, 2, 0.0)).unwrap();
        bridge.step(0);
        let rank = |bridge: &Bridge, sprite| {
            let slot = bridge.orders.sprites[&sprite].slot.unwrap();
            bridge.battery.rank_of(slot)
        };
        assert_eq!(rank(&bridge, 5), 1 << 32 | 5);
        assert_eq!(rank(&bridge, 6), 6);
        // Down to layer 0: 6 is on top now, by its id.
        bridge.run(on(0)).unwrap();
        bridge.step(0);
        assert_eq!(rank(&bridge, 5), 5);
        assert!(rank(&bridge, 6) > rank(&bridge, 5));
    }

    #[test]
    fn removed_sprites_leave_their_slots_to_new_ones() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &[solid(2, 1)])).unwrap();
        bridge.run(place(5, 1, 3, 0.0)).unwrap();
        bridge.step(0);
        bridge.run(Order::Remove { sprite: 5 }).unwrap();
        // Removed at once, the wake with the next publish.
        assert_eq!(bridge.shown(FIRST).1, None);
        assert_eq!(salvo(&mut bridge.battery, &fleet), [(3, 0), (4, 0)]);
        bridge.run(place(6, 1, 8, 0.0)).unwrap();
        bridge.step(0);
        assert_eq!(bridge.battery.len(), FIRST + 1);
        assert_eq!(bridge.shown(FIRST).1, Some((8, 0)));
        // Placed again with another image: the same slot.
        bridge.run(image(2, &[test_pattern(4, 1)])).unwrap();
        bridge.run(place(6, 2, 1, 0.0)).unwrap();
        bridge.step(0);
        assert_eq!(bridge.battery.len(), FIRST + 1);
        assert_eq!(bridge.shown(FIRST), (4, Some((1, 0))));
    }

    #[test]
    fn replaced_images_are_drawn_anew() {
        let mut bridge = Bridge::new();
        bridge.run(image(1, &three())).unwrap();
        bridge.run(place(5, 1, 0, 0.0)).unwrap();
        bridge
            .run(Order::Frame {
                sprite: 5,
                frame: 1,
            })
            .unwrap();
        bridge.step(0);
        assert_eq!(bridge.shown(FIRST).0, 2);
        bridge.run(image(1, &[bar(5), bar(6)])).unwrap();
        assert!(bridge.step(0));
        assert_eq!(bridge.shown(FIRST).0, 6);
        // Not without the frame the sprite shows.
        assert!(matches!(
            bridge.run(image(1, &[bar(5)])),
            Err(CaptainError::UnknownFrame { image: 1, frame: 1 })
        ));
    }

    #[test]
    fn a_fill_is_an_image_of_one_colour() {
        let mut bridge = Bridge::new();
        let fill = |width, height| Order::Fill {
            id: 1,
            width,
            height,
            colour: 0x123456,
        };
        bridge.run(fill(4, 3)).unwrap();
        bridge.run(place(5, 1, 0, 0.0)).unwrap();
        bridge.step(0);
        assert_eq!(bridge.shown(FIRST).0, 12);
        let (filled, _) = bridge.battery.sprite(FIRST);
        assert!(
            filled
                .drawn()
                .all(|(_, _, c)| c == Color::from_u32(0x123456))
        );
        // It replaces the image as an `Image` would, and is drawn anew.
        bridge.run(fill(2, 2)).unwrap();
        assert!(bridge.step(0));
        assert_eq!(bridge.shown(FIRST).0, 4);
        // Not without the frame a sprite shows, nor empty.
        bridge.run(image(2, &three())).unwrap();
        bridge.run(place(6, 2, 0, 0.0)).unwrap();
        bridge
            .run(Order::Frame {
                sprite: 6,
                frame: 1,
            })
            .unwrap();
        assert!(matches!(
            bridge.run(Order::Fill {
                id: 2,
                width: 1,
                height: 1,
                colour: 0,
            }),
            Err(CaptainError::UnknownFrame { image: 2, frame: 1 })
        ));
        assert!(matches!(
            bridge.run(fill(0, 3)),
            Err(CaptainError::Protocol(_))
        ));
    }

    #[test]
    fn abandoning_clears_the_display_for_the_next_captain() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &[solid(2, 1)])).unwrap();
        bridge.run(place(5, 1, 10, 0.0)).unwrap();
        bridge.run(place(6, 1, 14, 0.0)).unwrap();
        bridge.step(0);
        // Placed after the last step, so never drawn.
        bridge.run(place(7, 1, 17, 0.0)).unwrap();
        bridge.run(Order::Expire { sprite: 6, t: 0 }).unwrap();

        bridge.orders.abandon(&mut bridge.battery);
        let mut wake = salvo(&mut bridge.battery, &fleet);
        wake.sort_unstable();
        assert_eq!(wake, [(10, 0), (11, 0), (14, 0), (15, 0)]);
        assert!(bridge.orders.is_empty());

        // The next captain starts afresh, in the slots left free.
        assert!(matches!(
            bridge.run(place(5, 1, 0, 0.0)),
            Err(CaptainError::UnknownImage(1))
        ));
        bridge.run(image(1, &[solid(1, 1)])).unwrap();
        for sprite in 0..2 {
            bridge.run(place(sprite, 1, 0, 0.0)).unwrap();
        }
        bridge.step(0);
        assert_eq!(bridge.battery.len(), FIRST + 2);
    }

    #[test]
    fn clearing_removes_everything() {
        let mut bridge = Bridge::new();
        let fleet = Fleet::new(bridge.battery.broadsides());
        bridge.run(image(1, &[solid(2, 1)])).unwrap();
        bridge.run(place(5, 1, 10, 0.0)).unwrap();
        bridge.step(0);
        bridge.run(Order::Clear).unwrap();
        assert!(bridge.orders.is_empty());
        assert_eq!(salvo(&mut bridge.battery, &fleet), [(10, 0), (11, 0)]);
        assert!(matches!(
            bridge.run(place(5, 1, 0, 0.0)),
            Err(CaptainError::UnknownImage(1))
        ));
    }

    #[test]
    fn bad_orders() {
        let mut bridge = Bridge::new();
        assert!(matches!(
            bridge.run(place(1, 3, 0, 0.0)),
            Err(CaptainError::UnknownImage(3))
        ));
        bridge.run(image(3, &[solid(1, 1)])).unwrap();
        let mut second = place(1, 3, 0, 0.0);
        if let Order::Place { frame, .. } = &mut second {
            *frame = 1;
        }
        assert!(matches!(
            bridge.run(second),
            Err(CaptainError::UnknownFrame { image: 3, frame: 1 })
        ));
        assert!(matches!(
            bridge.run(place(1, 3, 0, f32::NAN)),
            Err(CaptainError::BadNumber(1))
        ));
        bridge.run(place(1, 3, 0, 0.0)).unwrap();
        assert!(matches!(
            bridge.run(Order::Frame {
                sprite: 1,
                frame: 1
            }),
            Err(CaptainError::UnknownFrame { image: 3, frame: 1 })
        ));
        for fps in [-1.0, f32::INFINITY, f32::NAN] {
            assert!(matches!(
                bridge.run(Order::Animate {
                    sprite: 1,
                    t: 0,
                    fps,
                    end: End::Hold
                }),
                Err(CaptainError::BadNumber(1))
            ));
        }
        assert!(matches!(
            bridge.run(Order::Move {
                sprite: 1,
                x: 0,
                y: 0,
                vx: 0.0,
                vy: f32::NEG_INFINITY,
                t: 0
            }),
            Err(CaptainError::BadNumber(1))
        ));
        assert!(matches!(
            bridge.run(Order::Forget { id: 3 }),
            Err(CaptainError::ImageInUse(3))
        ));
        assert!(matches!(
            bridge.run(Order::Forget { id: 4 }),
            Err(CaptainError::UnknownImage(4))
        ));
        for order in [
            Order::Remove { sprite: 9 },
            Order::Frame {
                sprite: 9,
                frame: 0,
            },
            Order::Expire { sprite: 9, t: 0 },
            Order::Animate {
                sprite: 9,
                t: 0,
                fps: 1.0,
                end: End::Hold,
            },
            Order::Move {
                sprite: 9,
                x: 0,
                y: 0,
                vx: 0.0,
                vy: 0.0,
                t: 0,
            },
        ] {
            assert!(matches!(
                bridge.run(order),
                Err(CaptainError::UnknownSprite(9))
            ));
        }
        assert!(matches!(
            bridge.run(Order::Welcome {
                display: "x:1".into(),
                width: 1,
                height: 1
            }),
            Err(CaptainError::WelcomeAgain)
        ));
        let wrong = Order::Image {
            id: 5,
            width: 2,
            height: 2,
            frames: 1,
            pixels: vec![0; 3],
        };
        assert!(matches!(
            bridge.run(wrong),
            Err(CaptainError::Protocol(ProtocolError::Image(_)))
        ));
        // A removed sprite is gone, and its image free to forget.
        bridge.run(Order::Remove { sprite: 1 }).unwrap();
        assert!(matches!(
            bridge.run(Order::Remove { sprite: 1 }),
            Err(CaptainError::UnknownSprite(1))
        ));
        bridge.run(Order::Forget { id: 3 }).unwrap();
    }
}
