//! Irrpixel (`games/irrpixel`) played through the helm's game, tick by
//! tick, with the time and the input made up.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::cmp::Ordering::{Equal, Greater, Less};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use helm::game::{Budget, Game, Start};
use pixelgischt::controller::{Rig, Value};
use pixelgischt::game::{Input, Player};
use pixelgischt::protocol::{NO_TILE, Order};

// Image ids: the manifest's images by name, sorted: digits, players, tiles
// and torches, each at the scales 1 to 4; the first of each here.
const DIGITS: u32 = 1;
const PLAYER: u32 = 5;
const TILES: u32 = 9;
const TORCH: u32 = 13;

const FLOOR: u16 = 0;
const WALL: u16 = 1;
const EXIT: u16 = 2;

/// 15 × 12 tiles of 8 pixels, at the smallest scale: three rows above the
/// maze for the clock, and a maze of 15 × 9.
const SIZE: (u32, u32) = (120, 96);
const TILE: i32 = 8;
const HUD: u32 = 3;
const BODY: i32 = 5;

const START: u64 = 1_000_000;
/// Microseconds a tick, at 30 a second.
const TICK: u64 = 33_333;

/// A budget whose times a busy machine never runs out of: the tests are
/// about the rules. How long a tick takes is checked by its own test, on
/// the middle of many ticks.
fn budget() -> Budget {
    Budget {
        start: Duration::from_secs(20),
        tick: Duration::from_secs(5),
        ..Budget::default()
    }
}

/// What the middle tick may take, built without optimisation: under a
/// third of the 33 ms a tick lasts, and some 30 times what it takes on an
/// idle machine, so that a busy one passes and a game grown slow does not.
const TICK_TIME: Duration = Duration::from_millis(10);

/// The middle of `took`.
fn median(took: &[Duration]) -> Duration {
    let mut sorted = took.to_vec();
    sorted.sort_unstable();
    sorted[sorted.len() / 2]
}

/// The game, copied for test `name`, with its maze made by `seed`.
fn irrpixel(name: &str, seed: u32) -> PathBuf {
    let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games/irrpixel");
    let to = std::env::temp_dir().join(format!("irrpixel-{}-{name}-{seed}", std::process::id()));
    let _ = fs::remove_dir_all(&to);
    fs::create_dir_all(&to).unwrap();
    for entry in fs::read_dir(&from).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
    let rules = to.join("rules.luau");
    let text = fs::read_to_string(&rules).unwrap();
    let seeded = text.replace("seed = nil", &format!("seed = {seed}"));
    assert_ne!(seeded, text, "the rules have a seed");
    fs::write(&rules, seeded).unwrap();
    to
}

struct Maze {
    game: Game,
    n: u64,
    log: Vec<Order>,
    rig: Rig,
    columns: u32,
    cells: Vec<u16>,
    player: u32,
    /// Where the player is, as last ordered.
    at: (i32, i32),
    /// Buttons held.
    held: HashSet<&'static str>,
    /// How the game ended, once it did.
    over: Option<pixelgischt::game::Outcome>,
    /// The scale of the pictures, 1 to 4.
    scale: i32,
    /// How long each tick took.
    took: Vec<Duration>,
}

impl Maze {
    fn new(name: &str, seed: u32) -> Maze {
        Maze::sized(name, seed, SIZE)
    }

    fn sized(name: &str, seed: u32, size: (u32, u32)) -> Maze {
        let player = Player {
            number: 1,
            name: "Anna".into(),
        };
        let (mut game, name, orders) = Game::load(
            &irrpixel(name, seed),
            &Start {
                size,
                t: START,
                players: &[player],
                settings: &Default::default(),
                crew: Default::default(),
                join: None,
            },
            budget(),
        )
        .unwrap();
        assert_eq!(name, "Irrpixel");
        let mut rig = Rig::default();
        for change in game.changes() {
            rig.apply(&change);
        }
        let (columns, cells, scale) = orders
            .iter()
            .find_map(|o| match o {
                Order::Map {
                    columns,
                    cells,
                    image,
                    ..
                } => Some((*columns, cells.clone(), (image - TILES + 1) as i32)),
                _ => None,
            })
            .expect("a map");
        let (player, at) = orders
            .iter()
            // The first dark sprite, at any scale.
            .find_map(|o| match *o {
                Order::Place {
                    sprite,
                    x,
                    y,
                    dark: true,
                    ..
                } => Some((sprite, (x, y))),
                _ => None,
            })
            .expect("the player");
        Maze {
            game,
            n: 0,
            log: orders,
            rig,
            columns,
            cells,
            player,
            at,
            held: HashSet::new(),
            over: None,
            scale,
            took: Vec::new(),
        }
    }

    fn tile(&self, column: i32, row: i32) -> Option<u16> {
        let (column, row) = (u32::try_from(column).ok()?, u32::try_from(row).ok()?);
        if column >= self.columns {
            return None;
        }
        self.cells
            .get((row * self.columns + column) as usize)
            .copied()
    }

    fn tile_of(&self, (x, y): (i32, i32)) -> (i32, i32) {
        let tile = TILE * self.scale;
        (x.div_euclid(tile), y.div_euclid(tile))
    }

    /// The next tick; returns its orders.
    fn tick(&mut self, input: &[(&str, f32)]) -> Vec<Order> {
        self.n += 1;
        let input: Vec<Input> = input
            .iter()
            .map(|&(control, value)| Input {
                player: 1,
                control: control.into(),
                value,
            })
            .collect();
        let started = Instant::now();
        let orders = self.game.tick(START + self.n * TICK, &[], &input).unwrap();
        self.took.push(started.elapsed());
        for change in self.game.changes() {
            self.rig.apply(&change);
        }
        for order in &orders {
            if let Order::Move { sprite, x, y, .. } = *order
                && sprite == self.player
            {
                self.at = (x, y);
                self.assert_on_floor();
            }
        }
        self.log.extend(orders.iter().cloned());
        orders
    }

    fn wait(&mut self, seconds: f64) -> Vec<Order> {
        let ticks = (seconds * 1e6 / TICK as f64).round() as u64;
        (0..ticks).flat_map(|_| self.tick(&[])).collect()
    }

    /// Holds the buttons `buttons` and lets go of the others.
    fn hold(&mut self, buttons: &[&'static str]) -> Vec<Order> {
        let mut input = Vec::new();
        for button in [
            "up",
            "up_right",
            "right",
            "down_right",
            "down",
            "down_left",
            "left",
            "up_left",
        ] {
            let wanted = buttons.contains(&button);
            if wanted != self.held.contains(button) {
                input.push((button, if wanted { 1.0 } else { 0.0 }));
                if wanted {
                    self.held.insert(button);
                } else {
                    self.held.remove(button);
                }
            }
        }
        self.tick(&input)
    }

    /// Every pixel of the player on floor or exit.
    fn assert_on_floor(&self) {
        let (x, y) = self.at;
        let body = BODY * self.scale;
        for py in [y, y + body - 1] {
            for px in [x, x + body - 1] {
                let (c, r) = self.tile_of((px, py));
                let tile = self.tile(c, r);
                assert!(
                    tile == Some(FLOOR) || tile == Some(EXIT),
                    "the player at {x}, {y} is on {tile:?}"
                );
            }
        }
    }

    fn exit(&self) -> (i32, i32) {
        let i = self.cells.iter().position(|&c| c == EXIT).unwrap() as u32;
        ((i % self.columns) as i32, (i / self.columns) as i32)
    }

    /// The tiles from `from` to `to` over floor and exit, both included.
    fn path(&self, from: (i32, i32), to: (i32, i32)) -> Option<Vec<(i32, i32)>> {
        let mut came = HashMap::from([(from, from)]);
        let mut queue = VecDeque::from([from]);
        while let Some(here) = queue.pop_front() {
            if here == to {
                let mut path = vec![to];
                let mut at = to;
                while at != from {
                    at = came[&at];
                    path.push(at);
                }
                path.reverse();
                return Some(path);
            }
            for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let next = (here.0 + dx, here.1 + dy);
                if matches!(self.tile(next.0, next.1), Some(FLOOR | EXIT))
                    && !came.contains_key(&next)
                {
                    came.insert(next, here);
                    queue.push_back(next);
                }
            }
        }
        None
    }

    /// Where the player stands centred in tile `column`, `row`.
    fn centred(column: i32, row: i32) -> (i32, i32) {
        let inset = (TILE - BODY) / 2;
        (column * TILE + inset, row * TILE + inset)
    }

    /// Steers the player to `goal` with the arrows, for at most 10 seconds;
    /// returns whether it got there, or the game ended first.
    fn steer(&mut self, goal: (i32, i32)) -> bool {
        for _ in 0..300 {
            if self.at == goal {
                self.hold(&[]);
                return true;
            }
            // The one arrow that points there.
            let arrow = match (self.at.0.cmp(&goal.0), self.at.1.cmp(&goal.1)) {
                (Less, Less) => "down_right",
                (Less, Equal) => "right",
                (Less, Greater) => "up_right",
                (Equal, Less) => "down",
                (Equal, Greater) => "up",
                (Greater, Less) => "down_left",
                (Greater, Equal) => "left",
                (Greater, Greater) => "up_left",
                (Equal, Equal) => unreachable!("there already"),
            };
            let buttons = [arrow];
            self.hold(&buttons);
            if self.over.is_none() {
                self.over = self.game.over();
            }
            if self.over.is_some() {
                return true;
            }
        }
        false
    }

    /// Walks the player to tile `to` along the maze; panics if it cannot.
    fn walk_to(&mut self, to: (i32, i32)) {
        let path = self.path(self.tile_of(self.at), to).expect("a way");
        for &(column, row) in &path[1..] {
            let goal = Maze::centred(column, row);
            assert!(
                self.steer(goal),
                "stuck at {:?} on the way to {goal:?}",
                self.at
            );
            if self.over.is_some() {
                return;
            }
        }
    }

    fn text(&self, control: &str) -> String {
        match self
            .rig
            .settings_of(1)
            .get(control)
            .and_then(|s| s.value.clone())
        {
            Some(Value::Text(text)) => text,
            Some(Value::Number(n)) => n.to_string(),
            other => panic!("nothing on {control}: {other:?}"),
        }
    }
}

const SEEDS: [u32; 5] = [1, 2, 3, 4, 5];

#[test]
fn the_maze_has_one_way_out_and_the_player_starts_in_it() {
    for seed in SEEDS {
        let maze = Maze::new("start", seed);
        assert_eq!(maze.columns, 15);
        assert_eq!(maze.cells.len(), 15 * 12);
        // Nothing above the maze, a ring of wall around it.
        assert!(
            maze.cells[..(15 * HUD) as usize]
                .iter()
                .all(|&c| c == NO_TILE)
        );
        let exits: Vec<usize> = (0..maze.cells.len())
            .filter(|&i| maze.cells[i] == EXIT)
            .collect();
        assert_eq!(exits.len(), 1, "seed {seed}");
        let (column, row) = maze.exit();
        let edge = column == 0 || column == 14 || row == HUD as i32 || row == 11;
        assert!(edge, "the exit at {column}, {row} is in the outer wall");
        for column in 0..15 {
            for row in [HUD as i32, 11] {
                assert!(matches!(maze.tile(column, row), Some(WALL | EXIT)));
            }
        }
        // The player stands in a room, lit, and can reach the exit.
        maze.assert_on_floor();
        let start = maze.tile_of(maze.at);
        assert!(maze.path(start, maze.exit()).is_some(), "seed {seed}");
        assert!(maze.log.iter().any(|o| matches!(
            *o,
            Order::Place { sprite, dark: true, .. } if sprite == maze.player
        )));
        assert!(maze.log.iter().any(|o| matches!(
            *o,
            Order::Lantern { follow: Some(f), .. } if f == maze.player
        )));
    }
}

#[test]
fn the_pictures_grow_with_the_display_to_keep_the_maze_about_30_rooms_across() {
    for (size, scale, columns) in [
        (SIZE, 1, 15),
        ((640, 360), 1, 80),
        ((1280, 720), 3, 53),
        ((1920, 1080), 4, 60),
    ] {
        let maze = Maze::sized("scale", 1, size);
        assert_eq!(maze.columns, columns, "{size:?}");
        let image = |o: &Order| match *o {
            Order::Map { image, .. } | Order::Place { image, .. } => Some(image),
            _ => None,
        };
        let images: Vec<u32> = maze.log.iter().filter_map(image).collect();
        assert_eq!(images[0], TILES + scale - 1, "{size:?}");
        assert!(images.contains(&(PLAYER + scale - 1)), "{size:?}");
        assert!(images.contains(&(DIGITS + scale - 1)), "{size:?}");
        // The light grows with it.
        let spread = maze.log.iter().find_map(|o| match *o {
            Order::Lantern { spread, .. } => Some(spread),
            _ => None,
        });
        assert_eq!(spread, Some(20.0 * scale as f32), "{size:?}");
    }
}

#[test]
fn walls_hold_the_player() {
    for (seed, size) in SEEDS.iter().map(|&s| (s, SIZE)).chain([(1, (1920, 1080))]) {
        let mut maze = Maze::sized("walls", seed, size);
        // Every move is checked to stay on floor.
        for buttons in [
            &["right"][..],
            &["up"],
            &["left"],
            &["down"],
            &["up_right"],
            &["down_left"],
            // Held together, arrows add up.
            &["up", "left"],
        ] {
            maze.hold(buttons);
            maze.wait(3.0);
        }
        maze.hold(&[]);
        let at = maze.at;
        // Standing still sends nothing for the player.
        let orders = maze.wait(1.0);
        assert!(!orders.iter().any(|o| matches!(
            *o,
            Order::Move { sprite, .. } if sprite == maze.player
        )));
        assert_eq!(maze.at, at);
    }
}

#[test]
fn the_player_walks_out_and_the_game_is_over_with_the_time() {
    for seed in SEEDS {
        let mut maze = Maze::new("out", seed);
        maze.walk_to(maze.exit());
        let over = maze.over.take().expect("out");
        let taken = (maze.n * TICK) as f64 / 1e6;
        let expected = format!("Out in {}:{:02}", taken as u64 / 60, taken as u64 % 60);
        assert_eq!(over.text, expected, "seed {seed}");
        // Over, the game takes no more input.
        maze.hold(&["right"]);
        assert!(maze.wait(1.0).is_empty());
    }
}

#[test]
fn the_player_slips_round_a_corner_a_little_off() {
    let mut tried = 0;
    for seed in 1..40 {
        let mut maze = Maze::new("corner", seed);
        // A corridor coming in from the left to a tile with a way down.
        let corner = (1..14)
            .flat_map(|c| (4..11).map(move |r| (c, r)))
            .find(|&(c, r)| {
                maze.tile(c, r) == Some(FLOOR)
                    && maze.tile(c - 1, r) == Some(FLOOR)
                    && maze.tile(c, r + 1) == Some(FLOOR)
                    && maze.tile(c - 1, r + 1) == Some(WALL)
            });
        let Some((column, row)) = corner else {
            continue;
        };
        if maze
            .path(maze.tile_of(maze.at), (column - 1, row))
            .is_none()
        {
            continue;
        }
        maze.walk_to((column - 1, row));
        if maze.over.is_some() {
            continue;
        }
        // Two pixels short of the corner, walking down.
        let (x, y) = Maze::centred(column, row);
        assert!(maze.steer((x - 2, y)));
        maze.hold(&["down"]);
        maze.wait(1.0);
        maze.hold(&[]);
        // Just as far as it takes to fit the way down.
        assert_eq!(maze.at.0, column * TILE, "seed {seed}: slipped round");
        assert!(maze.at.1 > y, "seed {seed}: and on down");
        tried += 1;
    }
    assert!(tried >= 3, "only {tried} mazes with such a corner");
}

#[test]
fn torches_dim_and_go_out_and_run_out() {
    let mut maze = Maze::new("torches", 1);
    assert_eq!(maze.text("torches"), "5");
    let mut lanterns = Vec::new();
    for left in (0..5).rev() {
        let orders = maze.tick(&[("torch", 1.0)]);
        maze.tick(&[("torch", 0.0)]);
        assert!(orders.iter().any(|o| matches!(
            o,
            Order::Place {
                image: TORCH,
                dark: true,
                ..
            }
        )));
        let lantern = orders
            .iter()
            .find_map(|o| match *o {
                Order::Lantern {
                    lantern,
                    strength,
                    follow: None,
                    ..
                } => Some((lantern, strength)),
                _ => None,
            })
            .expect("a lantern for the torch");
        assert_eq!(lantern.1, 3.0);
        lanterns.push(lantern.0);
        assert_eq!(maze.text("torches"), left.to_string());
    }
    // None left.
    let orders = maze.tick(&[("torch", 1.0)]);
    assert!(!orders.iter().any(|o| matches!(o, Order::Lantern { .. })));
    // A torch dims over its life of 40 seconds, then goes out.
    let orders = maze.wait(20.0);
    let strengths: Vec<f32> = orders
        .iter()
        .filter_map(|o| match *o {
            Order::Lantern {
                lantern, strength, ..
            } if lantern == lanterns[0] => Some(strength),
            _ => None,
        })
        .collect();
    assert!(strengths.len() >= 30, "{strengths:?}");
    assert!(strengths.windows(2).all(|w| w[1] < w[0]));
    assert!((strengths.last().unwrap() - 1.5).abs() < 0.1);
    let orders = maze.wait(21.0);
    let doused: HashSet<u32> = orders
        .iter()
        .filter_map(|o| match *o {
            Order::Douse { lantern } => Some(lantern),
            _ => None,
        })
        .collect();
    assert_eq!(doused, lanterns.iter().copied().collect());
}

#[test]
fn the_clock_shows_the_time() {
    let mut maze = Maze::new("clock", 1);
    assert_eq!(maze.text("time"), "0:00");
    let clock: Vec<u32> = maze
        .log
        .iter()
        .filter_map(|o| match *o {
            Order::Place {
                sprite,
                image: DIGITS,
                dark: false,
                ..
            } => Some(sprite),
            _ => None,
        })
        .collect();
    assert_eq!(clock.len(), 5);
    // A tick is a little under a 30th of a second.
    let orders = maze.wait(65.1);
    assert_eq!(maze.text("time"), "1:05");
    // The shown frames: 01:05.
    let mut shown = HashMap::new();
    for order in maze.log.iter().chain(&orders) {
        match *order {
            Order::Place {
                sprite,
                image: DIGITS,
                frame,
                ..
            } => {
                shown.insert(sprite, frame);
            }
            Order::Frame { sprite, frame } if clock.contains(&sprite) => {
                shown.insert(sprite, frame);
            }
            _ => {}
        }
    }
    let frames: Vec<u32> = clock.iter().map(|s| shown[s]).collect();
    assert_eq!(frames, [0, 1, 10, 0, 5]);
}

#[test]
fn a_tick_takes_little_time() {
    // The largest maze, walked about in for 20 seconds.
    let mut maze = Maze::sized("time", 1, (1920, 1080));
    for buttons in [&["right"][..], &["down"], &["left"], &["up"], &["up_right"]] {
        maze.hold(buttons);
        maze.wait(4.0);
    }
    let middle = median(&maze.took);
    assert!(middle < TICK_TIME, "the middle tick took {middle:?}");
}
