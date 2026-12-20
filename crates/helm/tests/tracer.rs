//! The tracer (`games/tracer`) as the figurehead, played through the
//! helm's game: the join code it gets from the captain (ADR 45), wandering
//! with the display's name under it.

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use helm::game::{Budget, Game, Start};
use pixelgischt::game::JoinCode;
use pixelgischt::protocol::Order;

// Image ids: the manifest's images by name, sorted, then the join code.
const LETTERS: u32 = 1;
const PATTERN: u32 = 2;
const JOIN: u32 = 3;

const START: u64 = 1_000_000;
/// Microseconds a tick, at 30 a second.
const TICK: u64 = 33_333;

fn tracer() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games/tracer")
}

/// The plain join code of `side` × `side` for display `display`, all dark.
fn code(display: &str, side: u32) -> JoinCode {
    JoinCode {
        display: display.into(),
        url: format!("https://harbour.example/d/{display}"),
        plain: true,
        width: side,
        height: side,
        rgba: [0, 0, 0, 255].repeat((side * side) as usize),
    }
}

/// The tracer on a display of `size`, with `join`; its first orders.
fn load(size: (u32, u32), join: Option<&JoinCode>) -> (Game, Vec<Order>) {
    let (game, name, orders) = Game::load(
        &tracer(),
        &Start {
            size,
            t: START,
            players: &[],
            settings: &Default::default(),
            crew: Default::default(),
            join,
        },
        Budget {
            start: Duration::from_secs(20),
            tick: Duration::from_secs(5),
            ..Budget::default()
        },
    )
    .unwrap();
    assert_eq!(name, "Tracer");
    (game, orders)
}

/// A sprite placed: its image, frame, layer, place and velocity.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    sprite: u32,
    image: u32,
    frame: u32,
    layer: u16,
    at: (i32, i32),
    v: (f32, f32),
}

fn placed(orders: &[Order]) -> Vec<Placed> {
    orders
        .iter()
        .filter_map(|o| match *o {
            Order::Place {
                sprite,
                image,
                frame,
                layer,
                x,
                y,
                vx,
                vy,
                ..
            } => Some(Placed {
                sprite,
                image,
                frame,
                layer,
                at: (x, y),
                v: (vx, vy),
            }),
            _ => None,
        })
        .collect()
}

#[test]
fn without_a_join_code_only_the_pattern_crosses() {
    let (_, orders) = load((640, 360), None);
    let shown = placed(&orders);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].image, PATTERN);
    assert!(
        !orders
            .iter()
            .any(|o| matches!(o, Order::Image { id: JOIN, .. }))
    );
}

#[test]
fn the_code_wanders_above_the_pattern_with_the_displays_name_under_it() {
    let join = code("hall", 120);
    let (_, orders) = load((640, 360), Some(&join));
    assert!(orders.iter().any(|o| matches!(
        o,
        Order::Image {
            id: JOIN,
            width: 120,
            height: 120,
            ..
        }
    )));
    let shown = placed(&orders);
    assert_eq!(shown[0].image, PATTERN);
    // The group: 120 wide, the code and 2 + 9 pixels of name, 131 high; a
    // quarter of the room from the top left.
    let (x, y) = ((640 - 120) / 4, (360 - 131) / 4);
    assert_eq!(
        shown[1],
        Placed {
            sprite: shown[1].sprite,
            image: JOIN,
            frame: 0,
            layer: 1,
            at: (x, y),
            v: (8.0, 6.0),
        }
    );
    // "hall", 4 letters of 6, in the middle under it.
    let letters: Vec<(u32, (i32, i32))> = shown[2..].iter().map(|p| (p.frame, p.at)).collect();
    let left = x + (120 - 24) / 2;
    let top = y + 122;
    assert_eq!(
        letters,
        [
            (7, (left, top)),
            (0, (left + 6, top)),
            (11, (left + 12, top)),
            (11, (left + 18, top)),
        ]
    );
    for letter in &shown[2..] {
        assert_eq!(
            (letter.image, letter.layer, letter.v),
            (LETTERS, 1, (8.0, 6.0))
        );
    }
}

#[test]
fn the_code_and_its_name_bounce_off_the_edges_together() {
    let join = code("a-1", 64);
    let size = (200, 160);
    let (mut game, orders) = load(size, Some(&join));
    let shown = placed(&orders);
    let group: Vec<u32> = shown[1..].iter().map(|p| p.sprite).collect();
    assert_eq!(group.len(), 4);
    // Each sprite's offset from the code.
    let offset: BTreeMap<u32, (i32, i32)> = shown[1..]
        .iter()
        .map(|p| (p.sprite, (p.at.0 - shown[1].at.0, p.at.1 - shown[1].at.1)))
        .collect();
    // 64 × 75 on 200 × 160: the right edge at x 136, the bottom at y 85.
    let (right, bottom) = (200 - 64, 160 - 75);
    let mut turns = Vec::new();
    for n in 1..=30 * 30 {
        let orders = game.tick(START + n * TICK, &[], &[]).unwrap();
        let moves: BTreeMap<u32, (i32, i32, f32, f32)> = orders
            .iter()
            .filter_map(|o| match *o {
                Order::Move {
                    sprite,
                    x,
                    y,
                    vx,
                    vy,
                    ..
                } if group.contains(&sprite) => Some((sprite, (x, y, vx, vy))),
                _ => None,
            })
            .collect();
        if moves.is_empty() {
            continue;
        }
        // All of the group at once, at their offsets, at one velocity.
        assert_eq!(moves.len(), group.len(), "tick {n}: {moves:?}");
        let (x, y, vx, vy) = moves[&group[0]];
        for (sprite, &(mx, my, mvx, mvy)) in &moves {
            let (dx, dy) = offset[sprite];
            assert_eq!((mx, my, mvx, mvy), (x + dx, y + dy, vx, vy), "tick {n}");
        }
        assert!(
            (0..=right).contains(&x) && (0..=bottom).contains(&y),
            "({x}, {y})"
        );
        turns.push((x, y, vx, vy));
    }
    // Off the bottom first, then the right, then the top, in 30 seconds.
    assert!(turns.len() >= 3, "{turns:?}");
    assert_eq!((turns[0].1, turns[0].3), (bottom, -6.0), "{turns:?}");
    assert_eq!((turns[1].0, turns[1].2), (right, -8.0), "{turns:?}");
    assert_eq!((turns[2].1, turns[2].3), (0, 6.0), "{turns:?}");
}

#[test]
fn a_generators_image_comes_without_the_name() {
    // The generator's image says what it says itself.
    let join = JoinCode {
        plain: false,
        ..code("hall", 120)
    };
    let (_, orders) = load((640, 360), Some(&join));
    let shown = placed(&orders);
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[1].image, JOIN);
    assert_eq!(shown[1].at, ((640 - 120) / 4, (360 - 120) / 4));
}

#[test]
fn a_code_larger_than_the_display_is_left_out() {
    let join = code("hall", 64);
    let (_, orders) = load((60, 100), Some(&join));
    let shown = placed(&orders);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].image, PATTERN);
}

#[test]
fn without_room_for_the_name_the_code_comes_alone() {
    // 64 high fits in 70, with the name under it, 75, not.
    let join = code("hall", 64);
    let (_, orders) = load((130, 70), Some(&join));
    let shown = placed(&orders);
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[1].image, JOIN);
    assert_eq!(shown[1].at, ((130 - 64) / 4, (70 - 64) / 4));
    // A name wider than the display: the same.
    let join = code(&"x".repeat(32), 64);
    let (_, orders) = load((150, 200), Some(&join));
    let shown = placed(&orders);
    assert_eq!(shown.len(), 2);
    assert_eq!(shown[1].image, JOIN);
}
