//! harbour's database (ADR 28): SQLite in one file, its schema brought up
//! to date at start by numbered migrations.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use rusqlite::{Connection, TransactionBehavior};

/// The schema, step by step: each migration runs once, in order, and the
/// database's `user_version` counts those done. Only ever append.
const MIGRATIONS: &[&str] = &[
    // 1: installations and their displays (plan 0008, part 1).
    "CREATE TABLE installations (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        token_hash BLOB NOT NULL UNIQUE,
        created INTEGER NOT NULL
    );
    CREATE TABLE displays (
        name TEXT PRIMARY KEY,
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE
    );",
    // 2: admins and their sessions (plan 0008, part 3).
    "CREATE TABLE admins (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        password TEXT NOT NULL,
        created INTEGER NOT NULL
    );
    CREATE TABLE sessions (
        token_hash BLOB PRIMARY KEY,
        admin INTEGER NOT NULL REFERENCES admins (id) ON DELETE CASCADE,
        expires INTEGER NOT NULL
    );",
    // 3: installations known by their captain's public key, not a token
    // (ADR 31, plan 0008 part 6). SQLite drops no UNIQUE column, so both
    // tables are made anew; the displays come along.
    "CREATE TABLE installations_3 (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        public_key BLOB UNIQUE,
        created INTEGER NOT NULL
    );
    INSERT INTO installations_3 (id, name, created) SELECT id, name, created FROM installations;
    CREATE TABLE displays_3 (
        name TEXT PRIMARY KEY,
        installation INTEGER NOT NULL REFERENCES installations_3 (id) ON DELETE CASCADE
    );
    INSERT INTO displays_3 (name, installation) SELECT name, installation FROM displays;
    DROP TABLE displays;
    DROP TABLE installations;
    ALTER TABLE installations_3 RENAME TO installations;
    ALTER TABLE displays_3 RENAME TO displays;",
    // 4: displays entered by admins, with their address, title and
    // description (ADR 32, plan 0008 part 7). The names gangways named had
    // no address; they go. The id orders them, oldest first.
    "DROP TABLE displays;
    CREATE TABLE displays (
        id INTEGER PRIMARY KEY,
        name TEXT NOT NULL UNIQUE,
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE,
        address TEXT NOT NULL,
        title TEXT NOT NULL,
        description TEXT NOT NULL,
        created INTEGER NOT NULL
    );",
    // 5: the games on offer, entered by admins by their GitHub reference,
    // and each installation's figurehead (ADR 30, ADR 32, plan 0008 part
    // 10b).
    "CREATE TABLE games (
        id INTEGER PRIMARY KEY,
        reference TEXT NOT NULL UNIQUE,
        following INTEGER NOT NULL,
        commit_id TEXT NOT NULL,
        name TEXT NOT NULL,
        fewest INTEGER NOT NULL,
        most INTEGER NOT NULL,
        hidden INTEGER NOT NULL,
        checked INTEGER NOT NULL
    );
    ALTER TABLE installations
        ADD COLUMN figurehead INTEGER REFERENCES games (id) ON DELETE SET NULL;",
    // 6: what each game says of itself, from its manifest when it was
    // loaded last (ADR 35, plan 0012 part 4); the authors one per line.
    "ALTER TABLE games ADD COLUMN description TEXT NOT NULL DEFAULT '';
    ALTER TABLE games ADD COLUMN authors TEXT NOT NULL DEFAULT '';
    ALTER TABLE games ADD COLUMN instructions TEXT NOT NULL DEFAULT '';
    ALTER TABLE games ADD COLUMN icon BLOB;",
    // 7: players' own games (ADR 40, plan 0019 part 1): whether each
    // installation allows them, and the sources blocked for all.
    "ALTER TABLE installations ADD COLUMN own_games INTEGER NOT NULL DEFAULT 0;
    CREATE TABLE blocked (
        id INTEGER PRIMARY KEY,
        source TEXT NOT NULL UNIQUE,
        admin TEXT NOT NULL,
        created INTEGER NOT NULL
    );",
    // 8: each game's version, from its manifest when it was loaded last
    // (ADR 35, plan 0020 part 3); none when it gives none.
    "ALTER TABLE games ADD COLUMN version TEXT;",
    // 9: options of the whole harbour, by name, such as whether dev routes
    // are allowed (ADR 42, plan 0023 part 2).
    "CREATE TABLE options (
        name TEXT PRIMARY KEY,
        value INTEGER NOT NULL
    );",
    // 10: the statistics over time (ADR 43, plan 0024 part 2): the
    // captains' sailings with their last totals, the sailors' pixels and
    // the scene by the minute, in seconds since the Unix epoch.
    "CREATE TABLE sailings (
        id TEXT PRIMARY KEY,
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE,
        version TEXT NOT NULL,
        started INTEGER NOT NULL,
        last INTEGER NOT NULL
    );
    CREATE INDEX sailings_by_installation ON sailings (installation, started);
    CREATE TABLE sailing_counts (
        sailing TEXT NOT NULL REFERENCES sailings (id) ON DELETE CASCADE,
        display TEXT NOT NULL,
        sailor TEXT NOT NULL,
        gang TEXT NOT NULL,
        pixels INTEGER NOT NULL,
        bytes INTEGER NOT NULL,
        PRIMARY KEY (sailing, display, sailor, gang)
    ) WITHOUT ROWID;
    CREATE TABLE minutes (
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE,
        display TEXT NOT NULL,
        minute INTEGER NOT NULL,
        sailor TEXT NOT NULL,
        gang TEXT NOT NULL,
        pixels INTEGER NOT NULL,
        bytes INTEGER NOT NULL,
        sessions INTEGER NOT NULL,
        PRIMARY KEY (installation, minute, display, sailor, gang)
    ) WITHOUT ROWID;
    CREATE TABLE scenes (
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE,
        display TEXT NOT NULL,
        minute INTEGER NOT NULL,
        total INTEGER NOT NULL,
        reports INTEGER NOT NULL,
        highest INTEGER NOT NULL,
        PRIMARY KEY (installation, minute, display)
    ) WITHOUT ROWID;",
    // 11: the games played (ADR 43, plan 0024 part 3), one row per
    // voyage, by its sailing and its number in the sailing.
    "CREATE TABLE voyages (
        sailing TEXT NOT NULL REFERENCES sailings (id) ON DELETE CASCADE,
        n INTEGER NOT NULL,
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE,
        game TEXT NOT NULL,
        name TEXT NOT NULL,
        source TEXT,
        display TEXT NOT NULL,
        started INTEGER NOT NULL,
        ended INTEGER,
        ending TEXT,
        most INTEGER NOT NULL,
        players INTEGER NOT NULL,
        PRIMARY KEY (sailing, n)
    ) WITHOUT ROWID;
    CREATE INDEX voyages_by_installation ON voyages (installation, started);",
    // 12: the soundings of the displays (ADR 36, ADR 43, plan 0024 part
    // 4), one row each, by its sailing and its number in the sailing; the
    // steps as JSON, as they are only ever read with their sounding.
    "CREATE TABLE soundings (
        sailing TEXT NOT NULL REFERENCES sailings (id) ON DELETE CASCADE,
        n INTEGER NOT NULL,
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE,
        display TEXT NOT NULL,
        at INTEGER NOT NULL,
        threshold REAL NOT NULL,
        steps TEXT NOT NULL,
        reach TEXT,
        pixels INTEGER NOT NULL,
        rate INTEGER NOT NULL,
        sailors INTEGER NOT NULL,
        PRIMARY KEY (sailing, n)
    ) WITHOUT ROWID;
    CREATE INDEX soundings_by_installation ON soundings (installation, at);",
    // 13: expeditions, the stretches a highscore is kept for, and the
    // names struck from the highscore (ADR 43, plan 0024 part 6).
    "CREATE TABLE expeditions (
        id INTEGER PRIMARY KEY,
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE,
        name TEXT NOT NULL,
        start INTEGER NOT NULL,
        end INTEGER NOT NULL,
        UNIQUE (installation, name)
    );
    CREATE TABLE strikes (
        installation INTEGER NOT NULL REFERENCES installations (id) ON DELETE CASCADE,
        kind TEXT NOT NULL,
        name TEXT NOT NULL,
        PRIMARY KEY (installation, kind, name)
    ) WITHOUT ROWID;",
    // 14: each installation's join codes (ADR 45, plan 0026 part 1): the
    // generator's template, empty for none, and the seconds of a turn.
    "ALTER TABLE installations ADD COLUMN join_template TEXT NOT NULL DEFAULT '';
    ALTER TABLE installations ADD COLUMN rotate INTEGER NOT NULL DEFAULT 60;",
    // 15: a name for the captain's key, which admins give it (plan 0027
    // part 2); empty for none.
    "ALTER TABLE installations ADD COLUMN key_name TEXT NOT NULL DEFAULT '';",
    // 16: displays hidden from the front page (plan 0027 part 3).
    "ALTER TABLE displays ADD COLUMN hidden INTEGER NOT NULL DEFAULT 0;",
    // 17: the games in an order of the admins' (plan 0027 part 4), at
    // first the order they were entered in.
    "ALTER TABLE games ADD COLUMN position INTEGER NOT NULL DEFAULT 0;
    UPDATE games SET position = id;",
];

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("{0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("the database has schema version {found}, newer than this harbour's {known}")]
    Newer { found: u32, known: u32 },
}

/// The database, shared by all requests.
pub struct Database {
    connection: Mutex<Connection>,
}

impl Database {
    /// Opens the database at `path`, making it if there is none, and
    /// brings its schema up to date.
    pub fn open(path: &Path) -> Result<Database, DbError> {
        Database::with(Connection::open(path)?)
    }

    /// A database in memory, for tests.
    pub fn in_memory() -> Result<Database, DbError> {
        Database::with(Connection::open_in_memory()?)
    }

    fn with(mut connection: Connection) -> Result<Database, DbError> {
        connection.pragma_update(None, "foreign_keys", true)?;
        connection.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut connection, MIGRATIONS)?;
        Ok(Database {
            connection: Mutex::new(connection),
        })
    }

    /// The connection, for one request at a time.
    pub fn lock(&self) -> MutexGuard<'_, Connection> {
        // A plain connection stays usable after a panic elsewhere.
        self.connection.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The schema version of the database.
    pub fn version(&self) -> Result<u32, DbError> {
        version(&self.lock())
    }
}

fn version(connection: &Connection) -> Result<u32, DbError> {
    Ok(connection.pragma_query_value(None, "user_version", |row| row.get(0))?)
}

/// Runs the migrations not yet done, each in a transaction of its own.
/// Another process may migrate the same file at once (harbour starting
/// while its admin command runs): each step takes the write lock first and
/// then looks at the version, so it runs once, by whoever comes first.
fn migrate(connection: &mut Connection, migrations: &[&str]) -> Result<(), DbError> {
    let known = migrations.len() as u32;
    loop {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let found = version(&transaction)?;
        if found > known {
            return Err(DbError::Newer { found, known });
        }
        let Some(sql) = migrations.get(found as usize) else {
            return Ok(());
        };
        transaction.execute_batch(sql)?;
        transaction.pragma_update(None, "user_version", found + 1)?;
        transaction.commit()?;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("harbour-db-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_new_database_gets_the_whole_schema() {
        let db = Database::in_memory().unwrap();
        assert_eq!(db.version().unwrap(), MIGRATIONS.len() as u32);
        let tables: Vec<String> = db
            .lock()
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(
            tables,
            [
                "admins",
                "blocked",
                "displays",
                "expeditions",
                "games",
                "installations",
                "minutes",
                "options",
                "sailing_counts",
                "sailings",
                "scenes",
                "sessions",
                "soundings",
                "strikes",
                "voyages"
            ]
        );
    }

    #[test]
    fn migrations_run_once_each_in_order_and_last() {
        let path = temp("migrate");
        let mut connection = Connection::open(&path).unwrap();
        let first = ["CREATE TABLE a (x INTEGER)"];
        migrate(&mut connection, &first).unwrap();
        connection.execute("INSERT INTO a VALUES (1)", []).unwrap();
        // Again with one more: only the new one runs, the data stays.
        let second = [first[0], "ALTER TABLE a ADD COLUMN y INTEGER"];
        migrate(&mut connection, &second).unwrap();
        migrate(&mut connection, &second).unwrap();
        assert_eq!(version(&connection).unwrap(), 2);
        let row: (i64, Option<i64>) = connection
            .query_row("SELECT x, y FROM a", [], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap();
        assert_eq!(row, (1, None));
        // A failing migration leaves the version where it was.
        let broken = [second[0], second[1], "NONSENSE"];
        assert!(migrate(&mut connection, &broken).is_err());
        assert_eq!(version(&connection).unwrap(), 2);
        drop(connection);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn two_that_migrate_at_once_do_each_step_once() {
        // harbour starting while its admin command opens the same file: one
        // migrates while the other waits for the lock, and then finds the
        // steps done.
        let path = temp("race");
        let steps = ["CREATE TABLE a (x INTEGER)", "CREATE TABLE b (y INTEGER)"];
        let first = Connection::open(&path).unwrap();
        first.busy_timeout(Duration::from_secs(10)).unwrap();
        first.execute_batch("BEGIN IMMEDIATE").unwrap();
        let other = {
            let path = path.clone();
            std::thread::spawn(move || {
                let mut second = Connection::open(&path).unwrap();
                second.busy_timeout(Duration::from_secs(10)).unwrap();
                migrate(&mut second, &steps).map(|()| version(&second).unwrap())
            })
        };
        // Time for the other to look and wait; were it slower, it would
        // find the steps done anyway.
        std::thread::sleep(Duration::from_millis(300));
        first.execute_batch(&steps.join(";")).unwrap();
        first
            .pragma_update(None, "user_version", steps.len() as u32)
            .unwrap();
        first.execute_batch("COMMIT").unwrap();
        assert_eq!(other.join().unwrap().unwrap(), 2);
        drop(first);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn installations_from_before_get_no_join_codes_and_the_usual_turn() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", true)
            .unwrap();
        migrate(&mut connection, &MIGRATIONS[..14]).unwrap();
        connection
            .execute(
                "INSERT INTO installations (name, created) VALUES ('hall', 9)",
                [],
            )
            .unwrap();
        migrate(&mut connection, MIGRATIONS).unwrap();
        let row: (String, u32) = connection
            .query_row("SELECT join_template, rotate FROM installations", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(row, (String::new(), pixelgischt::join::DEFAULT_ROTATE));
    }

    #[test]
    fn installations_and_displays_outlast_the_tokens_going() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", true)
            .unwrap();
        migrate(&mut connection, &MIGRATIONS[..2]).unwrap();
        connection
            .execute_batch(
                "INSERT INTO installations (id, name, token_hash, created) VALUES (4, 'hall', x'01', 9);
                 INSERT INTO displays (name, installation) VALUES ('a', 4);",
            )
            .unwrap();
        migrate(&mut connection, &MIGRATIONS[..3]).unwrap();
        let row: (i64, String, Option<Vec<u8>>, i64) = connection
            .query_row(
                "SELECT id, name, public_key, created FROM installations",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, (4, "hall".into(), None, 9));
        let display: (String, i64) = connection
            .query_row("SELECT name, installation FROM displays", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .unwrap();
        assert_eq!(display, ("a".into(), 4));
        // The displays still go with their installation.
        connection
            .execute("DELETE FROM installations WHERE id = 4", [])
            .unwrap();
        let left: i64 = connection
            .query_row("SELECT count(*) FROM displays", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0);
    }

    #[test]
    fn games_entered_before_they_could_say_anything_say_nothing() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection, &MIGRATIONS[..5]).unwrap();
        connection
            .execute(
                "INSERT INTO games (reference, following, commit_id, name, fewest, most, hidden, checked)
                 VALUES ('anna/race', 1, 'c', 'Race', 1, 2, 0, 9)",
                [],
            )
            .unwrap();
        migrate(&mut connection, MIGRATIONS).unwrap();
        let row: (String, String, String, Option<Vec<u8>>) = connection
            .query_row(
                "SELECT description, authors, instructions, icon FROM games",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert_eq!(row, (String::new(), String::new(), String::new(), None));
    }

    #[test]
    fn games_entered_before_they_had_a_version_have_none() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection, &MIGRATIONS[..7]).unwrap();
        connection
            .execute(
                "INSERT INTO games (reference, following, commit_id, name, fewest, most, hidden, checked)
                 VALUES ('anna/race', 1, 'c', 'Race', 1, 2, 0, 9)",
                [],
            )
            .unwrap();
        migrate(&mut connection, MIGRATIONS).unwrap();
        let version: Option<String> = connection
            .query_row("SELECT version FROM games", [], |r| r.get(0))
            .unwrap();
        assert_eq!(version, None);
    }

    #[test]
    fn installations_from_before_allow_no_own_games() {
        let mut connection = Connection::open_in_memory().unwrap();
        migrate(&mut connection, &MIGRATIONS[..6]).unwrap();
        connection
            .execute(
                "INSERT INTO installations (name, created) VALUES ('hall', 1)",
                [],
            )
            .unwrap();
        migrate(&mut connection, MIGRATIONS).unwrap();
        let own: bool = connection
            .query_row("SELECT own_games FROM installations", [], |r| r.get(0))
            .unwrap();
        assert!(!own);
        let blocked: i64 = connection
            .query_row("SELECT COUNT(*) FROM blocked", [], |r| r.get(0))
            .unwrap();
        assert_eq!(blocked, 0);
    }

    #[test]
    fn the_displays_gangways_named_go_for_the_ones_admins_enter() {
        let mut connection = Connection::open_in_memory().unwrap();
        connection
            .pragma_update(None, "foreign_keys", true)
            .unwrap();
        migrate(&mut connection, &MIGRATIONS[..3]).unwrap();
        connection
            .execute_batch(
                "INSERT INTO installations (id, name, created) VALUES (4, 'hall', 9);
                 INSERT INTO displays (name, installation) VALUES ('a', 4);",
            )
            .unwrap();
        migrate(&mut connection, MIGRATIONS).unwrap();
        let count = |table: &str| -> i64 {
            connection
                .query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!((count("installations"), count("displays")), (1, 0));
        connection
            .execute(
                "INSERT INTO displays (name, installation, address, title, description, created)
                 VALUES ('a', 4, '10.0.0.5:1337', 'Hall', '', 9)",
                [],
            )
            .unwrap();
        connection
            .execute("DELETE FROM installations WHERE id = 4", [])
            .unwrap();
        assert_eq!(count("displays"), 0);
    }

    #[test]
    fn a_database_newer_than_harbour_is_refused() {
        let path = temp("newer");
        let connection = Connection::open(&path).unwrap();
        connection
            .pragma_update(None, "user_version", MIGRATIONS.len() as u32 + 1)
            .unwrap();
        drop(connection);
        assert!(matches!(Database::open(&path), Err(DbError::Newer { .. })));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn the_database_lasts_in_its_file() {
        let path = temp("file");
        let db = Database::open(&path).unwrap();
        db.lock()
            .execute(
                "INSERT INTO installations (name, created) VALUES ('hall', 0)",
                [],
            )
            .unwrap();
        drop(db);
        let db = Database::open(&path).unwrap();
        let count: i64 = db
            .lock()
            .query_row("SELECT count(*) FROM installations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(count, 1);
        drop(db);
        std::fs::remove_file(&path).unwrap();
    }
}
