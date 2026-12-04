use std::net::TcpListener;
use std::sync::Arc;
use std::thread;

use anyhow::Context;
use clap::Parser;

use drydock::canvas::Canvas;
use drydock::config::Config;
use drydock::{server, window};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let canvas = Canvas::new(config.width, config.height).with_context(|| {
        format!(
            "creating a canvas of {}x{} pixels",
            config.width, config.height
        )
    })?;
    let canvas = Arc::new(canvas);
    let listener = TcpListener::bind(config.listen)
        .with_context(|| format!("listening for Pixelflut on {}", config.listen))?;
    println!(
        "drydock: canvas {}x{}, Pixelflut on {}",
        canvas.width(),
        canvas.height(),
        config.listen
    );

    if config.headless {
        server::serve(listener, canvas);
        return Ok(());
    }

    let shared = Arc::clone(&canvas);
    thread::Builder::new()
        .name("pf-server".into())
        .spawn(move || server::serve(listener, shared))
        .context("starting the Pixelflut server thread")?;
    let title = format!(
        "drydock {}x{} - Pixelflut on {}",
        canvas.width(),
        canvas.height(),
        config.listen
    );
    // Closing the window ends drydock.
    window::run(&canvas, &title).context("opening the window (use --headless without a display)")
}
