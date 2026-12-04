use std::net::TcpListener;
use std::sync::Arc;

use anyhow::Context;
use clap::Parser;

use drydock::canvas::Canvas;
use drydock::config::Config;
use drydock::server;

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let canvas = Canvas::new(config.width, config.height).with_context(|| {
        format!(
            "creating a canvas of {}x{} pixels",
            config.width, config.height
        )
    })?;
    let listener = TcpListener::bind(config.listen)
        .with_context(|| format!("listening for Pixelflut on {}", config.listen))?;
    println!(
        "drydock: canvas {}x{}, Pixelflut on {}",
        canvas.width(),
        canvas.height(),
        config.listen
    );
    server::serve(listener, Arc::new(canvas));
    Ok(())
}
