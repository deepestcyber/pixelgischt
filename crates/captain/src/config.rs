//! Command line options.

use clap::Parser;

/// Runs the game and directs the sailors. For now the tracer: one test
/// sprite, moved back and forth.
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

    /// Speed of the test sprite, in pixels per second.
    #[arg(long, default_value_t = 100, value_parser = clap::value_parser!(u32).range(0..=10_000))]
    pub speed: u32,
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
        assert_eq!(config.speed, 100);
    }

    #[test]
    fn options() {
        let config = parse(&[
            "--display",
            "wall:1",
            "--listen",
            "0.0.0.0:2",
            "--speed",
            "0",
        ])
        .unwrap();
        assert_eq!(
            config,
            Config {
                display: "wall:1".into(),
                listen: "0.0.0.0:2".into(),
                speed: 0
            }
        );
        assert!(parse(&["--speed", "10001"]).is_err());
        assert!(parse(&["--speed", "-1"]).is_err());
    }
}
