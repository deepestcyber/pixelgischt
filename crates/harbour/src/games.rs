//! The games on offer (ADR 30): admins enter them by their GitHub
//! reference, `owner/repo[/path][@ref]` (ADR 14), each either pinned to
//! the commit it had when entered or moved, or following its branch or
//! tag. harbour loads each entry when it is entered or checked again, reads
//! its manifest and keeps the game's name and players; an entry whose game
//! does not load is refused. It also keeps what the game says of itself
//! (ADR 35), for the office. It loads into a directory of its own and
//! removes it afterwards: harbour serves no games.
//!
//! Every entry is on offer at every installation, unless hidden. Each
//! installation may mark one entry as its figurehead (ADR 32), hidden or
//! not.

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use pixelgischt::games::{Games, Listed};
use pixelgischt::loader::{Loader, LoaderError, Reference};
use pixelgischt::login::hex;
use pixelgischt::quarters::About;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::db::{Database, DbError};
use crate::installations::Id;

/// Entries, at most.
pub const MAX_GAMES: usize = 200;

/// Most sources blocked.
pub const MAX_BLOCKED: usize = 500;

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
    #[error("making a directory to load the game in: {0}")]
    Scratch(std::io::Error),
    #[error("{0}")]
    Source(String),
    #[error("{0} is blocked already")]
    Blocked(String),
    #[error("there are {MAX_BLOCKED} blocked sources already")]
    BlockedFull,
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
    pub description: String,
    pub authors: Vec<String>,
    pub instructions: String,
    /// The side of its icon in pixels, if it has one.
    pub icon: Option<u32>,
    /// Its version, if it gives one (ADR 35).
    pub version: Option<String>,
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

    /// The side its icon is shown at: the largest whole multiple of its
    /// side up to 64 pixels, so that its pixels stay square.
    pub fn icon_shown(&self) -> u32 {
        self.icon
            .map_or(64, |side| side * (64 / side.max(1)).max(1))
    }

    /// The side its icon is shown at in a list's row: as
    /// [`Entry::icon_shown`], up to 32 pixels.
    pub fn icon_small(&self) -> u32 {
        self.icon
            .map_or(32, |side| side * (32 / side.max(1)).max(1))
    }

    /// Who made it: its authors as the manifest names them, else the
    /// owner of its repository.
    pub fn by(&self) -> String {
        if self.authors.is_empty() {
            self.reference
                .split('/')
                .next()
                .unwrap_or_default()
                .to_string()
        } else {
            self.authors.join(", ")
        }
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
    pub about: About,
}

/// Loads the game `text` names from `site` and reads its manifest; one that
/// is to follow may not name a commit.
pub fn check(site: &str, text: &str, following: bool) -> Result<Checked, GameError> {
    let reference = Reference::parse(text.trim()).map_err(GameError::Reference)?;
    if following && reference.is_commit() {
        return Err(GameError::FollowsCommit(reference.to_string()));
    }
    let dir = scratch().map_err(GameError::Scratch)?;
    let loaded = Loader::with_site(dir.clone(), site)
        .load(&reference)
        .and_then(|game| {
            let about = game
                .manifest
                .about(&game.dir)
                .map_err(|e| LoaderError::Manifest(reference.to_string(), e))?;
            Ok((game, about))
        });
    let _ = std::fs::remove_dir_all(&dir);
    let (game, about) = loaded?;
    Ok(Checked {
        reference,
        commit: game.commit,
        name: game.manifest.name,
        players: game.manifest.players,
        about,
    })
}

/// A builder of directories for harbour alone: mode 0700. harbour runs on
/// Linux; elsewhere it builds only for the tests of what is ported (plan
/// 0023 part 7), and the directory is in the user's temporary one.
#[cfg(unix)]
fn private_dir() -> std::fs::DirBuilder {
    use std::os::unix::fs::DirBuilderExt;
    let mut builder = std::fs::DirBuilder::new();
    builder.mode(0o700);
    builder
}

#[cfg(not(unix))]
fn private_dir() -> std::fs::DirBuilder {
    std::fs::DirBuilder::new()
}

/// A directory of its own for one load, made now, for harbour alone: a
/// random name, so that nobody else on the host can make it first and put
/// a game there, and mode 0700.
fn scratch() -> std::io::Result<PathBuf> {
    loop {
        let name: u128 = rand::random();
        let dir = std::env::temp_dir().join(format!("harbour-game-{name:032x}"));
        match private_dir().create(&dir) {
            Ok(()) => return Ok(dir),
            // Not to be expected, but not to be taken either.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
    }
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
    let about = &checked.about;
    let inserted = connection.execute(
        "INSERT INTO games (reference, following, commit_id, name, fewest, most, hidden, checked,
             description, authors, instructions, icon, version, position)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8, ?9, ?10, ?11, ?12,
             (SELECT COALESCE(MAX(position), 0) + 1 FROM games))",
        params![
            reference,
            following,
            checked.commit,
            checked.name,
            checked.players[0],
            checked.players[1],
            now(),
            about.description,
            about.authors.join("\n"),
            about.instructions,
            about.icon.as_deref(),
            about.version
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
    let about = &checked.about;
    let changed = db.lock().execute(
        "UPDATE games SET commit_id = ?2, name = ?3, fewest = ?4, most = ?5, checked = ?6,
             description = ?7, authors = ?8, instructions = ?9, icon = ?10, version = ?11
         WHERE id = ?1",
        params![
            id,
            checked.commit,
            checked.name,
            checked.players[0],
            checked.players[1],
            now(),
            about.description,
            about.authors.join("\n"),
            about.instructions,
            about.icon.as_deref(),
            about.version
        ],
    )?;
    if changed == 0 {
        return Err(GameError::Unknown);
    }
    Ok(())
}

/// Entry `id` changed to `checked`, as entered anew, following or
/// pinned; it keeps its place, and whether it is hidden. Nothing changes
/// when another entry has that reference.
pub fn change(db: &Database, id: i64, checked: &Checked, following: bool) -> Result<(), GameError> {
    let reference = checked.reference.to_string();
    let about = &checked.about;
    let changed = db.lock().execute(
        "UPDATE games SET reference = ?2, following = ?3, commit_id = ?4, name = ?5,
             fewest = ?6, most = ?7, checked = ?8, description = ?9, authors = ?10,
             instructions = ?11, icon = ?12, version = ?13
         WHERE id = ?1",
        params![
            id,
            reference,
            following,
            checked.commit,
            checked.name,
            checked.players[0],
            checked.players[1],
            now(),
            about.description,
            about.authors.join("\n"),
            about.instructions,
            about.icon.as_deref(),
            about.version
        ],
    );
    match changed {
        Ok(0) => Err(GameError::Unknown),
        Ok(_) => Ok(()),
        Err(e) if taken(&e) => Err(GameError::Taken(reference)),
        Err(e) => Err(e.into()),
    }
}

/// Moves entry `id` one place up, towards the first, or down; at the end
/// it stays.
pub fn shift(db: &Database, id: i64, up: bool) -> Result<(), GameError> {
    let mut connection = db.lock();
    let transaction = connection.transaction()?;
    let position: i64 = transaction
        .query_row("SELECT position FROM games WHERE id = ?1", [id], |r| {
            r.get(0)
        })
        .optional()?
        .ok_or(GameError::Unknown)?;
    let neighbour = if up {
        "SELECT id, position FROM games WHERE position < ?1 OR (position = ?1 AND id < ?2)
         ORDER BY position DESC, id DESC LIMIT 1"
    } else {
        "SELECT id, position FROM games WHERE position > ?1 OR (position = ?1 AND id > ?2)
         ORDER BY position, id LIMIT 1"
    };
    let other: Option<(i64, i64)> = transaction
        .query_row(neighbour, params![position, id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .optional()?;
    if let Some((other, theirs)) = other {
        // Equal places, which no entry gets but by hand, part first.
        let (mine, theirs) = if theirs == position {
            if up {
                (position - 1, position)
            } else {
                (position + 1, position)
            }
        } else {
            (theirs, position)
        };
        transaction.execute(
            "UPDATE games SET position = ?2 WHERE id = ?1",
            params![id, mine],
        )?;
        transaction.execute(
            "UPDATE games SET position = ?2 WHERE id = ?1",
            params![other, theirs],
        )?;
    }
    transaction.commit()?;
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

/// The icon's width is the 4 bytes after the PNG signature, the IHDR
/// chunk's length and type: harbour reads its side without the rest.
const COLUMNS: &str = "SELECT id, reference, following, commit_id, name, fewest, most, hidden, \
     checked, description, authors, instructions, substr(icon, 17, 4), version FROM games";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Entry> {
    let authors: String = r.get(10)?;
    let width: Option<Vec<u8>> = r.get(12)?;
    Ok(Entry {
        id: r.get(0)?,
        reference: r.get(1)?,
        following: r.get(2)?,
        commit: r.get(3)?,
        name: r.get(4)?,
        players: [r.get(5)?, r.get(6)?],
        description: r.get(9)?,
        authors: authors.lines().map(str::to_string).collect(),
        instructions: r.get(11)?,
        version: r.get(13)?,
        icon: width.and_then(|w| {
            <[u8; 4]>::try_from(w.as_slice())
                .ok()
                .map(u32::from_be_bytes)
        }),
        hidden: r.get(7)?,
        checked: r.get(8)?,
    })
}

/// The icon of entry `id`: its PNG file, if it has one.
pub fn icon(db: &Database, id: i64) -> Result<Option<Vec<u8>>, GameError> {
    Ok(db
        .lock()
        .query_row("SELECT icon FROM games WHERE id = ?1", [id], |r| r.get(0))
        .optional()?
        .flatten())
}

/// All entries, in the admins' order.
pub fn all(db: &Database) -> Result<Vec<Entry>, GameError> {
    let connection = db.lock();
    let mut statement = connection.prepare(&format!("{COLUMNS} ORDER BY position, id"))?;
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

/// Lets installation `installation`'s players bring their own games, or
/// not (ADR 40).
pub fn set_own(db: &Database, installation: &str, own: bool) -> Result<(), GameError> {
    let changed = db.lock().execute(
        "UPDATE installations SET own_games = ?2 WHERE name = ?1",
        params![installation, own],
    )?;
    if changed == 0 {
        return Err(GameError::NoInstallation(installation.to_string()));
    }
    Ok(())
}

/// Whether installation `installation`'s players may bring their own
/// games; not for an installation there is not.
pub fn own(db: &Database, installation: Id) -> Result<bool, GameError> {
    Ok(db
        .lock()
        .query_row(
            "SELECT own_games FROM installations WHERE id = ?1",
            [installation],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false))
}

/// A source blocked: no game may be brought from it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocked {
    pub id: i64,
    /// `owner` or `owner/repo`, in lower case.
    pub source: String,
    /// The admin who blocked it.
    pub admin: String,
    /// When, in seconds since the Unix epoch.
    pub created: i64,
}

/// Blocks `source`, as `admin`; its id.
pub fn block(db: &Database, source: &str, admin: &str) -> Result<i64, GameError> {
    let source = pixelgischt::games::source(source).map_err(GameError::Source)?;
    let connection = db.lock();
    let count: i64 = connection.query_row("SELECT COUNT(*) FROM blocked", [], |r| r.get(0))?;
    if count >= MAX_BLOCKED as i64 {
        return Err(GameError::BlockedFull);
    }
    let inserted = connection.execute(
        "INSERT INTO blocked (source, admin, created) VALUES (?1, ?2, ?3)
         ON CONFLICT (source) DO NOTHING",
        params![source, admin, now()],
    )?;
    if inserted == 0 {
        return Err(GameError::Blocked(source));
    }
    Ok(connection.last_insert_rowid())
}

/// Blocks source `id` no more.
pub fn unblock(db: &Database, id: i64) -> Result<(), GameError> {
    if db
        .lock()
        .execute("DELETE FROM blocked WHERE id = ?1", [id])?
        == 0
    {
        return Err(GameError::Unknown);
    }
    Ok(())
}

/// The sources blocked, in order.
pub fn blocked(db: &Database) -> Result<Vec<Blocked>, GameError> {
    let connection = db.lock();
    let mut statement =
        connection.prepare("SELECT id, source, admin, created FROM blocked ORDER BY source")?;
    let rows = statement.query_map([], |r| {
        Ok(Blocked {
            id: r.get(0)?,
            source: r.get(1)?,
            admin: r.get(2)?,
            created: r.get(3)?,
        })
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The games installation `installation` offers, as its captain gets
/// them, with whether its players bring their own, the sources blocked,
/// and their version.
pub fn listing(db: &Database, installation: Id) -> Result<Games, GameError> {
    let games: Vec<Listed> = all(db)?
        .iter()
        .filter(|e| !e.hidden)
        .map(Entry::listed)
        .collect();
    let figurehead = figurehead(db, installation)?.map(|e| e.listed());
    let own = own(db, installation)?;
    let blocked: Vec<String> = blocked(db)?.into_iter().map(|b| b.source).collect();
    let json =
        serde_json::to_vec(&(&games, &figurehead, own, &blocked)).expect("plain structs encode");
    Ok(Games {
        version: hex(&Sha256::digest(&json)[..16]),
        games,
        figurehead,
        own,
        blocked,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installations;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    const NEWER: &str = "fedcba9876543210fedcba9876543210fedcba98";

    #[test]
    fn each_load_gets_a_new_directory_for_harbour_alone() {
        let (a, b) = (scratch().unwrap(), scratch().unwrap());
        assert_ne!(a, b);
        for dir in [&a, &b] {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let mode = std::fs::metadata(dir).unwrap().permissions().mode() & 0o777;
                assert_eq!(mode, 0o700, "{dir:?}");
            }
            // Its name is not to be guessed: no process id, a long random part.
            let name = dir.file_name().unwrap().to_str().unwrap();
            assert!(!name.contains(&std::process::id().to_string()), "{name}");
            assert!(name.len() >= "harbour-game-".len() + 32, "{name}");
            std::fs::remove_dir(dir).unwrap();
        }
    }

    fn checked(text: &str, commit: &str, name: &str) -> Checked {
        Checked {
            reference: Reference::parse(text).unwrap(),
            commit: commit.into(),
            name: name.into(),
            players: [1, 4],
            about: About::default(),
        }
    }

    /// A PNG file's start, `side` pixels square: harbour reads no further.
    fn png(side: u32) -> Vec<u8> {
        let mut bytes = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        bytes.extend(side.to_be_bytes());
        bytes.extend(side.to_be_bytes());
        bytes.extend([8, 6, 0, 0, 0]);
        bytes
    }

    #[test]
    fn entries_keep_what_their_games_say_of_themselves() {
        let db = Database::in_memory().unwrap();
        let mut race = checked("anna/games/race@main", COMMIT, "Race");
        race.about = About {
            description: "Round the buoys.".into(),
            authors: vec!["Anna".into(), "Bo Ström".into()],
            instructions: "Steer.\n\nFire.".into(),
            icon: Some(std::sync::Arc::new(png(16))),
            version: Some("1.1".into()),
            // The changelog stays with the captain and the phones.
            changelog: Some("# 1.1".into()),
        };
        let id = add(&db, &race, false).unwrap();
        let entry = get(&db, id).unwrap().unwrap();
        assert_eq!(entry.description, "Round the buoys.");
        assert_eq!(entry.authors, ["Anna", "Bo Ström"]);
        assert_eq!(entry.instructions, "Steer.\n\nFire.");
        assert_eq!(entry.version.as_deref(), Some("1.1"));
        assert_eq!((entry.icon, entry.icon_shown()), (Some(16), 64));
        assert_eq!(icon(&db, id).unwrap(), Some(png(16)));
        // Loaded anew, it says what it says then: here nothing.
        update(&db, id, &checked("anna/games/race@main", NEWER, "Race")).unwrap();
        let entry = get(&db, id).unwrap().unwrap();
        assert_eq!(
            (entry.description.as_str(), entry.authors.len(), entry.icon),
            ("", 0, None)
        );
        assert_eq!(entry.version, None);
        assert_eq!(icon(&db, id).unwrap(), None);
        assert_eq!(icon(&db, 9999).unwrap(), None);
        // Shown at whole multiples.
        for (side, shown) in [(8, 64), (24, 48), (40, 40), (64, 64)] {
            let entry = Entry {
                icon: Some(side),
                ..entry.clone()
            };
            assert_eq!(entry.icon_shown(), shown, "{side}");
        }
    }

    #[test]
    fn installations_allow_own_games_and_sources_are_blocked() {
        let db = Database::in_memory().unwrap();
        let hall = installations::add(&db, "hall").unwrap();
        let foyer = installations::add(&db, "foyer").unwrap();
        assert!(!own(&db, hall).unwrap());
        let before = listing(&db, hall).unwrap();
        assert!(!before.own && before.blocked.is_empty());
        set_own(&db, "hall", true).unwrap();
        assert!(own(&db, hall).unwrap());
        assert!(!own(&db, foyer).unwrap());
        assert!(matches!(
            set_own(&db, "cellar", true),
            Err(GameError::NoInstallation(_))
        ));
        let anna = block(&db, "Anna", "admin").unwrap();
        block(&db, "bo/race", "admin").unwrap();
        assert!(matches!(block(&db, "anna", "other"), Err(GameError::Blocked(s)) if s == "anna"));
        assert!(matches!(
            block(&db, "an na", "admin"),
            Err(GameError::Source(_))
        ));
        let shown = blocked(&db).unwrap();
        assert_eq!(
            shown.iter().map(|b| b.source.as_str()).collect::<Vec<_>>(),
            ["anna", "bo/race"]
        );
        assert_eq!(shown[0].admin, "admin");
        // The captain gets both, and the version changes with them.
        let after = listing(&db, hall).unwrap();
        assert!(after.own);
        assert_eq!(after.blocked, ["anna", "bo/race"]);
        assert_ne!(after.version, before.version);
        assert!(!listing(&db, foyer).unwrap().own);
        unblock(&db, anna).unwrap();
        assert!(matches!(unblock(&db, anna), Err(GameError::Unknown)));
        assert_eq!(listing(&db, hall).unwrap().blocked, ["bo/race"]);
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
    fn entries_keep_the_admins_order() {
        let db = Database::in_memory().unwrap();
        let hall = installations::add(&db, "hall").unwrap();
        let a = add(&db, &checked("anna/games/a", COMMIT, "A"), false).unwrap();
        let b = add(&db, &checked("anna/games/b", COMMIT, "B"), false).unwrap();
        let c = add(&db, &checked("anna/games/c", COMMIT, "C"), false).unwrap();
        let order = || {
            all(&db)
                .unwrap()
                .iter()
                .map(|e| e.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(order(), ["A", "B", "C"]);
        shift(&db, c, true).unwrap();
        assert_eq!(order(), ["A", "C", "B"]);
        shift(&db, c, true).unwrap();
        assert_eq!(order(), ["C", "A", "B"]);
        // At the ends it stays.
        shift(&db, c, true).unwrap();
        shift(&db, b, false).unwrap();
        assert_eq!(order(), ["C", "A", "B"]);
        shift(&db, a, false).unwrap();
        assert_eq!(order(), ["C", "B", "A"]);
        // The captain gets them so; a new one comes last.
        let names = |db: &Database| {
            listing(db, hall)
                .unwrap()
                .games
                .iter()
                .map(|g| g.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(&db), ["C", "B", "A"]);
        let before = listing(&db, hall).unwrap().version;
        add(&db, &checked("anna/games/d", COMMIT, "D"), false).unwrap();
        assert_eq!(order(), ["C", "B", "A", "D"]);
        assert_ne!(listing(&db, hall).unwrap().version, before);
        // Removing one leaves the others in order.
        remove(&db, b).unwrap();
        assert_eq!(order(), ["C", "A", "D"]);
        shift(&db, a, true).unwrap();
        assert_eq!(order(), ["A", "C", "D"]);
        assert!(matches!(shift(&db, b, true), Err(GameError::Unknown)));
    }

    #[test]
    fn an_entry_is_changed_in_its_place() {
        let db = Database::in_memory().unwrap();
        let a = add(&db, &checked("anna/games/a", COMMIT, "A"), false).unwrap();
        let b = add(&db, &checked("anna/games/b@main", COMMIT, "B"), false).unwrap();
        add(&db, &checked("anna/games/c", COMMIT, "C"), false).unwrap();
        hide(&db, b, true).unwrap();
        let mut newer = checked("anna/games/b2@dev", NEWER, "B2");
        newer.players = [2, 2];
        change(&db, b, &newer, true).unwrap();
        let entry = get(&db, b).unwrap().unwrap();
        assert_eq!(entry.reference, "anna/games/b2@dev");
        assert!(entry.following);
        assert_eq!(entry.commit, NEWER);
        assert_eq!((entry.name.as_str(), entry.players), ("B2", [2, 2]));
        assert!(entry.hidden);
        let order: Vec<_> = all(&db).unwrap().iter().map(|e| e.name.clone()).collect();
        assert_eq!(order, ["A", "B2", "C"]);
        // Another entry's reference: nothing changes.
        assert!(matches!(
            change(&db, b, &checked("anna/games/a", COMMIT, "A"), false),
            Err(GameError::Taken(_))
        ));
        assert_eq!(get(&db, b).unwrap().unwrap().name, "B2");
        assert_eq!(get(&db, a).unwrap().unwrap().name, "A");
        assert!(matches!(
            change(&db, 99, &newer, false),
            Err(GameError::Unknown)
        ));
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
