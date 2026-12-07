use anyhow::{Context, anyhow};
use clap::Parser;
use tiny_http::Server;

use harbour::config::{self, Config};
use harbour::{Harbour, Settings, Timing};

fn main() -> anyhow::Result<()> {
    let config = Config::parse();
    let token =
        config::token(std::env::var(config::TOKEN_VARIABLE).ok()).map_err(|e| anyhow!(e))?;
    let server = Server::http(&config.listen)
        .map_err(|e| anyhow!("{e}"))
        .with_context(|| format!("listening on {}", config.listen))?;
    println!(
        "harbour: listening on {}; phones open /d/{}",
        config.listen, config.display
    );
    let harbour = Harbour::new(Settings {
        display: config.display,
        token,
        timing: Timing::default(),
    });
    harbour::serve(server, &harbour);
    Ok(())
}
