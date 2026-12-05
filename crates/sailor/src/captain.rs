//! Following the captain: logging in, then carrying out its orders.
//!
//! The tracer's protocol, [`pixelgischt::orders`]: the sailor sends
//! [`HELLO`], the captain answers where the display is and how big, then
//! sends sprites, places and removes instances of them, and publishes.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::io::{self, BufRead, Write};

use pixelgischt::Sprite;
use pixelgischt::orders::{HELLO, Order, OrderError};

use crate::battery::Battery;
use crate::fleet::Fleet;

#[derive(Debug, thiserror::Error)]
pub enum CaptainError {
    #[error("talking to the captain: {0}")]
    Io(#[from] io::Error),
    #[error("the captain closed the connection before saying where the display is")]
    Closed,
    #[error("the captain did not start with DISPLAY")]
    NoDisplay,
    #[error("an order from the captain: {0}")]
    Order(#[from] OrderError),
    #[error("the captain sent DISPLAY again")]
    DisplayAgain,
    #[error("the captain placed sprite {0}, which it never sent")]
    UnknownSprite(u32),
}

/// Where the display is and its size, as the captain says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Station {
    pub display: String,
    pub size: (u32, u32),
}

/// Logs in: sends [`HELLO`] and reads the captain's answer.
pub fn login(reader: &mut impl BufRead, writer: &mut impl Write) -> Result<Station, CaptainError> {
    writer.write_all(format!("{HELLO}\n").as_bytes())?;
    writer.flush()?;
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(CaptainError::Closed);
    }
    match Order::parse(&line)? {
        Order::Display {
            address,
            width,
            height,
        } => Ok(Station {
            display: address,
            size: (width, height),
        }),
        _ => Err(CaptainError::NoDisplay),
    }
}

/// What the captain has sent so far: sprites by id, and which battery slot
/// each instance is.
#[derive(Debug, Default)]
pub struct Orders {
    sprites: HashMap<u32, Sprite>,
    /// Instance id to its sprite id and battery index.
    instances: HashMap<u32, (u32, usize)>,
}

impl Orders {
    /// Carries out one order. Changes reach the display only with
    /// [`Order::Publish`].
    pub fn carry_out(
        &mut self,
        order: Order,
        battery: &mut Battery,
        fleet: &Fleet,
    ) -> Result<(), CaptainError> {
        match order {
            Order::Display { .. } => return Err(CaptainError::DisplayAgain),
            Order::Sprite { id, sprite } => {
                self.sprites.insert(id, sprite);
            }
            Order::Place {
                instance,
                sprite,
                x,
                y,
            } => {
                let image = self
                    .sprites
                    .get(&sprite)
                    .ok_or(CaptainError::UnknownSprite(sprite))?;
                match self.instances.entry(instance) {
                    Entry::Occupied(slot) if slot.get().0 == sprite => {
                        battery.place(slot.get().1, x, y);
                    }
                    Entry::Occupied(mut slot) => {
                        // Another sprite: the old slot goes, a new one
                        // comes. The tracer keeps emptied slots.
                        battery.remove(slot.get().1);
                        *slot.get_mut() = (sprite, battery.add(image.clone(), x, y));
                    }
                    Entry::Vacant(slot) => {
                        slot.insert((sprite, battery.add(image.clone(), x, y)));
                    }
                }
            }
            Order::Remove { instance } => {
                // Removing what is not there is no harm.
                if let Some(&(_, index)) = self.instances.get(&instance) {
                    battery.remove(index);
                }
            }
            Order::Publish => battery.publish(fleet),
        }
        Ok(())
    }
}

/// Carries out the captain's orders until it closes the connection.
pub fn obey(
    reader: &mut impl BufRead,
    battery: &mut Battery,
    fleet: &Fleet,
) -> Result<(), CaptainError> {
    let mut orders = Orders::default();
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        orders.carry_out(Order::parse(&line)?, battery, fleet)?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::battery::tests::{battery, columns, solid};
    use pixelgischt::orders::test_pattern;

    fn lines(orders: &[Order]) -> String {
        orders.iter().map(|o| o.to_line() + "\n").collect()
    }

    #[test]
    fn login_says_hello_and_reads_the_display() {
        let answer = lines(&[Order::Display {
            address: "wall:1337".into(),
            width: 64,
            height: 48,
        }]);
        let mut sent = Vec::new();
        let station = login(&mut answer.as_bytes(), &mut sent).unwrap();
        assert_eq!(sent, b"HELLO sailor\n");
        assert_eq!(
            station,
            Station {
                display: "wall:1337".into(),
                size: (64, 48)
            }
        );
    }

    #[test]
    fn login_fails_without_display() {
        let mut sink = Vec::new();
        assert!(matches!(
            login(&mut &b""[..], &mut sink),
            Err(CaptainError::Closed)
        ));
        assert!(matches!(
            login(&mut lines(&[Order::Publish]).as_bytes(), &mut sink),
            Err(CaptainError::NoDisplay)
        ));
        assert!(matches!(
            login(&mut &b"DISPLAY x\n"[..], &mut sink),
            Err(CaptainError::Order(OrderError::Fields("DISPLAY")))
        ));
    }

    #[test]
    fn obeys_until_the_captain_closes() {
        // The test battery holds two sprites already; instances come after.
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let script = lines(&[
            Order::Sprite {
                id: 1,
                sprite: solid(2, 1),
            },
            Order::Place {
                instance: 7,
                sprite: 1,
                x: 10,
                y: 0,
            },
            Order::Publish,
            Order::Place {
                instance: 7,
                sprite: 1,
                x: 12,
                y: 0,
            },
        ]);
        obey(&mut script.as_bytes(), &mut battery, &fleet).unwrap();
        assert_eq!(battery.len(), 3);
        assert_eq!(battery.sprite(2).1, Some((12, 0)));
        // The last move was not published.
        assert_eq!(columns(&fleet.load().1[2]), [10, 11]);
    }

    #[test]
    fn instances_are_placed_changed_and_removed() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let mut orders = Orders::default();
        let mut run = |order, battery: &mut Battery| orders.carry_out(order, battery, &fleet);
        for id in [1, 2] {
            run(
                Order::Sprite {
                    id,
                    sprite: test_pattern(id, 1),
                },
                &mut battery,
            )
            .unwrap();
        }
        let place = |instance, sprite, x| Order::Place {
            instance,
            sprite,
            x,
            y: 0,
        };
        run(place(5, 1, 3), &mut battery).unwrap();
        run(place(5, 1, 4), &mut battery).unwrap();
        assert_eq!((battery.len(), battery.sprite(2).1), (3, Some((4, 0))));
        // Another sprite for the same instance: a new slot.
        run(place(5, 2, 8), &mut battery).unwrap();
        assert_eq!(battery.len(), 4);
        assert_eq!(battery.sprite(2).1, None);
        assert_eq!(battery.sprite(3).0.width(), 2);
        run(Order::Remove { instance: 5 }, &mut battery).unwrap();
        assert_eq!(battery.sprite(3).1, None);
        run(Order::Remove { instance: 99 }, &mut battery).unwrap();
        // Placed again after removal: the same slot.
        run(place(5, 2, 9), &mut battery).unwrap();
        assert_eq!((battery.len(), battery.sprite(3).1), (4, Some((9, 0))));
    }

    #[test]
    fn bad_orders() {
        let mut battery = battery();
        let fleet = Fleet::new(battery.broadsides());
        let mut orders = Orders::default();
        let place = Order::Place {
            instance: 1,
            sprite: 3,
            x: 0,
            y: 0,
        };
        assert!(matches!(
            orders.carry_out(place, &mut battery, &fleet),
            Err(CaptainError::UnknownSprite(3))
        ));
        let display = Order::Display {
            address: "a:1".into(),
            width: 1,
            height: 1,
        };
        assert!(matches!(
            orders.carry_out(display, &mut battery, &fleet),
            Err(CaptainError::DisplayAgain)
        ));
        assert!(matches!(
            obey(&mut &b"FIRE\n"[..], &mut battery, &fleet),
            Err(CaptainError::Order(OrderError::Unknown(_)))
        ));
    }
}
