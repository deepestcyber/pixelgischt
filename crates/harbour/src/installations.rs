//! Installations (ADR 28): each one captain with its crew, made in harbour,
//! with the public key of its captain, which an admin registers and the
//! captain logs in with (ADR 31), and the displays it names.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use pixelgischt::display::check_name;
use pixelgischt::login::PUBLIC_KEY;
use rusqlite::{OptionalExtension, params};

use crate::db::{Database, DbError};

/// An installation's number in the database.
pub type Id = i64;

/// A captain's public key.
pub type Key = [u8; PUBLIC_KEY];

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
    #[error("this key belongs to another installation")]
    KeyTaken,
}

impl From<rusqlite::Error> for InstallationError {
    fn from(e: rusqlite::Error) -> Self {
        InstallationError::Db(e.into())
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Makes installation `name`, without a key yet; returns its id.
pub fn add(db: &Database, name: &str) -> Result<Id, InstallationError> {
    if check_name(name).is_err() {
        return Err(InstallationError::Name(name.into()));
    }
    let connection = db.lock();
    let added = connection.execute(
        "INSERT INTO installations (name, created) VALUES (?1, ?2)
         ON CONFLICT (name) DO NOTHING",
        params![name, now()],
    )?;
    if added == 0 {
        return Err(InstallationError::Taken(name.into()));
    }
    Ok(connection.last_insert_rowid())
}

/// Registers `key`, the public key of its captain, with installation
/// `name`, in place of the key it had; returns the installation's id.
pub fn register(db: &Database, name: &str, key: &Key) -> Result<Id, InstallationError> {
    let connection = db.lock();
    let taken: Option<String> = connection
        .query_row(
            "SELECT name FROM installations WHERE public_key = ?1",
            [key.as_slice()],
            |row| row.get(0),
        )
        .optional()?;
    if taken.is_some_and(|other| other != name) {
        return Err(InstallationError::KeyTaken);
    }
    connection
        .query_row(
            "UPDATE installations SET public_key = ?1 WHERE name = ?2 RETURNING id",
            params![key.as_slice(), name],
            |row| row.get(0),
        )
        .optional()?
        .ok_or_else(|| InstallationError::Unknown(name.into()))
}

/// The installation whose captain's key is `key`, if any.
pub fn by_key(db: &Database, key: &Key) -> Result<Option<Id>, InstallationError> {
    Ok(db
        .lock()
        .query_row(
            "SELECT id FROM installations WHERE public_key = ?1",
            [key.as_slice()],
            |row| row.get(0),
        )
        .optional()?)
}

/// The key registered with `installation`, if any.
pub fn key_of(db: &Database, installation: Id) -> Result<Option<Key>, InstallationError> {
    let key: Option<Option<Vec<u8>>> = db
        .lock()
        .query_row(
            "SELECT public_key FROM installations WHERE id = ?1",
            [installation],
            |row| row.get(0),
        )
        .optional()?;
    Ok(key.flatten().and_then(|k| k.try_into().ok()))
}

/// The names of all installations, by id.
pub fn list(db: &Database) -> Result<BTreeMap<Id, String>, InstallationError> {
    let connection = db.lock();
    let mut statement = connection.prepare("SELECT id, name FROM installations")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The keys registered, by installation.
pub fn keys(db: &Database) -> Result<BTreeMap<Id, Key>, InstallationError> {
    let connection = db.lock();
    let mut statement = connection
        .prepare("SELECT id, public_key FROM installations WHERE public_key IS NOT NULL")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, Id>(0)?, row.get::<_, Vec<u8>>(1)?))
    })?;
    let mut keys = BTreeMap::new();
    for row in rows {
        let (id, key) = row?;
        if let Ok(key) = key.try_into() {
            keys.insert(id, key);
        }
    }
    Ok(keys)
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
    fn a_key_registered_finds_its_installation() {
        let db = Database::in_memory().unwrap();
        let hall = add(&db, "hall").unwrap();
        let foyer = add(&db, "foyer").unwrap();
        assert_eq!(key_of(&db, hall).unwrap(), None);
        assert_eq!(register(&db, "hall", &[1; PUBLIC_KEY]).unwrap(), hall);
        assert_eq!(by_key(&db, &[1; PUBLIC_KEY]).unwrap(), Some(hall));
        assert_eq!(key_of(&db, hall).unwrap(), Some([1; PUBLIC_KEY]));
        // Again, the same: nothing changes. Another: the old one goes.
        register(&db, "hall", &[1; PUBLIC_KEY]).unwrap();
        register(&db, "hall", &[2; PUBLIC_KEY]).unwrap();
        assert_eq!(by_key(&db, &[1; PUBLIC_KEY]).unwrap(), None);
        assert_eq!(by_key(&db, &[2; PUBLIC_KEY]).unwrap(), Some(hall));
        // Another installation's key, or no installation: refused.
        assert!(matches!(
            register(&db, "foyer", &[2; PUBLIC_KEY]),
            Err(InstallationError::KeyTaken)
        ));
        assert!(matches!(
            register(&db, "cellar", &[3; PUBLIC_KEY]),
            Err(InstallationError::Unknown(_))
        ));
        assert_eq!(
            keys(&db).unwrap(),
            BTreeMap::from([(hall, [2; PUBLIC_KEY])])
        );
        assert_eq!(key_of(&db, foyer).unwrap(), None);
        assert_eq!(key_of(&db, 99).unwrap(), None);
    }

    #[test]
    fn names_are_proper_and_unique() {
        let db = Database::in_memory().unwrap();
        add(&db, "hall").unwrap();
        assert!(matches!(add(&db, "hall"), Err(InstallationError::Taken(_))));
        assert!(matches!(add(&db, "Hall"), Err(InstallationError::Name(_))));
        assert!(matches!(add(&db, ""), Err(InstallationError::Name(_))));
        let foyer = add(&db, "foyer").unwrap();
        assert_eq!(list(&db).unwrap()[&foyer], "foyer");
        assert_eq!(list(&db).unwrap().len(), 2);
    }

    #[test]
    fn display_names_are_unique_across_installations() {
        let db = Database::in_memory().unwrap();
        let hall = add(&db, "hall").unwrap();
        let foyer = add(&db, "foyer").unwrap();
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
