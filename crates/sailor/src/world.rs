//! What lanterns light (ADR 26): the world of the map and the dark sprites,
//! sent where there is light, as often as the light there says.
//!
//! The light at a pixel is the number of copies per round it gets on
//! average, rounded at random, so a dim pixel still comes now and then. Of
//! the world, a pixel shows the topmost dark sprite there, else the map's
//! tile; where a sprite drawn whole covers it, the light sends nothing, as
//! that sprite sends it.

use pixelgischt::light::{Lantern, Light};
use pixelgischt::{Broadside, Color, Image};
use rand::{Rng, RngExt};

/// A sprite where it is now.
#[derive(Clone, Copy, Debug)]
pub struct Placed<'a> {
    pub image: &'a Image,
    pub x: i32,
    pub y: i32,
}

/// Left, top, right and bottom on the display, the last two exclusive.
type Area = (u32, u32, u32, u32);

fn meet(a: Area, b: Area) -> bool {
    a.0 < b.2 && b.0 < a.2 && a.1 < b.3 && b.1 < a.3
}

impl Placed<'_> {
    /// Whether it lies, at least in part, in `area`.
    fn within(&self, (left, top, right, bottom): Area) -> bool {
        let (x, y) = (i64::from(self.x), i64::from(self.y));
        x < i64::from(right)
            && x + i64::from(self.image.width()) > i64::from(left)
            && y < i64::from(bottom)
            && y + i64::from(self.image.height()) > i64::from(top)
    }

    /// Its colour at display pixel `x`, `y`, if it draws one there.
    pub fn get(&self, x: u32, y: u32) -> Option<Color> {
        let sx = i64::from(x) - i64::from(self.x);
        let sy = i64::from(y) - i64::from(self.y);
        match (u32::try_from(sx), u32::try_from(sy)) {
            (Ok(sx), Ok(sy)) => self.image.get(sx, sy),
            _ => None,
        }
    }
}

/// The world as the light sees it.
pub struct Scene<'a, T> {
    pub lanterns: &'a [Lantern],
    /// The dark sprites, the topmost first.
    pub dark: &'a [Placed<'a>],
    /// The sprites drawn whole, which cover the world.
    pub whole: &'a [Placed<'a>],
    /// The map's colour at a display pixel.
    pub tiles: T,
    pub display: (u32, u32),
}

impl<T> Scene<'_, T>
where
    T: Fn(u32, u32) -> Option<Color>,
{
    /// Renders what the lanterns light into `broadside`, replacing what it
    /// held. `light` is a buffer to reuse.
    ///
    /// Each lantern's area is rendered with only what lies in it: the
    /// lanterns whose areas meet it (the others give less than
    /// [`DIM`](pixelgischt::light::DIM) there), the earlier areas that
    /// overlap it, and the sprites within it.
    pub fn render(&self, broadside: &mut Broadside, light: &mut Light, rng: &mut impl Rng) {
        let areas: Vec<_> = self.lanterns.iter().map(|l| l.area(self.display)).collect();
        let mut lines = Vec::new();
        let mut near = Vec::new();
        for (i, &area) in areas.iter().enumerate() {
            let Some(area @ (left, top, right, bottom)) = area else {
                continue;
            };
            near.clear();
            near.extend(
                self.lanterns
                    .iter()
                    .zip(&areas)
                    .filter(|(_, other)| other.is_some_and(|other| meet(area, other)))
                    .map(|(l, _)| *l),
            );
            light.fill(&near, left, top, right - left, bottom - top);
            // Where areas overlap, the first lantern's pixels count.
            let earlier: Vec<Area> = areas[..i]
                .iter()
                .flatten()
                .copied()
                .filter(|&other| meet(area, other))
                .collect();
            let dark: Vec<&Placed<'_>> = self.dark.iter().filter(|p| p.within(area)).collect();
            let whole: Vec<&Placed<'_>> = self.whole.iter().filter(|p| p.within(area)).collect();
            for y in top..bottom {
                for x in left..right {
                    let copies = (light.get(x - left, y - top) + rng.random::<f64>()).floor();
                    if copies < 1.0
                        || earlier
                            .iter()
                            .any(|&(l, t, r, b)| (l..r).contains(&x) && (t..b).contains(&y))
                        || whole.iter().any(|w| w.get(x, y).is_some())
                    {
                        continue;
                    }
                    // The topmost dark sprite there, else the tile.
                    let Some(color) = dark
                        .iter()
                        .find_map(|d| d.get(x, y))
                        .or_else(|| (self.tiles)(x, y))
                    else {
                        continue;
                    };
                    // Light is a few copies a round at most: it fits.
                    for _ in 0..copies as u32 {
                        lines.push((x, y, color));
                    }
                }
            }
        }
        broadside.render_lines(lines, rng);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::Xoshiro256PlusPlus;
    use std::collections::HashMap;

    const RED: u32 = 0xff0000;
    const BLUE: u32 = 0x0000ff;

    fn lantern(x: i32, y: i32, spread: f64, strength: f64) -> Lantern {
        Lantern {
            x,
            y,
            spread,
            strength,
        }
    }

    /// Each display pixel the broadside draws, with its colour and copies.
    fn drawn(broadside: &Broadside) -> HashMap<(u32, u32), (u32, usize)> {
        let mut drawn = HashMap::new();
        for line in std::str::from_utf8(broadside.bytes()).unwrap().lines() {
            let parts: Vec<&str> = line.split(' ').collect();
            let (x, y) = (parts[1].parse().unwrap(), parts[2].parse().unwrap());
            let color = u32::from_str_radix(parts[3], 16).unwrap();
            let entry = drawn.entry((x, y)).or_insert((color, 0));
            assert_eq!(entry.0, color, "one colour per pixel");
            entry.1 += 1;
        }
        drawn
    }

    fn render<T>(scene: &Scene<'_, T>, seed: u64) -> Broadside
    where
        T: Fn(u32, u32) -> Option<Color>,
    {
        let mut broadside = Broadside::new();
        let mut rng = Xoshiro256PlusPlus::seed_from_u64(seed);
        scene.render(&mut broadside, &mut Light::new(), &mut rng);
        broadside
    }

    fn red(_: u32, _: u32) -> Option<Color> {
        Some(Color::from_u32(RED))
    }

    #[test]
    fn the_lit_pixels_come_as_often_as_the_light_says() {
        let lanterns = [lantern(50, 50, 5.0, 4.0)];
        let scene = Scene {
            lanterns: &lanterns,
            dark: &[],
            tiles: red,
            whole: &[],
            display: (100, 100),
        };
        let mut centre = 0;
        let mut edge = 0;
        let rounds = 200;
        for seed in 0..rounds {
            let drawn = drawn(&render(&scene, seed));
            // Right at the lantern: its strength, always.
            assert_eq!(drawn[&(50, 50)], (RED, 4));
            centre += drawn[&(50, 50)].1;
            edge += drawn.get(&(55, 50)).map_or(0, |d| d.1);
            // Far out, nothing.
            assert!(!drawn.contains_key(&(50, 90)));
            assert!(!drawn.contains_key(&(0, 0)));
        }
        assert_eq!(centre, 4 * rounds as usize);
        let mean = edge as f64 / f64::from(rounds as u32);
        let expected = lanterns[0].light(55, 50);
        assert!((mean - expected).abs() < 0.2, "{mean} against {expected}");
    }

    #[test]
    fn dark_sprites_show_over_the_map_and_whole_sprites_send_their_own() {
        let blue = Image::new(2, 1, vec![Some(Color::from_u32(BLUE)), None]).unwrap();
        let lanterns = [lantern(5, 5, 50.0, 2.0)];
        let dot = Image::new(1, 1, vec![Some(Color::from_u32(RED))]).unwrap();
        let whole = [Placed {
            image: &dot,
            x: 6,
            y: 6,
        }];
        let dark = [Placed {
            image: &blue,
            x: 4,
            y: 5,
        }];
        let scene = Scene {
            lanterns: &lanterns,
            dark: &dark,
            // The map has tiles only in the left half.
            tiles: |x: u32, _| (x < 10).then(|| Color::from_u32(RED)),
            whole: &whole,
            display: (20, 10),
        };
        let drawn = drawn(&render(&scene, 1));
        assert_eq!(drawn[&(4, 5)].0, BLUE);
        // The dark sprite's transparent pixel shows the map.
        assert_eq!(drawn[&(5, 5)].0, RED);
        assert_eq!(drawn[&(9, 9)].0, RED);
        assert!(!drawn.contains_key(&(6, 6)));
        assert!(drawn.keys().all(|&(x, _)| x < 10));
    }

    #[test]
    fn overlapping_lanterns_add_up_and_count_each_pixel_once() {
        let lanterns = [lantern(10, 5, 2.0, 1.0), lantern(11, 5, 2.0, 1.0)];
        let scene = Scene {
            lanterns: &lanterns,
            dark: &[],
            tiles: red,
            whole: &[],
            display: (30, 10),
        };
        for seed in 0..20 {
            let drawn = drawn(&render(&scene, seed));
            let light = lanterns[0].light(10, 5) + lanterns[1].light(10, 5);
            let copies = drawn[&(10, 5)].1 as f64;
            assert!((copies - light).abs() < 1.0, "{copies} against {light}");
        }
    }

    #[test]
    fn lanterns_off_the_display_light_what_they_reach() {
        let lanterns = [lantern(-3, 5, 2.0, 3.0), lantern(500, 500, 2.0, 3.0)];
        let scene = Scene {
            lanterns: &lanterns,
            dark: &[],
            tiles: red,
            whole: &[],
            display: (20, 10),
        };
        let drawn = drawn(&render(&scene, 1));
        assert!(drawn.contains_key(&(0, 5)));
        assert!(drawn.keys().all(|&(x, _)| x < 10));
    }
}
