//! Command line options. With harbour, `https://pg.deepcyber.de` unless
//! `--harbour` names another (ADR 46), the displays, the games and the
//! figurehead come from harbour, where admins enter them (ADR 30, ADR 32).
//! Without, for development, from `--display`, `--game` and
//! `--figurehead`, which like `--no-harbour` run the captain without
//! harbour. With `--dev`, they come from those options too, and the
//! phones find the captain through a dev route on harbour (ADR 42).

use std::collections::BTreeSet;
use std::net::IpAddr;
use std::path::PathBuf;

use crate::places::{self, Os};
use clap::{Parser, Subcommand};
use pixelgischt::display::{check_address, check_name};

/// Runs a game and directs the sailors that draw it.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// A Pixelflut display by name, as NAME=HOST:PORT, HOST an IP address
    /// (IPv6 in brackets) or a name; repeat for several. Only without
    /// harbour, which has the displays otherwise. The crew draws on one at
    /// a time, the first at start; the name is the one on the display's QR
    /// code. The captain asks the display for its size and hands the
    /// address that answered to the sailors. By default
    /// drydock=127.0.0.1:1337.
    #[arg(
        long = "display",
        value_name = "NAME=HOST:PORT",
        value_parser = display,
        conflicts_with = "harbour"
    )]
    pub displays: Vec<(String, String)>,

    /// Where sailors log in, as HOST:PORT. By default [::]:1339 with
    /// harbour, which sends sailors from the LAN, and 127.0.0.1:1339
    /// without.
    #[arg(long = "listen", value_name = "HOST:PORT")]
    pub given_listen: Option<String>,

    /// A game on offer: a directory with a `pixelgischt.toml`; repeat for
    /// several. Its id is the directory's name. Only without harbour, which
    /// has the games otherwise. By default games/tracer, games/pirates and
    /// games/irrpixel.
    #[arg(long = "game", value_name = "DIRECTORY", conflicts_with = "harbour")]
    pub games: Vec<PathBuf>,

    /// The game shown while nothing is played. Only without harbour, which
    /// names it otherwise. By default games/tracer.
    #[arg(long, value_name = "DIRECTORY", conflicts_with = "harbour")]
    pub figurehead: Option<PathBuf>,

    /// Where the games harbour lists are kept once loaded from GitHub, by
    /// commit. By default `$XDG_CACHE_HOME/pixelgischt/games`, or under
    /// `~/.cache` without that variable; on macOS
    /// `~/Library/Caches/pixelgischt/games`, on Windows
    /// `%LOCALAPPDATA%\pixelgischt\games`.
    #[arg(long, value_name = "DIRECTORY", conflicts_with_all = ["dev", "no_harbour", "displays", "games", "figurehead"])]
    pub cache: Option<PathBuf>,

    /// The most the games' cache may hold, in MiB (ADR 44): past it, the
    /// games used longest ago go, never those on offer, waiting in a lobby
    /// or played. 0 for no limit.
    #[arg(
        long,
        value_name = "MIB",
        default_value_t = DEFAULT_CACHE_LIMIT,
        conflicts_with_all = ["dev", "no_harbour", "displays", "games", "figurehead"]
    )]
    pub cache_limit: u64,

    /// The helm that runs the game. By default the one next to the captain.
    #[arg(long, value_name = "PATH")]
    pub helm: Option<PathBuf>,

    /// Where players' input comes in as lines of text, as HOST:PORT, for
    /// playing without phones.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:1341")]
    pub input: String,

    /// harbour's URL, by default https://pg.deepcyber.de (ADR 46): the
    /// captain holds the players' phones, which find it through harbour,
    /// and logs in there with its key, which an admin entered for its
    /// installation. Over HTTPS, but on this host.
    #[arg(long, value_name = "URL", value_parser = harbour_url, conflicts_with = "dev")]
    pub harbour: Option<String>,

    /// Run without harbour: players play only through the input port, on
    /// the displays and games of --display, --game and --figurehead, which
    /// run it without harbour too.
    #[arg(long, conflicts_with_all = ["harbour", "dev"])]
    pub no_harbour: bool,

    /// Where sailors reach the captain in the LAN, as HOST:PORT, which
    /// harbour tells them. By default the address of the route to harbour,
    /// IPv6 first, with the port of --listen.
    #[arg(long, value_name = "HOST:PORT", value_parser = announced,
        conflicts_with_all = ["dev", "no_harbour", "displays", "games", "figurehead"])]
    pub announce: Option<String>,

    /// Where phones reach the captain in the LAN. By default the host of
    /// --announce, or in dev mode the address of the route to harbour.
    #[arg(long, value_name = "IP", value_parser = phones, conflicts_with = "no_harbour")]
    pub announce_phones: Option<IpAddr>,

    /// Dev mode (ADR 42), for writing games: harbour's URL, such as
    /// `https://pg.deepcyber.de`, where the captain opens a dev route for
    /// the phones, without an account; harbour's admins allow dev routes.
    /// The displays and the games are those of --display, --game and
    /// --figurehead, each game read anew when a lobby opens for it or a
    /// phone restarts it; sailors log in on this host, without TLS.
    #[arg(long, value_name = "URL", value_parser = harbour_url)]
    pub dev: Option<String>,

    /// Minutes from one sounding of the display to the next (ADR 36): while
    /// nothing is played, the crew draws a rectangle growing step by step
    /// in place of the figurehead, and the captain reads it back to find
    /// how many pixels the crew keeps recognisable. The first at start,
    /// another 10 seconds after sailors last came or went; 0 takes none.
    #[arg(long, value_name = "MINUTES", default_value_t = 15)]
    pub sound_every: u64,

    /// The share of a sprite's pixels, in percent, that must be ours for
    /// people to recognise it, as the soundings count it. By default what
    /// the perception test found (plan 0013 part 2).
    #[arg(long, value_name = "PERCENT", default_value_t = 35,
        value_parser = clap::value_parser!(u32).range(1..=100))]
    pub sound_threshold: u32,

    /// A file to write what the captain measures to, as lines of JSON, to
    /// read a game night afterwards (ADR 34): every phone, the game loop and
    /// every sailor, once a second or so. Appended to. By default none.
    #[arg(long, value_name = "FILE")]
    pub trace: Option<PathBuf>,

    /// The file with the captain's key, made at the first start; by default
    /// `$XDG_STATE_HOME/pixelgischt/captain.key`, or under
    /// `~/.local/state` without that variable; on macOS under
    /// `~/Library/Application Support`, on Windows under `%LOCALAPPDATA%`.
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

/// Reads `HOST:PORT` for sailors.
fn announced(value: &str) -> Result<String, String> {
    check_address(value)?;
    Ok(value.to_string())
}

/// Reads the phones' address: no link-local one, which phones reach only
/// with the interface named.
fn phones(value: &str) -> Result<IpAddr, String> {
    let ip: IpAddr = value.parse().map_err(|_| "not an IP address".to_string())?;
    if crate::position::link_local(ip) {
        return Err("a link-local address: phones do not reach it".into());
    }
    Ok(ip)
}

/// Reads `NAME=HOST:PORT`.
fn display(text: &str) -> Result<(String, String), String> {
    let (name, address) = text
        .split_once('=')
        .ok_or_else(|| "expected NAME=HOST:PORT".to_string())?;
    check_name(name)?;
    check_address(address)?;
    Ok((name.to_string(), address.to_string()))
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("{0}")]
    Displays(String),
    #[error("{0}")]
    Games(String),
    #[error("no place for the games' cache: set HOME (LOCALAPPDATA on Windows), or give --cache")]
    NoCache,
}

/// The games, as the options give them.
#[derive(Clone, Debug, PartialEq)]
pub struct Games {
    pub figurehead: PathBuf,
    /// By id: the name of each directory.
    pub offered: Vec<(String, PathBuf)>,
}

/// The figurehead where none is given.
const DEFAULT_FIGUREHEAD: &str = "games/tracer";

/// The most the games' cache holds where nothing else is given, in MiB
/// (ADR 44).
pub const DEFAULT_CACHE_LIMIT: u64 = 1024;

/// The games on offer where none are given.
const DEFAULT_GAMES: [&str; 3] = ["games/tracer", "games/pirates", "games/irrpixel"];

/// The display where none is given.
const DEFAULT_DISPLAY: (&str, &str) = ("drydock", "127.0.0.1:1337");

impl Config {
    /// The options with the defaults that depend on others (ADR 46): the
    /// default harbour, unless `--no-harbour`, `--dev`, `--display`,
    /// `--game` or `--figurehead` run the captain without; the default
    /// display without harbour. The phones' address is refused without
    /// harbour or dev mode.
    pub fn settled(mut self) -> Result<Config, String> {
        let local = self.no_harbour
            || !self.displays.is_empty()
            || !self.games.is_empty()
            || self.figurehead.is_some();
        if self.harbour.is_none() && self.dev.is_none() && !local {
            self.harbour = Some(pixelgischt::login::DEFAULT_HARBOUR.to_string());
        }
        if self.harbour.is_none() {
            if self.displays.is_empty() {
                self.displays = vec![(DEFAULT_DISPLAY.0.into(), DEFAULT_DISPLAY.1.into())];
            }
            if self.announce_phones.is_some() && self.dev.is_none() {
                return Err(
                    "--announce-phones is only for a captain with harbour or in dev \
                     mode; --display, --game and --figurehead run it without harbour"
                        .into(),
                );
            }
        }
        Ok(self)
    }

    /// How soundings go, as the options say.
    pub fn soundings(&self) -> crate::sounding::Rules {
        crate::sounding::Rules {
            threshold: f64::from(self.sound_threshold) / 100.0,
            every: (self.sound_every > 0)
                .then(|| std::time::Duration::from_secs(self.sound_every.saturating_mul(60))),
            ..crate::sounding::Rules::default()
        }
    }

    /// Where sailors log in: as given, or by default all addresses with
    /// harbour and this host only without.
    pub fn listen(&self) -> String {
        match (&self.given_listen, &self.harbour) {
            (Some(listen), _) => listen.clone(),
            (None, Some(_)) => "[::]:1339".into(),
            (None, None) => "127.0.0.1:1339".into(),
        }
    }

    /// The displays from `--display` as NAME and HOST:PORT, the first
    /// active at start. Checked: proper names, none twice.
    pub fn displays(&self) -> Result<Vec<(String, String)>, ConfigError> {
        check(&self.displays).map_err(ConfigError::Displays)?;
        Ok(self.displays.clone())
    }

    /// The figurehead and the games on offer without harbour: from the
    /// options where given, else the defaults. Checked: each id once.
    pub fn games(&self) -> Result<Games, ConfigError> {
        let figurehead = self
            .figurehead
            .clone()
            .unwrap_or_else(|| DEFAULT_FIGUREHEAD.into());
        let games = if self.games.is_empty() {
            DEFAULT_GAMES.iter().map(PathBuf::from).collect()
        } else {
            self.games.clone()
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

    /// Where the games from GitHub are kept: as given, or by default.
    pub fn cache(&self) -> Result<PathBuf, ConfigError> {
        if let Some(cache) = &self.cache {
            return Ok(cache.clone());
        }
        default_cache(Os::HERE, &places::env).ok_or(ConfigError::NoCache)
    }

    /// The most the games' cache may hold, in bytes; none for no limit.
    pub fn cache_limit(&self) -> Option<u64> {
        (self.cache_limit > 0).then(|| self.cache_limit.saturating_mul(1 << 20))
    }
}

/// The games' cache when no `--cache` is given: `games` in the captain's
/// cache directory on `os` ([`places::cache`]), with the environment
/// `var`.
pub fn default_cache(os: Os, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    Some(places::cache(os, var)?.join("games"))
}

fn check(displays: &[(String, String)]) -> Result<(), String> {
    if displays.is_empty() {
        return Err("no displays".into());
    }
    let mut names = BTreeSet::new();
    for (name, address) in displays {
        check_name(name)?;
        check_address(address)?;
        if !names.insert(name) {
            return Err(format!("display {name:?} is given twice"));
        }
    }
    Ok(())
}

/// harbour's URL, over HTTPS but on this host.
fn harbour_url(url: &str) -> Result<String, String> {
    pixelgischt::login::check_harbour_url(url).map(|()| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    /// The options settled; a refusal of either kind as an error.
    fn parse(args: &[&str]) -> Result<Config, String> {
        Config::try_parse_from(std::iter::once("captain").chain(args.iter().copied()))
            .map_err(|e| e.to_string())?
            .settled()
    }

    #[test]
    fn harbour_is_pg_deepcyber_de_unless_told_otherwise() {
        let config = parse(&[]).unwrap();
        assert_eq!(config.harbour.as_deref(), Some("https://pg.deepcyber.de"));
        assert!(config.displays.is_empty());
        assert_eq!(config.listen(), "[::]:1339");
        // The rest of an installation's captain needs no --harbour.
        let config = parse(&["--announce", "10.0.0.5:1339", "--cache", "/var/c"]).unwrap();
        assert_eq!(config.harbour.as_deref(), Some("https://pg.deepcyber.de"));
        // Without harbour: asked for, or by the options for it.
        for local in [
            &["--no-harbour"][..],
            &["--game", "games/tracer"],
            &["--figurehead", "games/tracer"],
            &["--display", "wall=wall:1"],
        ] {
            let config = parse(local).unwrap();
            assert_eq!(config.harbour, None, "{local:?}");
            assert_eq!(config.listen(), "127.0.0.1:1339", "{local:?}");
            assert!(!config.displays.is_empty(), "{local:?}");
        }
        // Dev mode has its harbour for the phones only.
        let dev = parse(&["--dev", "https://h.example"]).unwrap();
        assert_eq!(
            (dev.harbour, dev.dev.as_deref()),
            (None, Some("https://h.example"))
        );
        // Not both.
        assert!(parse(&["--no-harbour", "--harbour", "https://h.example"]).is_err());
        assert!(parse(&["--no-harbour", "--dev", "https://h.example"]).is_err());
        // What only harbour's captain takes.
        for wrong in [
            &["--no-harbour", "--announce", "10.0.0.5:1339"][..],
            &["--game", "g", "--cache", "/var/c"],
            &["--display", "a=b:1", "--cache-limit", "64"],
            &["--no-harbour", "--announce-phones", "10.0.0.5"],
        ] {
            assert!(parse(wrong).is_err(), "{wrong:?}");
        }
        let refused = parse(&["--game", "g", "--announce-phones", "10.0.0.5"]).unwrap_err();
        assert!(
            refused.contains("only for a captain with harbour or in dev mode"),
            "{refused}"
        );
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn the_games_say_their_tick_rate() {
        assert!(parse(&["--tick-rate", "30"]).is_err());
    }

    #[test]
    fn harbour_is_reached_over_https_but_on_this_host() {
        let config = parse(&["--harbour", "https://harbour.example.org"]).unwrap();
        assert_eq!(
            config.harbour.as_deref(),
            Some("https://harbour.example.org")
        );
        assert!(parse(&["--harbour", "http://127.0.0.1:8787"]).is_ok());
        assert!(parse(&["--harbour", "http://harbour.example.org"]).is_err());
    }

    #[test]
    fn without_harbour_the_defaults_fit_drydock() {
        let config = parse(&["--no-harbour"]).unwrap();
        assert_eq!(
            config.displays,
            [("drydock".to_string(), "127.0.0.1:1337".to_string())]
        );
        assert_eq!(config.listen(), "127.0.0.1:1339");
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
        assert_eq!(config.cache, None);
        assert_eq!(config.input, "127.0.0.1:1341");
        assert_eq!(config.harbour, None);
        assert_eq!(config.announce_phones, None);
        assert_eq!(config.key, None);
        assert_eq!(config.command, None);
        let rules = config.soundings();
        assert_eq!(rules.threshold, 0.35);
        assert_eq!(rules.every, Some(std::time::Duration::from_secs(900)));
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
            "--input",
            "0.0.0.0:3",
            "--trace",
            "/var/trace.jsonl",
            "--key",
            "/etc/captain.key",
            "--sound-every",
            "0",
            "--sound-threshold",
            "50",
        ])
        .unwrap();
        assert_eq!(
            config,
            Config {
                displays: vec![
                    ("wall".into(), "wall:1".into()),
                    ("hall-2".into(), "10.0.0.2:1234".into()),
                ],
                given_listen: Some("0.0.0.0:2".into()),
                games: vec!["pirates".into()],
                figurehead: Some("games/bow".into()),
                helm: Some("/opt/helm".into()),
                cache: None,
                cache_limit: DEFAULT_CACHE_LIMIT,
                input: "0.0.0.0:3".into(),
                harbour: None,
                no_harbour: false,
                announce: None,
                announce_phones: None,
                dev: None,
                trace: Some("/var/trace.jsonl".into()),
                key: Some("/etc/captain.key".into()),
                sound_every: 0,
                sound_threshold: 50,
                command: None,
            }
        );
        assert_eq!(config.soundings().every, None);
        assert_eq!(config.soundings().threshold, 0.5);
        for wrong in ["0", "101"] {
            assert!(parse(&["--sound-threshold", wrong]).is_err(), "{wrong}");
        }
        // The totals are harbour's to keep (ADR 43).
        assert!(parse(&["--stats", "/var/totals"]).is_err());
        assert_eq!(
            parse(&["--key", "k", "key"]).unwrap().command,
            Some(Command::Key)
        );
        // No trace unless asked for.
        assert_eq!(parse(&["--no-harbour"]).unwrap().trace, None);
        let harboured = parse(&[
            "--harbour",
            "https://h.example",
            "--announce-phones",
            "fd00::5",
        ])
        .unwrap();
        assert_eq!(harboured.harbour.as_deref(), Some("https://h.example"));
        assert_eq!(harboured.announce_phones, Some("fd00::5".parse().unwrap()));
        assert_eq!(harboured.announce, None);
    }

    #[test]
    fn dev_mode_takes_local_games_and_a_harbour_for_the_phones() {
        let config = parse(&[
            "--dev",
            "https://h.example",
            "--game",
            "mine/race",
            "--figurehead",
            "mine/bow",
            "--display",
            "drydock=127.0.0.1:1337",
            "--announce-phones",
            "192.168.1.5",
        ])
        .unwrap();
        assert_eq!(config.dev.as_deref(), Some("https://h.example"));
        assert_eq!(
            config.games().unwrap().figurehead,
            PathBuf::from("mine/bow")
        );
        // Sailors on this host only.
        assert_eq!(config.listen(), "127.0.0.1:1339");
        assert!(parse(&["--dev", "http://h.example"]).is_err());
        assert!(
            parse(&[
                "--dev",
                "https://h.example",
                "--harbour",
                "https://h.example"
            ])
            .is_err()
        );
        // The phones' address wants harbour or dev mode.
        assert!(parse(&["--no-harbour", "--announce-phones", "192.168.1.5"]).is_err());
        // What only an installation's captain has.
        assert!(parse(&["--dev", "https://h.example", "--announce", "10.0.0.1:1339"]).is_err());
        assert!(parse(&["--dev", "https://h.example", "--cache", "/var/cache"]).is_err());
    }

    #[test]
    fn with_harbour_sailors_log_in_from_the_lan() {
        assert_eq!(
            parse(&["--harbour", "https://h.example"]).unwrap().listen(),
            "[::]:1339"
        );
        assert_eq!(
            parse(&["--harbour", "https://h.example", "--listen", "10.0.0.5:2"])
                .unwrap()
                .listen(),
            "10.0.0.5:2"
        );
        assert_eq!(
            parse(&["--no-harbour", "--listen", "[::]:2"])
                .unwrap()
                .listen(),
            "[::]:2"
        );
    }

    #[test]
    fn where_sailors_and_phones_reach_the_captain() {
        // Found from the route to harbour when not given.
        let config = parse(&["--harbour", "https://h.example"]).unwrap();
        assert_eq!((config.announce, config.announce_phones), (None, None));
        let config = parse(&[
            "--harbour",
            "https://h.example",
            "--announce",
            "[fd00::5]:1339",
        ])
        .unwrap();
        assert_eq!(config.announce.as_deref(), Some("[fd00::5]:1339"));
        assert!(
            parse(&[
                "--harbour",
                "https://h.example",
                "--announce",
                "captain.lan:1339"
            ])
            .is_ok()
        );
        for bad in ["10.0.0.5", "[fe80::1]:1339", "10.0.0.5:0"] {
            assert!(
                parse(&["--harbour", "https://h.example", "--announce", bad]).is_err(),
                "{bad}"
            );
        }
        for bad in ["nonsense", "fe80::1", "169.254.0.1", "10.0.0.5:1"] {
            assert!(
                parse(&["--harbour", "https://h.example", "--announce-phones", bad]).is_err(),
                "{bad}"
            );
        }
        // Only with harbour, which tells them.
        assert!(parse(&["--no-harbour", "--announce", "10.0.0.5:1339"]).is_err());
        assert!(parse(&["--no-harbour", "--announce-phones", "10.0.0.5"]).is_err());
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
        assert_eq!(
            parse(&["--display", "a=[fd00::5]:1337"]).unwrap().displays,
            pairs(&[("a", "[fd00::5]:1337")])
        );
        assert!(parse(&["--display", "a=[fe80::1]:1337"]).is_err());
        assert!(parse(&["--display", "a=x"]).is_err());
        // With harbour, the displays come from there.
        assert!(
            parse(&[
                "--display",
                "a=x:1",
                "--harbour",
                "https://h",
                "--announce-phones",
                "10.0.0.1"
            ])
            .is_err()
        );
    }

    #[test]
    fn games_from_options() {
        let games = parse(&[
            "--game",
            "x/duel",
            "--game",
            "/opt/pirates",
            "--figurehead",
            "y",
        ])
        .unwrap()
        .games()
        .unwrap();
        assert_eq!(games.figurehead, PathBuf::from("y"));
        assert_eq!(
            games.offered,
            [
                ("duel".to_string(), PathBuf::from("x/duel")),
                ("pirates".to_string(), PathBuf::from("/opt/pirates")),
            ]
        );
        let twice = parse(&["--game", "a/race", "--game", "b/race"]).unwrap();
        assert!(matches!(twice.games(), Err(ConfigError::Games(_))));
        let nameless = parse(&["--game", "/"]).unwrap();
        assert!(matches!(nameless.games(), Err(ConfigError::Games(_))));
        // The file is gone.
        assert!(parse(&["--config", "captain.toml"]).is_err());
    }

    #[test]
    fn with_harbour_the_games_come_from_there() {
        let harbour = ["--harbour", "https://h.example"];
        for own in [["--game", "games/tracer"], ["--figurehead", "games/tracer"]] {
            assert!(
                parse(&[&harbour[..], &own[..]].concat()).is_err(),
                "{own:?}"
            );
        }
        let config = parse(&[&harbour[..], &["--cache", "/var/cache/games"][..]].concat()).unwrap();
        assert_eq!(config.cache().unwrap(), PathBuf::from("/var/cache/games"));
        // Only with harbour, whose games it keeps.
        assert!(parse(&["--no-harbour", "--cache", "/var/cache/games"]).is_err());
    }

    #[test]
    fn the_cache_has_a_limit() {
        let harbour = ["--harbour", "https://h.example"];
        let config = parse(&harbour).unwrap();
        assert_eq!(config.cache_limit(), Some(1024 << 20));
        let config = parse(&[&harbour[..], &["--cache-limit", "64"][..]].concat()).unwrap();
        assert_eq!(config.cache_limit(), Some(64 << 20));
        let config = parse(&[&harbour[..], &["--cache-limit", "0"][..]].concat()).unwrap();
        assert_eq!(config.cache_limit(), None);
        // Only with harbour, whose games it keeps; a number of MiB.
        assert!(parse(&["--no-harbour", "--cache-limit", "64"]).is_err());
        assert!(parse(&[&harbour[..], &["--cache-limit", "-1"][..]].concat()).is_err());
        assert!(parse(&[&harbour[..], &["--cache-limit", "1G"][..]].concat()).is_err());
    }

    #[test]
    fn the_cache_by_default() {
        let home = |name: &str| (name == "HOME").then(|| "/home/anna".to_string());
        assert_eq!(
            default_cache(Os::Unix, &home),
            Some(
                ["/home/anna", ".cache", "pixelgischt", "games"]
                    .iter()
                    .collect()
            )
        );
        assert_eq!(
            default_cache(Os::Mac, &home),
            Some(
                ["/home/anna", "Library", "Caches", "pixelgischt", "games"]
                    .iter()
                    .collect()
            )
        );
        assert_eq!(default_cache(Os::Windows, &home), None);
        assert_eq!(default_cache(Os::Unix, &|_| None), None);
    }
}
