//! The games on offer (ADR 30): admins enter them by their GitHub
//! reference, `owner/repo[/path][@ref]` (ADR 14), each either pinned to
//! the commit it had when entered or moved, or following its branch or
//! tag. harbour loads each entry when it is entered or checked again, reads
//! its manifest and keeps the game's name and players; an entry whose game
//! does not load is refused. It loads into a directory of its own and
//! removes it afterwards: harbour serves no games.
//!
//! Every entry is on offer at every installation, unless hidden. Each
//! installation may mark one entry as its figurehead (ADR 32), hidden or
//! not.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use pixelgischt::games::{Games, Listed};
use pixelgischt::loader::{Loader, LoaderError, Reference};
use pixelgischt::login::hex;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::db::{Database, DbError};
use crate::installations::Id;

/// Entries, at most.
pub const MAX_GAMES: usize = 200;

#[derive(Debug, thiserror::Error)]
pub enum GameError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("{0}")]
    Reference(String),
    #[error("{0} names a commit, which does not move: enter it pinned")]
    FollowsCommit(String),
    #[error("the game does not load: {0}")]
    Load(#[from] LoaderError),
    #[error("there is an entry for {0} already")]
    Taken(String),
    #[error("there is no such entry")]
    Unknown,
    #[error("there are {MAX_GAMES} entries already")]
    Full,
    #[error("there is no installation {0:?}")]
    NoInstallation(String),
}

impl From<rusqlite::Error> for GameError {
    fn from(e: rusqlite::Error) -> Self {
        GameError::Db(e.into())
    }
}

/// An entry as harbour keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub id: i64,
    /// As entered: `owner/repo[/path][@ref]`.
    pub reference: String,
    /// Whether it follows its branch or tag; else it is pinned to `commit`.
    pub following: bool,
    /// The commit it was loaded at last.
    pub commit: String,
    /// What the manifest said then.
    pub name: String,
    pub players: [u32; 2],
    pub hidden: bool,
    /// When it was loaded last, in seconds since the Unix epoch.
    pub checked: i64,
}

impl Entry {
    /// What the captain loads: the commit for a pinned entry, the
    /// reference as entered for one that follows.
    pub fn to_load(&self) -> String {
        if self.following {
            return self.reference.clone();
        }
        match Reference::parse(&self.reference) {
            Ok(reference) => reference.at_commit(&self.commit).to_string(),
            // Every reference kept was read when entered.
            Err(_) => self.reference.clone(),
        }
    }

    /// The commit, short, as GitHub shows it.
    pub fn short_commit(&self) -> &str {
        self.commit.get(..7).unwrap_or(&self.commit)
    }

    /// How many play: `2 players`, `1 to 4 players`.
    pub fn players_text(&self) -> String {
        match self.players {
            [1, 1] => "1 player".into(),
            [a, b] if a == b => format!("{a} players"),
            [a, b] => format!("{a} to {b} players"),
        }
    }

    fn listed(&self) -> Listed {
        Listed {
            id: self.id,
            reference: self.to_load(),
            name: self.name.clone(),
            players: self.players,
        }
    }
}

/// A game loaded and checked: its reference as read, its commit and what
/// its manifest says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checked {
    pub reference: Reference,
    pub commit: String,
    pub name: String,
    pub players: [u32; 2],
}

/// Loads the game `text` names from `site` and reads its manifest; one that
/// is to follow may not name a commit.
pub fn check(site: &str, text: &str, following: bool) -> Result<Checked, GameError> {
    let reference = Reference::parse(text.trim()).map_err(GameError::Reference)?;
    if following && reference.is_commit() {
        return Err(GameError::FollowsCommit(reference.to_string()));
    }
    let dir = scratch();
    let loaded = Loader::with_site(dir.clone(), site).load(&reference);
    let _ = std::fs::remove_dir_all(&dir);
    let game = loaded?;
    Ok(Checked {
        reference,
        commit: game.commit,
        name: game.manifest.name,
        players: game.manifest.players,
    })
}

/// A directory of its own for one load.
fn scratch() -> PathBuf {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    std::env::temp_dir().join(format!(
        "harbour-game-{}-{}",
        std::process::id(),
        COUNT.fetch_add(1, Ordering::Relaxed)
    ))
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// Whether `e` is the database refusing a second entry of that reference.
fn taken(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
    )
}

/// Enters `checked`, following or pinned; its id.
pub fn add(db: &Database, checked: &Checked, following: bool) -> Result<i64, GameError> {
    let connection = db.lock();
    let count: i64 = connection.query_row("SELECT COUNT(*) FROM games", [], |r| r.get(0))?;
    if count >= MAX_GAMES as i64 {
        return Err(GameError::Full);
    }
    let reference = checked.reference.to_string();
    let inserted = connection.execute(
        "INSERT INTO games (reference, following, commit_id, name, fewest, most, hidden, checked)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7)",
        params![
            reference,
            following,
            checked.commit,
            checked.name,
            checked.players[0],
            checked.players[1],
            now()
        ],
    );
    match inserted {
        Ok(_) => Ok(connection.last_insert_rowid()),
        Err(e) if taken(&e) => Err(GameError::Taken(reference)),
        Err(e) => Err(e.into()),
    }
}

/// Entry `id` loaded anew as `checked`: a pinned one moves on to its
/// commit.
pub fn update(db: &Database, id: i64, checked: &Checked) -> Result<(), GameError> {
    let changed = db.lock().execute(
        "UPDATE games SET commit_id = ?2, name = ?3, fewest = ?4, most = ?5, checked = ?6
         WHERE id = ?1",
        params![
            id,
            checked.commit,
            checked.name,
            checked.players[0],
            checked.players[1],
            now()
        ],
    )?;
    if changed == 0 {
        return Err(GameError::Unknown);
    }
    Ok(())
}

/// Hides entry `id` from the offer, or shows it again.
pub fn hide(db: &Database, id: i64, hidden: bool) -> Result<(), GameError> {
    let changed = db.lock().execute(
        "UPDATE games SET hidden = ?2 WHERE id = ?1",
        params![id, hidden],
    )?;
    if changed == 0 {
        return Err(GameError::Unknown);
    }
    Ok(())
}

/// Removes entry `id`; an installation that had it as its figurehead has
/// none then.
pub fn remove(db: &Database, id: i64) -> Result<(), GameError> {
    let changed = db.lock().execute("DELETE FROM games WHERE id = ?1", [id])?;
    if changed == 0 {
        return Err(GameError::Unknown);
    }
    Ok(())
}

const COLUMNS: &str =
    "SELECT id, reference, following, commit_id, name, fewest, most, hidden, checked FROM games";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Entry> {
    Ok(Entry {
        id: r.get(0)?,
        reference: r.get(1)?,
        following: r.get(2)?,
        commit: r.get(3)?,
        name: r.get(4)?,
        players: [r.get(5)?, r.get(6)?],
        hidden: r.get(7)?,
        checked: r.get(8)?,
    })
}

/// All entries, the oldest first.
pub fn all(db: &Database) -> Result<Vec<Entry>, GameError> {
    let connection = db.lock();
    let mut statement = connection.prepare(&format!("{COLUMNS} ORDER BY id"))?;
    let rows = statement.query_map([], row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Entry `id`, if there is one.
pub fn get(db: &Database, id: i64) -> Result<Option<Entry>, GameError> {
    Ok(db
        .lock()
        .query_row(&format!("{COLUMNS} WHERE id = ?1"), [id], row)
        .optional()?)
}

/// Marks entry `id` as installation `installation`'s figurehead; none
/// takes the mark away.
pub fn set_figurehead(db: &Database, installation: &str, id: Option<i64>) -> Result<(), GameError> {
    let connection = db.lock();
    if let Some(id) = id {
        let known: Option<i64> = connection
            .query_row("SELECT id FROM games WHERE id = ?1", [id], |r| r.get(0))
            .optional()?;
        if known.is_none() {
            return Err(GameError::Unknown);
        }
    }
    let changed = connection.execute(
        "UPDATE installations SET figurehead = ?2 WHERE name = ?1",
        params![installation, id],
    )?;
    if changed == 0 {
        return Err(GameError::NoInstallation(installation.to_string()));
    }
    Ok(())
}

/// Installation `installation`'s figurehead, if it has one.
pub fn figurehead(db: &Database, installation: Id) -> Result<Option<Entry>, GameError> {
    Ok(db
        .lock()
        .query_row(
            &format!("{COLUMNS} WHERE id = (SELECT figurehead FROM installations WHERE id = ?1)"),
            [installation],
            row,
        )
        .optional()?)
}

/// The games installation `installation` offers, as its captain gets
/// them, with their version.
pub fn listing(db: &Database, installation: Id) -> Result<Games, GameError> {
    let games: Vec<Listed> = all(db)?
        .iter()
        .filter(|e| !e.hidden)
        .map(Entry::listed)
        .collect();
    let figurehead = figurehead(db, installation)?.map(|e| e.listed());
    let json = serde_json::to_vec(&(&games, &figurehead)).expect("plain structs encode");
    Ok(Games {
        version: hex(&Sha256::digest(&json)[..16]),
        games,
        figurehead,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installations;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    const NEWER: &str = "fedcba9876543210fedcba9876543210fedcba98";

    fn checked(text: &str, commit: &str, name: &str) -> Checked {
        Checked {
            reference: Reference::parse(text).unwrap(),
            commit: commit.into(),
            name: name.into(),
            players: [1, 4],
        }
    }

    #[test]
    fn entries_are_made_moved_hidden_and_removed() {
        let db = Database::in_memory().unwrap();
        let race = add(&db, &checked("anna/games/race@main", COMMIT, "Race"), false).unwrap();
        let duel = add(&db, &checked("bo/duel", COMMIT, "Duel"), true).unwrap();
        assert!(matches!(
            add(&db, &checked("anna/games/race@main", NEWER, "Race"), true),
            Err(GameError::Taken(r)) if r == "anna/games/race@main"
        ));
        let entries = all(&db).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].to_load(), format!("anna/games/race@{COMMIT}"));
        assert_eq!(entries[1].to_load(), "bo/duel");
        assert!(!entries[0].following && entries[1].following);
        update(&db, race, &checked("anna/games/race@main", NEWER, "Race 2")).unwrap();
        let race_now = get(&db, race).unwrap().unwrap();
        assert_eq!(
            (race_now.commit.as_str(), race_now.name.as_str()),
            (NEWER, "Race 2")
        );
        hide(&db, duel, true).unwrap();
        assert!(get(&db, duel).unwrap().unwrap().hidden);
        remove(&db, duel).unwrap();
        assert_eq!(get(&db, duel).unwrap(), None);
        for missing in [
            update(&db, duel, &checked("bo/duel", COMMIT, "Duel")),
            hide(&db, duel, false),
            remove(&db, duel),
        ] {
            assert!(matches!(missing, Err(GameError::Unknown)));
        }
    }

    #[test]
    fn there_are_at_most_so_many_entries() {
        let db = Database::in_memory().unwrap();
        for n in 0..MAX_GAMES {
            add(&db, &checked(&format!("anna/g{n}"), COMMIT, "G"), true).unwrap();
        }
        assert!(matches!(
            add(&db, &checked("anna/one-more", COMMIT, "G"), true),
            Err(GameError::Full)
        ));
    }

    #[test]
    fn each_installation_lists_the_shown_games_and_its_figurehead() {
        let db = Database::in_memory().unwrap();
        let hall = installations::add(&db, "hall").unwrap();
        let foyer = installations::add(&db, "foyer").unwrap();
        let race = add(&db, &checked("anna/games/race@main", COMMIT, "Race"), false).unwrap();
        let idle = add(&db, &checked("anna/idle", COMMIT, "Idle"), true).unwrap();
        hide(&db, idle, true).unwrap();
        let before = listing(&db, hall).unwrap();
        assert_eq!(before.games.len(), 1);
        assert_eq!(
            before.games[0].reference,
            format!("anna/games/race@{COMMIT}")
        );
        assert_eq!(before.games[0].players, [1, 4]);
        assert_eq!(before.figurehead, None);
        // A hidden entry may be the figurehead.
        set_figurehead(&db, "hall", Some(idle)).unwrap();
        let hall_list = listing(&db, hall).unwrap();
        assert_eq!(
            hall_list.figurehead.as_ref().unwrap().reference,
            "anna/idle"
        );
        assert_ne!(hall_list.version, before.version);
        assert_eq!(listing(&db, foyer).unwrap().figurehead, None);
        assert_eq!(listing(&db, foyer).unwrap().version, before.version);
        assert!(matches!(
            set_figurehead(&db, "hall", Some(9999)),
            Err(GameError::Unknown)
        ));
        assert!(matches!(
            set_figurehead(&db, "cellar", Some(race)),
            Err(GameError::NoInstallation(_))
        ));
        // Gone with its entry.
        remove(&db, idle).unwrap();
        assert_eq!(figurehead(&db, hall).unwrap(), None);
        set_figurehead(&db, "hall", Some(race)).unwrap();
        set_figurehead(&db, "hall", None).unwrap();
        assert_eq!(figurehead(&db, hall).unwrap(), None);
    }

    #[test]
    fn a_following_entry_names_no_commit() {
        assert!(matches!(
            check("http://127.0.0.1:1", &format!("anna/games@{COMMIT}"), true),
            Err(GameError::FollowsCommit(_))
        ));
        assert!(matches!(
            check("http://127.0.0.1:1", "anna/../x", false),
            Err(GameError::Reference(_))
        ));
        assert!(matches!(
            check("http://127.0.0.1:1", "anna/games", false),
            Err(GameError::Load(LoaderError::Download(..)))
        ));
    }
}
