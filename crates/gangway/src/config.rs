//! Command line options. The token for harbour comes from the environment
//! (`GANGWAY_TOKEN`), so it stays out of process lists.

use std::net::IpAddr;

use clap::Parser;

/// Holds the players' phones for a captain: answers their WebRTC offers,
/// which harbour passes on, and hands their input to the captain.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// harbour's URL, such as `https://harbour.example.org`.
    #[arg(long, value_name = "URL")]
    pub harbour: String,

    /// The display's name at harbour.
    #[arg(long, value_name = "NAME")]
    pub display: String,

    /// This host's address in the LAN, where phones reach it.
    #[arg(long, value_name = "IP")]
    pub ip: IpAddr,

    /// The captain, as HOST:PORT.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:1342")]
    pub captain: String,
}

/// The environment variable that holds the token for harbour.
pub const TOKEN_VARIABLE: &str = "GANGWAY_TOKEN";

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("gangway").chain(args.iter().copied()))
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn options() {
        let config = parse(&[
            "--harbour",
            "https://h.example",
            "--display",
            "wall",
            "--ip",
            "10.0.0.5",
        ])
        .unwrap();
        assert_eq!(
            config,
            Config {
                harbour: "https://h.example".into(),
                display: "wall".into(),
                ip: "10.0.0.5".parse().unwrap(),
                captain: "127.0.0.1:1342".into(),
            }
        );
        assert!(parse(&["--harbour", "h", "--display", "d", "--ip", "nonsense"]).is_err());
        assert!(parse(&["--display", "d", "--ip", "10.0.0.5"]).is_err());
    }
}
