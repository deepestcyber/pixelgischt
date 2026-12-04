use anyhow::Context;
use clap::Parser;

use drydock::canvas::Canvas;
use drydock::config::Config;

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let canvas = Canvas::new(config.width, config.height).with_context(|| {
        format!(
            "creating a canvas of {}x{} pixels",
            config.width, config.height
        )
    })?;
    println!("drydock: canvas {}x{}", canvas.width(), canvas.height());
    Ok(())
}
