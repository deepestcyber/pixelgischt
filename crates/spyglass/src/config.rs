//! Command line options.

use clap::Parser;

/// Watches what captain and sailors say: sailors log in at the spyglass,
/// which passes every frame on unchanged and prints what it says.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// Where sailors log in instead of at the captain, as HOST:PORT.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:1340")]
    pub listen: String,

    /// The captain, as HOST:PORT.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:1339")]
    pub captain: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("spyglass").chain(args.iter().copied()))
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn defaults_sit_next_to_the_captain() {
        let config = parse(&[]).unwrap();
        assert_eq!(config.listen, "127.0.0.1:1340");
        assert_eq!(config.captain, "127.0.0.1:1339");
    }

    #[test]
    fn options() {
        let config = parse(&["--listen", "0.0.0.0:1", "--captain", "ship:2"]).unwrap();
        assert_eq!(
            config,
            Config {
                listen: "0.0.0.0:1".into(),
                captain: "ship:2".into(),
            }
        );
        assert!(parse(&["--display", "x"]).is_err());
    }
}
