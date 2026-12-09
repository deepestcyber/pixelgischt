//! Installations (ADR 28): each one captain with its crew and gangway, made
//! in harbour, with a token its processes log in with and the displays it
//! names. A token is shown once, when it is made; the database keeps only
//! its SHA-256 hash.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use pixelgischt::display::check_name;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::db::{Database, DbError};

/// The name of the installation made from the token of harbour's
/// configuration, before there were installations in the database.
pub const FIRST: &str = "main";

/// An installation's number in the database.
pub type Id = i64;

#[derive(Debug, thiserror::Error)]
pub enum InstallationError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("installation name {0:?}: lower-case letters, digits and -, 1 to 32 of them")]
    Name(String),
    #[error("there is an installation {0:?} already")]
    Taken(String),
    #[error("there is no installation {0:?}")]
    Unknown(String),
    #[error("display {0:?} belongs to another installation")]
    Display(String),
}

impl From<rusqlite::Error> for InstallationError {
    fn from(e: rusqlite::Error) -> Self {
        InstallationError::Db(e.into())
    }
}

/// A new random token: 64 hex digits.
pub fn token() -> String {
    rand::random::<[u8; 32]>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Makes installation `name` with a new token; returns its id and the
/// token, which is not kept.
pub fn add(db: &Database, name: &str) -> Result<(Id, String), InstallationError> {
    let token = token();
    let id = add_with(db, name, &token)?;
    Ok((id, token))
}

fn add_with(db: &Database, name: &str, token: &str) -> Result<Id, InstallationError> {
    if check_name(name).is_err() {
        return Err(InstallationError::Name(name.into()));
    }
    let connection = db.lock();
    let added = connection.execute(
        "INSERT INTO installations (name, token_hash, created) VALUES (?1, ?2, ?3)
         ON CONFLICT (name) DO NOTHING",
        params![name, hash(token), now()],
    )?;
    if added == 0 {
        return Err(InstallationError::Taken(name.into()));
    }
    Ok(connection.last_insert_rowid())
}

/// Gives installation `name` a new token, which ends the old one; returns
/// it.
pub fn renew(db: &Database, name: &str) -> Result<String, InstallationError> {
    let token = token();
    let changed = db.lock().execute(
        "UPDATE installations SET token_hash = ?1 WHERE name = ?2",
        params![hash(&token), name],
    )?;
    if changed == 0 {
        return Err(InstallationError::Unknown(name.into()));
    }
    Ok(token)
}

/// The installation whose token is `token`, if any.
pub fn by_token(db: &Database, token: &str) -> Result<Option<Id>, InstallationError> {
    Ok(db
        .lock()
        .query_row(
            "SELECT id FROM installations WHERE token_hash = ?1",
            [hash(token)],
            |row| row.get(0),
        )
        .optional()?)
}

/// The names of all installations, by id.
pub fn list(db: &Database) -> Result<BTreeMap<Id, String>, InstallationError> {
    let connection = db.lock();
    let mut statement = connection.prepare("SELECT id, name FROM installations")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// With no installation yet, makes the first from the token of harbour's
/// configuration, so that a gangway docking with it goes on doing so.
/// Returns whether it did.
pub fn adopt(db: &Database, token: &str) -> Result<bool, InstallationError> {
    if !list(db)?.is_empty() {
        return Ok(false);
    }
    add_with(db, FIRST, token)?;
    Ok(true)
}

/// Every display named, with its installation.
pub fn displays(db: &Database) -> Result<BTreeMap<String, Id>, InstallationError> {
    let connection = db.lock();
    let mut statement = connection.prepare("SELECT name, installation FROM displays")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The displays of `installation` are `names` now. Fails, changing
/// nothing, when another installation has one of them.
pub fn name_displays<'a>(
    db: &Database,
    installation: Id,
    names: impl IntoIterator<Item = &'a String>,
) -> Result<(), InstallationError> {
    let mut connection = db.lock();
    let transaction = connection.transaction()?;
    transaction.execute(
        "DELETE FROM displays WHERE installation = ?1",
        [installation],
    )?;
    for name in names {
        let added = transaction.execute(
            "INSERT INTO displays (name, installation) VALUES (?1, ?2)
             ON CONFLICT (name) DO NOTHING",
            params![name, installation],
        )?;
        if added == 0 {
            return Err(InstallationError::Display(name.clone()));
        }
    }
    transaction.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn tokens_are_new_each_time_and_kept_only_as_hashes() {
        let db = Database::in_memory().unwrap();
        let (hall, token) = add(&db, "hall").unwrap();
        assert_eq!(token.len(), 64);
        assert!(token.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(by_token(&db, &token).unwrap(), Some(hall));
        assert_eq!(by_token(&db, "wrong").unwrap(), None);
        let kept: Vec<u8> = db
            .lock()
            .query_row("SELECT token_hash FROM installations", [], |r| r.get(0))
            .unwrap();
        assert_eq!(kept.len(), 32);
        assert!(!String::from_utf8_lossy(&kept).contains(&token));
        // A new token ends the old one.
        let renewed = renew(&db, "hall").unwrap();
        assert_ne!(renewed, token);
        assert_eq!(by_token(&db, &token).unwrap(), None);
        assert_eq!(by_token(&db, &renewed).unwrap(), Some(hall));
        assert!(matches!(
            renew(&db, "foyer"),
            Err(InstallationError::Unknown(_))
        ));
    }

    #[test]
    fn names_are_proper_and_unique() {
        let db = Database::in_memory().unwrap();
        add(&db, "hall").unwrap();
        assert!(matches!(add(&db, "hall"), Err(InstallationError::Taken(_))));
        assert!(matches!(add(&db, "Hall"), Err(InstallationError::Name(_))));
        assert!(matches!(add(&db, ""), Err(InstallationError::Name(_))));
        let (foyer, _) = add(&db, "foyer").unwrap();
        assert_eq!(list(&db).unwrap()[&foyer], "foyer");
        assert_eq!(list(&db).unwrap().len(), 2);
    }

    #[test]
    fn the_configurations_token_makes_the_first_installation_once() {
        let db = Database::in_memory().unwrap();
        assert!(adopt(&db, "0123456789abcdef").unwrap());
        let id = by_token(&db, "0123456789abcdef").unwrap().unwrap();
        assert_eq!(list(&db).unwrap()[&id], FIRST);
        assert!(!adopt(&db, "fedcba9876543210").unwrap());
        assert_eq!(by_token(&db, "fedcba9876543210").unwrap(), None);
    }

    #[test]
    fn display_names_are_unique_across_installations() {
        let db = Database::in_memory().unwrap();
        let (hall, _) = add(&db, "hall").unwrap();
        let (foyer, _) = add(&db, "foyer").unwrap();
        name_displays(&db, hall, &names(&["a", "b"])).unwrap();
        // Named anew: the old ones go.
        name_displays(&db, hall, &names(&["b", "c"])).unwrap();
        name_displays(&db, foyer, &names(&["d"])).unwrap();
        let all = displays(&db).unwrap();
        assert_eq!(
            all,
            BTreeMap::from([("b".into(), hall), ("c".into(), hall), ("d".into(), foyer)])
        );
        // Another installation's name: refused, nothing changed.
        assert!(matches!(
            name_displays(&db, foyer, &names(&["c", "e"])),
            Err(InstallationError::Display(name)) if name == "c"
        ));
        assert_eq!(displays(&db).unwrap(), all);
    }
}
