//! Measurements (plan 0003, part 9; plan 0006, part 6): what a frame costs a
//! sailor drawing many moving sprites, and lighting a map with lanterns.
//! Ignored in normal runs; run them in a release build:
//!
//! `cargo test --release -p sailor --test load -- --ignored --nocapture`

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use pixelgischt::protocol::Order;
use pixelgischt::{Color, Image};
use rand::rngs::Xoshiro256PlusPlus;
use rand::{RngExt, SeedableRng};
use sailor::battery::{Battery, Painter};
use sailor::captain::Orders;
use sailor::fleet::Fleet;

const DISPLAY: (u32, u32) = (1920, 1080);
/// A frame at 60 a second, in microseconds.
const FRAME: u64 = 16_667;

/// A round image `size` pixels across.
fn ball(size: u32) -> Image {
    let r = size as f32 / 2.0;
    let pixels = (0..size * size)
        .map(|i| {
            let (x, y) = ((i % size) as f32 + 0.5 - r, (i / size) as f32 + 0.5 - r);
            (x * x + y * y <= r * r).then_some(Color::from_rgb(200, 200, 200))
        })
        .collect();
    Image::new(size, size, pixels).unwrap()
}

/// What frames cost, in milliseconds.
struct Cost {
    mean: f64,
    max: f64,
    /// Of the mean: stepping the orders, which places the sprites.
    step: f64,
    /// Of the mean: publishing, which renders and filters the wake.
    publish: f64,
}

/// What a frame costs for `count` sprites of `size` moving at random.
fn frames(count: u32, size: u32) -> Cost {
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(count.into());
    let painter = Painter {
        display: DISPLAY,
        rng: Xoshiro256PlusPlus::seed_from_u64(1),
    };
    let mut battery = Battery::new(Vec::new(), painter, Color::BLACK);
    let fleet = Fleet::new(Vec::new());
    let mut orders = Orders::default();
    orders
        .carry_out(Order::image(1, &[ball(size)]).unwrap(), &mut battery)
        .unwrap();
    for sprite in 1..=count {
        let place = Order::Place {
            sprite,
            image: 1,
            frame: 0,
            layer: 0,
            x: rng.random_range(0..DISPLAY.0 as i32),
            y: rng.random_range(0..DISPLAY.1 as i32),
            vx: rng.random_range(-150.0..150.0),
            vy: rng.random_range(-150.0..150.0),
            t: 0,
            dark: false,
        };
        orders.carry_out(place, &mut battery).unwrap();
    }
    orders.step(0, &mut battery);
    battery.publish(&fleet);
    let (mut step, mut publish, mut worst) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let n = 60;
    for frame in 1..=n {
        let started = Instant::now();
        orders.step(frame * FRAME, &mut battery);
        let stepped = Instant::now();
        battery.publish(&fleet);
        step += stepped - started;
        publish += stepped.elapsed();
        worst = worst.max(started.elapsed());
    }
    let ms = |d: Duration| d.as_secs_f64() * 1e3 / n as f64;
    Cost {
        mean: ms(step + publish),
        max: worst.as_secs_f64() * 1e3,
        step: ms(step),
        publish: ms(publish),
    }
}

#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn frame_cost_by_number_of_moving_sprites() {
    println!("| Sprites | Size | Mean ms/frame | Max | Step | Publish |");
    println!("| --- | --- | --- | --- | --- | --- |");
    for (count, size) in [
        (10, 4),
        (100, 4),
        (1_000, 4),
        (3_000, 4),
        (100, 24),
        (1_000, 24),
    ] {
        let c = frames(count, size);
        println!(
            "| {count} | {size}x{size} | {:.3} | {:.3} | {:.3} | {:.3} |",
            c.mean, c.max, c.step, c.publish
        );
    }
}

/// What frames of light cost: the light rendered anew every frame for a
/// moving lantern of `spread` and `strength` on a map of 8-pixel tiles over
/// the display, with `torches` more lanterns standing about and `whole`
/// sprites drawn whole. Also the lines the light sends a round.
fn lit_frames(spread: f32, strength: f32, torches: u32, whole: u32) -> (Cost, usize) {
    let mut rng = Xoshiro256PlusPlus::seed_from_u64(7);
    let painter = Painter {
        display: DISPLAY,
        rng: Xoshiro256PlusPlus::seed_from_u64(1),
    };
    let mut battery = Battery::new(Vec::new(), painter, Color::BLACK);
    let fleet = Fleet::new(Vec::new());
    let mut orders = Orders::default();
    let mut run = |order: Order, battery: &mut Battery| orders.carry_out(order, battery).unwrap();
    let floor = Image::new(8, 8, vec![Some(Color::from_rgb(70, 55, 40)); 64]).unwrap();
    let wall = Image::new(8, 8, vec![Some(Color::from_rgb(150, 150, 165)); 64]).unwrap();
    run(Order::image(1, &[floor, wall]).unwrap(), &mut battery);
    run(Order::image(2, &[ball(5)]).unwrap(), &mut battery);
    run(Order::image(3, &[ball(12)]).unwrap(), &mut battery);
    let (columns, rows) = (DISPLAY.0 / 8, DISPLAY.1 / 8);
    let cells = (0..columns * rows).map(|i| (i % 2) as u16).collect();
    run(
        Order::Map {
            image: 1,
            columns,
            rows,
            cells,
        },
        &mut battery,
    );
    let place = |sprite, image, x, y, vx, dark| Order::Place {
        sprite,
        image,
        frame: 0,
        layer: 0,
        x,
        y,
        vx,
        vy: 0.0,
        t: 0,
        dark,
    };
    // The player walks right across the middle, its light following.
    run(place(1, 2, 200, 540, 30.0, true), &mut battery);
    let lantern = |lantern, x, y, strength, follow| Order::Lantern {
        lantern,
        x,
        y,
        vx: 0.0,
        vy: 0.0,
        t: 0,
        spread,
        strength,
        follow,
    };
    run(lantern(1, 2, 2, strength, Some(1)), &mut battery);
    for torch in 0..torches {
        let (x, y) = (
            rng.random_range(0..DISPLAY.0 as i32),
            rng.random_range(0..DISPLAY.1 as i32),
        );
        run(lantern(2 + torch, x, y, strength, None), &mut battery);
    }
    for sprite in 0..whole {
        let (x, y) = (
            rng.random_range(0..DISPLAY.0 as i32),
            rng.random_range(0..DISPLAY.1 as i32),
        );
        run(place(100 + sprite, 3, x, y, 0.0, false), &mut battery);
    }
    orders.step(0, &mut battery);
    battery.publish(&fleet);
    let (mut step, mut publish, mut worst) = (Duration::ZERO, Duration::ZERO, Duration::ZERO);
    let n = 120;
    for frame in 1..=n {
        let started = Instant::now();
        orders.step(frame * FRAME, &mut battery);
        let stepped = Instant::now();
        battery.publish(&fleet);
        step += stepped - started;
        publish += stepped.elapsed();
        worst = worst.max(started.elapsed());
    }
    let lines = battery
        .lit()
        .bytes()
        .iter()
        .filter(|&&b| b == b'\n')
        .count();
    let ms = |d: Duration| d.as_secs_f64() * 1e3 / n as f64;
    let cost = Cost {
        mean: ms(step + publish),
        max: worst.as_secs_f64() * 1e3,
        step: ms(step),
        publish: ms(publish),
    };
    (cost, lines)
}

#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn frame_cost_of_the_light() {
    println!(
        "| Spread | Strength | Torches | Whole sprites | Mean ms/frame | Max | Step | Publish | Lines a round |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- | --- |");
    for (spread, strength, torches, whole) in [
        (20.0, 3.0, 0, 0),
        (40.0, 3.0, 0, 0),
        (80.0, 3.0, 0, 0),
        (20.0, 8.0, 0, 0),
        (20.0, 3.0, 5, 0),
        (20.0, 3.0, 20, 0),
        (20.0, 3.0, 5, 5),
        (20.0, 3.0, 5, 100),
        (40.0, 3.0, 20, 100),
    ] {
        let (c, lines) = lit_frames(spread, strength, torches, whole);
        println!(
            "| {spread} | {strength} | {torches} | {whole} | {:.3} | {:.3} | {:.3} | {:.3} | {lines} |",
            c.mean, c.max, c.step, c.publish
        );
    }
}
