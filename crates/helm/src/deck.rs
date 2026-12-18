//! The deck: the game's sprites, map and lanterns as the helm keeps them,
//! behind the script's interface (`docs/games/interface.md`). What the
//! script does here becomes orders for the crew; the deck keeps enough of it
//! to answer where a sprite is, what a cell of the map holds, and to know
//! which sprites have gone by themselves. Lanterns that go out by
//! themselves are doused by the deck when their time comes.

use std::collections::HashMap;

use pixelgischt::Trajectory;
use pixelgischt::game::Weights;
use pixelgischt::motion::Animation;
use pixelgischt::protocol::{End, MAX_CELLS, NO_TILE, Order};

/// The widest spread of a lantern, in pixels.
pub const MAX_SPREAD: f64 = 1000.0;
/// The strongest lantern: copies a round at its centre.
pub const MAX_STRENGTH: f64 = 16.0;

/// What a game may do at most.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Sprites at a time.
    pub sprites: usize,
    /// Orders per tick, or for the start.
    pub orders: usize,
    /// Lanterns at a time.
    pub lanterns: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            sprites: 10_000,
            orders: 20_000,
            lanterns: 256,
        }
    }
}

#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum DeckError {
    #[error("there is no image {0:?}")]
    UnknownImage(String),
    #[error("image {image:?} has no frame {frame}")]
    UnknownFrame { image: String, frame: i64 },
    #[error("{0} is not a number this can take")]
    NotANumber(String),
    #[error("more than {0} sprites at a time")]
    TooManySprites(usize),
    #[error("more than {0} orders in one tick")]
    TooManyOrders(usize),
    #[error("more than {0} lanterns at a time")]
    TooManyLanterns(usize),
    #[error("{0}")]
    BadMap(String),
    #[error("there is no map")]
    NoMap,
    #[error("a lantern follows only a sprite every sailor draws, dark or of weight 1")]
    Unfollowable,
}

/// An image the game may show.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
}

/// Where a new sprite starts, as the script gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Spec {
    pub image: String,
    pub frame: i64,
    pub layer: i64,
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    /// The share of the crew that draws it; all of it when `None`.
    pub weight: Option<f64>,
    /// Part of the world, seen only where lanterns light it (ADR 26).
    pub dark: bool,
}

/// A new lantern, as the script gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Light {
    /// Where it is, or with `follow` where it is from the sprite's top
    /// left.
    pub x: f64,
    pub y: f64,
    pub vx: f64,
    pub vy: f64,
    pub spread: f64,
    pub strength: f64,
    /// The sprite it follows.
    pub follow: Option<u32>,
}

#[derive(Clone, Debug)]
struct Lantern {
    trajectory: Trajectory,
    spread: f32,
    strength: f32,
    follow: Option<u32>,
    /// When it goes out by itself.
    expires: Option<u64>,
}

/// The map as laid.
#[derive(Clone, Debug)]
struct Map {
    image: String,
    frames: u32,
    columns: u32,
    rows: u32,
    cells: Vec<u16>,
}

#[derive(Clone, Debug)]
struct Ship {
    image: String,
    frames: u32,
    trajectory: Trajectory,
    /// When it goes by itself, by expiry.
    expires: Option<u64>,
    /// When it goes by itself, at the end of an animation.
    animation_ends: Option<u64>,
    /// Whether every sailor draws it: dark, or of weight 1.
    everywhere: bool,
}

impl Ship {
    fn ends(&self) -> Option<u64> {
        match (self.expires, self.animation_ends) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

#[derive(Debug)]
pub struct Deck {
    limits: Limits,
    /// The captain's time at the start of the game, and now, in
    /// microseconds.
    start: u64,
    now: u64,
    pictures: HashMap<String, Picture>,
    ships: HashMap<u32, Ship>,
    next: u32,
    orders: Vec<Order>,
    weights: Weights,
    lanterns: HashMap<u32, Lantern>,
    next_lantern: u32,
    map: Option<Map>,
}

impl Deck {
    /// A deck for a game started at `start` on the captain's clock, with
    /// `pictures` by name.
    pub fn new(limits: Limits, start: u64, pictures: HashMap<String, Picture>) -> Deck {
        Deck {
            limits,
            start,
            now: start,
            pictures,
            ships: HashMap::new(),
            next: 1,
            orders: Vec::new(),
            weights: Vec::new(),
            lanterns: HashMap::new(),
            next_lantern: 1,
            map: None,
        }
    }

    pub fn pictures(&self) -> &HashMap<String, Picture> {
        &self.pictures
    }

    /// Seconds since the game started.
    pub fn time(&self) -> f64 {
        (self.now - self.start) as f64 / 1e6
    }

    /// Moves on to `now` on the captain's clock: sprites whose time is up
    /// are gone, and lanterns whose time is up are doused. The douses do not
    /// count against the orders of a tick.
    pub fn advance(&mut self, now: u64) {
        self.now = self.now.max(now);
        let now = self.now;
        self.ships
            .retain(|_, ship| ship.ends().is_none_or(|t| t > now));
        let mut out: Vec<u32> = self
            .lanterns
            .iter()
            .filter(|(_, l)| l.expires.is_some_and(|t| t <= now))
            .map(|(&id, _)| id)
            .collect();
        out.sort_unstable();
        for lantern in out {
            self.lanterns.remove(&lantern);
            self.orders.push(Order::Douse { lantern });
        }
    }

    /// The orders given since the last call.
    pub fn take_orders(&mut self) -> Vec<Order> {
        std::mem::take(&mut self.orders)
    }

    /// The weights of sprites created since the last call, where not 1.
    pub fn take_weights(&mut self) -> Weights {
        std::mem::take(&mut self.weights)
    }

    /// Sprites there now.
    pub fn len(&self) -> usize {
        self.ships.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ships.is_empty()
    }

    /// Creates a sprite; returns its id.
    pub fn sprite(&mut self, spec: &Spec) -> Result<u32, DeckError> {
        if self.ships.len() >= self.limits.sprites {
            return Err(DeckError::TooManySprites(self.limits.sprites));
        }
        let picture = self.picture(&spec.image)?.clone();
        let frame = frame(&spec.image, &picture, spec.frame)?;
        let layer = u16::try_from(spec.layer)
            .map_err(|_| DeckError::NotANumber(format!("layer {}", spec.layer)))?;
        let trajectory = self.trajectory(spec.x, spec.y, spec.vx, spec.vy)?;
        let weight = match spec.weight {
            None => 1.0,
            Some(w) if w > 0.0 && w <= 1.0 => w as f32,
            Some(w) => return Err(DeckError::NotANumber(format!("weight {w}"))),
        };
        let id = self.next;
        self.next += 1;
        self.order(Order::Place {
            sprite: id,
            image: picture.id,
            frame,
            layer,
            x: trajectory.x,
            y: trajectory.y,
            vx: trajectory.vx,
            vy: trajectory.vy,
            t: trajectory.t,
            dark: spec.dark,
        })?;
        if weight < 1.0 {
            self.weights.push((id, weight));
        }
        self.ships.insert(
            id,
            Ship {
                image: spec.image.clone(),
                frames: picture.frames,
                trajectory,
                expires: None,
                animation_ends: None,
                everywhere: spec.dark || weight >= 1.0,
            },
        );
        Ok(id)
    }

    /// Stamps a sprite on the display (ADR 41): placed and dropped at once,
    /// drawn once and left there; gone to the game right away.
    pub fn stamp(&mut self, spec: &Spec) -> Result<(), DeckError> {
        let id = self.sprite(spec)?;
        self.order(Order::Drop {
            sprite: id,
            t: self.now,
        })?;
        self.ships.remove(&id);
        Ok(())
    }

    /// Lays the map: `columns` × `rows` cells of frames of `image`, given
    /// row by row, each a frame or -1 for no tile. Replaces a map laid
    /// before.
    pub fn lay_map(
        &mut self,
        image: &str,
        columns: i64,
        rows: i64,
        cells: &[i64],
    ) -> Result<(), DeckError> {
        let picture = self.picture(image)?.clone();
        let size = |name: &str, n: i64| {
            u32::try_from(n)
                .ok()
                .filter(|&n| n >= 1)
                .ok_or_else(|| DeckError::BadMap(format!("{name} {n}")))
        };
        let (columns, rows) = (size("columns", columns)?, size("rows", rows)?);
        let count = u64::from(columns) * u64::from(rows);
        if count > MAX_CELLS as u64 {
            return Err(DeckError::BadMap(format!(
                "{count} cells, more than {MAX_CELLS}"
            )));
        }
        if cells.len() as u64 != count {
            return Err(DeckError::BadMap(format!(
                "{} cells for {columns} × {rows}",
                cells.len()
            )));
        }
        let cells = cells
            .iter()
            .map(|&cell| tile(image, picture.frames, cell))
            .collect::<Result<Vec<u16>, _>>()?;
        self.order(Order::Map {
            image: picture.id,
            columns,
            rows,
            cells: cells.clone(),
        })?;
        self.map = Some(Map {
            image: image.to_string(),
            frames: picture.frames,
            columns,
            rows,
            cells,
        });
        Ok(())
    }

    /// Sets the cell at `column`, `row` of the map to frame `frame`, or -1
    /// for no tile.
    pub fn set_tile(&mut self, column: i64, row: i64, frame: i64) -> Result<(), DeckError> {
        let map = self.map.as_ref().ok_or(DeckError::NoMap)?;
        let cell = cell(map, column, row)
            .ok_or_else(|| DeckError::BadMap(format!("no cell {column}, {row} on the map")))?;
        let tile = tile(&map.image, map.frames, frame)?;
        if map.cells[cell] == tile {
            return Ok(());
        }
        self.order(Order::Tile {
            column: column as u32,
            row: row as u32,
            tile,
        })?;
        self.map.as_mut().expect("laid").cells[cell] = tile;
        Ok(())
    }

    /// The frame in the cell at `column`, `row` of the map; `None` for no
    /// tile, no map, or a cell outside it.
    pub fn tile(&self, column: i64, row: i64) -> Option<u32> {
        let map = self.map.as_ref()?;
        let tile = map.cells[cell(map, column, row)?];
        (tile != NO_TILE).then_some(u32::from(tile))
    }

    /// Lights a lantern; returns its id.
    pub fn lantern(&mut self, light: &Light) -> Result<u32, DeckError> {
        if self.lanterns.len() >= self.limits.lanterns {
            return Err(DeckError::TooManyLanterns(self.limits.lanterns));
        }
        if let Some(sprite) = light.follow
            && self.ships.get(&sprite).is_some_and(|s| !s.everywhere)
        {
            return Err(DeckError::Unfollowable);
        }
        let lantern = Lantern {
            trajectory: self.trajectory(light.x, light.y, light.vx, light.vy)?,
            spread: spread(light.spread)?,
            strength: strength(light.strength)?,
            follow: light.follow,
            expires: None,
        };
        let id = self.next_lantern;
        self.next_lantern += 1;
        self.light(id, &lantern)?;
        self.lanterns.insert(id, lantern);
        Ok(id)
    }

    /// Whether lantern `id` still burns. Everything else does nothing for a
    /// lantern that went out.
    pub fn burns(&self, id: u32) -> bool {
        self.lanterns.contains_key(&id)
    }

    /// Sends lantern `id` on from `x`, `y` now, at `vx`, `vy`; for a lantern
    /// following a sprite, `x`, `y` are from the sprite's top left.
    pub fn steer_lantern(
        &mut self,
        id: u32,
        x: f64,
        y: f64,
        vx: f64,
        vy: f64,
    ) -> Result<(), DeckError> {
        let trajectory = self.trajectory(x, y, vx, vy)?;
        self.relight(id, |l| l.trajectory = trajectory)
    }

    /// Sets lantern `id`'s strength.
    pub fn strength(&mut self, id: u32, strength: f64) -> Result<(), DeckError> {
        let strength = self::strength(strength)?;
        self.relight(id, |l| l.strength = strength)
    }

    /// Lets lantern `id` go out by itself `seconds` from now.
    pub fn expire_lantern(&mut self, id: u32, seconds: f64) -> Result<(), DeckError> {
        if !(seconds.is_finite() && seconds >= 0.0) {
            return Err(DeckError::NotANumber(format!("{seconds} seconds")));
        }
        if let Some(lantern) = self.lanterns.get_mut(&id) {
            lantern.expires = Some(self.now.saturating_add((seconds * 1e6) as u64));
        }
        Ok(())
    }

    /// Puts lantern `id` out.
    pub fn douse(&mut self, id: u32) -> Result<(), DeckError> {
        if !self.burns(id) {
            return Ok(());
        }
        self.order(Order::Douse { lantern: id })?;
        self.lanterns.remove(&id);
        Ok(())
    }

    /// Changes lantern `id` and sends it whole again.
    fn relight(&mut self, id: u32, change: impl FnOnce(&mut Lantern)) -> Result<(), DeckError> {
        let Some(mut lantern) = self.lanterns.get(&id).cloned() else {
            return Ok(());
        };
        change(&mut lantern);
        self.light(id, &lantern)?;
        self.lanterns.insert(id, lantern);
        Ok(())
    }

    fn light(&mut self, id: u32, lantern: &Lantern) -> Result<(), DeckError> {
        let t = lantern.trajectory;
        self.order(Order::Lantern {
            lantern: id,
            x: t.x,
            y: t.y,
            vx: t.vx,
            vy: t.vy,
            t: t.t,
            spread: lantern.spread,
            strength: lantern.strength,
            follow: lantern.follow,
        })
    }

    /// Whether sprite `id` is there; gone once removed, expired or at the
    /// end of an animation that removes it. Everything else does nothing
    /// for a sprite that is gone.
    pub fn alive(&self, id: u32) -> bool {
        self.ships.contains_key(&id)
    }

    /// Sends sprite `id` on from `x`, `y` now, at `vx`, `vy` pixels per
    /// second.
    pub fn steer(&mut self, id: u32, x: f64, y: f64, vx: f64, vy: f64) -> Result<(), DeckError> {
        let trajectory = self.trajectory(x, y, vx, vy)?;
        if !self.alive(id) {
            return Ok(());
        }
        self.order(Order::Move {
            sprite: id,
            x: trajectory.x,
            y: trajectory.y,
            vx: trajectory.vx,
            vy: trajectory.vy,
            t: trajectory.t,
        })?;
        self.ships.get_mut(&id).expect("alive").trajectory = trajectory;
        Ok(())
    }

    /// Shows frame `frame` of sprite `id`'s image; ends an animation.
    pub fn frame(&mut self, id: u32, frame: i64) -> Result<(), DeckError> {
        let Some(ship) = self.ships.get(&id) else {
            return Ok(());
        };
        let picture = self.picture(&ship.image)?;
        let frame = self::frame(&ship.image, picture, frame)?;
        self.order(Order::Frame { sprite: id, frame })?;
        self.ships.get_mut(&id).expect("alive").animation_ends = None;
        Ok(())
    }

    /// Plays sprite `id`'s frames from the first, `fps` a second, then
    /// `end`. A rate of 0 stops on the frame shown.
    pub fn animate(&mut self, id: u32, fps: f64, end: End) -> Result<(), DeckError> {
        if !(fps.is_finite() && fps >= 0.0 && fps <= f64::from(f32::MAX)) {
            return Err(DeckError::NotANumber(format!("frame rate {fps}")));
        }
        let Some(ship) = self.ships.get(&id) else {
            return Ok(());
        };
        // Gone after the last frame as the sailors count it.
        let ends = matches!(end, End::Remove | End::Drop)
            .then(|| {
                Animation {
                    t: self.now,
                    fps: fps as f32,
                    end,
                }
                .over(ship.frames)
            })
            .flatten();
        self.order(Order::Animate {
            sprite: id,
            t: self.now,
            fps: fps as f32,
            end,
        })?;
        self.ships.get_mut(&id).expect("alive").animation_ends = ends;
        Ok(())
    }

    /// Lets sprite `id` go by itself `seconds` from now: dropped (ADR 41)
    /// with `drop`, else removed.
    pub fn expire(&mut self, id: u32, seconds: f64, drop: bool) -> Result<(), DeckError> {
        if !(seconds.is_finite() && seconds >= 0.0) {
            return Err(DeckError::NotANumber(format!("{seconds} seconds")));
        }
        if !self.alive(id) {
            return Ok(());
        }
        // Saturates far in the future.
        let t = self.now.saturating_add((seconds * 1e6) as u64);
        self.order(if drop {
            Order::Drop { sprite: id, t }
        } else {
            Order::Expire { sprite: id, t }
        })?;
        self.ships.get_mut(&id).expect("alive").expires = Some(t);
        Ok(())
    }

    /// Removes sprite `id`.
    pub fn remove(&mut self, id: u32) -> Result<(), DeckError> {
        if !self.alive(id) {
            return Ok(());
        }
        self.order(Order::Remove { sprite: id })?;
        self.ships.remove(&id);
        Ok(())
    }

    /// Where sprite `id` is now, in whole pixels, as the sailors draw it.
    pub fn position(&self, id: u32) -> Option<(i32, i32)> {
        Some(self.ships.get(&id)?.trajectory.at(self.now))
    }

    fn picture(&self, name: &str) -> Result<&Picture, DeckError> {
        self.pictures
            .get(name)
            .ok_or_else(|| DeckError::UnknownImage(name.to_string()))
    }

    fn trajectory(&self, x: f64, y: f64, vx: f64, vy: f64) -> Result<Trajectory, DeckError> {
        let whole = |name: &str, v: f64| {
            if v.is_finite() && v >= f64::from(i32::MIN) && v <= f64::from(i32::MAX) {
                Ok(v.floor() as i32)
            } else {
                Err(DeckError::NotANumber(format!("{name} {v}")))
            }
        };
        let speed = |name: &str, v: f64| {
            if v.is_finite() && v.abs() <= f64::from(f32::MAX) {
                Ok(v as f32)
            } else {
                Err(DeckError::NotANumber(format!("{name} {v}")))
            }
        };
        Ok(Trajectory {
            x: whole("x", x)?,
            y: whole("y", y)?,
            vx: speed("vx", vx)?,
            vy: speed("vy", vy)?,
            t: self.now,
        })
    }

    fn order(&mut self, order: Order) -> Result<(), DeckError> {
        if self.orders.len() >= self.limits.orders {
            return Err(DeckError::TooManyOrders(self.limits.orders));
        }
        self.orders.push(order);
        Ok(())
    }
}

/// The index of the cell at `column`, `row`, if the map has it.
fn cell(map: &Map, column: i64, row: i64) -> Option<usize> {
    let column = u32::try_from(column).ok().filter(|&c| c < map.columns)?;
    let row = u32::try_from(row).ok().filter(|&r| r < map.rows)?;
    Some(row as usize * map.columns as usize + column as usize)
}

/// A cell: frame `frame` of an image of `frames` frames, or no tile for
/// -1. A frame of 65535 or more cannot be a tile.
fn tile(image: &str, frames: u32, frame: i64) -> Result<u16, DeckError> {
    if frame == -1 {
        return Ok(NO_TILE);
    }
    u16::try_from(frame)
        .ok()
        .filter(|&f| f != NO_TILE && u32::from(f) < frames)
        .ok_or_else(|| DeckError::UnknownFrame {
            image: image.to_string(),
            frame,
        })
}

fn spread(spread: f64) -> Result<f32, DeckError> {
    if spread > 0.0 && spread <= MAX_SPREAD {
        Ok(spread as f32)
    } else {
        Err(DeckError::NotANumber(format!("spread {spread}")))
    }
}

fn strength(strength: f64) -> Result<f32, DeckError> {
    if (0.0..=MAX_STRENGTH).contains(&strength) {
        Ok(strength as f32)
    } else {
        Err(DeckError::NotANumber(format!("strength {strength}")))
    }
}

/// Frame `frame` of `picture`, if it has it.
fn frame(image: &str, picture: &Picture, frame: i64) -> Result<u32, DeckError> {
    u32::try_from(frame)
        .ok()
        .filter(|&f| f < picture.frames)
        .ok_or_else(|| DeckError::UnknownFrame {
            image: image.to_string(),
            frame,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: u64 = 1_000_000;

    fn deck(limits: Limits) -> Deck {
        let pictures = HashMap::from([(
            "ship".to_string(),
            Picture {
                id: 7,
                width: 4,
                height: 2,
                frames: 4,
            },
        )]);
        Deck::new(limits, START, pictures)
    }

    fn ship(x: f64, vx: f64) -> Spec {
        Spec {
            image: "ship".into(),
            x,
            vx,
            ..Spec::default()
        }
    }

    #[test]
    fn sprites_become_orders() {
        let mut deck = deck(Limits::default());
        deck.advance(START + 500_000);
        assert_eq!(deck.time(), 0.5);
        let id = deck.sprite(&ship(3.7, 10.0)).unwrap();
        assert_eq!(
            deck.take_orders(),
            [Order::Place {
                sprite: id,
                image: 7,
                frame: 0,
                layer: 0,
                x: 3,
                y: 0,
                vx: 10.0,
                vy: 0.0,
                t: START + 500_000,
                dark: false,
            }]
        );
        deck.advance(START + 1_500_000);
        assert_eq!(deck.position(id), Some((13, 0)));
        deck.steer(id, 0.0, 5.0, 0.0, -1.0).unwrap();
        deck.frame(id, 3).unwrap();
        deck.animate(id, 8.0, End::Loop).unwrap();
        deck.expire(id, 2.0, false).unwrap();
        assert_eq!(
            deck.take_orders(),
            [
                Order::Move {
                    sprite: id,
                    x: 0,
                    y: 5,
                    vx: 0.0,
                    vy: -1.0,
                    t: START + 1_500_000
                },
                Order::Frame {
                    sprite: id,
                    frame: 3
                },
                Order::Animate {
                    sprite: id,
                    t: START + 1_500_000,
                    fps: 8.0,
                    end: End::Loop
                },
                Order::Expire {
                    sprite: id,
                    t: START + 3_500_000
                },
            ]
        );
        deck.remove(id).unwrap();
        assert_eq!(deck.take_orders(), [Order::Remove { sprite: id }]);
        assert!(!deck.alive(id));
        assert_eq!(deck.position(id), None);
    }

    #[test]
    fn weights_other_than_one_are_kept_for_the_captain() {
        let mut deck = deck(Limits::default());
        let full = deck.sprite(&ship(0.0, 0.0)).unwrap();
        let light = deck
            .sprite(&Spec {
                weight: Some(0.25),
                ..ship(0.0, 0.0)
            })
            .unwrap();
        deck.sprite(&Spec {
            weight: Some(1.0),
            ..ship(0.0, 0.0)
        })
        .unwrap();
        assert_ne!(full, light);
        assert_eq!(deck.take_weights(), [(light, 0.25)]);
        assert_eq!(deck.take_weights(), []);
        for wrong in [0.0, -0.5, 1.5, f64::NAN, f64::INFINITY] {
            let spec = Spec {
                weight: Some(wrong),
                ..ship(0.0, 0.0)
            };
            assert!(
                matches!(deck.sprite(&spec), Err(DeckError::NotANumber(_))),
                "{wrong}"
            );
        }
        assert_eq!(deck.len(), 3);
    }

    #[test]
    fn ids_are_new_for_every_sprite() {
        let mut deck = deck(Limits::default());
        let a = deck.sprite(&ship(0.0, 0.0)).unwrap();
        deck.remove(a).unwrap();
        let b = deck.sprite(&ship(0.0, 0.0)).unwrap();
        assert_ne!(a, b);
    }

    #[test]
    fn sprites_go_by_themselves_and_are_left_alone_then() {
        let mut deck = deck(Limits::default());
        let expiring = deck.sprite(&ship(0.0, 0.0)).unwrap();
        deck.expire(expiring, 1.0, false).unwrap();
        let animated = deck.sprite(&ship(0.0, 0.0)).unwrap();
        // Four frames at 8 a second: half a second.
        deck.animate(animated, 8.0, End::Remove).unwrap();
        let held = deck.sprite(&ship(0.0, 0.0)).unwrap();
        deck.animate(held, 8.0, End::Hold).unwrap();
        deck.take_orders();
        deck.advance(START + 499_999);
        assert_eq!(deck.len(), 3);
        deck.advance(START + 500_000);
        assert!(!deck.alive(animated));
        deck.advance(START + 1_000_000);
        assert!(!deck.alive(expiring));
        assert!(deck.alive(held));
        // Orders for gone sprites are not sent.
        deck.steer(expiring, 1.0, 1.0, 0.0, 0.0).unwrap();
        deck.frame(animated, 1).unwrap();
        deck.remove(expiring).unwrap();
        deck.expire(animated, 1.0, false).unwrap();
        deck.animate(animated, 1.0, End::Hold).unwrap();
        assert_eq!(deck.take_orders(), []);
        // A frame of its own ends an animation, and its removal.
        let stopped = deck.sprite(&ship(0.0, 0.0)).unwrap();
        deck.animate(stopped, 8.0, End::Remove).unwrap();
        deck.frame(stopped, 0).unwrap();
        deck.advance(START + 9_000_000);
        assert!(deck.alive(stopped));
        // Time never runs back.
        deck.advance(START);
        assert_eq!(deck.time(), 9.0);
    }

    #[test]
    fn sprites_dropped_go_as_they_are_left_on_the_display() {
        let mut deck = deck(Limits::default());
        let dropping = deck.sprite(&ship(0.0, 0.0)).unwrap();
        deck.expire(dropping, 1.0, true).unwrap();
        let animated = deck.sprite(&ship(0.0, 0.0)).unwrap();
        // Four frames at 8 a second: dropped after half a second.
        deck.animate(animated, 8.0, End::Drop).unwrap();
        let orders = deck.take_orders();
        assert!(orders.contains(&Order::Drop {
            sprite: dropping,
            t: START + 1_000_000
        }));
        assert!(orders.contains(&Order::Animate {
            sprite: animated,
            t: START,
            fps: 8.0,
            end: End::Drop
        }));
        deck.advance(START + 499_999);
        assert_eq!(deck.len(), 2);
        deck.advance(START + 500_000);
        assert!(!deck.alive(animated));
        deck.advance(START + 1_000_000);
        assert!(!deck.alive(dropping));
        assert_eq!(deck.position(dropping), None);
        // Orders for them are not sent.
        deck.expire(dropping, 1.0, true).unwrap();
        assert_eq!(deck.take_orders(), []);
    }

    #[test]
    fn a_stamp_is_placed_and_dropped_at_once() {
        let mut deck = deck(Limits {
            sprites: 1,
            ..Limits::default()
        });
        deck.advance(START + 7);
        for _ in 0..3 {
            deck.stamp(&Spec {
                weight: Some(0.5),
                ..ship(3.0, 0.0)
            })
            .unwrap();
        }
        // Gone to the game at once: the limit of one sprite never reached.
        assert!(deck.is_empty());
        let orders = deck.take_orders();
        assert_eq!(orders.len(), 6);
        assert!(matches!(
            orders[0],
            Order::Place {
                sprite: 1,
                x: 3,
                ..
            }
        ));
        assert_eq!(
            orders[1],
            Order::Drop {
                sprite: 1,
                t: START + 7
            }
        );
        assert_eq!(deck.take_weights(), [(1, 0.5), (2, 0.5), (3, 0.5)]);
        // What does not fit fails as for a sprite.
        assert_eq!(
            deck.stamp(&Spec {
                image: "kraken".into(),
                ..Spec::default()
            }),
            Err(DeckError::UnknownImage("kraken".into()))
        );
    }

    #[test]
    fn wrong_values_are_errors() {
        let mut deck = deck(Limits::default());
        assert_eq!(
            deck.sprite(&Spec {
                image: "kraken".into(),
                ..Spec::default()
            }),
            Err(DeckError::UnknownImage("kraken".into()))
        );
        for frame in [-1, 4] {
            assert!(matches!(
                deck.sprite(&Spec {
                    frame,
                    ..ship(0.0, 0.0)
                }),
                Err(DeckError::UnknownFrame { .. })
            ));
        }
        for spec in [
            ship(f64::NAN, 0.0),
            ship(0.0, f64::INFINITY),
            ship(1e12, 0.0),
            Spec {
                layer: 70_000,
                ..ship(0.0, 0.0)
            },
        ] {
            assert!(matches!(deck.sprite(&spec), Err(DeckError::NotANumber(_))));
        }
        let id = deck.sprite(&ship(0.0, 0.0)).unwrap();
        assert!(matches!(
            deck.frame(id, 9),
            Err(DeckError::UnknownFrame { .. })
        ));
        assert!(matches!(
            deck.animate(id, -1.0, End::Hold),
            Err(DeckError::NotANumber(_))
        ));
        assert!(matches!(
            deck.expire(id, f64::NAN, false),
            Err(DeckError::NotANumber(_))
        ));
        assert!(matches!(
            deck.steer(id, 0.0, 0.0, f64::NAN, 0.0),
            Err(DeckError::NotANumber(_))
        ));
        // Far in the future is fine.
        deck.expire(id, 1e30, false).unwrap();
    }

    #[test]
    fn limits_hold() {
        let mut deck = deck(Limits {
            sprites: 2,
            orders: 3,
            ..Limits::default()
        });
        let a = deck.sprite(&ship(0.0, 0.0)).unwrap();
        deck.sprite(&ship(0.0, 0.0)).unwrap();
        assert_eq!(
            deck.sprite(&ship(0.0, 0.0)),
            Err(DeckError::TooManySprites(2))
        );
        deck.frame(a, 1).unwrap();
        assert_eq!(deck.frame(a, 2), Err(DeckError::TooManyOrders(3)));
        // A new tick, new orders.
        deck.take_orders();
        deck.frame(a, 2).unwrap();
    }

    #[test]
    fn the_map_becomes_orders_and_answers_what_its_cells_hold() {
        let mut deck = deck(Limits::default());
        assert_eq!(deck.set_tile(0, 0, 1), Err(DeckError::NoMap));
        assert_eq!(deck.tile(0, 0), None);
        deck.lay_map("ship", 3, 2, &[0, 1, -1, 3, 3, 3]).unwrap();
        assert_eq!(
            deck.take_orders(),
            [Order::Map {
                image: 7,
                columns: 3,
                rows: 2,
                cells: vec![0, 1, NO_TILE, 3, 3, 3],
            }]
        );
        assert_eq!(deck.tile(1, 0), Some(1));
        assert_eq!(deck.tile(2, 0), None);
        assert_eq!(deck.tile(3, 0), None);
        assert_eq!(deck.tile(-1, 0), None);
        deck.set_tile(2, 0, 2).unwrap();
        deck.set_tile(0, 1, -1).unwrap();
        // The same again sends nothing.
        deck.set_tile(0, 1, -1).unwrap();
        assert_eq!(
            deck.take_orders(),
            [
                Order::Tile {
                    column: 2,
                    row: 0,
                    tile: 2
                },
                Order::Tile {
                    column: 0,
                    row: 1,
                    tile: NO_TILE
                },
            ]
        );
        assert_eq!(deck.tile(2, 0), Some(2));
        assert_eq!(deck.tile(0, 1), None);
        assert!(matches!(deck.set_tile(3, 0, 0), Err(DeckError::BadMap(_))));
        assert!(matches!(
            deck.set_tile(0, 0, 4),
            Err(DeckError::UnknownFrame { .. })
        ));
        assert!(matches!(
            deck.set_tile(0, 0, -2),
            Err(DeckError::UnknownFrame { .. })
        ));
        // A new map replaces the old.
        deck.lay_map("ship", 1, 1, &[2]).unwrap();
        assert_eq!(deck.tile(0, 0), Some(2));
        assert_eq!(deck.tile(1, 0), None);
    }

    #[test]
    fn maps_that_do_not_fit_are_errors() {
        let mut deck = deck(Limits::default());
        assert_eq!(
            deck.lay_map("kraken", 1, 1, &[0]),
            Err(DeckError::UnknownImage("kraken".into()))
        );
        for (columns, rows, cells) in [(0, 1, vec![]), (2, -1, vec![]), (2, 2, vec![0; 3])] {
            assert!(matches!(
                deck.lay_map("ship", columns, rows, &cells),
                Err(DeckError::BadMap(_))
            ));
        }
        let too_many = (MAX_CELLS + 1) as i64;
        assert!(matches!(
            deck.lay_map("ship", too_many, 1, &[]),
            Err(DeckError::BadMap(_))
        ));
        assert!(matches!(
            deck.lay_map("ship", 1, 1, &[4]),
            Err(DeckError::UnknownFrame { .. })
        ));
        assert_eq!(deck.take_orders(), []);
        assert_eq!(deck.set_tile(0, 0, 0), Err(DeckError::NoMap));
    }

    fn lamp(x: f64) -> Light {
        Light {
            x,
            spread: 4.0,
            strength: 2.0,
            ..Light::default()
        }
    }

    #[test]
    fn lanterns_become_orders_and_go_out_by_themselves() {
        let mut deck = deck(Limits::default());
        deck.advance(START + 500_000);
        let a = deck.lantern(&lamp(3.0)).unwrap();
        let lantern = |x, vx, strength, t| Order::Lantern {
            lantern: a,
            x,
            y: 0,
            vx,
            vy: 0.0,
            t,
            spread: 4.0,
            strength,
            follow: None,
        };
        assert_eq!(deck.take_orders(), [lantern(3, 0.0, 2.0, START + 500_000)]);
        deck.steer_lantern(a, 5.0, 0.0, 2.0, 0.0).unwrap();
        deck.strength(a, 0.5).unwrap();
        // Sent whole each time, the trajectory where it was set.
        assert_eq!(
            deck.take_orders(),
            [
                lantern(5, 2.0, 2.0, START + 500_000),
                lantern(5, 2.0, 0.5, START + 500_000)
            ]
        );
        deck.expire_lantern(a, 1.0).unwrap();
        assert_eq!(deck.take_orders(), []);
        deck.advance(START + 1_499_999);
        assert!(deck.burns(a));
        assert_eq!(deck.take_orders(), []);
        deck.advance(START + 1_500_000);
        assert!(!deck.burns(a));
        assert_eq!(deck.take_orders(), [Order::Douse { lantern: a }]);
        // Gone, it is left alone.
        deck.strength(a, 1.0).unwrap();
        deck.steer_lantern(a, 0.0, 0.0, 0.0, 0.0).unwrap();
        deck.expire_lantern(a, 1.0).unwrap();
        deck.douse(a).unwrap();
        assert_eq!(deck.take_orders(), []);
        let b = deck.lantern(&lamp(0.0)).unwrap();
        assert_ne!(a, b);
        deck.douse(b).unwrap();
        assert!(!deck.burns(b));
        assert_eq!(deck.take_orders()[1..], [Order::Douse { lantern: b }]);
    }

    #[test]
    fn lanterns_follow_sprites_every_sailor_draws() {
        let mut deck = deck(Limits::default());
        let whole = deck.sprite(&ship(0.0, 0.0)).unwrap();
        let spread = deck
            .sprite(&Spec {
                weight: Some(0.5),
                ..ship(0.0, 0.0)
            })
            .unwrap();
        let dark = deck
            .sprite(&Spec {
                weight: Some(0.5),
                dark: true,
                ..ship(0.0, 0.0)
            })
            .unwrap();
        deck.take_orders();
        let follow = |sprite| Light {
            follow: Some(sprite),
            ..lamp(1.0)
        };
        assert_eq!(deck.lantern(&follow(spread)), Err(DeckError::Unfollowable));
        deck.lantern(&follow(whole)).unwrap();
        let id = deck.lantern(&follow(dark)).unwrap();
        assert!(matches!(
            deck.take_orders()[1],
            Order::Lantern {
                lantern,
                x: 1,
                follow: Some(f),
                ..
            } if lantern == id && f == dark
        ));
    }

    #[test]
    fn dark_sprites_say_so() {
        let mut deck = deck(Limits::default());
        deck.sprite(&Spec {
            dark: true,
            ..ship(0.0, 0.0)
        })
        .unwrap();
        assert!(matches!(
            deck.take_orders()[..],
            [Order::Place { dark: true, .. }]
        ));
    }

    #[test]
    fn lanterns_that_do_not_fit_are_errors() {
        let mut deck = deck(Limits {
            lanterns: 1,
            ..Limits::default()
        });
        for (spread, strength) in [
            (0.0, 1.0),
            (-1.0, 1.0),
            (f64::NAN, 1.0),
            (MAX_SPREAD + 1.0, 1.0),
            (4.0, -0.5),
            (4.0, f64::NAN),
            (4.0, MAX_STRENGTH + 1.0),
        ] {
            let light = Light {
                spread,
                strength,
                ..Light::default()
            };
            assert!(
                matches!(deck.lantern(&light), Err(DeckError::NotANumber(_))),
                "{spread} {strength}"
            );
        }
        assert!(matches!(
            deck.lantern(&Light {
                vx: f64::INFINITY,
                ..lamp(0.0)
            }),
            Err(DeckError::NotANumber(_))
        ));
        let a = deck.lantern(&lamp(0.0)).unwrap();
        assert_eq!(deck.lantern(&lamp(0.0)), Err(DeckError::TooManyLanterns(1)));
        assert!(matches!(
            deck.strength(a, -1.0),
            Err(DeckError::NotANumber(_))
        ));
        assert!(matches!(
            deck.expire_lantern(a, f64::NAN),
            Err(DeckError::NotANumber(_))
        ));
        // Strength 0 is a lantern that gives no light, yet.
        deck.strength(a, 0.0).unwrap();
        deck.douse(a).unwrap();
        deck.lantern(&lamp(0.0)).unwrap();
    }
}
