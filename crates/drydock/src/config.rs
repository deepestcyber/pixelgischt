//! Command line options.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use clap::Parser;

use crate::fog::FogSpec;

/// A simulated, heavily contested Pixelflut display for development.
#[derive(Debug, PartialEq, Parser)]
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

    /// Close a Pixelflut connection right away when its host has this many
    /// open already, as some real displays do [default: no limit].
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub max_connections_per_host: Option<u32>,

    /// Address the control connection listens on (screenshots on demand).
    #[arg(long, default_value = "127.0.0.1:1338")]
    pub control: SocketAddr,

    /// Run without a window, e.g. where there is no display.
    #[arg(long)]
    pub headless: bool,

    /// Directory for screenshots [default: drydock in the system's temporary
    /// directory].
    #[arg(long, value_name = "DIR")]
    pub screenshot_dir: Option<PathBuf>,

    /// Also write a screenshot every SECONDS (fractions allowed), always to
    /// latest.png in the screenshot directory.
    #[arg(long, value_name = "SECONDS", value_parser = parse_interval)]
    pub screenshot_interval: Option<Duration>,

    /// Simulated contention: DENSITY for the whole canvas, or
    /// X,Y,WIDTH,HEIGHT,DENSITY for an area. DENSITY is how often each pixel
    /// is overwritten per second on average. Repeat for several areas;
    /// overlapping densities add up. No fog without this option.
    #[arg(long, value_name = "SPEC")]
    pub fog: Vec<FogSpec>,

    /// Also print a line of statistics every SECONDS (fractions allowed).
    /// STATS on the control connection gives the details any time.
    #[arg(long, value_name = "SECONDS", value_parser = parse_interval)]
    pub stats_interval: Option<Duration>,

    /// Seed for the fog, to repeat the same sequence of pixels [default:
    /// random, printed at start].
    #[arg(long)]
    pub seed: Option<u64>,
}

impl Config {
    pub fn screenshot_dir(&self) -> PathBuf {
        self.screenshot_dir
            .clone()
            .unwrap_or_else(|| std::env::temp_dir().join("drydock"))
    }
}

/// Shortest accepted screenshot interval.
pub const MIN_INTERVAL: Duration = Duration::from_millis(10);

fn parse_interval(value: &str) -> Result<Duration, String> {
    let seconds: f64 = value
        .parse()
        .map_err(|_| format!("'{value}' is not a number of seconds"))?;
    let interval = Duration::try_from_secs_f64(seconds)
        .map_err(|_| format!("'{value}' is not a valid number of seconds"))?;
    if interval < MIN_INTERVAL {
        return Err(format!(
            "must be at least {} seconds",
            MIN_INTERVAL.as_secs_f64()
        ));
    }
    Ok(interval)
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
                max_connections_per_host: None,
                control: "127.0.0.1:1338".parse().unwrap(),
                headless: false,
                screenshot_dir: None,
                screenshot_interval: None,
                fog: Vec::new(),
                stats_interval: None,
                seed: None,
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
    fn max_connections_per_host_is_at_least_one() {
        let config = parse(&["--max-connections-per-host", "1"]).unwrap();
        assert_eq!(config.max_connections_per_host, Some(1));
        assert!(parse(&["--max-connections-per-host", "0"]).is_err());
    }

    #[test]
    fn control_address_is_taken() {
        let config = parse(&["--control", "0.0.0.0:2000"]).unwrap();
        assert_eq!(config.control, "0.0.0.0:2000".parse().unwrap());
    }

    #[test]
    fn screenshot_dir_defaults_to_temp() {
        let config = parse(&[]).unwrap();
        assert_eq!(
            config.screenshot_dir(),
            std::env::temp_dir().join("drydock")
        );
        let config = parse(&["--screenshot-dir", "shots"]).unwrap();
        assert_eq!(config.screenshot_dir(), PathBuf::from("shots"));
    }

    #[test]
    fn screenshot_interval_takes_seconds() {
        let interval = |v| {
            parse(&["--screenshot-interval", v])
                .unwrap()
                .screenshot_interval
        };
        assert_eq!(interval("2"), Some(Duration::from_secs(2)));
        assert_eq!(interval("0.25"), Some(Duration::from_millis(250)));
        assert_eq!(interval("0.01"), Some(MIN_INTERVAL));
    }

    #[test]
    fn bad_screenshot_intervals_are_errors() {
        for bad in ["0", "0.005", "-1", "abc", "", "inf", "NaN", "1e300"] {
            assert!(parse(&["--screenshot-interval", bad]).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn fog_is_repeatable_and_keeps_order() {
        let config = parse(&["--fog", "0.5", "--fog", "1,2,3,4,20"]).unwrap();
        let fog: Vec<String> = config.fog.iter().map(ToString::to_string).collect();
        assert_eq!(fog, ["0.5", "1,2,3,4,20"]);
    }

    #[test]
    fn bad_fog_is_an_error() {
        assert!(parse(&["--fog", "1,2,3"]).is_err());
        assert!(parse(&["--fog", "0"]).is_err());
    }

    #[test]
    fn stats_interval_takes_seconds() {
        let config = parse(&["--stats-interval", "2.5"]).unwrap();
        assert_eq!(config.stats_interval, Some(Duration::from_millis(2500)));
        assert!(parse(&["--stats-interval", "0"]).is_err());
    }

    #[test]
    fn seed_is_taken() {
        assert_eq!(parse(&["--seed", "42"]).unwrap().seed, Some(42));
        assert!(parse(&["--seed", "-1"]).is_err());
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
