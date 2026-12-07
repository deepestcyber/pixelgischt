//! Command line options, and the configuration file they may name:
//!
//! ```toml
//! # The displays, the first active at start; names as on their QR codes.
//! [[displays]]
//! name = "hall"
//! address = "10.0.0.5:1337"
//!
//! [[displays]]
//! name = "foyer"
//! address = "10.0.0.6:1337"
//! ```

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use clap::Parser;
use pixelgischt::display::check_name;
use serde::Deserialize;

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
        value_parser = display,
        conflicts_with = "config"
    )]
    pub displays: Vec<(String, String)>,

    /// A TOML file with the displays, in place of `--display`.
    #[arg(long, value_name = "FILE")]
    pub config: Option<PathBuf>,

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
    check_name(name)?;
    if address.is_empty() {
        return Err("expected NAME=HOST:PORT".into());
    }
    Ok((name.to_string(), address.to_string()))
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading {0}: {1}")]
    Read(PathBuf, std::io::Error),
    #[error("{0}: {1}")]
    Parse(PathBuf, toml::de::Error),
    #[error("{0}")]
    Displays(String),
}

/// A display as the file gives it.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Display {
    name: String,
    address: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    displays: Vec<Display>,
}

impl Config {
    /// The displays as NAME and HOST:PORT, the first active at start: from
    /// the file if one is given, else from `--display`. Checked: at least
    /// one, proper names, none twice.
    pub fn displays(&self) -> Result<Vec<(String, String)>, ConfigError> {
        let displays = match &self.config {
            Some(path) => {
                let text = std::fs::read_to_string(path)
                    .map_err(|e| ConfigError::Read(path.clone(), e))?;
                read(&text, path)?
            }
            None => self.displays.clone(),
        };
        check(&displays).map_err(ConfigError::Displays)?;
        Ok(displays)
    }
}

/// The displays in a file's text; `path` names it in errors.
fn read(text: &str, path: &Path) -> Result<Vec<(String, String)>, ConfigError> {
    let file: File = toml::from_str(text).map_err(|e| ConfigError::Parse(path.into(), e))?;
    Ok(file
        .displays
        .into_iter()
        .map(|d| (d.name, d.address))
        .collect())
}

fn check(displays: &[(String, String)]) -> Result<(), String> {
    if displays.is_empty() {
        return Err("no displays".into());
    }
    let mut names = BTreeSet::new();
    for (name, address) in displays {
        check_name(name)?;
        if address.is_empty() {
            return Err(format!("display {name:?} has no address"));
        }
        if !names.insert(name) {
            return Err(format!("display {name:?} is given twice"));
        }
    }
    Ok(())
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
        assert_eq!(config.config, None);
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
                config: None,
                tick_rate: 1,
                input: "0.0.0.0:3".into(),
                gangway: "0.0.0.0:4".into(),
            }
        );
        assert!(parse(&["--tick-rate", "0"]).is_err());
        assert!(parse(&["--tick-rate", "1001"]).is_err());
    }

    fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(n, a)| (n.to_string(), a.to_string()))
            .collect()
    }

    #[test]
    fn displays_on_the_command_line() {
        assert!(parse(&["--display", "wall:1"]).is_err());
        assert!(parse(&["--display", "Wall=wall:1"]).is_err());
        assert!(parse(&["--display", "wall="]).is_err());
        let config = parse(&["--display", "b=y:1", "--display", "a=x:1"]).unwrap();
        // In the order given: the first is active.
        assert_eq!(
            config.displays().unwrap(),
            pairs(&[("b", "y:1"), ("a", "x:1")])
        );
        let twice = parse(&["--display", "a=x:1", "--display", "a=y:1"]).unwrap();
        assert!(matches!(twice.displays(), Err(ConfigError::Displays(_))));
        assert!(parse(&["--display", "a=x:1", "--config", "c.toml"]).is_err());
    }

    #[test]
    fn displays_from_a_file() {
        let dir = std::env::temp_dir().join(format!("captain-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("captain.toml");
        std::fs::write(
            &path,
            "[[displays]]\nname = \"hall\"\naddress = \"10.0.0.5:1337\"\n\
             [[displays]]\nname = \"foyer\"\naddress = \"10.0.0.6:1337\"\n",
        )
        .unwrap();
        let config = parse(&["--config", path.to_str().unwrap()]).unwrap();
        let displays = config.displays().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            displays,
            pairs(&[("hall", "10.0.0.5:1337"), ("foyer", "10.0.0.6:1337")])
        );
        // Gone now.
        assert!(matches!(config.displays(), Err(ConfigError::Read(..))));
    }

    #[test]
    fn bad_files() {
        let file = |text: &str| {
            read(text, Path::new("captain.toml")).and_then(|displays| {
                check(&displays).map_err(ConfigError::Displays)?;
                Ok(displays)
            })
        };
        let parse_error = |text: &str| matches!(file(text), Err(ConfigError::Parse(..)));
        let bad_displays = |text: &str| matches!(file(text), Err(ConfigError::Displays(_)));
        assert!(parse_error("nonsense"));
        assert!(parse_error(""));
        assert!(parse_error("[[displays]]\nname = \"a\""));
        assert!(parse_error(
            "[[displays]]\nname = \"a\"\naddress = \"x:1\"\nport = 1"
        ));
        assert!(parse_error(
            "game = \"x\"\n[[displays]]\nname = \"a\"\naddress = \"x:1\""
        ));
        assert!(bad_displays("displays = []"));
        assert!(bad_displays(
            "[[displays]]\nname = \"A\"\naddress = \"x:1\""
        ));
        assert!(bad_displays("[[displays]]\nname = \"a\"\naddress = \"\""));
        assert!(bad_displays(
            "[[displays]]\nname = \"a\"\naddress = \"x:1\"\n\
             [[displays]]\nname = \"a\"\naddress = \"y:1\""
        ));
    }
}
