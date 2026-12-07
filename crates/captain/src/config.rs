//! Command line options.

use std::path::PathBuf;

use clap::Parser;

/// Runs a game and directs the sailors that draw it.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// The Pixelflut display, as HOST:PORT. The captain asks it for its size
    /// and hands the address to the sailors.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:1337")]
    pub display: String,

    /// Where sailors log in, as HOST:PORT.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:1339")]
    pub listen: String,

    /// The game: a directory with a `pixelgischt.toml`.
    #[arg(long, value_name = "DIRECTORY", default_value = "games/tracer")]
    pub game: PathBuf,

    /// The helm that runs the game. By default the one next to the captain.
    #[arg(long, value_name = "PATH")]
    pub helm: Option<PathBuf>,

    /// Ticks of the game a second.
    #[arg(long, default_value_t = 30, value_parser = clap::value_parser!(u32).range(1..=1000))]
    pub tick_rate: u32,

    /// Where players' input comes in as lines of text, as HOST:PORT, for
    /// playing without phones.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:1341")]
    pub input: String,

    /// Where gangway logs in, which holds the players' phones, as HOST:PORT.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:1342")]
    pub gangway: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("captain").chain(args.iter().copied()))
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn defaults_fit_drydock() {
        let config = parse(&[]).unwrap();
        assert_eq!(config.display, "127.0.0.1:1337");
        assert_eq!(config.listen, "127.0.0.1:1339");
        assert_eq!(config.game, PathBuf::from("games/tracer"));
        assert_eq!(config.helm, None);
        assert_eq!(config.tick_rate, 30);
        assert_eq!(config.input, "127.0.0.1:1341");
        assert_eq!(config.gangway, "127.0.0.1:1342");
    }

    #[test]
    fn options() {
        let config = parse(&[
            "--display",
            "wall:1",
            "--listen",
            "0.0.0.0:2",
            "--game",
            "pirates",
            "--helm",
            "/opt/helm",
            "--tick-rate",
            "1",
            "--input",
            "0.0.0.0:3",
            "--gangway",
            "0.0.0.0:4",
        ])
        .unwrap();
        assert_eq!(
            config,
            Config {
                display: "wall:1".into(),
                listen: "0.0.0.0:2".into(),
                game: "pirates".into(),
                helm: Some("/opt/helm".into()),
                tick_rate: 1,
                input: "0.0.0.0:3".into(),
                gangway: "0.0.0.0:4".into(),
            }
        );
        assert!(parse(&["--tick-rate", "0"]).is_err());
        assert!(parse(&["--tick-rate", "1001"]).is_err());
    }
}
