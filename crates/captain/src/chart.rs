//! The chart: what the game has ordered so far, kept so that a sailor that
//! logs in later can be given the same state as the others: images, the
//! map (ADR 26) and sprites.

use std::collections::BTreeMap;

use pixelgischt::Trajectory;
use pixelgischt::protocol::{End, Order};

/// A sprite as ordered.
#[derive(Clone, Debug, PartialEq)]
struct Sprite {
    image: u32,
    frame: u32,
    layer: u16,
    trajectory: Trajectory,
    animation: Option<(u64, f32, End)>,
    expires: Option<u64>,
    dark: bool,
}

#[derive(Debug, Default)]
pub struct Chart {
    /// The `Image` orders, by id.
    images: BTreeMap<u32, Order>,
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
            Order::Image { id, .. } => {
                self.images.insert(*id, order.clone());
            }
            Order::Forget { id } => {
                self.images.remove(id);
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
                    s.expires = Some(t);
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
        let images = &self.images;
        let mut gone = Vec::new();
        self.sprites.retain(|&id, s| {
            let ended = s.expires.is_some_and(|t| t <= now)
                || match (s.animation, images.get(&s.image)) {
                    (Some((t, fps, End::Remove)), Some(Order::Image { frames, .. })) => {
                        let lasts = f64::from(*frames) / f64::from(fps) * 1e6;
                        t as f64 + lasts <= now as f64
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

    /// What every sailor holds: the `Image` orders of the images known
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
        if let Some(t) = s.expires {
            orders.push(Order::Expire { sprite, t });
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
}
