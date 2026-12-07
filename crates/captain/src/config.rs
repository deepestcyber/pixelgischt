//! Command line options.

use std::collections::BTreeMap;
use std::path::PathBuf;

use clap::Parser;

/// Runs a game and directs the sailors that draw it.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// A Pixelflut display by name, as NAME=HOST:PORT; repeat for several.
    /// The crew draws on one at a time, the first at start; the name is the
    /// one on the display's QR code. The captain asks the display for its
    /// size and hands the address to the sailors.
    #[arg(
        long = "display",
        value_name = "NAME=HOST:PORT",
        default_value = "drydock=127.0.0.1:1337",
        value_parser = display
    )]
    pub displays: Vec<(String, String)>,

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

/// Reads `NAME=HOST:PORT`.
fn display(text: &str) -> Result<(String, String), String> {
    let (name, address) = text
        .split_once('=')
        .ok_or_else(|| "expected NAME=HOST:PORT".to_string())?;
    pixelgischt::display::check_name(name)?;
    if address.is_empty() {
        return Err("expected NAME=HOST:PORT".into());
    }
    Ok((name.to_string(), address.to_string()))
}

impl Config {
    /// The displays, checked for names given twice.
    pub fn displays(&self) -> Result<BTreeMap<String, String>, String> {
        let mut displays = BTreeMap::new();
        for (name, address) in &self.displays {
            if displays.insert(name.clone(), address.clone()).is_some() {
                return Err(format!("display {name:?} is given twice"));
            }
        }
        Ok(displays)
    }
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
        assert_eq!(
            config.displays,
            [("drydock".to_string(), "127.0.0.1:1337".to_string())]
        );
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
            "wall=wall:1",
            "--display",
            "hall-2=10.0.0.2:1234",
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
                displays: vec![
                    ("wall".into(), "wall:1".into()),
                    ("hall-2".into(), "10.0.0.2:1234".into()),
                ],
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

    #[test]
    fn displays() {
        assert!(parse(&["--display", "wall:1"]).is_err());
        assert!(parse(&["--display", "Wall=wall:1"]).is_err());
        assert!(parse(&["--display", "wall="]).is_err());
        let config = parse(&["--display", "a=x:1", "--display", "b=y:1"]).unwrap();
        assert_eq!(config.displays().unwrap().len(), 2);
        let twice = parse(&["--display", "a=x:1", "--display", "a=y:1"]).unwrap();
        assert!(twice.displays().is_err());
    }
}
