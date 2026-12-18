//! The chart: what the game has ordered so far, kept so that a sailor that
//! logs in later can be given the same state as the others: images, the
//! map (ADR 26) and sprites. From it the captain also counts the scene's
//! pixels (ADR 37).

use std::collections::BTreeMap;

use pixelgischt::light::{self, DIM, Light};
use pixelgischt::motion::Animation;
use pixelgischt::protocol::{self, End, Order};
use pixelgischt::{Color, Image, Trajectory};

/// A sprite as ordered.
#[derive(Clone, Debug, PartialEq)]
struct Sprite {
    image: u32,
    frame: u32,
    layer: u16,
    trajectory: Trajectory,
    animation: Option<(u64, f32, End)>,
    /// When it goes by itself, and whether it is dropped then (ADR 41)
    /// rather than removed.
    expires: Option<(u64, bool)>,
    dark: bool,
}

#[derive(Debug, Default)]
pub struct Chart {
    /// The `Image` orders, by id.
    images: BTreeMap<u32, Order>,
    /// Their frames, to count pixels by.
    frames: BTreeMap<u32, Vec<Image>>,
    /// The `Map` order, with the `Tile` orders since taken in.
    map: Option<Order>,
    sprites: BTreeMap<u32, Sprite>,
    /// The `Lantern` orders, by id.
    lanterns: BTreeMap<u32, Order>,
}

impl Chart {
    /// Takes in an order the crew is given.
    pub fn apply(&mut self, order: &Order) {
        match order {
            Order::Image {
                id,
                width,
                height,
                frames,
                pixels,
            } => {
                self.images.insert(*id, order.clone());
                match protocol::frames(*width, *height, *frames, pixels) {
                    Ok(frames) => self.frames.insert(*id, frames),
                    Err(_) => self.frames.remove(id),
                };
            }
            &Order::Fill {
                id,
                width,
                height,
                colour,
            } => {
                self.images.insert(id, order.clone());
                match protocol::fill(width, height, colour) {
                    Ok(frame) => self.frames.insert(id, vec![frame]),
                    Err(_) => self.frames.remove(&id),
                };
            }
            Order::Forget { id } => {
                self.images.remove(id);
                self.frames.remove(id);
            }
            &Order::Place {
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
                let sprite_state = Sprite {
                    image,
                    frame,
                    layer,
                    trajectory: Trajectory { x, y, vx, vy, t },
                    animation: None,
                    expires: None,
                    dark,
                };
                self.sprites.insert(sprite, sprite_state);
            }
            &Order::Move {
                sprite,
                x,
                y,
                vx,
                vy,
                t,
            } => {
                if let Some(s) = self.sprites.get_mut(&sprite) {
                    s.trajectory = Trajectory { x, y, vx, vy, t };
                }
            }
            &Order::Frame { sprite, frame } => {
                if let Some(s) = self.sprites.get_mut(&sprite) {
                    s.frame = frame;
                    s.animation = None;
                }
            }
            &Order::Animate {
                sprite,
                t,
                fps,
                end,
            } => {
                if let Some(s) = self.sprites.get_mut(&sprite) {
                    if fps > 0.0 {
                        s.frame = 0;
                        s.animation = Some((t, fps, end));
                    } else {
                        s.animation = None;
                    }
                }
            }
            &Order::Expire { sprite, t } => {
                if let Some(s) = self.sprites.get_mut(&sprite) {
                    s.expires = Some((t, false));
                }
            }
            &Order::Drop { sprite, t } => {
                if let Some(s) = self.sprites.get_mut(&sprite) {
                    s.expires = Some((t, true));
                }
            }
            Order::Remove { sprite } => {
                self.sprites.remove(sprite);
            }
            Order::Map { .. } => self.map = Some(order.clone()),
            &Order::Tile { column, row, tile } => {
                if let Some(Order::Map {
                    columns,
                    rows,
                    cells,
                    ..
                }) = &mut self.map
                    && column < *columns
                    && row < *rows
                    && let Some(cell) =
                        cells.get_mut(row as usize * *columns as usize + column as usize)
                {
                    *cell = tile;
                }
            }
            &Order::Lantern { lantern, .. } => {
                self.lanterns.insert(lantern, order.clone());
            }
            Order::Douse { lantern } => {
                self.lanterns.remove(lantern);
            }
            Order::Clear => {
                self.images.clear();
                self.frames.clear();
                self.map = None;
                self.sprites.clear();
                self.lanterns.clear();
            }
            Order::Welcome { .. }
            | Order::Refused { .. }
            | Order::Pong { .. }
            | Order::Tick { .. }
            | Order::Moved { .. } => {}
        }
    }

    /// Forgets sprites that have gone by themselves by `now`; returns them.
    pub fn prune(&mut self, now: u64) -> Vec<u32> {
        let frames = &self.frames;
        let mut gone = Vec::new();
        self.sprites.retain(|&id, s| {
            let ended = s.expires.is_some_and(|(t, _)| t <= now)
                || match (s.animation, frames.get(&s.image)) {
                    (Some((t, fps, end @ (End::Remove | End::Drop))), Some(frames)) => {
                        (Animation { t, fps, end })
                            .over(frames.len() as u32)
                            .is_some_and(|over| over <= now)
                    }
                    _ => false,
                };
            if ended {
                gone.push(id);
            }
            !ended
        });
        gone
    }

    /// Orders that bring a new sailor to the state ordered so far.
    pub fn replay(&self) -> Vec<Order> {
        let mut orders = self.shared();
        for &sprite in self.sprites.keys() {
            orders.extend(self.replay_sprite(sprite));
        }
        orders.extend(self.lanterns());
        orders
    }

    /// The `Lantern` orders of the lanterns lit now; every sailor gets them,
    /// after the sprites they may follow.
    pub fn lanterns(&self) -> Vec<Order> {
        self.lanterns.values().cloned().collect()
    }

    /// Whether sprite `sprite` is dark, part of the world every sailor holds.
    pub fn is_dark(&self, sprite: u32) -> bool {
        self.sprites.get(&sprite).is_some_and(|s| s.dark)
    }

    /// What every sailor holds: the `Image` and `Fill` orders of the images known
    /// now, then the map, if one is laid.
    pub fn shared(&self) -> Vec<Order> {
        self.images.values().chain(&self.map).cloned().collect()
    }

    /// Orders that bring a sailor to sprite `sprite` as ordered so far;
    /// none for a sprite not on the chart.
    pub fn replay_sprite(&self, sprite: u32) -> Vec<Order> {
        let Some(s) = self.sprites.get(&sprite) else {
            return Vec::new();
        };
        let Trajectory { x, y, vx, vy, t } = s.trajectory;
        let mut orders = vec![Order::Place {
            sprite,
            image: s.image,
            frame: s.frame,
            layer: s.layer,
            x,
            y,
            vx,
            vy,
            t,
            dark: s.dark,
        }];
        if let Some((t, fps, end)) = s.animation {
            orders.push(Order::Animate {
                sprite,
                t,
                fps,
                end,
            });
        }
        match s.expires {
            Some((t, false)) => orders.push(Order::Expire { sprite, t }),
            Some((t, true)) => orders.push(Order::Drop { sprite, t }),
            None => {}
        }
        orders
    }

    /// The sprites on the chart, by id.
    pub fn sprites(&self) -> impl Iterator<Item = u32> + '_ {
        self.sprites.keys().copied()
    }

    /// The image sprite `sprite` shows.
    pub fn image_of(&self, sprite: u32) -> Option<u32> {
        self.sprites.get(&sprite).map(|s| s.image)
    }

    /// Sprites on the chart.
    pub fn len(&self) -> usize {
        self.sprites.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sprites.is_empty()
    }

    /// The pixels a round of the scene sends at `now` on a display of
    /// `size` (ADR 37): the opaque pixels of every sprite drawn whole, once
    /// each, as far as they lie on the display, and the lit world: each
    /// pixel where there is world (a dark sprite or a map tile), not covered
    /// by a sprite drawn whole, weighted by the light there, which says how
    /// often a sailor sends it (ADR 26).
    pub fn scene(&self, now: u64, size: (u32, u32)) -> u64 {
        let (whole, dark) = self.placed(now);
        let lanterns = self.lanterns_at(now);
        let mut pixels = 0.0;
        for sprite in &whole {
            pixels += sprite.count(size) as f64;
        }
        let tiles = self.map.as_ref().and_then(|map| match map {
            Order::Map {
                image,
                columns,
                rows,
                cells,
            } => Some((*columns, *rows, cells, self.frames.get(image)?)),
            _ => None,
        });
        let world = |x: u32, y: u32| {
            dark.iter().any(|d| d.get(x, y).is_some())
                || tiles.is_some_and(|(columns, rows, cells, tiles)| {
                    protocol::tile_at(columns, rows, cells, tiles, x.into(), y.into()).is_some()
                })
        };
        // As the sailors light it: each lantern's area with the lanterns
        // that meet it, a pixel counted in the first area it lies in.
        let areas: Vec<_> = lanterns.iter().map(|l| l.area(size)).collect();
        let mut light = Light::new();
        for (i, area) in areas.iter().enumerate() {
            let Some(area @ (left, top, right, bottom)) = *area else {
                continue;
            };
            let near: Vec<_> = lanterns
                .iter()
                .zip(&areas)
                .filter(|(_, other)| other.is_some_and(|other| meet(area, other)))
                .map(|(l, _)| *l)
                .collect();
            light.fill(&near, left, top, right - left, bottom - top);
            let earlier: Vec<Area> = areas[..i]
                .iter()
                .flatten()
                .copied()
                .filter(|&other| meet(area, other))
                .collect();
            let whole: Vec<_> = whole.iter().filter(|p| p.meets(area)).collect();
            for y in top..bottom {
                for x in left..right {
                    let lit = light.get(x - left, y - top);
                    if lit < DIM
                        || earlier
                            .iter()
                            .any(|&(l, t, r, b)| (l..r).contains(&x) && (t..b).contains(&y))
                        || whole.iter().any(|w| w.get(x, y).is_some())
                        || !world(x, y)
                    {
                        continue;
                    }
                    pixels += lit;
                }
            }
        }
        pixels.round() as u64
    }

    /// The sprites still there at `now`, where they are and with the frame
    /// they show: those drawn whole, then the dark ones.
    fn placed(&self, now: u64) -> (Vec<Placed<'_>>, Vec<Placed<'_>>) {
        let (mut whole, mut dark) = (Vec::new(), Vec::new());
        for s in self.sprites.values() {
            if s.expires.is_some_and(|(t, _)| t <= now) {
                continue;
            }
            let Some(frames) = self.frames.get(&s.image) else {
                continue;
            };
            let frame = match s.animation {
                Some((t, fps, end)) => {
                    match (Animation { t, fps, end }).frame(now, frames.len() as u32) {
                        Some(frame) => frame,
                        None => continue,
                    }
                }
                None => s.frame,
            };
            let Some(image) = frames.get(frame as usize) else {
                continue;
            };
            let (x, y) = s.trajectory.at(now);
            let placed = Placed { image, x, y };
            if s.dark {
                dark.push(placed);
            } else {
                whole.push(placed);
            }
        }
        (whole, dark)
    }

    /// The lanterns where they are at `now`; one following a sprite that is
    /// not there gives no light.
    fn lanterns_at(&self, now: u64) -> Vec<light::Lantern> {
        self.lanterns
            .values()
            .filter_map(|order| {
                let &Order::Lantern {
                    x,
                    y,
                    vx,
                    vy,
                    t,
                    spread,
                    strength,
                    follow,
                    ..
                } = order
                else {
                    return None;
                };
                let (x, y) = match follow {
                    Some(id) => {
                        let (sx, sy) = self.sprites.get(&id)?.trajectory.at(now);
                        (sx.saturating_add(x), sy.saturating_add(y))
                    }
                    None => Trajectory { x, y, vx, vy, t }.at(now),
                };
                Some(light::Lantern {
                    x,
                    y,
                    spread: f64::from(spread),
                    strength: f64::from(strength),
                })
            })
            .collect()
    }
}

/// Left, top, right and bottom on the display, the last two exclusive.
type Area = (u32, u32, u32, u32);

fn meet(a: Area, b: Area) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

/// A frame where it is now.
struct Placed<'a> {
    image: &'a Image,
    x: i32,
    y: i32,
}

impl Placed<'_> {
    /// Its colour at display pixel `x`, `y`, if it draws one there.
    fn get(&self, x: u32, y: u32) -> Option<Color> {
        let sx = i64::from(x) - i64::from(self.x);
        let sy = i64::from(y) - i64::from(self.y);
        match (u32::try_from(sx), u32::try_from(sy)) {
            (Ok(sx), Ok(sy)) => self.image.get(sx, sy),
            _ => None,
        }
    }

    /// Whether it lies, at least in part, in `area`.
    fn meets(&self, (left, top, right, bottom): Area) -> bool {
        let (x, y) = (i64::from(self.x), i64::from(self.y));
        x < i64::from(right)
            && x + i64::from(self.image.width()) > i64::from(left)
            && y < i64::from(bottom)
            && y + i64::from(self.image.height()) > i64::from(top)
    }

    /// Its opaque pixels on a display of `size`.
    fn count(&self, (width, height): (u32, u32)) -> u64 {
        let clip = |start: i32, length: u32, max: u32| {
            let from = i64::from(start).clamp(0, i64::from(max));
            let to = (i64::from(start) + i64::from(length)).clamp(0, i64::from(max));
            (from as u32, to as u32)
        };
        let (left, right) = clip(self.x, self.image.width(), width);
        let (top, bottom) = clip(self.y, self.image.height(), height);
        let mut n = 0;
        for y in top..bottom {
            for x in left..right {
                if self.get(x, y).is_some() {
                    n += 1;
                }
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::Image;
    use pixelgischt::protocol::NO_TILE;

    fn image(id: u32, frames: u32) -> Order {
        let frame = Image::new(1, 1, vec![None]).unwrap();
        Order::image(id, &vec![frame; frames as usize]).unwrap()
    }

    fn place(sprite: u32) -> Order {
        Order::Place {
            sprite,
            image: 1,
            frame: 1,
            layer: 3,
            x: 1,
            y: 2,
            vx: 3.0,
            vy: 4.0,
            t: 5,
            dark: false,
        }
    }

    #[test]
    fn a_fill_is_kept_and_counted_as_an_image() {
        let fill = Order::Fill {
            id: 1,
            width: 4,
            height: 2,
            colour: 0x123456,
        };
        let mut chart = Chart::default();
        chart.apply(&fill);
        chart.apply(&at(7, 1, 0, 0, false));
        assert_eq!(chart.replay(), [fill.clone(), at(7, 1, 0, 0, false)]);
        assert_eq!(chart.scene(0, DISPLAY), 8);
        // It ends an animation that removes its sprite after its one frame.
        chart.apply(&Order::Animate {
            sprite: 7,
            t: 0,
            fps: 2.0,
            end: End::Remove,
        });
        assert!(chart.prune(400_000).is_empty());
        assert_eq!(chart.prune(500_000), [7]);
        chart.apply(&Order::Forget { id: 1 });
        assert!(chart.replay().is_empty());
    }

    #[test]
    fn replays_what_was_ordered() {
        let mut chart = Chart::default();
        for order in [
            image(1, 4),
            image(2, 1),
            place(7),
            place(8),
            Order::Move {
                sprite: 8,
                x: 0,
                y: 0,
                vx: 0.0,
                vy: 0.0,
                t: 9,
            },
            Order::Animate {
                sprite: 8,
                t: 9,
                fps: 2.0,
                end: End::Loop,
            },
            Order::Expire { sprite: 7, t: 100 },
            Order::Forget { id: 2 },
            Order::Tick { n: 1, t: 9 },
        ] {
            chart.apply(&order);
        }
        assert_eq!(
            chart.replay(),
            [
                image(1, 4),
                place(7),
                Order::Expire { sprite: 7, t: 100 },
                Order::Place {
                    sprite: 8,
                    image: 1,
                    frame: 0,
                    layer: 3,
                    x: 0,
                    y: 0,
                    vx: 0.0,
                    vy: 0.0,
                    t: 9,
                    dark: false,
                },
                Order::Animate {
                    sprite: 8,
                    t: 9,
                    fps: 2.0,
                    end: End::Loop
                },
            ]
        );
        chart.apply(&Order::Frame {
            sprite: 8,
            frame: 2,
        });
        chart.apply(&Order::Remove { sprite: 7 });
        assert_eq!(chart.len(), 1);
        assert!(matches!(
            chart.replay()[1],
            Order::Place {
                sprite: 8,
                frame: 2,
                ..
            }
        ));
        assert_eq!(chart.replay().len(), 2);
        chart.apply(&Order::Clear);
        assert_eq!(chart.replay(), []);
    }

    #[test]
    fn keeps_the_map_with_its_changes() {
        let mut chart = Chart::default();
        let map = |cells: Vec<u16>| Order::Map {
            image: 1,
            columns: 2,
            rows: 2,
            cells,
        };
        chart.apply(&image(1, 4));
        chart.apply(&Order::Tile {
            column: 0,
            row: 0,
            tile: 3,
        });
        assert_eq!(chart.shared(), [image(1, 4)]);
        chart.apply(&map(vec![0, 1, 2, 3]));
        chart.apply(&place(7));
        for (column, row) in [(1, 1), (2, 0), (0, 2)] {
            chart.apply(&Order::Tile {
                column,
                row,
                tile: NO_TILE,
            });
        }
        assert_eq!(chart.shared(), [image(1, 4), map(vec![0, 1, 2, NO_TILE])]);
        assert_eq!(chart.replay()[..2], chart.shared());
        assert!(matches!(chart.replay()[2], Order::Place { sprite: 7, .. }));
        // Another map replaces it; Clear takes it away.
        chart.apply(&map(vec![1; 4]));
        assert_eq!(chart.shared()[1], map(vec![1; 4]));
        chart.apply(&Order::Clear);
        assert_eq!(chart.shared(), []);
    }

    #[test]
    fn keeps_dark_sprites_and_lanterns() {
        let mut chart = Chart::default();
        let lantern = |strength| Order::Lantern {
            lantern: 2,
            x: 1,
            y: 1,
            vx: 0.0,
            vy: 0.0,
            t: 0,
            spread: 8.0,
            strength,
            follow: Some(7),
        };
        let mut dark = place(7);
        if let Order::Place { dark, .. } = &mut dark {
            *dark = true;
        }
        for order in [
            image(1, 4),
            dark.clone(),
            place(8),
            lantern(1.0),
            lantern(3.0),
        ] {
            chart.apply(&order);
        }
        assert!(chart.is_dark(7));
        assert!(!chart.is_dark(8) && !chart.is_dark(9));
        // Lanterns after the sprites they follow.
        assert_eq!(chart.replay(), [image(1, 4), dark, place(8), lantern(3.0)]);
        assert_eq!(chart.lanterns(), [lantern(3.0)]);
        chart.apply(&Order::Douse { lantern: 2 });
        assert_eq!(chart.lanterns(), []);
        chart.apply(&lantern(1.0));
        chart.apply(&Order::Clear);
        assert_eq!(chart.lanterns(), []);
        assert!(!chart.is_dark(7));
    }

    #[test]
    fn sprites_gone_by_themselves_are_pruned() {
        let mut chart = Chart::default();
        chart.apply(&image(1, 4));
        for sprite in 1..=3 {
            chart.apply(&place(sprite));
        }
        chart.apply(&Order::Expire {
            sprite: 1,
            t: 1_000,
        });
        // Four frames at 2 a second: two seconds.
        chart.apply(&Order::Animate {
            sprite: 2,
            t: 0,
            fps: 2.0,
            end: End::Remove,
        });
        assert_eq!(chart.prune(999), Vec::<u32>::new());
        assert_eq!(chart.len(), 3);
        assert_eq!(chart.prune(1_000), [1]);
        assert_eq!(chart.len(), 2);
        assert_eq!(chart.prune(2_000_000), [2]);
        assert_eq!(chart.len(), 1);
        assert_eq!(chart.sprites().collect::<Vec<_>>(), [3]);
        assert_eq!(chart.image_of(3), Some(1));
        assert_eq!(chart.image_of(2), None);
        assert_eq!(chart.replay_sprite(2), []);
    }

    #[test]
    fn dropped_sprites_are_replayed_until_they_go_and_pruned_then() {
        let mut chart = Chart::default();
        chart.apply(&image(1, 4));
        for sprite in 1..=3 {
            chart.apply(&place(sprite));
        }
        chart.apply(&Order::Drop {
            sprite: 1,
            t: 1_000,
        });
        // Four frames at 2 a second, dropped on the last after two seconds.
        chart.apply(&Order::Animate {
            sprite: 2,
            t: 0,
            fps: 2.0,
            end: End::Drop,
        });
        // A later expiry replaces a drop.
        chart.apply(&Order::Drop { sprite: 3, t: 5 });
        chart.apply(&Order::Expire {
            sprite: 3,
            t: 1_500_000,
        });
        assert_eq!(
            chart.replay_sprite(1)[1],
            Order::Drop {
                sprite: 1,
                t: 1_000
            }
        );
        assert_eq!(
            chart.replay_sprite(3)[1],
            Order::Expire {
                sprite: 3,
                t: 1_500_000
            }
        );
        assert_eq!(chart.prune(999), Vec::<u32>::new());
        assert_eq!(chart.prune(1_000), [1]);
        assert_eq!(chart.prune(1_999_999), [3]);
        assert_eq!(chart.prune(2_000_000), [2]);
        assert!(chart.is_empty());
    }

    const DISPLAY: (u32, u32) = (100, 100);

    /// An image `id` of `frames`, each `width` × `height`, with the
    /// first `opaque` pixels of frame `i` drawn, `opaque[i]` of them.
    fn drawn(id: u32, width: u32, height: u32, opaque: &[usize]) -> Order {
        let red = Some(Color::from_u32(0xff0000));
        let frames: Vec<_> = opaque
            .iter()
            .map(|&n| {
                let pixels = (0..(width * height) as usize)
                    .map(|i| if i < n { red } else { None })
                    .collect();
                Image::new(width, height, pixels).unwrap()
            })
            .collect();
        Order::image(id, &frames).unwrap()
    }

    fn at(sprite: u32, image: u32, x: i32, y: i32, dark: bool) -> Order {
        Order::Place {
            sprite,
            image,
            frame: 0,
            layer: 0,
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            t: 0,
            dark,
        }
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

    fn chart(orders: &[Order]) -> Chart {
        let mut chart = Chart::default();
        for order in orders {
            chart.apply(order);
        }
        chart
    }

    /// A map of 10 × 10 tiles of 10 × 10 pixels over the whole display,
    /// tile 0 solid, tile 1 transparent.
    fn map(cells: u16) -> [Order; 2] {
        [
            drawn(9, 10, 10, &[100, 0]),
            Order::Map {
                image: 9,
                columns: 10,
                rows: 10,
                cells: vec![cells; 100],
            },
        ]
    }

    #[test]
    fn the_scene_counts_the_opaque_pixels_of_sprites_drawn_whole() {
        let solid = drawn(1, 4, 4, &[16]);
        let half = drawn(2, 4, 4, &[8]);
        assert_eq!(chart(&[]).scene(0, DISPLAY), 0);
        assert_eq!(
            chart(&[solid.clone(), at(1, 1, 0, 0, false)]).scene(0, DISPLAY),
            16
        );
        assert_eq!(
            chart(&[half.clone(), at(1, 2, 5, 5, false)]).scene(0, DISPLAY),
            8
        );
        // Overlapping, each counts: both are sent.
        let both = [solid.clone(), at(1, 1, 0, 0, false), at(2, 1, 2, 2, false)];
        assert_eq!(chart(&both).scene(0, DISPLAY), 32);
        // As far as they lie on the display.
        for (x, y, n) in [(-2, 0, 8), (98, 98, 4), (100, 0, 0), (-4, -4, 0)] {
            let scene = chart(&[solid.clone(), at(1, 1, x, y, false)]).scene(0, DISPLAY);
            assert_eq!(scene, n, "at {x}, {y}");
        }
        // Moving off the display.
        let moving = Order::Place {
            sprite: 1,
            image: 1,
            frame: 0,
            layer: 0,
            x: 90,
            y: 0,
            vx: 100.0,
            vy: 0.0,
            t: 0,
            dark: false,
        };
        let chart_moving = chart(&[solid.clone(), moving]);
        assert_eq!(chart_moving.scene(0, DISPLAY), 16);
        assert_eq!(chart_moving.scene(1_000_000, DISPLAY), 0);
        // Dark sprites alone are not sent: no lantern lights them.
        assert_eq!(chart(&[solid, at(1, 1, 0, 0, true)]).scene(0, DISPLAY), 0);
    }

    #[test]
    fn the_scene_counts_the_frame_shown_and_not_what_went() {
        let image = drawn(1, 4, 4, &[16, 1]);
        let animated = [
            image.clone(),
            at(1, 1, 0, 0, false),
            Order::Animate {
                sprite: 1,
                t: 0,
                fps: 1.0,
                end: End::Remove,
            },
        ];
        let c = chart(&animated);
        assert_eq!(c.scene(500_000, DISPLAY), 16);
        assert_eq!(c.scene(1_500_000, DISPLAY), 1);
        assert_eq!(c.scene(2_500_000, DISPLAY), 0);
        let framed = [
            image.clone(),
            at(1, 1, 0, 0, false),
            Order::Frame {
                sprite: 1,
                frame: 1,
            },
        ];
        assert_eq!(chart(&framed).scene(0, DISPLAY), 1);
        let expiring = [
            image.clone(),
            at(1, 1, 0, 0, false),
            Order::Expire { sprite: 1, t: 10 },
        ];
        let c = chart(&expiring);
        assert_eq!((c.scene(9, DISPLAY), c.scene(10, DISPLAY)), (16, 0));
        // Dropped, it costs nothing more (ADR 41).
        let dropped = [
            image.clone(),
            at(1, 1, 0, 0, false),
            Order::Drop { sprite: 1, t: 10 },
        ];
        let c = chart(&dropped);
        assert_eq!((c.scene(9, DISPLAY), c.scene(10, DISPLAY)), (16, 0));
        let animated = [
            image,
            at(1, 1, 0, 0, false),
            Order::Animate {
                sprite: 1,
                t: 0,
                fps: 1.0,
                end: End::Drop,
            },
        ];
        let c = chart(&animated);
        assert_eq!(
            (c.scene(1_500_000, DISPLAY), c.scene(2_500_000, DISPLAY)),
            (1, 0)
        );
    }

    /// The light of a lantern of `strength` and spread 3 over the plane:
    /// `strength · 2π · 3²`.
    fn plane(strength: f64) -> f64 {
        strength * 2.0 * std::f64::consts::PI * 9.0
    }

    fn near(scene: u64, expected: f64) {
        assert!(
            (scene as f64 - expected).abs() <= 1.0 + expected * 0.01,
            "{scene}, expected {expected}"
        );
    }

    #[test]
    fn the_scene_counts_the_lit_world_by_its_light() {
        let [tiles, solid_map] = map(0);
        let lit = |orders: &[Order]| {
            let mut all = vec![tiles.clone(), solid_map.clone()];
            all.extend_from_slice(orders);
            chart(&all).scene(0, DISPLAY)
        };
        assert_eq!(lit(&[]), 0);
        near(lit(&[lantern(1, 50, 50, 1.0, None)]), plane(1.0));
        near(lit(&[lantern(1, 50, 50, 3.0, None)]), plane(3.0));
        // Lanterns add up, apart or in one place.
        near(
            lit(&[lantern(1, 20, 20, 1.0, None), lantern(2, 80, 80, 1.0, None)]),
            2.0 * plane(1.0),
        );
        near(
            lit(&[lantern(1, 50, 50, 1.0, None), lantern(2, 50, 50, 1.0, None)]),
            2.0 * plane(1.0),
        );
        // In a corner, a quarter of it.
        near(lit(&[lantern(1, 0, 0, 1.0, None)]), plane(1.0) / 4.0 + 3.0);
        // A sprite drawn whole covers the world: its pixels, not the light.
        let cover = drawn(1, 30, 30, &[900]);
        near(
            lit(&[
                cover,
                at(1, 1, 35, 35, false),
                lantern(1, 50, 50, 1.0, None),
            ]),
            900.0,
        );
        // Following a sprite, and gone with it.
        let small = drawn(2, 1, 1, &[1]);
        near(
            lit(&[
                small.clone(),
                at(5, 2, 47, 47, true),
                lantern(1, 3, 3, 1.0, Some(5)),
            ]),
            plane(1.0),
        );
        assert_eq!(lit(&[lantern(1, 3, 3, 1.0, Some(5))]), 0);
    }

    #[test]
    fn the_scene_lights_only_where_there_is_world() {
        let [tiles, empty_map] = map(1);
        let lantern = lantern(1, 50, 50, 1.0, None);
        assert_eq!(chart(std::slice::from_ref(&lantern)).scene(0, DISPLAY), 0);
        let c = chart(&[tiles.clone(), empty_map.clone(), lantern.clone()]);
        assert_eq!(c.scene(0, DISPLAY), 0);
        let [_, no_tiles] = map(NO_TILE);
        assert_eq!(
            chart(&[tiles.clone(), no_tiles, lantern.clone()]).scene(0, DISPLAY),
            0
        );
        // A dark sprite of 4 × 4 right at the lantern, all lit about fully.
        let dark = [drawn(1, 4, 4, &[16]), at(1, 1, 48, 48, true), lantern];
        let scene = chart(&dark).scene(0, DISPLAY);
        assert!((13..=16).contains(&scene), "{scene}");
    }
}
