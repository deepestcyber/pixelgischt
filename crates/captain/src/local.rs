//! The games of a captain without harbour, or in dev mode: from
//! directories, each with a `pixelgischt.toml`. In dev mode (ADR 42) they
//! are read anew when a lobby opens or a phone restarts a game.

use pixelgischt::manifest::Manifest;
use pixelgischt::quarters::Offering;

use crate::config::Games;
use crate::quarters::Berth;

/// The games on offer, read from their directories; why not, for the
/// first that does not read.
pub fn read(games: &Games) -> Result<Vec<Berth>, String> {
    games
        .offered
        .iter()
        .map(|(id, dir)| {
            let wrong = |e: &dyn std::fmt::Display| format!("reading game {}: {e}", dir.display());
            let manifest = Manifest::read(dir).map_err(|e| wrong(&e))?;
            let about = manifest.about(dir).map_err(|e| wrong(&e))?;
            let settings = manifest.offered_settings();
            Ok(Berth {
                offering: Offering {
                    id: id.clone(),
                    name: manifest.name,
                    players: manifest.players,
                    late: manifest.late,
                    settings,
                    source: None,
                },
                dir: dir.clone(),
                about,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn shipped(id: &str) -> (String, PathBuf) {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../games")
            .join(id);
        (id.to_string(), dir)
    }

    #[test]
    fn reads_the_games_from_their_directories() {
        let games = Games {
            figurehead: shipped("tracer").1,
            offered: vec![shipped("tracer"), shipped("pirates")],
        };
        let berths = read(&games).unwrap();
        assert_eq!(
            berths
                .iter()
                .map(|b| b.offering.id.as_str())
                .collect::<Vec<_>>(),
            ["tracer", "pirates"]
        );
        assert_eq!(berths[1].offering.name, "Pixel Pirates");
        assert!(!berths[1].offering.settings.is_empty());
    }

    #[test]
    fn says_which_game_does_not_read() {
        let games = Games {
            figurehead: shipped("tracer").1,
            offered: vec![shipped("tracer"), ("gone".into(), "/nowhere/gone".into())],
        };
        let why = read(&games).unwrap_err();
        assert!(why.contains("/nowhere/gone"), "{why}");
    }
}
