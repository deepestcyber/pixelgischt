use anyhow::{Context, anyhow};
use clap::Parser;
use tiny_http::Server;

use harbour::config::{self, Config};
use harbour::{Harbour, Limits, Settings, Timing};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let installation = config::load(&config.config)?;
    let server = Server::http(&config.listen)
        .map_err(|e| anyhow!("{e}"))
        .with_context(|| format!("listening on {}", config.listen))?;
    println!(
        "harbour: listening on {}{}",
        config.listen,
        if installation.forwarded {
            ", behind a proxy"
        } else {
            ""
        }
    );
    let harbour = Harbour::new(Settings {
        token: installation.token,
        forwarded: installation.forwarded,
        timing: Timing::default(),
        limits: Limits::default(),
    });
    harbour::serve(server, &harbour);
    Ok(())
}
