//! Pixel Pirates (`games/pirates`) played through the helm's game, tick by
//! tick, with the time, the players and their input made up.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use helm::game::{Budget, Game, Start};
use pixelgischt::controller::{Controller, Item, Rig, Setting, Value};
use pixelgischt::game::{Event, Input, Player};
use pixelgischt::manifest::Manifest;
use pixelgischt::protocol::{End, Order};
use pixelgischt::settings::Chosen;

// Image ids: the manifest's images by name, sorted, at scale 1. Each but the
// chart comes at scales 2 and 4 too, with the next two ids.
const BALL: u32 = 1;
const BAR: u32 = 4;
const BLAST: u32 = 7;
const CRATE: u32 = 11;
const SHIELD: u32 = 14;
const SHIP_BLUE: u32 = 17;
const SHIP_GREEN: u32 = 23;
const SHIP_RED: u32 = 35;
const SINK: u32 = 41;
const SPLASH: u32 = 44;
const WIND: u32 = 47;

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

/// The game, copied so that `rules.luau` can be changed by `rules`; ships
/// that set sail are not protected, which the tests of protection change,
/// and take the first free colour, red for the first player, blue for the
/// second and so on, which the tests of colours change.
fn pirates(name: &str, rules: impl Fn(String) -> String) -> PathBuf {
    protected(name, |text| {
        let text = rule(text, "protect = 3,", "protect = 0,");
        rules(rule(text, "first_free = false,", "first_free = true,"))
    })
}

/// The game with colours by chance, seeded with `seed`, no protection,
/// the rules changed by `rules`.
fn chance(name: &str, seed: u32, rules: impl Fn(String) -> String) -> PathBuf {
    protected(&format!("{name}-{seed}"), |text| {
        let text = rule(text, "protect = 3,", "protect = 0,");
        rules(rule(text, "seed = nil,", &format!("seed = {seed},")))
    })
}

/// The images of the ships placed in `orders`, in their order.
fn hulls(orders: &[Order]) -> Vec<u32> {
    orders
        .iter()
        .filter_map(|o| match *o {
            Order::Place { image, .. } if (SHIP_BLUE..SINK).contains(&image) => Some(image),
            _ => None,
        })
        .collect()
}

/// The game with the rules as `rules` makes them, protection included.
fn protected(name: &str, rules: impl Fn(String) -> String) -> PathBuf {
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

fn unchanged(text: String) -> String {
    text
}

/// Replaces `from` in the rules, which must be there.
fn rule(text: String, from: &str, to: &str) -> String {
    let changed = text.replace(from, to);
    assert_ne!(changed, text, "{from:?} is not in the rules");
    changed
}

/// Only two berths, 20 pixels apart on a 60x60 display, the first heading
/// north, the second south: broadside to broadside.
fn close(text: String) -> String {
    let start = text.find("\tberths = {").unwrap();
    let end = start + text[start..].find("\n\t},\n").unwrap() + "\n\t},\n".len();
    let mut changed = text[..start].to_string();
    changed.push_str("\tberths = { { 1 / 3, 1 / 2, 270 }, { 2 / 3, 1 / 2, 90 } },\n");
    changed.push_str(&text[end..]);
    changed
}

/// The rules with only `berths`, in Luau, and the ships lying still.
fn berths(text: String, berths: &str) -> String {
    rule(sailing(text, berths), "speed = 40,", "speed = 0,")
}

/// The rules with only `berths`, in Luau, the ships sailing.
fn sailing(text: String, berths: &str) -> String {
    let start = text.find("\tberths = {").unwrap();
    let end = start + text[start..].find("\n\t},\n").unwrap() + "\n\t},\n".len();
    let mut changed = text[..start].to_string();
    changed.push_str(&format!("\tberths = {{ {berths} }},\n"));
    changed.push_str(&text[end..]);
    changed
}

/// Crates holding only `kind`, the first after `first` seconds and each
/// next at least as long after, taken by the first ship within 300 pixels.
fn crates(text: String, kind: &str, first: u32) -> String {
    let text = rule(text, "take = 16,", "take = 300,");
    let text = rule(
        text,
        r#"kinds = { "repair", "speed", "fire", "invulnerable" },"#,
        &format!(r#"kinds = {{ "{kind}" }},"#),
    );
    rule(text, "many = 6 }", &format!("many = {} }}", 2 * first))
}

/// Small, with many power-ups.
fn many() -> Chosen {
    Chosen::from([("scale".into(), 0), ("powerups".into(), 2)])
}

/// The speed of `sprite` as last sent on.
fn knots(orders: &[Order], sprite: u32) -> f32 {
    let (_, _, vx, vy) = last_move(orders, sprite);
    vx.hypot(vy)
}

/// Small, with walls at the edges.
fn walls() -> Chosen {
    Chosen::from([
        ("scale".into(), 0),
        ("edges".into(), 1),
        ("powerups".into(), 0),
    ])
}

/// Two berths 20 pixels apart across the right edge of a 60x60 display:
/// Anna at x 50 heading north, Bo at x 10 heading south.
fn edge(text: String) -> String {
    berths(text, "{ 50 / 60, 1 / 2, 270 }, { 10 / 60, 1 / 2, 90 }")
}

/// Close, lying still, and sunk by one hit: every broadside sinks.
fn frail(text: String) -> String {
    rule(
        rule(close(text), "hp = 10,", "hp = 1,"),
        "speed = 40,",
        "speed = 0,",
    )
}

fn player(number: u32, name: &str) -> Player {
    Player {
        number,
        name: name.into(),
    }
}

struct Sea {
    game: Game,
    controller: Controller,
    n: u64,
    /// Every order so far.
    log: Vec<Order>,
    /// What the game set on the controllers so far.
    rig: Rig,
    /// Players the game let go, tick by tick.
    leaving: Vec<u32>,
    /// How long each tick took.
    took: Vec<Duration>,
}

impl Sea {
    /// The game with Anna (1) and Bo (2) seated.
    fn new(dir: &Path, size: (u32, u32)) -> Sea {
        Sea::with(dir, size, &[player(1, "Anna"), player(2, "Bo")])
    }

    /// At the smallest size, which the numbers of the tests are made for.
    fn with(dir: &Path, size: (u32, u32), players: &[Player]) -> Sea {
        Sea::set(
            dir,
            size,
            players,
            &Chosen::from([("scale".into(), 0), ("powerups".into(), 0)]),
        )
    }

    /// The game with `players` seated and `settings` chosen in its lobby.
    fn set(dir: &Path, size: (u32, u32), players: &[Player], settings: &Chosen) -> Sea {
        let (mut game, name, orders) = Game::load(
            dir,
            &Start {
                size,
                t: START,
                players,
                settings,
                crew: Default::default(),
                join: None,
            },
            budget(),
        )
        .unwrap();
        assert_eq!(name, "Pixel Pirates");
        let mut rig = Rig::default();
        for change in game.changes() {
            rig.apply(&change);
        }
        Sea {
            controller: game.controller(),
            game,
            n: 0,
            log: orders,
            rig,
            leaving: Vec::new(),
            took: Vec::new(),
        }
    }

    /// The next tick, with `events` and `waiting` players waiting for a
    /// seat; returns its orders.
    fn step(&mut self, events: &[Event], waiting: u32, input: &[(u32, &str, f32)]) -> Vec<Order> {
        self.n += 1;
        let input: Vec<Input> = input
            .iter()
            .map(|&(player, control, value)| Input {
                player,
                control: control.into(),
                value,
            })
            .collect();
        let started = Instant::now();
        let orders = self
            .game
            .set_waiting(waiting)
            .tick(START + self.n * TICK, events, &input)
            .unwrap();
        self.took.push(started.elapsed());
        for change in self.game.changes() {
            self.rig.apply(&change);
        }
        self.leaving.extend(self.game.leaving());
        self.log.extend(orders.iter().cloned());
        orders
    }

    /// The next tick; returns its orders.
    fn tick(&mut self, input: &[(u32, &str, f32)]) -> Vec<Order> {
        self.step(&[], 0, input)
    }

    /// Ticks for `seconds` without input; returns their orders.
    fn wait(&mut self, seconds: f64) -> Vec<Order> {
        self.wait_with(seconds, 0)
    }

    /// Ticks for `seconds` without input, `waiting` players waiting for a
    /// seat; returns their orders.
    fn wait_with(&mut self, seconds: f64, waiting: u32) -> Vec<Order> {
        let ticks = (seconds * 1e6 / TICK as f64).round() as u64;
        (0..ticks)
            .flat_map(|_| self.step(&[], waiting, &[]))
            .collect()
    }

    /// The sprite placed first with `image`.
    fn sprite(&self, image: u32) -> u32 {
        placed(&self.log, image)[0]
    }

    /// The layout `player` sees.
    fn layout(&self, player: u32) -> String {
        self.rig
            .layout_of(player, &self.controller)
            .unwrap()
            .to_string()
    }

    /// What is set on `player`'s controls.
    fn settings(&self, player: u32) -> BTreeMap<String, Setting> {
        self.rig.settings_of(player)
    }

    /// The value of `control` on `player`'s phone.
    fn value(&self, player: u32, control: &str) -> Option<Value> {
        self.settings(player)
            .get(control)
            .and_then(|s| s.value.clone())
    }

    /// The list of ships, as every phone shows it.
    fn ships(&self) -> Vec<Item> {
        match self.value(1, "ships") {
            Some(Value::List(items)) => items,
            other => panic!("no list of ships: {other:?}"),
        }
    }

    /// The texts of the list of ships.
    fn listed(&self) -> Vec<String> {
        self.ships().into_iter().map(|i| i.text).collect()
    }

    fn text(&self, player: u32, control: &str) -> String {
        match self.value(player, control) {
            Some(Value::Text(text)) => text,
            other => panic!("no text on {control}: {other:?}"),
        }
    }

    fn enabled(&self, player: u32, control: &str) -> Option<bool> {
        self.settings(player).get(control).and_then(|s| s.enabled)
    }

    /// Fires Anna's starboard guns at Bo's ship, broadside to broadside,
    /// until it sinks; returns the orders.
    fn broadside(&mut self) -> Vec<Order> {
        let mut orders = self.tick(&[(1, "starboard", 1.0)]);
        orders.extend(self.wait(0.2));
        orders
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

#[test]
fn the_ships_set_sail_with_the_wind_across() {
    let sea = Sea::new(&pirates("sail", unchanged), (1920, 1080));
    let images = sea
        .log
        .iter()
        .filter(|o| matches!(o, Order::Image { .. }))
        .count();
    assert_eq!(images, 49);
    for image in [SHIP_RED, SHIP_BLUE, WIND] {
        assert_eq!(placed(&sea.log, image).len(), 1, "image {image}");
    }
    assert_eq!(placed(&sea.log, BAR).len(), 2);
    // Anna's red ship heads north, Bo's blue one south, as far apart as
    // the berths go, both at full speed with the wind from the west.
    let red = sea.sprite(SHIP_RED);
    let blue = sea.sprite(SHIP_BLUE);
    let last = |ship: u32| {
        sea.log
            .iter()
            .rev()
            .find_map(|o| match *o {
                Order::Move {
                    sprite,
                    x,
                    y,
                    vx,
                    vy,
                    ..
                } if sprite == ship => Some((x, y, vx, vy)),
                _ => None,
            })
            .unwrap()
    };
    let (x, y, vx, vy) = last(red);
    assert_eq!((x, y), (240 - 12, 270 - 12));
    assert!(vx.abs() < 0.01 && (vy + 40.0).abs() < 0.01, "{vx} {vy}");
    let (x, y, vx, vy) = last(blue);
    assert_eq!((x, y), (1680 - 12, 810 - 12));
    assert!(vx.abs() < 0.01 && (vy - 40.0).abs() < 0.01, "{vx} {vy}");
    // Both phones steer, their hulls whole.
    for p in [1, 2] {
        assert_eq!(sea.layout(p), "wheel");
        assert_eq!(sea.value(p, "hull"), Some(Value::Number(1.0)));
    }
}

#[test]
fn the_phones_show_the_wind_as_the_display_does_next_to_the_ship() {
    let dir = pirates("wind", |text| {
        rule(text, "wind_every = 30,", "wind_every = 1,")
    });
    let mut sea = Sea::new(&dir, (1920, 1080));
    let boat = |sea: &Sea, p: u32| match sea.value(p, "boat") {
        Some(Value::Image(item)) => (item.image, item.frame),
        other => panic!("no boat: {other:?}"),
    };
    // Blowing east: 90° clockwise from up, for everyone. Each phone shows
    // its own ship as the display does: Anna's heading north, Bo's south.
    assert_eq!(sea.value(1, "wind"), Some(Value::Number(90.0)));
    assert_eq!(sea.value(2, "wind"), Some(Value::Number(90.0)));
    assert_eq!(boat(&sea, 1), ("ship_red_2".into(), 24));
    assert_eq!(boat(&sea, 2), ("ship_blue_2".into(), 8));
    // Anna turns: her ship turns on her phone, the wind stays.
    let red = sea.sprite(SHIP_RED);
    sea.tick(&[(1, "rudder", 1.0)]);
    sea.wait(0.5);
    let shown = sea
        .log
        .iter()
        .rev()
        .find_map(|o| match *o {
            Order::Frame { sprite, frame } if sprite == red => Some(frame),
            _ => None,
        })
        .unwrap();
    assert_ne!(shown, 24);
    assert_eq!(boat(&sea, 1), ("ship_red_2".into(), shown));
    assert_eq!(boat(&sea, 2), ("ship_blue_2".into(), 8));
    // The wind turns: the phones follow the display's arrow.
    let wind = sea.sprite(WIND);
    sea.tick(&[(1, "rudder", 0.0)]);
    for _ in 0..10 {
        sea.wait(1.0);
        let frame = sea
            .log
            .iter()
            .rev()
            .find_map(|o| match *o {
                Order::Frame { sprite, frame } if sprite == wind => Some(frame),
                _ => None,
            })
            .unwrap_or(0);
        let degrees = (frame as f32 * 22.5 + 90.0) % 360.0;
        assert_eq!(sea.value(1, "wind"), Some(Value::Number(degrees)));
        assert_eq!(sea.value(2, "wind"), Some(Value::Number(degrees)));
    }
}

#[test]
fn a_tiny_chart_shows_each_player_where_their_ship_is() {
    let mut sea = Sea::new(&pirates("chart", unchanged), (1920, 1080));
    let cell = |sea: &Sea, p: u32| match sea.value(p, "chart") {
        Some(Value::Image(item)) => {
            assert_eq!(item.image, "chart");
            item.frame
        }
        other => panic!("no chart: {other:?}"),
    };
    // 16 x 9 cells of 120 pixels: Anna at 240, 270 heading north, Bo at
    // 1680, 810 heading south.
    assert_eq!(cell(&sea, 1), 2 * 16 + 2);
    assert_eq!(cell(&sea, 2), 6 * 16 + 14);
    // At 40 pixels a second Anna is a row further north in 1.6 seconds,
    // Bo a row further south. Their columns stay, give or take the edge
    // of a cell they sail along.
    let place = |cell: u32| (cell / 16, cell % 16);
    sea.wait(1.6);
    let (row, column) = place(cell(&sea, 1));
    assert!(row == 1 && (1..=2).contains(&column), "{row} {column}");
    let (row, column) = place(cell(&sea, 2));
    assert!(row == 7 && (13..=14).contains(&column), "{row} {column}");
    // Off the top Anna comes back at the bottom: 424 pixels north of 270
    // is 949 after the wrap.
    sea.wait(9.0);
    assert_eq!(place(cell(&sea, 1)).0, 7);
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
    // Players not seated steer nothing.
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
    // The phone shows the reload.
    let cooldown = sea.settings(1)["starboard"].cooldown.unwrap();
    assert_eq!(cooldown.seconds, 3.0);
    assert!(!sea.settings(2).contains_key("starboard"));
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
    let mut sea = Sea::new(&pirates("hit", close), (60, 60));
    let bar = placed(&sea.log, BAR)[1];
    let orders = sea.broadside();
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
    // Bo's phone shows the hull as it is.
    assert_eq!(sea.value(2, "hull"), Some(Value::Number(hp as f32 / 10.0)));
    // A ship's own balls do not hit it: red is unhurt.
    let red_bar = placed(&sea.log, BAR)[0];
    assert!(
        !sea.log
            .iter()
            .any(|o| matches!(*o, Order::Frame { sprite, .. } if sprite == red_bar))
    );
    assert_eq!(sea.value(1, "hull"), Some(Value::Number(1.0)));
}

#[test]
fn balls_come_back_on_the_other_side_and_hit_there() {
    let mut sea = Sea::new(&pirates("edge", edge), (60, 60));
    let bar = placed(&sea.log, BAR)[1];
    // Anna fires east, over the right edge, at Bo on the left.
    let balls = placed(&sea.tick(&[(1, "starboard", 1.0)]), BALL);
    let orders = sea.wait(0.3);
    // The balls were moved back onto the display ...
    assert!(
        orders.iter().any(
            |o| matches!(*o, Order::Move { sprite, x, .. } if balls.contains(&sprite) && x < 10)
        ),
        "{orders:?}"
    );
    // ... and hit Bo there.
    assert!(!placed(&orders, BLAST).is_empty(), "{orders:?}");
    assert!(
        orders
            .iter()
            .any(|o| matches!(*o, Order::Frame { sprite, frame } if sprite == bar && frame < 10))
    );
    assert!(matches!(sea.value(2, "hull"), Some(Value::Number(hull)) if hull < 1.0));
}

#[test]
fn balls_splash_on_the_display_after_crossing_an_edge() {
    let apart = |text| berths(text, "{ 50 / 60, 1 / 6, 270 }, { 10 / 60, 5 / 6, 90 }");
    let mut sea = Sea::new(&pirates("splash-edge", apart), (60, 60));
    // Anna fires west, on a line where Bo is not: 220 pixels, over the
    // left edge more than three times.
    sea.tick(&[(1, "port", 1.0)]);
    let orders = sea.wait(1.8);
    let splashes: Vec<(i32, i32)> = orders
        .iter()
        .filter_map(|o| match *o {
            Order::Place {
                image: SPLASH,
                x,
                y,
                ..
            } => Some((x + 6, y + 6)),
            _ => None,
        })
        .collect();
    assert_eq!(splashes.len(), 3, "{orders:?}");
    for (x, y) in splashes {
        assert!((0..60).contains(&x) && (0..60).contains(&y), "{x} {y}");
    }
}

#[test]
fn with_walls_a_ship_stops_at_the_edge_and_slides_along_it() {
    // Anna heads south-east, 18 pixels from where her hull meets the right
    // wall of a 200x200 display; the wind blows east.
    let rules = |text| sailing(text, "{ 170 / 200, 1 / 2, 45 }, { 30 / 200, 1 / 4, 90 }");
    let players = [player(1, "Anna"), player(2, "Bo")];
    let mut sea = Sea::set(&pirates("wall", rules), (200, 200), &players, &walls());
    let red = sea.sprite(SHIP_RED);
    let (_, _, vx, vy) = last_move(&sea.log, red);
    assert!(vx > 20.0 && vy > 20.0, "{vx} {vy}");
    sea.wait(2.0);
    // At the wall, its hull's edge on the display's: on south only.
    let (x, y, vx, vy) = last_move(&sea.log, red);
    assert_eq!(x, 200 - 24);
    assert!(vx == 0.0 && vy > 20.0, "{vx} {vy}");
    assert!(y > 100 - 12, "{y}");
    // Sliding along it, it is not sent on again each tick.
    let orders = sea.wait(0.5);
    assert!(
        !orders
            .iter()
            .any(|o| matches!(*o, Order::Move { sprite, .. } if sprite == red)),
        "{orders:?}"
    );
    // Turned away from the wall, it sails off it again.
    sea.tick(&[(1, "rudder", 1.0)]);
    sea.wait(1.5);
    let (_, _, vx, _) = last_move(&sea.log, red);
    assert!(vx < 0.0, "{vx}");
}

#[test]
fn with_walls_the_bar_of_a_ship_at_the_top_stays_on_the_display() {
    // Anna heads north, the wind across.
    let rules = |text| sailing(text, "{ 1 / 2, 1 / 2, 270 }, { 1 / 4, 3 / 4, 90 }");
    let players = [player(1, "Anna"), player(2, "Bo")];
    let mut sea = Sea::set(&pirates("wall-top", rules), (200, 200), &players, &walls());
    let (red, bar) = (sea.sprite(SHIP_RED), placed(&sea.log, BAR)[0]);
    sea.wait(4.0);
    let (_, y, _, vy) = last_move(&sea.log, red);
    assert_eq!((y, vy), (3, 0.0));
    let (_, y, _, _) = last_move(&sea.log, bar);
    assert_eq!(y, 0);
}

#[test]
fn with_walls_balls_fall_into_the_sea_at_the_edge() {
    // Anna lies 20 pixels from the right wall, heading north, and fires
    // east; Bo lies where balls coming round would hit him.
    let rules = |text| berths(text, "{ 180 / 200, 1 / 2, 270 }, { 20 / 200, 1 / 2, 90 }");
    let players = [player(1, "Anna"), player(2, "Bo")];
    let mut sea = Sea::set(
        &pirates("wall-balls", rules),
        (200, 200),
        &players,
        &walls(),
    );
    let balls = placed(&sea.tick(&[(1, "starboard", 1.0)]), BALL);
    assert_eq!(balls.len(), 3);
    let orders = sea.wait(0.3);
    // Splashes at the wall, long before the end of their range, the balls
    // gone.
    let splashes: Vec<(i32, i32)> = orders
        .iter()
        .filter_map(|o| match *o {
            Order::Place {
                image: SPLASH,
                x,
                y,
                ..
            } => Some((x + 6, y + 6)),
            _ => None,
        })
        .collect();
    assert_eq!(splashes.len(), 3, "{orders:?}");
    for (x, y) in splashes {
        assert!((195..200).contains(&x) && (0..200).contains(&y), "{x} {y}");
    }
    for ball in balls {
        assert!(orders.contains(&Order::Remove { sprite: ball }), "{ball}");
    }
    // Nothing comes round to Bo.
    sea.wait(2.0);
    assert!(placed(&sea.log, BLAST).is_empty());
}

#[test]
fn the_edges_are_chosen_in_the_lobby_wrapping_by_default() {
    let manifest = Manifest::read(&pirates("edges", unchanged)).unwrap();
    let edges = &manifest.offered_settings()[1];
    assert_eq!(
        (edges.name.as_str(), edges.label.as_str()),
        ("edges", "Edges")
    );
    let choices: Vec<(&str, &str)> = edges
        .choices
        .iter()
        .map(|c| (c.value.as_str(), c.label.as_str()))
        .collect();
    assert_eq!(choices, [("wrap", "Wrap around"), ("walls", "Walls")]);
    assert_eq!(edges.default, 0);
}

/// Sinkings in `orders`.
fn sinkings(orders: &[Order]) -> usize {
    placed(orders, SINK).len()
}

#[test]
fn ships_that_ram_each_other_both_sink() {
    // Anna sails east with the wind, Bo west into it, on one line.
    let rules = |text| sailing(text, "{ 40 / 200, 1 / 2, 0 }, { 160 / 200, 1 / 2, 180 }");
    let mut sea = Sea::new(&pirates("ram", rules), (200, 200));
    let (red, blue) = (sea.sprite(SHIP_RED), sea.sprite(SHIP_BLUE));
    let orders = sea.wait(3.0);
    assert_eq!(sinkings(&orders), 0);
    let orders = sea.wait(2.0);
    assert_eq!(sinkings(&orders), 2, "{orders:?}");
    assert!(orders.contains(&Order::Remove { sprite: red }));
    assert!(orders.contains(&Order::Remove { sprite: blue }));
    // Each sunk by the other, and neither has a kill for it.
    assert!(sea.text(1, "note").starts_with("Sunk by Bo."));
    assert!(sea.text(2, "note").starts_with("Sunk by Anna."));
    sea.wait(0.6);
    assert_eq!(sea.listed(), ["Anna: 0 (sunk)", "Bo: 0 (sunk)"]);
}

#[test]
fn a_ship_that_cannot_be_hurt_sinks_the_one_it_rams() {
    // Anna lies still; Bo's berth is 10 pixels from hers.
    let rules = |text| berths(text, "{ 100 / 200, 1 / 2, 270 }, { 110 / 200, 1 / 2, 270 }");
    let mut sea = Sea::with(
        &protected("ram-safe", rules),
        (200, 200),
        &[player(1, "Anna")],
    );
    // Anna's protection is over when Bo comes, protected.
    sea.wait(4.0);
    let mut orders = sea.step(&[Event::Join(player(2, "Bo"))], 0, &[]);
    assert_eq!(placed(&orders, SHIELD).len(), 1);
    orders.extend(sea.tick(&[]));
    assert_eq!(sinkings(&orders), 1, "{orders:?}");
    assert!(sea.text(1, "note").starts_with("Sunk by Bo."));
    sea.wait(0.6);
    assert_eq!(sea.listed(), ["Bo: 1", "Anna: 0 (sunk)"]);
}

#[test]
fn ships_that_cannot_be_hurt_pass_each_other_and_balls() {
    // Both protected, their berths 10 pixels apart: they pass, until the
    // protection is over.
    let rules = |text| berths(text, "{ 100 / 200, 1 / 2, 270 }, { 110 / 200, 1 / 2, 90 }");
    let mut sea = Sea::new(&protected("pass-safe", rules), (200, 200));
    let rings = placed(&sea.log, SHIELD);
    assert_eq!(rings.len(), 2);
    assert!(sea.log.iter().any(|o| matches!(
        *o,
        Order::Animate { sprite, end: End::Loop, .. } if sprite == rings[0]
    )));
    // Balls pass them too.
    sea.tick(&[(1, "starboard", 1.0)]);
    let orders = sea.wait(2.5);
    assert_eq!(sinkings(&orders), 0);
    assert!(placed(&orders, BLAST).is_empty(), "{orders:?}");
    // Over after 3 s: the rings go, and they have rammed each other.
    let orders = sea.wait(1.0);
    for ring in rings {
        assert!(orders.contains(&Order::Remove { sprite: ring }), "{ring}");
    }
    assert_eq!(sinkings(&orders), 2, "{orders:?}");
}

#[test]
fn a_ship_is_protected_after_setting_sail_and_its_ring_goes_with_it() {
    let mut sea = Sea::new(&protected("protect", frail), (60, 60));
    // Broadside to broadside at once: nothing.
    let orders = sea.broadside();
    assert_eq!(sinkings(&orders), 0);
    assert!(placed(&orders, BLAST).is_empty());
    sea.wait(3.0);
    let orders = sea.broadside();
    assert_eq!(sinkings(&orders), 1, "{orders:?}");
    // Sailing again, protected again; the ring goes with a player who
    // goes ashore.
    sea.tick(&[(2, "respawn", 1.0)]);
    let ring = *placed(&sea.log, SHIELD).last().unwrap();
    let orders = sea.step(&[Event::Leave(2)], 0, &[]);
    assert!(
        orders.contains(&Order::Remove { sprite: ring }),
        "{orders:?}"
    );
}

#[test]
fn crates_drift_up_and_go_unless_power_ups_are_off() {
    let players = [player(1, "Anna"), player(2, "Bo")];
    // The same chance for each seed, so that a crate's place fails or
    // holds the same way each run.
    for seed in 1..=20 {
        let rules = |text| {
            let text = berths(text, "{ 1 / 8, 1 / 2, 270 }, { 7 / 8, 1 / 2, 90 }");
            rule(text, "seed = nil,", &format!("seed = {seed},"))
        };
        let dir = pirates(&format!("crates-{seed}"), rules);
        let mut sea = Sea::set(&dir, (1920, 1080), &players, &many());
        // Many: the first after 3 s, the next within 3 to 9 s.
        assert!(placed(&sea.wait(2.9), CRATE).is_empty());
        let orders = sea.wait(13.0);
        let placed_crates = placed(&orders, CRATE);
        assert!((2..=5).contains(&placed_crates.len()), "{orders:?}");
        // Each drifts 25 s, far from the ships, which lie still at either
        // side: the farthest of a few places by chance, measured across
        // the edges, as the sea wraps around.
        let ships = [(240, 540), (1680, 540)];
        let across = |a: i32, b: i32, size: i32| {
            let d = (a - b).rem_euclid(size);
            d.min(size - d)
        };
        for o in &orders {
            if let Order::Place {
                image: CRATE,
                x,
                y,
                frame,
                t,
                sprite,
                ..
            } = *o
            {
                assert!((0..4).contains(&frame));
                // The crate's centre, near enough at this scale.
                let (cx, cy) = (x + 5, y + 5);
                let near = ships
                    .iter()
                    .map(|&(sx, sy)| {
                        let (dx, dy) = (across(cx, sx, 1920), across(cy, sy, 1080));
                        f64::from(dx * dx + dy * dy).sqrt()
                    })
                    .fold(f64::MAX, f64::min);
                assert!(
                    near > 300.0,
                    "seed {seed}: {cx},{cy} is {near:.0} from a ship"
                );
                assert!(orders.contains(&Order::Expire {
                    sprite,
                    t: t + 25_000_000
                }));
            }
        }
    }
    // Off: none.
    let rules = |text| berths(text, "{ 1 / 8, 1 / 2, 270 }, { 7 / 8, 1 / 2, 90 }");
    let mut sea = Sea::new(&pirates("no-crates", rules), (1920, 1080));
    assert!(placed(&sea.wait(30.0), CRATE).is_empty());
}

#[test]
fn a_repair_crate_gives_hit_points_back() {
    // Bo fires his starboard guns at Anna, broadside to broadside.
    let rules = |text| {
        crates(
            berths(text, "{ 1 / 3, 1 / 2, 270 }, { 2 / 3, 1 / 2, 90 }"),
            "repair",
            1,
        )
    };
    let players = [player(1, "Anna"), player(2, "Bo")];
    let mut sea = Sea::set(&pirates("repair", rules), (60, 60), &players, &many());
    sea.tick(&[(2, "starboard", 1.0)]);
    sea.wait(0.5);
    let Some(Value::Number(hurt)) = sea.value(1, "hull") else {
        panic!("no hull");
    };
    assert!(hurt <= 0.9, "{hurt}");
    // The crate comes after a second, and Anna takes it at once.
    let orders = sea.wait(1.0);
    let crate_ = placed(&orders, CRATE)[0];
    assert!(orders.contains(&Order::Remove { sprite: crate_ }));
    let healed = (hurt + 0.5).min(1.0);
    assert_eq!(sea.value(1, "hull"), Some(Value::Number(healed)));
}

#[test]
fn speed_makes_a_ship_faster_for_a_while() {
    let rules = |text| crates(sailing(text, "{ 1 / 2, 1 / 2, 270 }"), "speed", 15);
    let mut sea = Sea::set(
        &pirates("speed", rules),
        (60, 60),
        &[player(1, "Anna")],
        &many(),
    );
    let red = sea.sprite(SHIP_RED);
    let before = knots(&sea.log, red);
    sea.tick(&[]);
    assert_eq!(sea.settings(1)["boosts"].shown, Some(false));
    sea.wait(15.1);
    assert!((knots(&sea.log, red) / before - 1.5).abs() < 0.01);
    // Worn beside the bar, shown on the phone.
    let worn = placed(&sea.log, CRATE)[1];
    assert!(sea.log.iter().any(|o| matches!(
        *o,
        Order::Place { sprite, frame: 1, layer: 5, .. } if sprite == worn
    )));
    assert_eq!(sea.text(1, "boosts"), "Speed 10 s");
    assert_eq!(sea.settings(1)["boosts"].shown, Some(true));
    sea.wait(5.0);
    assert_eq!(sea.text(1, "boosts"), "Speed 5 s");
    // Over after 10 s.
    let orders = sea.wait(5.1);
    assert!((knots(&sea.log, red) - before).abs() < 0.01);
    assert!(orders.contains(&Order::Remove { sprite: worn }));
    assert_eq!(sea.settings(1)["boosts"].shown, Some(false));
}

#[test]
fn fire_power_makes_balls_hit_twice_as_hard() {
    let rules = |text| {
        let text = berths(text, "{ 1 / 3, 1 / 2, 270 }, { 2 / 3, 1 / 2, 90 }");
        rule(crates(text, "fire", 15), "guns = 3,", "guns = 1,")
    };
    let players = [player(1, "Anna"), player(2, "Bo")];
    let mut sea = Sea::set(&pirates("fire", rules), (60, 60), &players, &many());
    sea.wait(15.1);
    assert_eq!(sea.text(1, "boosts"), "Fire power 10 s");
    sea.broadside();
    assert_eq!(sea.value(2, "hull"), Some(Value::Number(0.8)));
    // Over after 10 s: one again.
    sea.wait(10.0);
    sea.broadside();
    assert_eq!(sea.value(2, "hull"), Some(Value::Number(0.7)));
}

#[test]
fn an_invulnerable_ship_sinks_what_it_rams() {
    // Anna and Bo sail at each other; Anna takes the crate first.
    let rules = |text| {
        crates(
            sailing(text, "{ 40 / 200, 1 / 2, 0 }, { 160 / 200, 1 / 2, 180 }"),
            "invulnerable",
            1,
        )
    };
    let players = [player(1, "Anna"), player(2, "Bo")];
    let mut sea = Sea::set(
        &pirates("invulnerable", rules),
        (200, 200),
        &players,
        &many(),
    );
    let orders = sea.wait(1.1);
    assert_eq!(placed(&orders, SHIELD).len(), 1);
    assert_eq!(sea.text(1, "boosts"), "Invulnerable 8 s");
    let orders = sea.wait(4.0);
    assert_eq!(sinkings(&orders), 1, "{orders:?}");
    assert!(sea.text(2, "note").starts_with("Sunk by Anna."));
    assert_eq!(sea.layout(1), "wheel");
    sea.wait(0.6);
    assert_eq!(sea.listed()[0], "Anna: 1");
}

#[test]
fn a_sunk_ship_loses_its_power_ups() {
    let rules = |text| frail(crates(text, "fire", 1));
    let players = [player(1, "Anna"), player(2, "Bo")];
    let mut sea = Sea::set(&pirates("lose", rules), (60, 60), &players, &many());
    sea.wait(1.1);
    let worn = placed(&sea.log, CRATE)[1];
    // Bo sinks Anna.
    let mut orders = sea.tick(&[(2, "starboard", 1.0)]);
    orders.extend(sea.wait(0.2));
    assert_eq!(sinkings(&orders), 1, "{orders:?}");
    assert!(orders.contains(&Order::Remove { sprite: worn }));
    // Sailing again, she has none.
    sea.tick(&[(1, "respawn", 1.0)]);
    assert_eq!(sea.settings(1)["boosts"].shown, Some(false));
}

#[test]
fn the_power_ups_are_chosen_in_the_lobby_few_by_default() {
    let manifest = Manifest::read(&pirates("powerups", unchanged)).unwrap();
    let powerups = &manifest.offered_settings()[2];
    assert_eq!(
        (powerups.name.as_str(), powerups.label.as_str()),
        ("powerups", "Power-ups")
    );
    let choices: Vec<&str> = powerups.choices.iter().map(|c| c.label.as_str()).collect();
    assert_eq!(choices, ["Off", "Few", "Many"]);
    assert_eq!(powerups.default, 1);
}

#[test]
fn players_get_colours_by_chance_each_of_its_own() {
    let players: Vec<Player> = (1..=8).map(|n| player(n, &format!("P{n}"))).collect();
    let mut firsts = BTreeSet::new();
    for seed in 1..=12 {
        let sea = Sea::with(&chance("chance", seed, unchanged), (1920, 1080), &players);
        let mut images = hulls(&sea.log);
        firsts.insert(images[0]);
        images.sort();
        assert_eq!(
            images,
            (SHIP_BLUE..SINK).step_by(3).collect::<Vec<u32>>(),
            "{seed}"
        );
    }
    // Not the first free one each time: the first player is not always red.
    assert!(firsts.len() > 2, "{firsts:?}");
}

#[test]
fn without_a_seed_each_game_has_its_own_chance() {
    // Twelve games, all with a red first ship, would be one in 8^11.
    let mut firsts = BTreeSet::new();
    for n in 0..12 {
        let dir = protected(&format!("unseeded-{n}"), unchanged);
        let sea = Sea::with(&dir, (1920, 1080), &[player(1, "Anna")]);
        firsts.insert(hulls(&sea.log)[0]);
    }
    assert!(firsts.len() > 1, "{firsts:?}");
}

#[test]
fn a_ship_keeps_its_colour_when_it_sails_again() {
    for seed in 1..=4 {
        let mut sea = Sea::new(&chance("keep", seed, frail), (60, 60));
        let bo = hulls(&sea.log)[1];
        let orders = sea.broadside();
        assert_eq!(placed(&orders, SINK).len(), 1, "{orders:?}");
        let orders = sea.tick(&[(2, "respawn", 1.0)]);
        assert_eq!(hulls(&orders), [bo], "{seed}");
    }
}

#[test]
fn a_sunk_ship_sails_again_when_its_player_wants() {
    let mut sea = Sea::new(&pirates("again", frail), (60, 60));
    let blue = sea.sprite(SHIP_BLUE);
    let orders = sea.broadside();
    assert_eq!(placed(&orders, SINK).len(), 1, "{orders:?}");
    assert!(orders.contains(&Order::Remove { sprite: blue }));
    // Bo is asked; Anna has a kill.
    assert_eq!(sea.layout(2), "sunk");
    assert_eq!(sea.text(2, "note"), "Sunk by Anna. Sail again? 10 s left.");
    assert_eq!(sea.enabled(2, "respawn"), Some(true));
    sea.wait(0.5);
    assert_eq!(sea.listed(), ["Anna: 1", "Bo: 0 (sunk)"]);
    sea.wait(3.0);
    assert_eq!(sea.text(2, "note"), "Sunk by Anna. Sail again? 7 s left.");
    // Guns and rudder of the sunk ship do nothing.
    assert!(placed(&sea.tick(&[(2, "port", 1.0), (2, "rudder", 1.0)]), BALL).is_empty());
    // Sail again: a new ship, whole, steering.
    let back = sea.tick(&[(2, "respawn", 1.0)]);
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
    assert_eq!(sea.layout(2), "wheel");
    assert_eq!(sea.value(2, "hull"), Some(Value::Number(1.0)));
    sea.wait(0.5);
    assert_eq!(sea.listed(), ["Anna: 1", "Bo: 0"]);
    assert!(sea.leaving.is_empty());
}

#[test]
fn a_sunk_ship_goes_ashore_when_its_player_wants_or_waits_too_long() {
    let mut sea = Sea::new(&pirates("ashore", frail), (60, 60));
    sea.broadside();
    sea.tick(&[(2, "ashore", 1.0)]);
    assert_eq!(sea.leaving, [2]);
    // Gone with the player's leave.
    sea.step(&[Event::Leave(2)], 0, &[]);
    sea.wait(0.5);
    assert_eq!(sea.listed(), ["Anna: 1"]);

    let mut sea = Sea::new(&pirates("late", frail), (60, 60));
    sea.broadside();
    sea.wait(9.5);
    assert!(sea.leaving.is_empty());
    sea.wait(0.5);
    assert_eq!(sea.leaving, [2]);
    // Asked once only.
    sea.wait(1.0);
    assert_eq!(sea.leaving, [2]);
}

#[test]
fn balls_fired_before_a_ship_sets_sail_pass_it() {
    let mut sea = Sea::new(&pirates("pass", frail), (60, 60));
    let mut orders = sea.step(&[], 1, &[(1, "starboard", 1.0)]);
    orders.extend(sea.wait_with(0.1, 1));
    assert_eq!(placed(&orders, SINK).len(), 1);
    // Cy takes Bo's seat and berth while the rest of the broadside flies.
    sea.step(&[Event::Leave(2), Event::Join(player(3, "Cy"))], 0, &[]);
    let orders = sea.wait(2.0);
    assert!(placed(&orders, SINK).is_empty(), "{orders:?}");
    assert!(placed(&orders, BLAST).is_empty(), "{orders:?}");
    // Fired after, they hit.
    sea.wait(1.0);
    assert_eq!(placed(&sea.broadside(), SINK).len(), 1);
}

#[test]
fn a_sunk_ship_makes_room_for_someone_waiting() {
    let mut sea = Sea::new(&pirates("room", frail), (60, 60));
    let mut orders = sea.step(&[], 1, &[(1, "starboard", 1.0)]);
    orders.extend(sea.wait_with(0.2, 1));
    assert_eq!(placed(&orders, SINK).len(), 1);
    // Ashore at once, not asked.
    assert_eq!(sea.leaving, [2]);
    assert_eq!(sea.layout(2), "wheel");
}

#[test]
fn someone_waiting_takes_the_chance_to_sail_again() {
    let mut sea = Sea::new(&pirates("chance", frail), (60, 60));
    sea.broadside();
    sea.wait(1.0);
    // Someone comes to wait for a seat while Bo thinks it over.
    sea.wait_with(1.0, 1);
    assert_eq!(sea.enabled(2, "respawn"), Some(false));
    assert_eq!(
        sea.text(2, "note"),
        "Sunk by Anna. Someone waits for your seat: ashore in 8 s."
    );
    assert!(placed(&sea.step(&[], 1, &[(2, "respawn", 1.0)]), SHIP_BLUE).is_empty());
    sea.wait_with(8.0, 1);
    assert_eq!(sea.leaving, [2]);
}

#[test]
fn players_come_and_go_with_ships_of_their_own() {
    let dir = pirates("come", unchanged);
    let mut sea = Sea::with(&dir, (1920, 1080), &[player(1, "Anna")]);
    let red = sea.sprite(SHIP_RED);
    sea.wait(0.5);
    assert_eq!(sea.listed(), ["Anna: 0"]);
    // Bo comes: blue; Cy: green.
    sea.step(
        &[Event::Join(player(2, "Bo")), Event::Join(player(7, "Cy"))],
        0,
        &[],
    );
    assert_eq!(placed(&sea.log, SHIP_BLUE).len(), 1);
    assert_eq!(placed(&sea.log, SHIP_GREEN).len(), 1);
    assert_eq!(sea.layout(7), "wheel");
    sea.wait(0.5);
    assert_eq!(sea.listed(), ["Anna: 0", "Bo: 0", "Cy: 0"]);
    let ships = sea.ships();
    assert_eq!(ships[2].image, "ship_green_2");
    assert_eq!(ships[2].colour, "#28be3c");
    // Anna goes, and her ship with her; her colour is free for the next.
    let orders = sea.step(&[Event::Leave(1)], 0, &[]);
    assert!(orders.contains(&Order::Remove { sprite: red }));
    sea.step(&[Event::Join(player(9, "Di"))], 0, &[]);
    assert_eq!(placed(&sea.log, SHIP_RED).len(), 2);
    sea.wait(0.5);
    assert_eq!(sea.listed(), ["Bo: 0", "Cy: 0", "Di: 0"]);
    // Someone who is not there leaves: nothing happens.
    sea.step(&[Event::Leave(42)], 0, &[]);
}

#[test]
fn eight_ships_each_in_a_colour_of_its_own() {
    let players: Vec<Player> = (1..=8).map(|n| player(n, &format!("P{n}"))).collect();
    let sea = Sea::with(&pirates("eight", unchanged), (1920, 1080), &players);
    let mut images: Vec<u32> = sea
        .log
        .iter()
        .filter_map(|o| match *o {
            Order::Place { image, .. } if (SHIP_BLUE..SINK).contains(&image) => Some(image),
            _ => None,
        })
        .collect();
    images.sort();
    assert_eq!(images, (SHIP_BLUE..SINK).step_by(3).collect::<Vec<u32>>());
}

#[test]
fn the_list_has_the_most_kills_first_and_kills_count_for_a_life() {
    let mut sea = Sea::new(&pirates("kills", frail), (60, 60));
    sea.broadside();
    sea.tick(&[(2, "respawn", 1.0)]);
    sea.wait(3.0);
    sea.broadside();
    sea.wait(0.5);
    assert_eq!(sea.listed(), ["Anna: 2", "Bo: 0 (sunk)"]);
    // Bo's ship heads north in the list, sunk; Anna's as she sails.
    let ships = sea.ships();
    assert_eq!(ships[1].frame, 24);
    assert_eq!(ships[0].image, "ship_red_2");
    assert_eq!(ships[0].colour, "#dc2828");
}

/// The last move of `sprite` in `orders`: x, y, vx, vy.
fn last_move(orders: &[Order], sprite: u32) -> (i32, i32, f32, f32) {
    orders
        .iter()
        .rev()
        .find_map(|o| match *o {
            Order::Move {
                sprite: s,
                x,
                y,
                vx,
                vy,
                ..
            } if s == sprite => Some((x, y, vx, vy)),
            _ => None,
        })
        .unwrap()
}

#[test]
fn at_scale_2_everything_on_the_display_is_twice_as_large_and_fast() {
    // Medium: the second choice.
    let mut sea = Sea::set(
        &pirates("scale", unchanged),
        (1920, 1080),
        &[player(1, "Anna"), player(2, "Bo")],
        &Chosen::from([("scale".into(), 1), ("powerups".into(), 0)]),
    );
    // The pictures drawn at scale 2, the next id each; the wind's arrow
    // twice as far from the corner.
    assert!(placed(&sea.log, SHIP_RED).is_empty());
    let red = sea.sprite(SHIP_RED + 1);
    sea.sprite(SHIP_BLUE + 1);
    assert_eq!(placed(&sea.log, BAR + 1).len(), 2);
    assert!(sea.log.iter().any(|o| matches!(
        *o,
        Order::Place { image, x: 8, y: 8, .. } if image == WIND + 1
    )));
    // A ship 48 pixels square at the same berth, at 80 pixels a second
    // with the wind across.
    let (x, y, vx, vy) = last_move(&sea.log, red);
    assert_eq!((x, y), (240 - 24, 270 - 24));
    assert!(vx.abs() < 0.01 && (vy + 80.0).abs() < 0.01, "{vx} {vy}");
    // The phones show the ships at scale 2, as always.
    assert!(matches!(
        sea.value(1, "boat"),
        Some(Value::Image(item)) if item.image == "ship_red_2"
    ));
    // Heading north at 80, firing to starboard: balls of 8 pixels east at
    // 280 pixels a second, for 440 pixels; they splash at scale 2.
    let orders = sea.tick(&[(1, "starboard", 1.0)]);
    assert!(placed(&orders, BALL).is_empty());
    let balls = placed(&orders, BALL + 1);
    assert_eq!(balls.len(), 3);
    let speeds: Vec<f32> = orders
        .iter()
        .filter_map(|o| match *o {
            Order::Place { image, vx, .. } if image == BALL + 1 => Some(vx),
            _ => None,
        })
        .collect();
    assert!(
        speeds.iter().all(|vx| (vx - 280.0).abs() < 0.01),
        "{speeds:?}"
    );
    let life = orders
        .iter()
        .find_map(|o| match *o {
            Order::Expire { sprite, t } if sprite == balls[0] => Some(t),
            _ => None,
        })
        .unwrap()
        - (START + sea.n * TICK);
    assert!((1_571_000..1_572_000).contains(&life), "{life}");
    let orders = sea.wait(1.7);
    assert_eq!(placed(&orders, SPLASH + 1).len(), 3);
    assert!(placed(&orders, SPLASH).is_empty());
}

#[test]
fn at_scale_4_everything_on_the_display_is_four_times_as_large_and_fast() {
    // Large: the third choice.
    let mut sea = Sea::set(
        &pirates("scale-4", unchanged),
        (1920, 1080),
        &[player(1, "Anna"), player(2, "Bo")],
        &Chosen::from([("scale".into(), 2), ("powerups".into(), 0)]),
    );
    // The pictures drawn at scale 4, two ids on; the wind's arrow four
    // times as far from the corner.
    assert!(placed(&sea.log, SHIP_RED).is_empty() && placed(&sea.log, SHIP_RED + 1).is_empty());
    let red = sea.sprite(SHIP_RED + 2);
    sea.sprite(SHIP_BLUE + 2);
    assert_eq!(placed(&sea.log, BAR + 2).len(), 2);
    assert!(sea.log.iter().any(|o| matches!(
        *o,
        Order::Place { image, x: 16, y: 16, .. } if image == WIND + 2
    )));
    // A ship 96 pixels square at the same berth, at 160 pixels a second
    // with the wind across.
    let (x, y, vx, vy) = last_move(&sea.log, red);
    assert_eq!((x, y), (240 - 48, 270 - 48));
    assert!(vx.abs() < 0.01 && (vy + 160.0).abs() < 0.01, "{vx} {vy}");
    // The phones show the ships at scale 2, as always.
    assert!(matches!(
        sea.value(1, "boat"),
        Some(Value::Image(item)) if item.image == "ship_red_2"
    ));
    // Balls at 560 pixels a second, drawn at scale 4.
    let orders = sea.tick(&[(1, "starboard", 1.0)]);
    let speeds: Vec<f32> = orders
        .iter()
        .filter_map(|o| match *o {
            Order::Place { image, vx, .. } if image == BALL + 2 => Some(vx),
            _ => None,
        })
        .collect();
    assert_eq!(speeds.len(), 3);
    assert!(
        speeds.iter().all(|vx| (vx - 560.0).abs() < 0.01),
        "{speeds:?}"
    );
}

#[test]
fn the_size_is_chosen_in_the_lobby_medium_by_default() {
    let manifest = Manifest::read(&pirates("offered", unchanged)).unwrap();
    let offered = manifest.offered_settings();
    assert_eq!(offered.len(), 3);
    assert_eq!(offered[0].name, "scale");
    assert_eq!(offered[0].label, "Size");
    let choices: Vec<(&str, &str)> = offered[0]
        .choices
        .iter()
        .map(|c| (c.value.as_str(), c.label.as_str()))
        .collect();
    assert_eq!(choices, [("1", "Small"), ("2", "Medium"), ("4", "Large")]);
    assert_eq!(offered[0].default, 1);
    // Not chosen: medium, the pictures at scale 2.
    let sea = Sea::set(
        &pirates("medium", unchanged),
        (1920, 1080),
        &[player(1, "Anna")],
        &Chosen::new(),
    );
    assert_eq!(placed(&sea.log, SHIP_RED + 1).len(), 1);
    assert!(placed(&sea.log, SHIP_RED).is_empty());
}

#[test]
fn a_tick_takes_little_time() {
    // Four ships on the largest sea, sailing, turning and firing for 20
    // seconds.
    let dir = pirates("time", unchanged);
    let players: Vec<Player> = ["Anna", "Bo", "Cem", "Dana"]
        .iter()
        .zip(1..)
        .map(|(name, number)| player(number, name))
        .collect();
    let mut sea = Sea::set(&dir, (1920, 1080), &players, &many());
    for second in 0..20u32 {
        let turn = if second % 2 == 0 { 1.0 } else { -1.0 };
        let input: Vec<(u32, &str, f32)> = (1..=4)
            .flat_map(|p| [(p, "rudder", turn), (p, "starboard", 1.0), (p, "port", 1.0)])
            .collect();
        sea.tick(&input);
        sea.wait(1.0);
    }
    let middle = median(&sea.took);
    assert!(middle < TICK_TIME, "the middle tick took {middle:?}");
}
