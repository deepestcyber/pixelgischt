//! Command line options.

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
                height: 1080
            }
        );
    }

    #[test]
    fn width_and_height_are_taken() {
        assert_eq!(
            parse(&["--height", "480", "--width", "640"]).unwrap(),
            Config {
                width: 640,
                height: 480
            }
        );
    }

    #[test]
    fn one_option_keeps_the_other_default() {
        assert_eq!(parse(&["--width", "100"]).unwrap().height, 1080);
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
