use std::net::TcpListener;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use anyhow::Context;
use clap::Parser;

use drydock::canvas::Canvas;
use drydock::config::Config;
use drydock::screenshot::Screenshots;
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

    let shared = Arc::clone(&canvas);
    let pixelflut = thread::Builder::new()
        .name("pixelflut".into())
        .spawn(move || server::serve(pixelflut, shared))
        .context("starting the Pixelflut server thread")?;

    let (shared, shots) = (Arc::clone(&canvas), Arc::clone(&screenshots));
    thread::Builder::new()
        .name("control".into())
        .spawn(move || control::serve(control, shared, shots))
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
    window::run(&canvas, &title).context("opening the window (use --headless without a display)")
}

fn screenshot_every(interval: Duration, canvas: &Canvas, screenshots: &Screenshots) {
    loop {
        thread::sleep(interval);
        if let Err(e) = screenshots.take_latest(canvas) {
            eprintln!("drydock: interval screenshot: {e}");
        }
    }
}
