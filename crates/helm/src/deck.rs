//! The deck: the game's sprites as the helm keeps them, behind the script's
//! interface (`docs/games/interface.md`). What the script does here becomes
//! orders for the crew; the deck keeps enough of it to answer where a sprite
//! is, and to know which sprites have gone by themselves.

use std::collections::HashMap;

use pixelgischt::Trajectory;
use pixelgischt::game::Weights;
use pixelgischt::protocol::{End, Order};

/// What a game may do at most.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// Sprites at a time.
    pub sprites: usize,
    /// Orders per tick, or for the start.
    pub orders: usize,
}

impl Default for Limits {
    fn default() -> Limits {
        Limits {
            sprites: 10_000,
            orders: 20_000,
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
    /// are gone.
    pub fn advance(&mut self, now: u64) {
        self.now = self.now.max(now);
        let now = self.now;
        self.ships
            .retain(|_, ship| ship.ends().is_none_or(|t| t > now));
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
            dark: false,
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
            },
        );
        Ok(id)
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
        let ends = (fps > 0.0 && end == End::Remove)
            .then(|| self.now + (f64::from(ship.frames) / fps * 1e6).ceil() as u64);
        self.order(Order::Animate {
            sprite: id,
            t: self.now,
            fps: fps as f32,
            end,
        })?;
        self.ships.get_mut(&id).expect("alive").animation_ends = ends;
        Ok(())
    }

    /// Lets sprite `id` go by itself `seconds` from now.
    pub fn expire(&mut self, id: u32, seconds: f64) -> Result<(), DeckError> {
        if !(seconds.is_finite() && seconds >= 0.0) {
            return Err(DeckError::NotANumber(format!("{seconds} seconds")));
        }
        if !self.alive(id) {
            return Ok(());
        }
        // Saturates far in the future.
        let t = self.now.saturating_add((seconds * 1e6) as u64);
        self.order(Order::Expire { sprite: id, t })?;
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
        deck.expire(id, 2.0).unwrap();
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
        deck.expire(expiring, 1.0).unwrap();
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
        deck.expire(animated, 1.0).unwrap();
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
            deck.expire(id, f64::NAN),
            Err(DeckError::NotANumber(_))
        ));
        assert!(matches!(
            deck.steer(id, 0.0, 0.0, f64::NAN, 0.0),
            Err(DeckError::NotANumber(_))
        ));
        // Far in the future is fine.
        deck.expire(id, 1e30).unwrap();
    }

    #[test]
    fn limits_hold() {
        let mut deck = deck(Limits {
            sprites: 2,
            orders: 3,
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
}
