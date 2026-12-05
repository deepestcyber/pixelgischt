use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::Parser;

use drydock::canvas::Canvas;
use drydock::config::Config;
use drydock::fog::FogWriter;
use drydock::screenshot::Screenshots;
use drydock::stats::Stats;
use drydock::{control, server, window};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let canvas = Canvas::new(config.width, config.height).with_context(|| {
        format!(
            "creating a canvas of {}x{} pixels",
            config.width, config.height
        )
    })?;
    let canvas = Arc::new(canvas);
    let fog = config
        .fog
        .iter()
        .map(|spec| {
            spec.resolve(canvas.width(), canvas.height())
                .with_context(|| format!("fog area {spec}"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let seed = config.seed.unwrap_or_else(rand::random);
    let screenshot_dir = config.screenshot_dir();
    let screenshots = Screenshots::new(&screenshot_dir).with_context(|| {
        format!(
            "creating the screenshot directory {}",
            screenshot_dir.display()
        )
    })?;
    let screenshots = Arc::new(screenshots);
    let pixelflut = TcpListener::bind(config.listen)
        .with_context(|| format!("listening for Pixelflut on {}", config.listen))?;
    let control = TcpListener::bind(config.control)
        .with_context(|| format!("listening for control on {}", config.control))?;

    // The bound addresses, not the configured ones: port 0 picks a free port.
    let pixelflut_addr = pixelflut.local_addr()?;
    let control_addr = control.local_addr()?;
    println!(
        "drydock: canvas {}x{}, Pixelflut on {pixelflut_addr}, control on {control_addr}, \
         screenshots in {}",
        canvas.width(),
        canvas.height(),
        screenshots.dir().display()
    );

    if !fog.is_empty() {
        let rate: f64 = fog.iter().map(|area| area.rate()).sum();
        println!(
            "drydock: fog in {} area(s), {:.1} Mpx/s, seed {seed}",
            fog.len(),
            rate / 1e6
        );
    }
    let stats = Stats::new(fog.len());
    for (i, area) in fog.into_iter().enumerate() {
        let writer = FogWriter::new(area, seed.wrapping_add(i as u64));
        let (shared, counters) = (Arc::clone(&canvas), Arc::clone(&stats));
        thread::Builder::new()
            .name(format!("fog-{i}"))
            .spawn(move || writer.run(&shared, counters.fog_counter(i)))
            .context("starting a fog thread")?;
    }

    let sampled = Arc::clone(&stats);
    thread::Builder::new()
        .name("stats".into())
        .spawn(move || sample_every_second(&sampled))
        .context("starting the statistics thread")?;

    if let Some(interval) = config.stats_interval {
        let printed = Arc::clone(&stats);
        thread::Builder::new()
            .name("stats-print".into())
            .spawn(move || print_stats_every(interval, &printed))
            .context("starting the statistics printing thread")?;
    }

    let (shared, counters) = (Arc::clone(&canvas), Arc::clone(&stats));
    let max_per_host = config.max_connections_per_host.map(|n| n as usize);
    let pixelflut = thread::Builder::new()
        .name("pixelflut".into())
        .spawn(move || server::serve(pixelflut, shared, counters, max_per_host))
        .context("starting the Pixelflut server thread")?;

    let (shared, shots, counters) = (
        Arc::clone(&canvas),
        Arc::clone(&screenshots),
        Arc::clone(&stats),
    );
    thread::Builder::new()
        .name("control".into())
        .spawn(move || control::serve(control, shared, shots, counters))
        .context("starting the control thread")?;

    if let Some(interval) = config.screenshot_interval {
        let (shared, shots) = (Arc::clone(&canvas), Arc::clone(&screenshots));
        thread::Builder::new()
            .name("screenshot-interval".into())
            .spawn(move || screenshot_every(interval, &shared, &shots))
            .context("starting the screenshot thread")?;
    }

    if config.headless {
        // The accept loop never ends; this keeps drydock running.
        pixelflut
            .join()
            .map_err(|_| anyhow::anyhow!("the Pixelflut server thread panicked"))?;
        return Ok(());
    }

    let title = format!(
        "drydock {}x{} - Pixelflut on {pixelflut_addr}",
        canvas.width(),
        canvas.height(),
    );
    // Closing the window ends drydock.
    window::run(&canvas, &title, &stats)
        .context("opening the window (use --headless without a display)")
}

fn screenshot_every(interval: Duration, canvas: &Canvas, screenshots: &Screenshots) {
    loop {
        thread::sleep(interval);
        if let Err(e) = screenshots.take_latest(canvas) {
            eprintln!("drydock: interval screenshot: {e}");
        }
    }
}

fn sample_every_second(stats: &Stats) {
    let mut last = Instant::now();
    loop {
        thread::sleep(Duration::from_secs(1));
        let now = Instant::now();
        stats.sample(now - last);
        last = now;
    }
}

fn print_stats_every(interval: Duration, stats: &Stats) {
    loop {
        thread::sleep(interval);
        println!("drydock: {}", stats.latest().summary());
    }
}
