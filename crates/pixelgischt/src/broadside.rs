//! Broadsides: the Pixelflut bytes of a placed sprite, rendered in advance
//! and in random order, so output is only writing bytes.

use rand::seq::SliceRandom;
use rand::{Rng, RngExt};

use crate::color::Color;
use crate::poi::{Poi, Weights};
use crate::sprite::Sprite;

/// Two lowercase hex digits for every byte value.
const HEX_PAIRS: [[u8; 2]; 256] = {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut table = [[0; 2]; 256];
    let mut i = 0;
    while i < 256 {
        table[i] = [HEX[i >> 4], HEX[i & 0xf]];
        i += 1;
    }
    table
};

/// A coordinate as decimal digits followed by a space, ready to copy.
#[derive(Clone, Copy, Debug)]
struct Digits {
    bytes: [u8; 11],
    len: u8,
}

impl Digits {
    fn new(mut value: u32) -> Digits {
        let mut bytes = [b' '; 11];
        let mut start = 10;
        loop {
            start -= 1;
            bytes[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        bytes.copy_within(start..11, 0);
        Digits {
            bytes,
            // At most 10 digits and the space.
            len: (11 - start) as u8,
        }
    }

    fn as_bytes(&self) -> &[u8] {
        &self.bytes[..usize::from(self.len)]
    }
}

/// The `PX <x> <y> <rrggbb>\n` lines of a sprite placed on a display, one per
/// drawn pixel inside the display, in random order.
///
/// Rendering reuses the broadside's buffers: re-rendering a sprite of the same
/// size or smaller allocates nothing.
#[derive(Clone, Debug, Default)]
pub struct Broadside {
    bytes: Vec<u8>,
    /// Drawn pixels inside the display, each as often as it appears: in
    /// sprite coordinates, or in display coordinates after
    /// [`render_lines`](Broadside::render_lines).
    pixels: Vec<(u32, u32, Color)>,
    /// Per sprite column and row: its display coordinate as digits, or `None`
    /// when it lies outside the display.
    columns: Vec<Option<Digits>>,
    rows: Vec<Option<Digits>>,
    /// Points of interest's weights over the sprite.
    weights: Weights,
}

impl Broadside {
    pub fn new() -> Broadside {
        Broadside::default()
    }

    /// Renders `sprite` with its top-left corner at `x`, `y` on a display of
    /// `width` x `height`, replacing what the broadside held. Pixels outside
    /// the display are left out; every other drawn pixel appears once.
    pub fn render(
        &mut self,
        sprite: &Sprite,
        x: i32,
        y: i32,
        display: (u32, u32),
        rng: &mut impl Rng,
    ) {
        self.render_weighted(sprite, x, y, display, &[], 1, rng);
    }

    /// Like [`render`](Broadside::render), but weighted by points of
    /// interest: a pixel of weight `w` appears `w * peak` times on average
    /// (rounded at random, so fractions still count), and a pixel outside
    /// every point's radius not at all. Without points of interest, every
    /// pixel appears `peak` times.
    #[allow(clippy::too_many_arguments)] // all of them make up one rendering
    pub fn render_weighted(
        &mut self,
        sprite: &Sprite,
        x: i32,
        y: i32,
        (width, height): (u32, u32),
        pois: &[Poi],
        peak: u32,
        rng: &mut impl Rng,
    ) {
        // The digits of every coordinate are computed once per column and
        // row, not once per pixel.
        fill_digits(&mut self.columns, x, sprite.width(), width);
        fill_digits(&mut self.rows, y, sprite.height(), height);
        let (columns, rows) = (&self.columns, &self.rows);
        self.pixels.clear();
        let visible = sprite
            .drawn()
            .filter(|&(sx, sy, _)| columns[sx as usize].is_some() && rows[sy as usize].is_some());
        if pois.is_empty() {
            for pixel in visible {
                for _ in 0..peak {
                    self.pixels.push(pixel);
                }
            }
        } else {
            self.weights
                .fill(pois, x, y, sprite.width(), sprite.height());
            let peak = f64::from(peak);
            for pixel @ (sx, sy, _) in visible {
                let w = self.weights.get(sx, sy);
                // Random rounding: 2.3 copies are 2 or 3, on average 2.3.
                let copies = (w * peak + rng.random::<f64>()).floor();
                // At most `peak`, a u32.
                for _ in 0..copies as u32 {
                    self.pixels.push(pixel);
                }
            }
        }
        self.pixels.shuffle(rng);

        let longest = |digits: &[Option<Digits>]| {
            digits
                .iter()
                .flatten()
                .map(|d| usize::from(d.len))
                .max()
                .unwrap_or(0)
        };
        let line = 3 + longest(columns) + longest(rows) + 7;
        self.bytes.clear();
        self.bytes.reserve(self.pixels.len() * line);
        for &(sx, sy, color) in &self.pixels {
            // Both are `Some`: the filter above kept only such pixels.
            let (Some(column), Some(row)) = (&columns[sx as usize], &rows[sy as usize]) else {
                continue;
            };
            push_line(&mut self.bytes, column, row, color);
        }
    }

    /// Renders single pixels at display coordinates, each line as often as it
    /// is given, in random order, replacing what the broadside held. For
    /// pixels that belong to no sprite, such as what a moved sprite leaves
    /// behind. The caller keeps them inside the display.
    pub fn render_lines(
        &mut self,
        lines: impl IntoIterator<Item = (u32, u32, Color)>,
        rng: &mut impl Rng,
    ) {
        self.pixels.clear();
        self.pixels.extend(lines);
        self.pixels.shuffle(rng);
        self.bytes.clear();
        // "PX ", two coordinates of up to four digits and their spaces, the
        // colour and the line break.
        self.bytes.reserve(self.pixels.len() * 20);
        for &(x, y, color) in &self.pixels {
            push_line(&mut self.bytes, &Digits::new(x), &Digits::new(y), color);
        }
    }

    /// The rendered lines, ready to write to the display.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// How many lines the broadside holds: pixels, counting each as often as
    /// it appears.
    pub fn pixel_count(&self) -> usize {
        self.pixels.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pixels.is_empty()
    }
}

/// Appends `PX <x> <y> <rrggbb>\n`.
fn push_line(bytes: &mut Vec<u8>, column: &Digits, row: &Digits, color: Color) {
    let (r, g, b) = color.to_rgb();
    bytes.extend_from_slice(b"PX ");
    bytes.extend_from_slice(column.as_bytes());
    bytes.extend_from_slice(row.as_bytes());
    bytes.extend_from_slice(&HEX_PAIRS[usize::from(r)]);
    bytes.extend_from_slice(&HEX_PAIRS[usize::from(g)]);
    bytes.extend_from_slice(&HEX_PAIRS[usize::from(b)]);
    bytes.push(b'\n');
}

/// For a sprite edge of `len` pixels starting at display coordinate `start`:
/// the digits of each display coordinate inside `0..max`, `None` outside.
fn fill_digits(digits: &mut Vec<Option<Digits>>, start: i32, len: u32, max: u32) {
    digits.clear();
    digits.extend((0..len).map(|i| {
        let coordinate = u32::try_from(i64::from(start) + i64::from(i)).ok()?;
        (coordinate < max).then(|| Digits::new(coordinate))
    }));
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
    fn digits_are_decimal_with_a_trailing_space() {
        for value in [0, 7, 10, 99, 1920, 4_294_967_295] {
            assert_eq!(
                Digits::new(value).as_bytes(),
                format!("{value} ").as_bytes()
            );
        }
    }

    #[test]
    fn hex_pairs_are_lowercase() {
        for byte in [0x00, 0x0a, 0x9f, 0xff] {
            assert_eq!(HEX_PAIRS[byte], format!("{byte:02x}").as_bytes());
        }
    }

    #[test]
    fn colour_is_six_lowercase_hex_digits() {
        let sprite = Sprite::new(1, 1, vec![Some(Color::from_u32(0x0a0bcd))]).unwrap();
        let broadside = render(&sprite, 12, 0, (100, 100), 1);
        assert_eq!(broadside.bytes(), b"PX 12 0 0a0bcd\n");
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
    fn large_coordinates() {
        let sprite = solid(2, 1, 0x000001);
        let broadside = render(&sprite, i32::MAX, 0, (u32::MAX, 1), 1);
        assert_eq!(
            sorted_lines(&broadside),
            ["PX 2147483647 0 000001", "PX 2147483648 0 000001"]
        );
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

    fn copies(broadside: &Broadside) -> std::collections::HashMap<String, usize> {
        let mut counts = std::collections::HashMap::new();
        for line in lines(broadside) {
            *counts.entry(line).or_insert(0) += 1;
        }
        counts
    }

    fn render_weighted(sprite: &Sprite, pois: &[Poi], peak: u32, seed: u64) -> Broadside {
        let mut broadside = Broadside::new();
        broadside.render_weighted(sprite, 0, 0, (100, 100), pois, peak, &mut rng(seed));
        broadside
    }

    #[test]
    fn without_points_every_pixel_appears_peak_times() {
        let broadside = render_weighted(&solid(5, 5, 0xffffff), &[], 3, 1);
        let counts = copies(&broadside);
        assert_eq!(counts.len(), 25);
        assert!(counts.values().all(|&n| n == 3));
    }

    #[test]
    fn the_pixel_at_a_point_appears_peak_times() {
        let poi = Poi::new(4, 4, 2.0, 10.0).unwrap();
        for seed in 0..20 {
            let broadside = render_weighted(&solid(9, 9, 0xffffff), &[poi], 8, seed);
            assert_eq!(copies(&broadside)["PX 4 4 ffffff"], 8);
        }
    }

    #[test]
    fn pixels_beyond_every_radius_never_appear() {
        let poi = Poi::new(0, 0, 100.0, 3.0).unwrap();
        let broadside = render_weighted(&solid(10, 10, 0xffffff), &[poi], 8, 1);
        for line in copies(&broadside).keys() {
            let mut n = line.split(' ').skip(1).map(|v| v.parse::<i64>().unwrap());
            let (x, y) = (n.next().unwrap(), n.next().unwrap());
            assert!(x * x + y * y <= 9, "{line}");
        }
    }

    #[test]
    fn copies_follow_the_weight_on_average() {
        // A wide sprite, a point at its left edge: near pixels must come far
        // more often than far ones, close to weight * peak.
        let poi = Poi::new(0, 0, 10.0, 1000.0).unwrap();
        let sprite = solid(40, 1, 0xffffff);
        let mut near = 0;
        let mut far = 0;
        let rounds = 200;
        for seed in 0..rounds {
            let counts = copies(&render_weighted(&sprite, &[poi], 8, seed));
            near += counts.get("PX 5 0 ffffff").copied().unwrap_or(0);
            far += counts.get("PX 25 0 ffffff").copied().unwrap_or(0);
        }
        let mean = |n: usize| n as f64 / rounds as f64;
        let expected = |x: i64| poi.weight(x, 0) * 8.0;
        assert!(
            (mean(near) - expected(5)).abs() < 0.3,
            "near {}",
            mean(near)
        );
        assert!((mean(far) - expected(25)).abs() < 0.1, "far {}", mean(far));
    }

    #[test]
    fn weighted_rendering_depends_only_on_the_seed() {
        let poi = Poi::new(5, 5, 3.0, 8.0).unwrap();
        let sprite = solid(12, 12, 0x123456);
        let a = render_weighted(&sprite, &[poi], 8, 3);
        let b = render_weighted(&sprite, &[poi], 8, 3);
        assert_eq!(a.bytes(), b.bytes());
    }

    #[test]
    fn lines_appear_as_often_as_given_in_random_order() {
        let given = [
            (0, 0, Color::BLACK),
            (1920, 1080, Color::from_u32(0xff0010)),
            (7, 3, Color::BLACK),
            (7, 3, Color::BLACK),
        ];
        let mut broadside = Broadside::new();
        broadside.render_lines(given, &mut rng(1));
        assert_eq!(broadside.pixel_count(), 4);
        assert_eq!(
            sorted_lines(&broadside),
            [
                "PX 0 0 000000",
                "PX 1920 1080 ff0010",
                "PX 7 3 000000",
                "PX 7 3 000000"
            ]
        );
        // Another seed, another order of the same lines.
        let many: Vec<_> = (0..100).map(|x| (x, 0, Color::BLACK)).collect();
        let mut a = Broadside::new();
        let mut b = Broadside::new();
        a.render_lines(many.iter().copied(), &mut rng(1));
        b.render_lines(many.iter().copied(), &mut rng(2));
        assert_ne!(lines(&a), lines(&b));
        assert_eq!(sorted_lines(&a), sorted_lines(&b));
    }

    #[test]
    fn no_lines_give_an_empty_broadside() {
        let mut broadside = render(&solid(3, 3, 0xffffff), 0, 0, (10, 10), 1);
        broadside.render_lines([], &mut rng(1));
        assert!(broadside.is_empty());
        assert!(broadside.bytes().is_empty());
    }
}
