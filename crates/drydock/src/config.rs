//! Command line options.

use std::net::SocketAddr;

use clap::Parser;

/// A simulated, heavily contested Pixelflut display for development.
#[derive(Debug, PartialEq, Eq, Parser)]
#[command(version)]
pub struct Config {
    /// Canvas width in pixels.
    #[arg(long, default_value_t = 1920)]
    pub width: u32,

    /// Canvas height in pixels.
    #[arg(long, default_value_t = 1080)]
    pub height: u32,

    /// Address the Pixelflut server listens on. Use 0.0.0.0:1337 to reach it
    /// from other machines.
    #[arg(long, default_value = "127.0.0.1:1337")]
    pub listen: SocketAddr,

    /// Run without a window, e.g. where there is no display.
    #[arg(long)]
    pub headless: bool,
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;
    use clap::error::ErrorKind;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("drydock").chain(args.iter().copied()))
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn no_arguments_give_defaults() {
        assert_eq!(
            parse(&[]).unwrap(),
            Config {
                width: 1920,
                height: 1080,
                listen: "127.0.0.1:1337".parse().unwrap(),
                headless: false,
            }
        );
    }

    #[test]
    fn width_and_height_are_taken() {
        let config = parse(&["--height", "480", "--width", "640"]).unwrap();
        assert_eq!((config.width, config.height), (640, 480));
    }

    #[test]
    fn one_option_keeps_the_other_default() {
        assert_eq!(parse(&["--width", "100"]).unwrap().height, 1080);
    }

    #[test]
    fn listen_address_is_taken() {
        let config = parse(&["--listen", "0.0.0.0:1234"]).unwrap();
        assert_eq!(config.listen, "0.0.0.0:1234".parse().unwrap());
        let config = parse(&["--listen", "[::1]:1337"]).unwrap();
        assert_eq!(config.listen, "[::1]:1337".parse().unwrap());
    }

    #[test]
    fn bad_listen_address_is_an_error() {
        for bad in ["localhost", "1.2.3.4", "1.2.3.4:99999", ""] {
            assert!(parse(&["--listen", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn headless_is_a_flag() {
        assert!(parse(&["--headless"]).unwrap().headless);
        assert!(parse(&["--headless", "yes"]).is_err());
    }

    #[test]
    fn unknown_argument_is_an_error() {
        assert_eq!(
            parse(&["--depth", "3"]).unwrap_err().kind(),
            ErrorKind::UnknownArgument
        );
    }

    #[test]
    fn bad_numbers_are_errors() {
        for bad in ["abc", "-1", "1.5", "", "4294967296"] {
            assert!(parse(&["--height", bad]).is_err(), "{bad:?}");
        }
    }
}
