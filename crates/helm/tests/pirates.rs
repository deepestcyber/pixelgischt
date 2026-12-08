//! Pixel Pirates (`games/pirates`) played through the helm's game, tick by
//! tick, with the time and the input made up.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};

use helm::game::{Budget, Game};
use pixelgischt::game::Input;
use pixelgischt::protocol::{End, Order};

// Image ids: the manifest's images by name, sorted.
const BALL: u32 = 1;
const BAR: u32 = 2;
const BLAST: u32 = 3;
const SHIP_BLUE: u32 = 4;
const SHIP_RED: u32 = 5;
const SINK: u32 = 6;
const SPLASH: u32 = 7;
const WIND: u32 = 8;

const START: u64 = 1_000_000;
/// Microseconds a tick, at 30 a second.
const TICK: u64 = 33_333;

/// The game, copied so that `rules.luau` can be changed by `rules`.
fn pirates(name: &str, rules: impl Fn(String) -> String) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games/pirates");
    let to = std::env::temp_dir().join(format!("pirates-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&to);
    fs::create_dir_all(&to).unwrap();
    for entry in fs::read_dir(&from).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
    let rules_file = to.join("rules.luau");
    let text = fs::read_to_string(&rules_file).unwrap();
    fs::write(&rules_file, rules(text)).unwrap();
    to
}

struct Sea {
    game: Game,
    n: u64,
    /// Every order so far.
    log: Vec<Order>,
}

impl Sea {
    fn new(dir: &Path, size: (u32, u32)) -> Sea {
        let (game, name, orders) = Game::load(dir, size, START, &[], Budget::default()).unwrap();
        assert_eq!(name, "Pixel Pirates");
        Sea {
            game,
            n: 0,
            log: orders,
        }
    }

    /// The next tick; returns its orders.
    fn tick(&mut self, input: &[(u32, &str, f32)]) -> Vec<Order> {
        self.n += 1;
        let input: Vec<Input> = input
            .iter()
            .map(|&(player, control, value)| Input {
                player,
                control: control.into(),
                value,
            })
            .collect();
        let orders = self.game.tick(START + self.n * TICK, &[], &input).unwrap();
        self.log.extend(orders.iter().cloned());
        orders
    }

    /// Ticks for `seconds` without input; returns their orders.
    fn wait(&mut self, seconds: f64) -> Vec<Order> {
        let ticks = (seconds * 1e6 / TICK as f64).round() as u64;
        (0..ticks).flat_map(|_| self.tick(&[])).collect()
    }

    /// The sprite placed first with `image`.
    fn sprite(&self, image: u32) -> u32 {
        placed(&self.log, image)[0]
    }
}

/// Sprites placed with `image` in `orders`.
fn placed(orders: &[Order], image: u32) -> Vec<u32> {
    orders
        .iter()
        .filter_map(|o| match *o {
            Order::Place {
                sprite, image: i, ..
            } if i == image => Some(sprite),
            _ => None,
        })
        .collect()
}

fn unchanged(text: String) -> String {
    text
}

#[test]
fn the_ships_set_sail_with_the_wind_across() {
    let sea = Sea::new(&pirates("sail", unchanged), (1920, 1080));
    let images = sea
        .log
        .iter()
        .filter(|o| matches!(o, Order::Image { .. }))
        .count();
    assert_eq!(images, 8);
    for image in [SHIP_RED, SHIP_BLUE, WIND] {
        assert_eq!(placed(&sea.log, image).len(), 1, "image {image}");
    }
    assert_eq!(placed(&sea.log, BAR).len(), 2);
    // Red heads north, blue south, both at full speed with the wind from
    // the west.
    let red = sea.sprite(SHIP_RED);
    let blue = sea.sprite(SHIP_BLUE);
    let velocity = |ship: u32| {
        sea.log
            .iter()
            .rev()
            .find_map(|o| match *o {
                Order::Move { sprite, vx, vy, .. } if sprite == ship => Some((vx, vy)),
                _ => None,
            })
            .unwrap()
    };
    let (vx, vy) = velocity(red);
    assert!(vx.abs() < 0.01 && (vy + 40.0).abs() < 0.01, "{vx} {vy}");
    let (vx, vy) = velocity(blue);
    assert!(vx.abs() < 0.01 && (vy - 40.0).abs() < 0.01, "{vx} {vy}");
}

#[test]
fn sailing_straight_sends_nothing() {
    let mut sea = Sea::new(&pirates("straight", unchanged), (1920, 1080));
    assert_eq!(sea.wait(2.0), []);
}

#[test]
fn the_rudder_turns_a_ship_frame_by_frame() {
    let mut sea = Sea::new(&pirates("rudder", unchanged), (1920, 1080));
    let red = sea.sprite(SHIP_RED);
    sea.tick(&[(1, "rudder", 1.0)]);
    let orders = sea.wait(1.0);
    let frames: Vec<u32> = orders
        .iter()
        .filter_map(|o| match *o {
            Order::Frame { sprite, frame } if sprite == red => Some(frame),
            _ => None,
        })
        .collect();
    // From north (24 of 32) to starboard at 60° a second, 62° in all: a
    // frame is 11.25°, and the nearest is shown.
    assert_eq!(frames, [25, 26, 27, 28, 29, 30]);
    // Rudder amidships: straight on.
    sea.tick(&[(1, "rudder", 0.0)]);
    sea.wait(0.1);
    assert_eq!(sea.wait(1.0), []);
    // Players other than 1 and 2 steer nothing.
    sea.tick(&[(3, "rudder", 1.0)]);
    assert_eq!(sea.wait(1.0), []);
}

#[test]
fn guns_fire_from_either_side_and_reload() {
    let mut sea = Sea::new(&pirates("guns", unchanged), (1920, 1080));
    let balls = placed(&sea.tick(&[(1, "starboard", 1.0)]), BALL);
    assert_eq!(balls.len(), 3);
    // Drawn by a quarter of the crew.
    let weights: Vec<(u32, f32)> = balls.iter().map(|&b| (b, 0.25)).collect();
    assert_eq!(sea.game.weights(), weights);
    assert_eq!(placed(&sea.tick(&[(1, "starboard", 1.0)]), BALL).len(), 0);
    assert_eq!(placed(&sea.tick(&[(1, "port", 1.0)]), BALL).len(), 3);
    assert_eq!(placed(&sea.tick(&[(2, "port", 0.0)]), BALL).len(), 0);
    sea.wait(3.0);
    assert_eq!(placed(&sea.tick(&[(1, "starboard", 1.0)]), BALL).len(), 3);
    // Starboard of a ship heading north is east.
    let east = sea
        .log
        .iter()
        .any(|o| matches!(*o, Order::Place { image: BALL, vx, vy, .. } if vx > 100.0 && vy < 0.0));
    assert!(east);
}

#[test]
fn balls_splash_at_the_end_of_their_range() {
    let mut sea = Sea::new(&pirates("splash", unchanged), (1920, 1080));
    let balls = placed(&sea.tick(&[(1, "port", 1.0)]), BALL);
    let expires: Vec<u64> = sea
        .log
        .iter()
        .filter_map(|o| match *o {
            Order::Expire { sprite, t } if balls.contains(&sprite) => Some(t),
            _ => None,
        })
        .collect();
    assert_eq!(expires.len(), 3);
    // 220 px at 140 px/s.
    let life = expires[0] - (START + TICK);
    assert!((1_571_000..1_572_000).contains(&life), "{life}");
    let orders = sea.wait(1.7);
    let splashes = placed(&orders, SPLASH);
    assert_eq!(splashes.len(), 3);
    assert!(orders.iter().any(|o| matches!(
        *o,
        Order::Animate { end: End::Remove, sprite, .. } if sprite == splashes[0]
    )));
    // The sailors remove the balls by their expiry.
    assert!(!orders.iter().any(|o| matches!(o, Order::Remove { .. })));
}

#[test]
fn a_broadside_close_by_hits() {
    // Ships 20 pixels apart, broadside to broadside.
    let mut sea = Sea::new(&pirates("hit", unchanged), (60, 60));
    let bar = placed(&sea.log, BAR)[1];
    let mut orders = sea.tick(&[(1, "starboard", 1.0)]);
    orders.extend(sea.wait(0.2));
    assert!(!placed(&orders, BLAST).is_empty(), "{orders:?}");
    let hp = orders
        .iter()
        .rev()
        .find_map(|o| match *o {
            Order::Frame { sprite, frame } if sprite == bar => Some(frame),
            _ => None,
        })
        .unwrap();
    assert!(hp < 10, "{hp}");
    // A ship's own balls do not hit it: red is unhurt.
    let red_bar = placed(&sea.log, BAR)[0];
    assert!(
        !sea.log
            .iter()
            .any(|o| matches!(*o, Order::Frame { sprite, .. } if sprite == red_bar))
    );
}

#[test]
fn a_ship_without_hit_points_sinks_and_comes_back() {
    let dir = pirates("sink", |text| {
        let changed = text.replace("hp = 10,", "hp = 1,");
        assert_ne!(changed, text);
        changed
    });
    let mut sea = Sea::new(&dir, (60, 60));
    let blue = sea.sprite(SHIP_BLUE);
    let mut orders = sea.tick(&[(1, "starboard", 1.0)]);
    orders.extend(sea.wait(0.2));
    assert_eq!(placed(&orders, SINK).len(), 1, "{orders:?}");
    assert!(orders.contains(&Order::Remove { sprite: blue }));
    // Back after four seconds, whole.
    let back = sea.wait(4.0);
    let ships = placed(&back, SHIP_BLUE);
    assert_eq!(ships.len(), 1);
    assert_ne!(ships[0], blue);
    assert!(back.iter().any(|o| matches!(
        *o,
        Order::Place {
            image: BAR,
            frame: 1,
            ..
        }
    )));
}
