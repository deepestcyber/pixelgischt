//! Measurement (plan 0003, part 9): what a frame costs a sailor drawing many
//! moving sprites. Ignored in normal runs; run it in a release build:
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
        pois: Vec::new(),
        peak: 1,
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
