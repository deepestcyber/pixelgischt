//! Measurements (plan 0003, part 9). Ignored in normal runs; run them in a
//! release build, one at a time:
//!
//! `cargo test --release -p captain --test measure -- --ignored --nocapture --test-threads=1`

// This whole file is test code, but `allow-unwrap-in-tests` only covers
// `#[test]` functions, not the helpers shared between them.
#![allow(clippy::unwrap_used)]

mod common;

use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::thread;
use std::time::{Duration, Instant};

use captain::bridge::{Call, Pace};
use captain::crew::{Batch, Crew, Papers};
use common::{Captain, Display, Sailor, game};
use helm::game::{Budget, Game, Start};
use pixelgischt::Color;
use pixelgischt::game::Input;
use pixelgischt::protocol::write_frame;

/// A copy of the game `name` with `edit` applied to its file `file`.
fn copy(name: &str, file: &str, edit: impl Fn(String) -> String) -> PathBuf {
    let from = game(name);
    let to = std::env::temp_dir().join(format!("measure-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&to);
    fs::create_dir_all(&to).unwrap();
    for entry in fs::read_dir(&from).unwrap() {
        let entry = entry.unwrap();
        fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
    }
    let path = to.join(file);
    let text = fs::read_to_string(&path).unwrap_or_default();
    fs::write(&path, edit(text)).unwrap();
    to
}

fn percentiles(mut samples: Vec<f64>) -> String {
    samples.sort_by(f64::total_cmp);
    let at = |p: f64| samples[((samples.len() - 1) as f64 * p).round() as usize];
    format!(
        "min {:.1}, median {:.1}, 90 % {:.1}, max {:.1} ms ({} samples)",
        at(0.0),
        at(0.5),
        at(0.9),
        at(1.0),
        samples.len()
    )
}

/// From a player's input to the display: the input waits for the next tick,
/// the game places or removes a sprite, the captain sends the batch, the
/// sailor renders it and its connection sends the pixels. With the display
/// connection idle before, and with it busy drawing other sprites.
#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn latency_from_input_to_display() {
    const SIZE: (u32, u32) = (320, 200);
    for busy in [0, 100] {
        let dir = copy("tracer", "main.luau", |_| {
            format!(
                r#"
                local shown
                return {{
                    start = function()
                        for i = 1, {busy} do
                            pg.sprite{{image = "pattern", x = 40 + i * 2, y = 60 + i}}
                        end
                    end,
                    tick = function(input)
                        for _, e in input do
                            if e.control == "show" then
                                shown = pg.sprite{{image = "pattern", x = 10, y = 10}}
                            elseif shown then
                                shown:remove()
                                shown = nil
                            end
                        end
                    end,
                }}
                "#
            )
        });
        for rate in [30, 100] {
            let display = Display::new(SIZE);
            let captain = Captain::with_pace(dir.clone(), &display, SIZE, Pace::at(rate));
            let sailor = Sailor::new(captain.addr, 1);
            captain.wait_for_sailors(1);
            // The pattern's red quarter, then black once it is gone.
            let red = Color::from_rgb(255, 0, 0).to_u32();
            let (mut shown, mut gone) = (Vec::new(), Vec::new());
            // Let the clock settle first.
            thread::sleep(Duration::from_millis(500));
            for i in 0..40 {
                for (control, colour, samples) in [
                    ("show", red, &mut shown),
                    ("hide", Color::BLACK.to_u32(), &mut gone),
                ] {
                    // At any point of a tick.
                    thread::sleep(Duration::from_millis(
                        20 + (i * 7 + samples.len() as u64 * 13) % 40,
                    ));
                    let sent = Instant::now();
                    captain
                        .input
                        .send(Call::Input(Input {
                            player: 1,
                            control: control.into(),
                            value: 1.0,
                        }))
                        .unwrap();
                    while display.canvas.get(13, 13).map(|p| p.to_u32()) != Some(colour) {
                        assert!(
                            sent.elapsed() < Duration::from_secs(5),
                            "{control} never showed"
                        );
                        std::hint::spin_loop();
                    }
                    samples.push(sent.elapsed().as_secs_f64() * 1e3);
                }
            }
            println!(
                "{busy} other sprites, {rate} ticks/s, shown: {}",
                percentiles(shown)
            );
            println!(
                "{busy} other sprites, {rate} ticks/s, gone:  {}",
                percentiles(gone)
            );
            captain.stop();
            sailor.finish().unwrap();
        }
    }
}

/// What the sailors get in Pixel Pirates with both ships firing all the
/// time: orders, batches and bytes, by number of sailors.
#[test]
#[ignore = "a measurement; run in release with --ignored --nocapture"]
fn traffic_in_a_battle() {
    const SIZE: (u32, u32) = (1920, 1080);
    const SECONDS: u64 = 10;
    const RATE: u64 = 30;
    println!(
        "| Reload | Sailors | Sprites | Game orders/s | Per sailor: batches/s | orders/s | kB/s | pixels a round |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- | --- |");
    for reload in ["3", "0.2", "0.05"] {
        let dir = copy("pirates", "rules.luau", |text| {
            text.replace("reload = 3,", &format!("reload = {reload},"))
        });
        for sailors in [1u64, 4, 16] {
            let crew = Crew::new(Instant::now(), Default::default());
            let (ids, joined): (Vec<_>, Vec<Receiver<Batch>>) = (0..sailors)
                .map(|seed| {
                    let j = crew.join(seed, "deck", Papers::ours());
                    (j.id, j.batches)
                })
                .unzip();
            let (mut game, _, orders) = Game::load(
                &dir,
                &Start {
                    size: SIZE,
                    t: crew.now(),
                    players: &[],
                    settings: &Default::default(),
                    crew: Default::default(),
                    join: None,
                },
                Budget::default(),
            )
            .unwrap();
            let weights = game.weights();
            let mut sent = orders.len();
            crew.order(1, orders, &weights);
            let (mut sprites, mut samples, mut load) = (0, 0, 0);
            let start = Instant::now();
            for n in 2..2 + SECONDS * RATE {
                let due = start + Duration::from_micros(n * 1_000_000 / RATE);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    thread::sleep(wait);
                }
                // Both ships fire whatever is loaded and turn now and then.
                let rudder = if (n / RATE / 2).is_multiple_of(2) {
                    0.5
                } else {
                    -0.5
                };
                let input: Vec<Input> = [1, 2]
                    .into_iter()
                    .flat_map(|player| {
                        [("port", 1.0), ("starboard", 1.0), ("rudder", rudder)].map(
                            |(control, value)| Input {
                                player,
                                control: control.into(),
                                value,
                            },
                        )
                    })
                    .collect();
                let orders = game.tick(crew.now(), &[], &input).unwrap();
                let weights = game.weights();
                sent += orders.len();
                if !orders.is_empty() {
                    crew.order(n, orders, &weights);
                }
                sprites += crew.sprites();
                load += ids.iter().map(|&id| crew.load(id)).sum::<u64>() / sailors;
                samples += 1;
            }
            let (mut batches, mut orders, mut bytes) = (0, 0, 0);
            for receiver in &joined {
                for batch in receiver.try_iter() {
                    batches += 1;
                    orders += batch.len();
                    for order in batch.iter() {
                        let mut wire = Vec::new();
                        write_frame(&mut wire, order).unwrap();
                        bytes += wire.len();
                    }
                }
            }
            let per = |v: usize| v as f64 / sailors as f64 / SECONDS as f64;
            println!(
                "| {reload} s | {sailors} | {} | {:.0} | {:.1} | {:.0} | {:.1} | {} |",
                sprites / samples,
                sent as f64 / SECONDS as f64,
                per(batches),
                per(orders),
                per(bytes) / 1e3,
                load / samples as u64,
            );
        }
    }
}
