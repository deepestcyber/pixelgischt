//! Orders: what the captain tells a sailor, one line each.
//!
//! The tracer's protocol (plan 0003, part 1): plain text lines over TCP, the
//! simplest that gets a sprite from the captain onto the display. Part 2 of
//! the plan replaces it with the full protocol.
//!
//! A sailor opens with [`HELLO`]; the captain answers with
//! [`Order::Display`], then sends the other orders.

use crate::color::Color;
use crate::sprite::{Sprite, SpriteError};

/// The line a sailor opens with, without its line break.
pub const HELLO: &str = "HELLO sailor";

/// One order from the captain.
#[derive(Clone, Debug, PartialEq)]
pub enum Order {
    /// Where the display is and its size.
    Display {
        address: String,
        width: u32,
        height: u32,
    },
    /// A sprite to keep under `id`.
    Sprite { id: u32, sprite: Sprite },
    /// Puts instance `instance` of sprite `sprite` at `x`, `y`: creates it,
    /// or moves it if it exists.
    Place {
        instance: u32,
        sprite: u32,
        x: i32,
        y: i32,
    },
    /// Takes an instance off the display.
    Remove { instance: u32 },
    /// The end of a batch: what came before goes onto the display together.
    Publish,
}

#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum OrderError {
    #[error("unknown order '{0}'")]
    Unknown(String),
    #[error("'{0}' has the wrong number of fields")]
    Fields(&'static str),
    #[error("'{0}' has a field that is not a number")]
    Number(&'static str),
    #[error("the pixels of a sprite are not 8 hex digits each")]
    Pixels,
    #[error("a sprite does not fit its pixels")]
    Sprite(#[from] SpriteError),
}

impl Order {
    /// The order as a line, without its line break.
    pub fn to_line(&self) -> String {
        match self {
            Order::Display {
                address,
                width,
                height,
            } => format!("DISPLAY {address} {width} {height}"),
            Order::Sprite { id, sprite } => {
                let mut line = format!("SPRITE {id} {} {} ", sprite.width(), sprite.height());
                line.reserve(sprite.width() as usize * sprite.height() as usize * 8);
                for y in 0..sprite.height() {
                    for x in 0..sprite.width() {
                        match sprite.get(x, y) {
                            Some(color) => {
                                let (r, g, b) = color.to_rgb();
                                line.push_str(&format!("{r:02x}{g:02x}{b:02x}ff"));
                            }
                            None => line.push_str("00000000"),
                        }
                    }
                }
                line
            }
            Order::Place {
                instance,
                sprite,
                x,
                y,
            } => format!("PLACE {instance} {sprite} {x} {y}"),
            Order::Remove { instance } => format!("REMOVE {instance}"),
            Order::Publish => "PUBLISH".to_string(),
        }
    }

    /// Reads an order from a line, with or without its line break.
    pub fn parse(line: &str) -> Result<Order, OrderError> {
        let fields: Vec<&str> = line.trim_end_matches(['\r', '\n']).split(' ').collect();
        match fields[0] {
            "DISPLAY" => {
                let [_, address, width, height] = fields[..] else {
                    return Err(OrderError::Fields("DISPLAY"));
                };
                Ok(Order::Display {
                    address: address.to_string(),
                    width: number(width, "DISPLAY")?,
                    height: number(height, "DISPLAY")?,
                })
            }
            "SPRITE" => {
                let [_, id, width, height, pixels] = fields[..] else {
                    return Err(OrderError::Fields("SPRITE"));
                };
                let (width, height) = (number(width, "SPRITE")?, number(height, "SPRITE")?);
                Ok(Order::Sprite {
                    id: number(id, "SPRITE")?,
                    sprite: Sprite::from_rgba(width, height, &hex_bytes(pixels)?)?,
                })
            }
            "PLACE" => {
                let [_, instance, sprite, x, y] = fields[..] else {
                    return Err(OrderError::Fields("PLACE"));
                };
                Ok(Order::Place {
                    instance: number(instance, "PLACE")?,
                    sprite: number(sprite, "PLACE")?,
                    x: number(x, "PLACE")?,
                    y: number(y, "PLACE")?,
                })
            }
            "REMOVE" => {
                let [_, instance] = fields[..] else {
                    return Err(OrderError::Fields("REMOVE"));
                };
                Ok(Order::Remove {
                    instance: number(instance, "REMOVE")?,
                })
            }
            "PUBLISH" if fields.len() == 1 => Ok(Order::Publish),
            "PUBLISH" => Err(OrderError::Fields("PUBLISH")),
            other => Err(OrderError::Unknown(other.chars().take(32).collect())),
        }
    }
}

fn number<T: std::str::FromStr>(field: &str, order: &'static str) -> Result<T, OrderError> {
    field.parse().map_err(|_| OrderError::Number(order))
}

/// Bytes from pairs of hex digits, eight per pixel.
fn hex_bytes(text: &str) -> Result<Vec<u8>, OrderError> {
    if !text.len().is_multiple_of(8) {
        return Err(OrderError::Pixels);
    }
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            std::str::from_utf8(pair)
                .ok()
                .and_then(|p| u8::from_str_radix(p, 16).ok())
                .ok_or(OrderError::Pixels)
        })
        .collect()
}

/// A sprite of colour gradients, without holes, for the captain's tracer.
pub fn test_pattern(width: u32, height: u32) -> Sprite {
    let pixels = (0..height)
        .flat_map(|y| {
            (0..width).map(move |x| {
                let r = (x * 255 / width.max(1)) as u8;
                let g = (y * 255 / height.max(1)) as u8;
                Some(Color::from_rgb(r, g, 0x80))
            })
        })
        .collect();
    Sprite::new(width, height, pixels).expect("width × height pixels")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(order: Order) {
        let line = order.to_line();
        assert!(!line.contains('\n'));
        assert_eq!(Order::parse(&line), Ok(order.clone()), "{line}");
        assert_eq!(Order::parse(&format!("{line}\r\n")), Ok(order));
    }

    #[test]
    fn every_order_survives_a_round_trip() {
        round_trip(Order::Display {
            address: "wall.example:1234".into(),
            width: 1920,
            height: 1080,
        });
        round_trip(Order::Sprite {
            id: 7,
            sprite: test_pattern(5, 3),
        });
        round_trip(Order::Place {
            instance: 1,
            sprite: 7,
            x: -20,
            y: 1079,
        });
        round_trip(Order::Remove { instance: 1 });
        round_trip(Order::Publish);
    }

    #[test]
    fn transparent_pixels_survive() {
        let sprite = Sprite::new(2, 1, vec![None, Some(Color::from_u32(0x123456))]).unwrap();
        let line = Order::Sprite { id: 1, sprite }.to_line();
        assert_eq!(line, "SPRITE 1 2 1 00000000123456ff");
        round_trip(Order::Sprite {
            id: 1,
            sprite: Sprite::new(2, 1, vec![None, Some(Color::from_u32(0x123456))]).unwrap(),
        });
    }

    #[test]
    fn bad_lines() {
        for (line, error) in [
            ("", OrderError::Unknown(String::new())),
            ("FIRE 1", OrderError::Unknown("FIRE".into())),
            ("DISPLAY x:1 10", OrderError::Fields("DISPLAY")),
            ("DISPLAY x:1 10 y", OrderError::Number("DISPLAY")),
            ("PLACE 1 2 3", OrderError::Fields("PLACE")),
            ("PLACE 1 2 3 x", OrderError::Number("PLACE")),
            ("PLACE -1 2 3 4", OrderError::Number("PLACE")),
            ("REMOVE", OrderError::Fields("REMOVE")),
            ("PUBLISH now", OrderError::Fields("PUBLISH")),
            ("SPRITE 1 1 1 0000000", OrderError::Pixels),
            ("SPRITE 1 1 1 zz000000", OrderError::Pixels),
            (
                "SPRITE 1 2 1 00000000",
                OrderError::Sprite(SpriteError::Length {
                    expected: 8,
                    actual: 4,
                }),
            ),
            ("SPRITE 1 0 0 ", OrderError::Sprite(SpriteError::Empty)),
        ] {
            assert_eq!(Order::parse(line), Err(error), "{line:?}");
        }
    }

    #[test]
    fn the_test_pattern_has_no_holes() {
        let sprite = test_pattern(16, 8);
        assert_eq!(sprite.drawn_count(), 16 * 8);
        assert_ne!(sprite.get(0, 0), sprite.get(15, 7));
    }
}
