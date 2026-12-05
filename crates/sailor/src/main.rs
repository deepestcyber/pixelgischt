use anyhow::Context;
use clap::Parser;

use sailor::config::Config;
use sailor::load;

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    for placement in &config.sprites {
        let sprite = load::load_png(&placement.path)
            .with_context(|| format!("loading sprite {}", placement.path.display()))?;
        println!(
            "sailor: sprite {} ({}x{}, {} pixels drawn) at {},{}",
            placement.path.display(),
            sprite.width(),
            sprite.height(),
            sprite.drawn_count(),
            placement.x,
            placement.y
        );
    }
    Ok(())
}
