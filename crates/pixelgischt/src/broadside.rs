//! Broadsides: the Pixelflut bytes of a placed sprite, rendered in advance
//! and in random order, so output is only writing bytes.

use rand::Rng;
use rand::seq::SliceRandom;

use crate::color::Color;
use crate::sprite::Sprite;

/// Longest line a broadside holds: `PX 4294967295 4294967295 rrggbb\n`.
const MAX_LINE: usize = 2 + 1 + 10 + 1 + 10 + 1 + 6 + 1;

const HEX: &[u8; 16] = b"0123456789abcdef";

/// The `PX <x> <y> <rrggbb>\n` lines of a sprite placed on a display, one per
/// drawn pixel inside the display, in random order.
///
/// Rendering reuses the broadside's buffers: re-rendering a sprite of the same
/// size or smaller allocates nothing.
#[derive(Clone, Debug, Default)]
pub struct Broadside {
    bytes: Vec<u8>,
    pixels: Vec<(u32, u32, Color)>,
}

impl Broadside {
    pub fn new() -> Broadside {
        Broadside::default()
    }

    /// Renders `sprite` with its top-left corner at `x`, `y` on a display of
    /// `width` x `height`, replacing what the broadside held. Pixels outside
    /// the display are left out.
    pub fn render(
        &mut self,
        sprite: &Sprite,
        x: i32,
        y: i32,
        (width, height): (u32, u32),
        rng: &mut impl Rng,
    ) {
        self.pixels.clear();
        self.pixels
            .extend(sprite.drawn().filter_map(|(sx, sy, color)| {
                let dx = u32::try_from(i64::from(x) + i64::from(sx)).ok()?;
                let dy = u32::try_from(i64::from(y) + i64::from(sy)).ok()?;
                (dx < width && dy < height).then_some((dx, dy, color))
            }));
        self.pixels.shuffle(rng);
        self.bytes.clear();
        self.bytes.reserve(self.pixels.len() * MAX_LINE);
        for &(px, py, color) in &self.pixels {
            write_line(&mut self.bytes, px, py, color);
        }
    }

    /// The rendered lines, ready to write to the display.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// How many pixels, and so lines, the broadside holds.
    pub fn pixel_count(&self) -> usize {
        self.pixels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pixels.is_empty()
    }
}

/// Appends `PX <x> <y> <rrggbb>\n`, without going through `fmt`.
fn write_line(out: &mut Vec<u8>, x: u32, y: u32, color: Color) {
    out.extend_from_slice(b"PX ");
    write_decimal(out, x);
    out.push(b' ');
    write_decimal(out, y);
    out.push(b' ');
    let rgb = color.to_u32();
    for shift in [20, 16, 12, 8, 4, 0] {
        out.push(HEX[((rgb >> shift) & 0xf) as usize]);
    }
    out.push(b'\n');
}

fn write_decimal(out: &mut Vec<u8>, mut value: u32) {
    let mut digits = [0u8; 10];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    out.extend_from_slice(&digits[start..]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::Xoshiro256PlusPlus;
    use std::collections::HashSet;

    fn rng(seed: u64) -> Xoshiro256PlusPlus {
        Xoshiro256PlusPlus::seed_from_u64(seed)
    }

    fn render(sprite: &Sprite, x: i32, y: i32, display: (u32, u32), seed: u64) -> Broadside {
        let mut broadside = Broadside::new();
        broadside.render(sprite, x, y, display, &mut rng(seed));
        broadside
    }

    fn lines(broadside: &Broadside) -> Vec<String> {
        std::str::from_utf8(broadside.bytes())
            .unwrap()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn sorted_lines(broadside: &Broadside) -> Vec<String> {
        let mut lines = lines(broadside);
        lines.sort();
        lines
    }

    fn solid(width: u32, height: u32, rgb: u32) -> Sprite {
        let pixels = vec![Some(Color::from_u32(rgb)); (width * height) as usize];
        Sprite::new(width, height, pixels).unwrap()
    }

    #[test]
    fn writes_decimal_numbers() {
        for value in [0, 7, 10, 99, 1920, 4_294_967_295] {
            let mut out = Vec::new();
            write_decimal(&mut out, value);
            assert_eq!(out, value.to_string().as_bytes());
        }
    }

    #[test]
    fn writes_px_lines_with_six_lowercase_hex_digits() {
        let mut out = Vec::new();
        write_line(&mut out, 12, 0, Color::from_u32(0x0a0bcd));
        write_line(
            &mut out,
            4_294_967_295,
            4_294_967_295,
            Color::from_u32(0xffffff),
        );
        assert_eq!(
            out,
            b"PX 12 0 0a0bcd\nPX 4294967295 4294967295 ffffff\n".as_slice()
        );
        assert_eq!(out.len() - 15, MAX_LINE);
    }

    #[test]
    fn one_line_per_drawn_pixel_at_the_placed_position() {
        let sprite = Sprite::new(
            2,
            2,
            vec![
                Some(Color::from_u32(0x112233)),
                None,
                None,
                Some(Color::from_u32(0xaabbcc)),
            ],
        )
        .unwrap();
        let broadside = render(&sprite, 10, 20, (100, 100), 1);
        assert_eq!(broadside.pixel_count(), 2);
        assert_eq!(
            sorted_lines(&broadside),
            ["PX 10 20 112233", "PX 11 21 aabbcc"]
        );
    }

    #[test]
    fn leaves_out_pixels_outside_the_display() {
        let sprite = solid(3, 3, 0xffffff);
        // Top-left corner off the display: the sprite covers only display
        // pixels 0..2 in both directions.
        let broadside = render(&sprite, -1, -1, (10, 10), 1);
        assert_eq!(
            sorted_lines(&broadside),
            [
                "PX 0 0 ffffff",
                "PX 0 1 ffffff",
                "PX 1 0 ffffff",
                "PX 1 1 ffffff"
            ]
        );
        // Bottom-right corner off the display.
        let broadside = render(&sprite, 8, 9, (10, 10), 1);
        assert_eq!(sorted_lines(&broadside), ["PX 8 9 ffffff", "PX 9 9 ffffff"]);
    }

    #[test]
    fn a_sprite_fully_outside_gives_an_empty_broadside() {
        let sprite = solid(2, 2, 0xffffff);
        for (x, y) in [
            (10, 0),
            (0, 10),
            (-2, 0),
            (0, -2),
            (i32::MIN, i32::MIN),
            (i32::MAX, 0),
        ] {
            let broadside = render(&sprite, x, y, (10, 10), 1);
            assert!(broadside.is_empty(), "({x}, {y})");
            assert!(broadside.bytes().is_empty());
        }
    }

    #[test]
    fn every_pixel_once_in_random_order() {
        let sprite = solid(20, 20, 0x123456);
        let broadside = render(&sprite, 0, 0, (20, 20), 1);
        let lines = lines(&broadside);
        let unique: HashSet<_> = lines.iter().collect();
        assert_eq!(unique.len(), 400);
        // Not row by row: the drawn order of a solid sprite would be sorted.
        let mut row_order = lines.clone();
        row_order.sort_by_key(|l| {
            let mut parts = l.split(' ').skip(1).map(|n| n.parse::<u32>().unwrap());
            let (x, y) = (parts.next().unwrap(), parts.next().unwrap());
            (y, x)
        });
        assert_ne!(lines, row_order);
    }

    #[test]
    fn order_depends_only_on_the_seed() {
        let sprite = solid(16, 16, 0xabcdef);
        let a = render(&sprite, 0, 0, (16, 16), 7);
        let b = render(&sprite, 0, 0, (16, 16), 7);
        let c = render(&sprite, 0, 0, (16, 16), 8);
        assert_eq!(a.bytes(), b.bytes());
        assert_ne!(a.bytes(), c.bytes());
    }

    #[test]
    fn re_rendering_replaces_the_content_and_reuses_the_buffer() {
        let mut broadside = Broadside::new();
        let mut rng = rng(1);
        broadside.render(&solid(8, 8, 0xff0000), 0, 0, (100, 100), &mut rng);
        let capacity = broadside.bytes.capacity();
        broadside.render(&solid(4, 4, 0x00ff00), 50, 50, (100, 100), &mut rng);
        assert_eq!(broadside.pixel_count(), 16);
        assert!(lines(&broadside).iter().all(|l| l.ends_with(" 00ff00")));
        assert!(lines(&broadside).iter().all(|l| l.starts_with("PX 5")));
        assert_eq!(broadside.bytes.capacity(), capacity);
    }
}
