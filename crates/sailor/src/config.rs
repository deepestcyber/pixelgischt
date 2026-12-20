//! Command line options.

use std::path::PathBuf;
use std::str::FromStr;

use clap::{ArgGroup, Parser};
use pixelgischt::login::{PIN, read_pin};
use pixelgischt::protocol::{check_gang, check_sailor_name};

/// Writes sprites to a Pixelflut display.
#[derive(Debug, PartialEq, Parser)]
#[command(version, group(ArgGroup::new("trust").args(["pin", "plain"])))]
pub struct Config {
    /// Place a sprite from a PNG file at X,Y on the display (top-left corner;
    /// may be negative or reach beyond the display). Repeatable.
    #[arg(
        long = "sprite",
        value_name = "FILE@X,Y",
        requires = "display",
        conflicts_with_all = ["captain", "harbour"]
    )]
    pub sprites: Vec<Placement>,

    /// The Pixelflut display, as HOST:PORT.
    #[arg(
        long,
        value_name = "HOST:PORT",
        requires = "sprites",
        conflicts_with_all = ["captain", "harbour"]
    )]
    pub display: Option<String>,

    /// Follow the captain that harbour names at this URL, such as
    /// `https://harbour.example.org/api/crew/hall`: harbour says where the
    /// captain is and the pin of its key, before each login, so the sailor
    /// follows the captain wherever it goes. Talks to the captain over TLS.
    /// Harbour's address alone follows the installation its admins chose
    /// as the default (ADR 46). Without this, --captain or --display, the
    /// default installation of https://pg.deepcyber.de.
    #[arg(
        long,
        value_name = "URL",
        conflicts_with_all = ["captain", "velocity"],
        value_parser = harbour_url
    )]
    pub harbour: Option<String>,

    /// Follow the captain at HOST:PORT instead: it says where the display is
    /// and what to draw. Needs --pin, or --plain.
    #[arg(
        long,
        value_name = "HOST:PORT",
        conflicts_with = "velocity",
        requires = "trust"
    )]
    pub captain: Option<String>,

    /// The captain's pin, which it logs at its start: the sailor talks to it
    /// over TLS and takes it only with the key the pin names.
    #[arg(
        long,
        value_name = "sha256:HEX",
        value_parser = read_pin,
        requires = "captain",
        conflicts_with_all = ["display", "sprites", "harbour"]
    )]
    pub pin: Option<[u8; PIN]>,

    /// Talk to the captain without TLS, for development: anyone in between
    /// could pose as the captain.
    // clap does not hold `requires` up against what conflicts with the
    // required option, so the conflicts are named too, here and for --pin.
    #[arg(long, requires = "captain", conflicts_with_all = ["display", "sprites", "harbour"])]
    pub plain: bool,

    /// The sailor's name, which the captain counts its pixels under and
    /// shows in public: letters, digits, -, _ and ., at most 24. Only for
    /// following a captain.
    #[arg(
        long,
        default_value = "anonymous",
        value_parser = parse_name
    )]
    pub name: String,

    /// The gang the sailor sails in, whose pixels its own count for too
    /// (ADR 43): as a name. Anyone naming a gang sails in it. Only for
    /// following a captain.
    #[arg(long, value_name = "NAME", value_parser = parse_gang)]
    pub gang: Option<String>,

    /// Connections to open to the display. A display may allow only one per
    /// host; the sailor goes on with those that work.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=64))]
    pub connections: u32,

    /// For testing: move every sprite at VX,VY pixels per second, bouncing at
    /// the display's edges, re-rendering as it goes.
    // Hyphen values: velocities may be negative, as in `--velocity -40,10`.
    #[arg(
        long,
        value_name = "VX,VY",
        value_parser = parse_velocity,
        allow_hyphen_values = true
    )]
    pub velocity: Option<(f64, f64)>,

    /// How often moving sprites are moved and re-rendered, per second.
    #[arg(long, default_value_t = 60, value_parser = clap::value_parser!(u32).range(1..=1000))]
    pub frame_rate: u32,

    /// Seed for the order of pixels in the broadsides [default: random,
    /// printed at start].
    #[arg(long)]
    pub seed: Option<u64>,
}

/// A sprite file and where to put it, as `FILE@X,Y`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Placement {
    pub path: PathBuf,
    pub x: i32,
    pub y: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PlacementError {
    #[error("expected FILE@X,Y")]
    Shape,
    #[error("X and Y must be whole numbers")]
    Number,
}

impl FromStr for Placement {
    type Err = PlacementError;

    fn from_str(value: &str) -> Result<Placement, PlacementError> {
        // The last `@` separates, so file names may contain `@`.
        let (path, position) = value.rsplit_once('@').ok_or(PlacementError::Shape)?;
        let (x, y) = position.split_once(',').ok_or(PlacementError::Shape)?;
        if path.is_empty() {
            return Err(PlacementError::Shape);
        }
        let number = |s: &str| s.trim().parse().map_err(|_| PlacementError::Number);
        Ok(Placement {
            path: PathBuf::from(path),
            x: number(x)?,
            y: number(y)?,
        })
    }
}

fn parse_gang(value: &str) -> Result<String, String> {
    // Empty is no gang in `Hello`; here it is a mistake.
    if value.is_empty() {
        return Err("a gang needs a name".into());
    }
    check_gang(value)?;
    Ok(value.to_string())
}

fn parse_name(value: &str) -> Result<String, String> {
    check_sailor_name(value)?;
    Ok(value.to_string())
}

fn parse_velocity(value: &str) -> Result<(f64, f64), String> {
    let (x, y) = value.split_once(',').ok_or("expected VX,VY")?;
    let number = |s: &str| {
        s.trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .ok_or_else(|| "VX and VY must be numbers".to_string())
    };
    Ok((number(x)?, number(y)?))
}

/// harbour's URL, over HTTPS but on this host; harbour's address alone,
/// without a path, stands for its default installation's crew (ADR 46).
fn harbour_url(url: &str) -> Result<String, String> {
    pixelgischt::login::check_harbour_url(url)?;
    Ok(crew_url(url))
}

/// The crew's URL of `url`: as given with a path, else its default
/// installation's, `/api/crew`.
fn crew_url(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.find('/').map_or("", |at| &rest[at..]);
    if path.trim_end_matches('/').is_empty() {
        format!("{}/api/crew", url.trim_end_matches('/'))
    } else {
        url.to_string()
    }
}

impl Config {
    /// The options with the defaults that depend on others: a sailor told
    /// neither a captain nor a display follows the default installation
    /// of the default harbour (ADR 46).
    pub fn settled(mut self) -> Config {
        if self.harbour.is_none() && self.captain.is_none() && self.display.is_none() {
            self.harbour = Some(crew_url(pixelgischt::login::DEFAULT_HARBOUR));
        }
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("sailor").chain(args.iter().copied()))
            .map(Config::settled)
    }

    #[test]
    fn without_a_course_the_default_installation_of_pg_deepcyber_de() {
        let config = parse(&["--name", "deck"]).unwrap();
        assert_eq!(
            config.harbour.as_deref(),
            Some("https://pg.deepcyber.de/api/crew")
        );
        assert_eq!(config.name, "deck");
        assert_eq!(
            parse(&[]).unwrap().harbour.as_deref(),
            Some("https://pg.deepcyber.de/api/crew")
        );
        // A gang and the rest go with it.
        assert!(parse(&["--gang", "galley", "--connections", "4"]).is_ok());
    }

    #[test]
    fn harbours_address_alone_follows_its_default_installation() {
        for (given, followed) in [
            ("https://h.example", "https://h.example/api/crew"),
            ("https://h.example/", "https://h.example/api/crew"),
            ("https://h.example:8443", "https://h.example:8443/api/crew"),
            ("http://127.0.0.1:8787", "http://127.0.0.1:8787/api/crew"),
            (
                "https://h.example/api/crew/hall",
                "https://h.example/api/crew/hall",
            ),
            ("https://h.example/api/crew", "https://h.example/api/crew"),
        ] {
            assert_eq!(
                parse(&["--harbour", given]).unwrap().harbour.as_deref(),
                Some(followed),
                "{given}"
            );
        }
    }

    fn placement(path: &str, x: i32, y: i32) -> Placement {
        Placement {
            path: PathBuf::from(path),
            x,
            y,
        }
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn parses_placements() {
        assert_eq!("ship.png@10,20".parse(), Ok(placement("ship.png", 10, 20)));
        assert_eq!("a@b.png@-5, 7".parse(), Ok(placement("a@b.png", -5, 7)));
    }

    #[test]
    fn bad_placements() {
        for (bad, err) in [
            ("ship.png", PlacementError::Shape),
            ("ship.png@10", PlacementError::Shape),
            ("@1,2", PlacementError::Shape),
            ("ship.png@x,2", PlacementError::Number),
            ("ship.png@1,2,3", PlacementError::Number),
            ("ship.png@1.5,2", PlacementError::Number),
        ] {
            assert_eq!(bad.parse::<Placement>(), Err(err), "{bad}");
        }
    }

    #[test]
    fn sprites_are_repeatable_and_required() {
        let config = parse(&[
            "--display",
            "d:1",
            "--sprite",
            "a.png@0,0",
            "--sprite",
            "b.png@1,2",
        ])
        .unwrap();
        assert_eq!(
            config.sprites,
            [placement("a.png", 0, 0), placement("b.png", 1, 2)]
        );
        assert!(parse(&["--display", "d:1"]).is_err());
    }

    #[test]
    fn display_is_required_and_connections_default_to_one() {
        assert!(parse(&["--sprite", "a.png@0,0"]).is_err());
        assert!(parse(&["--display", "d:1"]).is_err());
        let config = parse(&["--sprite", "a.png@0,0", "--display", "wall.example:1234"]).unwrap();
        assert_eq!(config.display.as_deref(), Some("wall.example:1234"));
        assert_eq!(config.connections, 1);
        assert_eq!(config.seed, None);
    }

    #[test]
    fn the_captain_replaces_sprites_and_display() {
        let config = parse(&["--captain", "ship:1339", "--plain", "--connections", "2"]).unwrap();
        assert_eq!(config.captain.as_deref(), Some("ship:1339"));
        assert_eq!((config.display, config.sprites), (None, vec![]));
        assert_eq!(config.name, "anonymous");
        assert!(config.plain && config.pin.is_none());
        assert!(parse(&["--captain", "c:1", "--plain", "--display", "d:1"]).is_err());
        assert!(parse(&["--captain", "c:1", "--plain", "--sprite", "a.png@0,0"]).is_err());
        assert!(parse(&["--captain", "c:1", "--plain", "--velocity", "1,1"]).is_err());
    }

    #[test]
    fn harbour_names_the_captain() {
        let url = "https://h.example/api/crew/hall";
        let config = parse(&["--harbour", url, "--name", "deck"]).unwrap();
        assert_eq!(config.harbour.as_deref(), Some(url));
        assert_eq!(
            (config.captain, config.pin, config.plain),
            (None, None, false)
        );
        assert!(parse(&["--harbour", url, "--captain", "c:1", "--plain"]).is_err());
        assert!(parse(&["--harbour", url, "--plain"]).is_err());
        assert!(parse(&["--harbour", url, "--display", "d:1"]).is_err());
        assert!(parse(&["--harbour", url, "--sprite", "a.png@0,0"]).is_err());
        assert!(parse(&["--harbour", url, "--velocity", "1,1"]).is_err());
        // Plain HTTP only on this host: the pin comes that way.
        assert!(parse(&["--harbour", "http://h.example/api/crew/hall"]).is_err());
        assert!(parse(&["--harbour", "http://127.0.0.1:8787/api/crew/hall"]).is_ok());
    }

    #[test]
    fn the_captain_is_pinned_or_plain_by_choice() {
        let pin = format!("sha256:{}", "ab".repeat(32));
        let config = parse(&["--captain", "c:1", "--pin", &pin]).unwrap();
        assert_eq!(config.pin, Some([0xab; 32]));
        assert!(!config.plain);
        // One or the other, and only with a captain.
        assert!(parse(&["--captain", "c:1"]).is_err());
        assert!(parse(&["--captain", "c:1", "--pin", &pin, "--plain"]).is_err());
        assert!(parse(&["--captain", "c:1", "--pin", "sha256:ab"]).is_err());
        assert!(parse(&["--captain", "c:1", "--pin", &"ab".repeat(32)]).is_err());
        let drawing = ["--sprite", "a.png@0,0", "--display", "d:1"];
        assert!(parse(&[&drawing[..], &["--plain"]].concat()).is_err());
        assert!(parse(&[&drawing[..], &["--pin", &pin]].concat()).is_err());
    }

    #[test]
    fn names_are_checked() {
        let config = parse(&["--captain", "c:1", "--plain", "--name", "deck-7"]).unwrap();
        assert_eq!(config.name, "deck-7");
        assert!(parse(&["--captain", "c:1", "--plain", "--name", "two words"]).is_err());
        assert!(parse(&["--captain", "c:1", "--plain", "--name", ""]).is_err());
        assert_eq!(config.gang, None);
        let long = "n".repeat(25);
        assert!(parse(&["--captain", "c:1", "--plain", "--name", &long]).is_err());
    }

    #[test]
    fn a_gang_is_named_as_a_sailor() {
        let at = ["--captain", "c:1", "--plain"];
        let config = parse(&[&at[..], &["--gang", "galley"]].concat()).unwrap();
        assert_eq!(config.gang.as_deref(), Some("galley"));
        for bad in ["", "two words", &"n".repeat(25)] {
            assert!(
                parse(&[&at[..], &["--gang", bad]].concat()).is_err(),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn connections_are_bounded() {
        let with = |n: &str| {
            parse(&[
                "--sprite",
                "a.png@0,0",
                "--display",
                "d:1",
                "--connections",
                n,
            ])
        };
        assert_eq!(with("8").unwrap().connections, 8);
        assert!(with("0").is_err());
        assert!(with("65").is_err());
    }

    #[test]
    fn velocity_and_frame_rate() {
        let with = |extra: &[&str]| {
            let mut args = vec!["--sprite", "a.png@0,0", "--display", "d:1"];
            args.extend_from_slice(extra);
            parse(&args)
        };
        let config = with(&[]).unwrap();
        assert_eq!(config.velocity, None);
        assert_eq!(config.frame_rate, 60);
        let config = with(&["--velocity", "-40, 2.5", "--frame-rate", "30"]).unwrap();
        assert_eq!(config.velocity, Some((-40.0, 2.5)));
        assert_eq!(config.frame_rate, 30);
        for bad in ["1", "1,2,3", "x,1", "1,inf", "NaN,0"] {
            assert!(parse_velocity(bad).is_err(), "{bad}");
        }
        assert!(with(&["--frame-rate", "0"]).is_err());
        assert!(with(&["--frame-rate", "1001"]).is_err());
    }
}
