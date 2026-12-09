//! Command line options, and the configuration file they may name:
//!
//! ```toml
//! # Shown while nothing is played; by default games/tracer.
//! figurehead = "games/tracer"
//! # The games on offer; by default games/tracer, games/pirates and
//! # games/irrpixel.
//! games = ["games/tracer", "games/pirates", "games/irrpixel"]
//! # Where the sailors' totals are kept; by default nowhere.
//! stats = "/var/lib/pixelgischt/totals"
//!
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
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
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

    /// A game on offer: a directory with a `pixelgischt.toml`; repeat for
    /// several. Its id is the directory's name. By default games/tracer,
    /// games/pirates and games/irrpixel.
    #[arg(long = "game", value_name = "DIRECTORY")]
    pub games: Vec<PathBuf>,

    /// The game shown while nothing is played. By default games/tracer.
    #[arg(long, value_name = "DIRECTORY")]
    pub figurehead: Option<PathBuf>,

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

    /// harbour's URL, such as `https://harbour.example.org`: with it, the
    /// captain holds the players' phones, which find it through harbour,
    /// and logs in there with its key. Without it, players play only
    /// through the input port.
    #[arg(long, value_name = "URL", requires = "announce_phones")]
    pub harbour: Option<String>,

    /// The captain's address in the LAN where phones reach it.
    #[arg(long, value_name = "IP", requires = "harbour")]
    pub announce_phones: Option<IpAddr>,

    /// A file to keep the sailors' totals in, so that they outlast the
    /// captain. By default they are kept only while it runs.
    #[arg(long, value_name = "FILE")]
    pub stats: Option<PathBuf>,

    /// The file with the captain's key, made at the first start; by default
    /// `$XDG_STATE_HOME/pixelgischt/captain.key`, or under
    /// `~/.local/state` without that variable.
    #[arg(long, value_name = "FILE")]
    pub key: Option<PathBuf>,

    /// What to do instead of running.
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum Command {
    /// Prints the captain's public key, for an admin to register with the
    /// installation in harbour; makes the key first if there is none.
    Key,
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
    #[error("{0}")]
    Games(String),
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
    #[serde(default)]
    figurehead: Option<PathBuf>,
    #[serde(default)]
    games: Option<Vec<PathBuf>>,
    #[serde(default)]
    stats: Option<PathBuf>,
}

/// The games, as the options or the file give them.
#[derive(Clone, Debug, PartialEq)]
pub struct Games {
    pub figurehead: PathBuf,
    /// By id: the name of each directory.
    pub offered: Vec<(String, PathBuf)>,
}

/// The figurehead where none is given.
const DEFAULT_FIGUREHEAD: &str = "games/tracer";

/// The games on offer where none are given.
const DEFAULT_GAMES: [&str; 3] = ["games/tracer", "games/pirates", "games/irrpixel"];

impl Config {
    /// The displays as NAME and HOST:PORT, the first active at start: from
    /// the file if one is given, else from `--display`. Checked: at least
    /// one, proper names, none twice.
    pub fn displays(&self) -> Result<Vec<(String, String)>, ConfigError> {
        let displays = match &self.config {
            Some(path) => {
                let file = self.file(path)?;
                file.displays
                    .into_iter()
                    .map(|d| (d.name, d.address))
                    .collect()
            }
            None => self.displays.clone(),
        };
        check(&displays).map_err(ConfigError::Displays)?;
        Ok(displays)
    }

    /// The figurehead and the games on offer: from the options where
    /// given, else from the file, else the defaults. Checked: each id once.
    pub fn games(&self) -> Result<Games, ConfigError> {
        let file = match &self.config {
            Some(path) => Some(self.file(path)?),
            None => None,
        };
        let (file_figurehead, file_games) = file.map_or((None, None), |f| (f.figurehead, f.games));
        let figurehead = self
            .figurehead
            .clone()
            .or(file_figurehead)
            .unwrap_or_else(|| DEFAULT_FIGUREHEAD.into());
        let games = match (self.games.is_empty(), file_games) {
            (false, _) => self.games.clone(),
            (true, Some(games)) => games,
            (true, None) => DEFAULT_GAMES.iter().map(PathBuf::from).collect(),
        };
        let mut offered: Vec<(String, PathBuf)> = Vec::new();
        for dir in games {
            let id = dir
                .file_name()
                .and_then(|n| n.to_str())
                .ok_or_else(|| ConfigError::Games(format!("{} names no game", dir.display())))?
                .to_string();
            if offered.iter().any(|(other, _)| *other == id) {
                return Err(ConfigError::Games(format!("two games are called {id:?}")));
            }
            offered.push((id, dir));
        }
        Ok(Games {
            figurehead,
            offered,
        })
    }

    /// The file for the sailors' totals: from the option if given, else
    /// from the file; none by default.
    pub fn stats(&self) -> Result<Option<PathBuf>, ConfigError> {
        if self.stats.is_some() {
            return Ok(self.stats.clone());
        }
        match &self.config {
            Some(path) => Ok(self.file(path)?.stats),
            None => Ok(None),
        }
    }

    fn file(&self, path: &Path) -> Result<File, ConfigError> {
        let text =
            std::fs::read_to_string(path).map_err(|e| ConfigError::Read(path.to_path_buf(), e))?;
        parse_file(&text, path)
    }
}

fn parse_file(text: &str, path: &Path) -> Result<File, ConfigError> {
    toml::from_str(text).map_err(|e| ConfigError::Parse(path.into(), e))
}

/// The displays in a file's text; `path` names it in errors.
#[cfg(test)]
fn read(text: &str, path: &Path) -> Result<Vec<(String, String)>, ConfigError> {
    Ok(parse_file(text, path)?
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
        assert_eq!(
            config.games().unwrap(),
            Games {
                figurehead: "games/tracer".into(),
                offered: vec![
                    ("tracer".into(), "games/tracer".into()),
                    ("pirates".into(), "games/pirates".into()),
                    ("irrpixel".into(), "games/irrpixel".into()),
                ],
            }
        );
        assert_eq!(config.helm, None);
        assert_eq!(config.config, None);
        assert_eq!(config.tick_rate, 30);
        assert_eq!(config.input, "127.0.0.1:1341");
        assert_eq!(config.harbour, None);
        assert_eq!(config.announce_phones, None);
        assert_eq!(config.key, None);
        assert_eq!(config.command, None);
        assert_eq!(config.stats().unwrap(), None);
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
            "--figurehead",
            "games/bow",
            "--helm",
            "/opt/helm",
            "--tick-rate",
            "1",
            "--input",
            "0.0.0.0:3",
            "--harbour",
            "https://h.example",
            "--announce-phones",
            "fd00::5",
            "--stats",
            "/var/totals",
            "--key",
            "/etc/captain.key",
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
                games: vec!["pirates".into()],
                figurehead: Some("games/bow".into()),
                helm: Some("/opt/helm".into()),
                config: None,
                tick_rate: 1,
                input: "0.0.0.0:3".into(),
                harbour: Some("https://h.example".into()),
                announce_phones: Some("fd00::5".parse().unwrap()),
                stats: Some("/var/totals".into()),
                key: Some("/etc/captain.key".into()),
                command: None,
            }
        );
        assert_eq!(
            parse(&["--key", "k", "key"]).unwrap().command,
            Some(Command::Key)
        );
        assert!(parse(&["--tick-rate", "0"]).is_err());
        assert!(parse(&["--tick-rate", "1001"]).is_err());
        // harbour and the address for phones go together.
        assert!(parse(&["--harbour", "https://h.example"]).is_err());
        assert!(parse(&["--announce-phones", "10.0.0.5"]).is_err());
        assert!(parse(&["--harbour", "h", "--announce-phones", "nonsense"]).is_err());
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
    fn games_from_options_or_file() {
        let dir = std::env::temp_dir().join(format!("captain-games-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("captain.toml");
        std::fs::write(
            &path,
            "figurehead = \"games/bow\"\ngames = [\"games/tracer\", \"/opt/pirates\"]\n\
             stats = \"/var/totals\"\n\
             [[displays]]\nname = \"hall\"\naddress = \"10.0.0.5:1337\"\n",
        )
        .unwrap();
        let file = path.to_str().unwrap();
        let games = parse(&["--config", file]).unwrap().games().unwrap();
        assert_eq!(
            games,
            Games {
                figurehead: "games/bow".into(),
                offered: vec![
                    ("tracer".into(), "games/tracer".into()),
                    ("pirates".into(), "/opt/pirates".into()),
                ],
            }
        );
        let stats = parse(&["--config", file]).unwrap().stats().unwrap();
        assert_eq!(stats, Some(PathBuf::from("/var/totals")));
        // The options go first.
        let options = parse(&["--config", file, "--stats", "here"]).unwrap();
        assert_eq!(options.stats().unwrap(), Some(PathBuf::from("here")));
        let games = parse(&["--config", file, "--game", "x/duel", "--figurehead", "y"])
            .unwrap()
            .games()
            .unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(games.figurehead, PathBuf::from("y"));
        assert_eq!(
            games.offered,
            [("duel".to_string(), PathBuf::from("x/duel"))]
        );
        let twice = parse(&["--game", "a/race", "--game", "b/race"]).unwrap();
        assert!(matches!(twice.games(), Err(ConfigError::Games(_))));
        let nameless = parse(&["--game", "/"]).unwrap();
        assert!(matches!(nameless.games(), Err(ConfigError::Games(_))));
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
        assert!(parse_error(
            "games = \"x\"\n[[displays]]\nname = \"a\"\naddress = \"x:1\""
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
