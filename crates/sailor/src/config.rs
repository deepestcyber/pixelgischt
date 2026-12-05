//! Command line options.

use std::path::PathBuf;
use std::str::FromStr;

use clap::Parser;

/// Writes sprites to a Pixelflut display.
#[derive(Debug, PartialEq, Eq, Parser)]
#[command(version)]
pub struct Config {
    /// Place a sprite from a PNG file at X,Y on the display (top-left corner;
    /// may be negative or reach beyond the display). Repeatable.
    #[arg(long = "sprite", value_name = "FILE@X,Y", required = true)]
    pub sprites: Vec<Placement>,

    /// The Pixelflut display, as HOST:PORT.
    #[arg(long, value_name = "HOST:PORT")]
    pub display: String,

    /// Connections to open to the display. A display may allow only one per
    /// host; the sailor goes on with those that work.
    #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=64))]
    pub connections: u32,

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

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("sailor").chain(args.iter().copied()))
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
        let config = parse(&["--sprite", "a.png@0,0", "--display", "wall.example:1234"]).unwrap();
        assert_eq!(config.display, "wall.example:1234");
        assert_eq!(config.connections, 1);
        assert_eq!(config.seed, None);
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
}
