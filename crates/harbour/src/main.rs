use anyhow::{Context, anyhow};
use clap::Parser;
use tiny_http::Server;

use harbour::config::{self, Config};
use harbour::{Harbour, Limits, Settings, Timing};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let displays = config::load(&config.config)?;
    let server = Server::http(&config.listen)
        .map_err(|e| anyhow!("{e}"))
        .with_context(|| format!("listening on {}", config.listen))?;
    let names: Vec<&str> = displays.tokens.keys().map(String::as_str).collect();
    println!(
        "harbour: listening on {}{}; displays {}",
        config.listen,
        if displays.forwarded {
            ", behind a proxy"
        } else {
            ""
        },
        names.join(", ")
    );
    let harbour = Harbour::new(Settings {
        displays: displays.tokens,
        forwarded: displays.forwarded,
        timing: Timing::default(),
        limits: Limits::default(),
    });
    harbour::serve(server, &harbour);
    Ok(())
}
