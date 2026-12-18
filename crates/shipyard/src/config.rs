//! shipyard's command line, and what each child gets of it.

use std::ffi::OsString;
use std::net::IpAddr;
use std::path::{Path, PathBuf};

use clap::Parser;

/// Our harbour, which allows dev routes.
pub const DEFAULT_HARBOUR: &str = "https://pg.deepcyber.de";

/// Plays games in development with phones: drydock, the captain in dev
/// mode and sailors, on this machine.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// The games to play: directories, each with a `pixelgischt.toml`.
    /// Their files are read anew each time a lobby opens or a phone
    /// restarts the game.
    #[arg(required = true, value_name = "GAME_DIR")]
    pub games: Vec<PathBuf>,

    /// The game shown while nothing is played. By default the first game.
    #[arg(long, value_name = "DIRECTORY")]
    pub figurehead: Option<PathBuf>,

    /// harbour, where the captain opens a dev route for the phones; its
    /// admins allow dev routes.
    #[arg(long, value_name = "URL", default_value = DEFAULT_HARBOUR, value_parser = harbour_url)]
    pub harbour: String,

    /// The fog on drydock, as drydock takes it: DENSITY for the whole
    /// display, or X,Y,WIDTH,HEIGHT,DENSITY for an area; repeat for
    /// several.
    #[arg(
        long,
        value_name = "SPEC",
        default_value = "1",
        conflicts_with = "clear"
    )]
    pub fog: Vec<String>,

    /// No fog.
    #[arg(long)]
    pub clear: bool,

    /// The display's width, in pixels.
    #[arg(long, default_value_t = 1920)]
    pub width: u32,

    /// The display's height, in pixels.
    #[arg(long, default_value_t = 1080)]
    pub height: u32,

    /// drydock without its window; SCREENSHOT on its control port shows
    /// what is drawn.
    #[arg(long)]
    pub headless: bool,

    /// How many sailors draw.
    #[arg(long, default_value_t = 2, value_parser = clap::value_parser!(u32).range(1..=16))]
    pub sailors: u32,

    /// Where the phones reach the captain in the LAN. By default the
    /// address of the route to harbour, which the captain finds.
    #[arg(long, value_name = "IP")]
    pub announce_phones: Option<IpAddr>,

    /// The first of the ports on this host: drydock's Pixelflut on it, its
    /// control on the next, the captain's sailors on the one after, its
    /// input two further.
    #[arg(long, default_value_t = 1337, value_parser = clap::value_parser!(u16).range(1..=65530))]
    pub port: u16,

    /// Where drydock, captain, helm and sailor are. By default beside
    /// shipyard.
    #[arg(long, value_name = "DIRECTORY")]
    pub bin: Option<PathBuf>,
}

/// The ports on this host, from [`Config::port`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ports {
    pub display: u16,
    pub control: u16,
    pub sailors: u16,
    pub input: u16,
}

fn harbour_url(url: &str) -> Result<String, String> {
    pixelgischt::login::check_harbour_url(url).map(|()| url.to_string())
}

impl Config {
    pub fn ports(&self) -> Ports {
        Ports {
            display: self.port,
            control: self.port + 1,
            sailors: self.port + 2,
            input: self.port + 4,
        }
    }

    /// The binary `name`, in `--bin` or beside shipyard at `own`.
    pub fn binary(&self, own: &Path, name: &str) -> PathBuf {
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        match &self.bin {
            Some(dir) => dir.join(file),
            None => own.with_file_name(file),
        }
    }

    /// drydock's arguments.
    pub fn drydock(&self) -> Vec<OsString> {
        let ports = self.ports();
        let mut args: Vec<OsString> = vec![
            "--width".into(),
            self.width.to_string().into(),
            "--height".into(),
            self.height.to_string().into(),
            "--listen".into(),
            format!("127.0.0.1:{}", ports.display).into(),
            "--control".into(),
            format!("127.0.0.1:{}", ports.control).into(),
        ];
        if self.headless {
            args.push("--headless".into());
        }
        if !self.clear {
            for spec in &self.fog {
                args.push("--fog".into());
                args.push(spec.into());
            }
        }
        args
    }

    /// The captain's arguments: dev mode, the games, drydock as its
    /// display.
    pub fn captain(&self) -> Vec<OsString> {
        let ports = self.ports();
        let mut args: Vec<OsString> = vec![
            "--dev".into(),
            self.harbour.clone().into(),
            "--display".into(),
            format!("drydock=127.0.0.1:{}", ports.display).into(),
            "--listen".into(),
            format!("127.0.0.1:{}", ports.sailors).into(),
            "--input".into(),
            format!("127.0.0.1:{}", ports.input).into(),
            "--figurehead".into(),
            self.figurehead
                .clone()
                .unwrap_or_else(|| self.games[0].clone())
                .into(),
        ];
        for game in &self.games {
            args.push("--game".into());
            args.push(game.into());
        }
        if let Some(ip) = self.announce_phones {
            args.push("--announce-phones".into());
            args.push(ip.to_string().into());
        }
        args
    }

    /// Sailor `n`'s arguments, from 1.
    pub fn sailor(&self, n: u32) -> Vec<OsString> {
        vec![
            "--captain".into(),
            format!("127.0.0.1:{}", self.ports().sailors).into(),
            "--plain".into(),
            "--name".into(),
            format!("shipyard-{n}").into(),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("shipyard").chain(args.iter().copied()))
    }

    fn strings(args: Vec<OsString>) -> Vec<String> {
        args.into_iter()
            .map(|a| a.into_string().expect("plain text"))
            .collect()
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn it_wants_a_game_and_takes_harbour_over_https() {
        assert!(parse(&[]).is_err());
        let config = parse(&["mine/race"]).expect("one game");
        assert_eq!(config.harbour, DEFAULT_HARBOUR);
        assert!(parse(&["mine/race", "--harbour", "http://h.example"]).is_err());
        assert!(parse(&["mine/race", "--harbour", "http://127.0.0.1:8787"]).is_ok());
        assert!(parse(&["mine/race", "--sailors", "0"]).is_err());
        assert!(parse(&["mine/race", "--clear", "--fog", "2"]).is_err());
    }

    #[test]
    fn each_child_gets_its_part() {
        let config = parse(&["mine/race", "mine/duel"]).expect("two games");
        assert_eq!(
            strings(config.drydock()),
            [
                "--width",
                "1920",
                "--height",
                "1080",
                "--listen",
                "127.0.0.1:1337",
                "--control",
                "127.0.0.1:1338",
                "--fog",
                "1"
            ]
        );
        assert_eq!(
            strings(config.captain()),
            [
                "--dev",
                DEFAULT_HARBOUR,
                "--display",
                "drydock=127.0.0.1:1337",
                "--listen",
                "127.0.0.1:1339",
                "--input",
                "127.0.0.1:1341",
                "--figurehead",
                "mine/race",
                "--game",
                "mine/race",
                "--game",
                "mine/duel"
            ]
        );
        assert_eq!(
            strings(config.sailor(2)),
            [
                "--captain",
                "127.0.0.1:1339",
                "--plain",
                "--name",
                "shipyard-2"
            ]
        );
    }

    #[test]
    fn the_options_reach_the_children() {
        let config = parse(&[
            "mine/race",
            "--figurehead",
            "mine/bow",
            "--harbour",
            "https://h.example",
            "--fog",
            "0,0,960,1080,3",
            "--fog",
            "0.5",
            "--width",
            "640",
            "--height",
            "480",
            "--headless",
            "--announce-phones",
            "192.168.1.5",
            "--port",
            "4000",
        ])
        .expect("options");
        let drydock = strings(config.drydock());
        assert_eq!(
            drydock[4..],
            [
                "--listen",
                "127.0.0.1:4000",
                "--control",
                "127.0.0.1:4001",
                "--headless",
                "--fog",
                "0,0,960,1080,3",
                "--fog",
                "0.5"
            ]
        );
        assert_eq!(drydock[1], "640");
        let captain = strings(config.captain());
        assert_eq!(captain[1], "https://h.example");
        assert_eq!(captain[3], "drydock=127.0.0.1:4000");
        assert_eq!(captain[5], "127.0.0.1:4002");
        assert_eq!(captain[7], "127.0.0.1:4004");
        assert_eq!(captain[9], "mine/bow");
        assert_eq!(captain[12..], ["--announce-phones", "192.168.1.5"]);
        assert_eq!(strings(config.sailor(1))[1], "127.0.0.1:4002");
        // No fog.
        let clear = parse(&["mine/race", "--clear"]).expect("clear");
        assert!(!strings(clear.drydock()).contains(&"--fog".to_string()));
    }

    #[test]
    fn the_binaries_are_beside_shipyard_or_where_given() {
        let own = Path::new("/opt/pg/shipyard");
        let suffix = std::env::consts::EXE_SUFFIX;
        let config = parse(&["mine/race"]).expect("a game");
        assert_eq!(
            config.binary(own, "captain"),
            PathBuf::from(format!("/opt/pg/captain{suffix}"))
        );
        let config = parse(&["mine/race", "--bin", "/usr/lib/pg"]).expect("a game");
        assert_eq!(
            config.binary(own, "sailor"),
            PathBuf::from(format!("/usr/lib/pg/sailor{suffix}"))
        );
    }
}
