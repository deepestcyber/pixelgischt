//! The world of ADR 26 end to end: a map of tiles and a dark sprite, sent by
//! a sailor where a lantern lights them, onto drydock.

mod common;

use common::{Captain, Display, Sailor};
use pixelgischt::protocol::Order;
use pixelgischt::{Color, Image};

const SIZE: (u32, u32) = (64, 48);
const RED: u32 = 0xff0000;
const BLUE: u32 = 0x0000ff;

fn solid(id: u32, width: u32, height: u32, rgb: u32) -> Order {
    let pixels = vec![Some(Color::from_u32(rgb)); (width * height) as usize];
    let image = Image::new(width, height, pixels).expect("pixels for the size");
    Order::image(id, &[image]).expect("one frame")
}

#[test]
fn a_lantern_lights_the_map_and_a_dark_sprite() {
    let display = Display::new(SIZE);
    let captain = Captain::idle(&display, SIZE);
    let sailor = Sailor::new(captain.addr, 1);
    captain.wait_for_sailors(1);
    let at = |display: &Display, x, y| display.canvas.get(x, y).map(|p| p.to_u32());

    // Red tiles of 4×4 over the whole display, a lantern at 16,24.
    let lantern = |x| Order::Lantern {
        lantern: 1,
        x,
        y: 24,
        vx: 0.0,
        vy: 0.0,
        t: 0,
        spread: 4.0,
        strength: 4.0,
        follow: None,
    };
    captain.crew.order(
        1,
        vec![
            solid(1, 4, 4, RED),
            Order::Map {
                image: 1,
                columns: 16,
                rows: 12,
                cells: vec![0; 16 * 12],
            },
            lantern(16),
        ],
        &[],
    );
    display.wait_until("the lit map", |d| at(d, 16, 24) == Some(RED));
    // Beyond the light's reach nothing is sent.
    assert!(at(&display, 60, 4).is_none_or(|p| p != RED));

    // A dark sprite with the lantern following it, at the far right.
    captain.crew.order(
        2,
        vec![
            solid(2, 2, 2, BLUE),
            Order::Place {
                sprite: 5,
                image: 2,
                frame: 0,
                layer: 0,
                x: 50,
                y: 10,
                vx: 0.0,
                vy: 0.0,
                t: 0,
                dark: true,
            },
            // The same lantern, now following sprite 5, at its top left.
            Order::Lantern {
                lantern: 1,
                x: 0,
                y: 0,
                vx: 0.0,
                vy: 0.0,
                t: 0,
                spread: 4.0,
                strength: 4.0,
                follow: Some(5),
            },
        ],
        &[],
    );
    display.wait_until("the dark sprite", |d| at(d, 50, 10) == Some(BLUE));
    display.wait_until("its surroundings", |d| at(d, 53, 10) == Some(RED));

    captain.stop();
    sailor.finish().unwrap();
    assert_eq!(display.closed().counts.invalid, 0, "invalid lines");
}

#[test]
fn a_whole_sprite_leaves_the_map_behind() {
    let display = Display::new(SIZE);
    let captain = Captain::idle(&display, SIZE);
    let sailor = Sailor::new(captain.addr, 1);
    captain.wait_for_sailors(1);
    let at = |display: &Display, x, y| display.canvas.get(x, y).map(|p| p.to_u32());

    // A map of red tiles without a lantern: nothing lights it.
    let map = Order::Map {
        image: 1,
        columns: 16,
        rows: 12,
        cells: vec![0; 16 * 12],
    };
    let place = Order::Place {
        sprite: 5,
        image: 2,
        frame: 0,
        layer: 0,
        x: 10,
        y: 10,
        vx: 0.0,
        vy: 0.0,
        t: 0,
        dark: false,
    };
    captain.crew.order(
        1,
        vec![solid(1, 4, 4, RED), solid(2, 3, 3, BLUE), map, place],
        &[],
    );
    display.wait_until("the whole sprite", |d| at(d, 12, 12) == Some(BLUE));
    // Its wake is the map beneath, not black.
    captain
        .crew
        .order(2, vec![Order::Remove { sprite: 5 }], &[]);
    display.wait_until("the map in its wake", |d| {
        (10..13).all(|x| (10..13).all(|y| at(d, x, y) == Some(RED)))
    });

    captain.stop();
    sailor.finish().unwrap();
    assert_eq!(display.closed().counts.invalid, 0, "invalid lines");
}
