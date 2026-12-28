//! Installations (ADR 28): each one captain with its crew, made in harbour,
//! with the public key of its captain, which an admin registers and the
//! captain logs in with (ADR 31), and its displays ([`crate::displays`]).

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use pixelgischt::display::check_name;
use pixelgischt::join::{JoinCodes, MAX_ROTATE, check_template};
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
    #[error("this key belongs to another installation")]
    KeyTaken,
    #[error("{0}")]
    Join(String),
    #[error("the key's name: at most {MAX_KEY_NAME} characters, no control characters")]
    KeyName,
}

/// The characters of a key's name, at most.
pub const MAX_KEY_NAME: usize = 40;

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

/// The installation named `name`, with its key if one is registered.
pub fn by_name(db: &Database, name: &str) -> Result<Option<(Id, Option<Key>)>, InstallationError> {
    let found: Option<(Id, Option<Vec<u8>>)> = db
        .lock()
        .query_row(
            "SELECT id, public_key FROM installations WHERE name = ?1",
            [name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    Ok(found.map(|(id, key)| (id, key.and_then(|k| k.try_into().ok()))))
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

/// Names the key of installation `name`'s captain `key_name`, trimmed;
/// empty for no name.
pub fn name_key(db: &Database, name: &str, key_name: &str) -> Result<(), InstallationError> {
    let key_name = key_name.trim();
    if key_name.chars().count() > MAX_KEY_NAME || key_name.chars().any(char::is_control) {
        return Err(InstallationError::KeyName);
    }
    let changed = db.lock().execute(
        "UPDATE installations SET key_name = ?2 WHERE name = ?1",
        params![name, key_name],
    )?;
    if changed == 0 {
        return Err(InstallationError::Unknown(name.into()));
    }
    Ok(())
}

/// The names of the captains' keys, by installation; empty for none.
pub fn key_names(db: &Database) -> Result<BTreeMap<Id, String>, InstallationError> {
    let connection = db.lock();
    let mut statement = connection.prepare("SELECT id, key_name FROM installations")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Removes installation `name` and with it, by the database's cascade,
/// its displays, its key and its statistics; it is no longer the default.
/// Its id, for what harbour keeps of it beside the database.
pub fn remove(db: &Database, name: &str) -> Result<Id, InstallationError> {
    let mut connection = db.lock();
    let transaction = connection.transaction()?;
    let id: Id = transaction
        .query_row(
            "DELETE FROM installations WHERE name = ?1 RETURNING id",
            [name],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| InstallationError::Unknown(name.into()))?;
    transaction.execute(
        "DELETE FROM options WHERE name = ?1 AND value = ?2",
        params![DEFAULT, id],
    )?;
    transaction.commit()?;
    Ok(id)
}

/// The name of the default installation in `options`.
const DEFAULT: &str = "default_installation";

/// The installation sailors follow when they name none (ADR 46), if the
/// admins chose one.
pub fn default(db: &Database) -> Result<Option<Id>, InstallationError> {
    Ok(db
        .lock()
        .query_row(
            "SELECT i.id FROM options o JOIN installations i ON i.id = o.value
             WHERE o.name = ?1",
            [DEFAULT],
            |r| r.get(0),
        )
        .optional()?)
}

/// Makes installation `name` the default, or none.
pub fn set_default(db: &Database, name: Option<&str>) -> Result<(), InstallationError> {
    let connection = db.lock();
    match name {
        None => {
            connection.execute("DELETE FROM options WHERE name = ?1", [DEFAULT])?;
        }
        Some(name) => {
            let id: Id = connection
                .query_row(
                    "SELECT id FROM installations WHERE name = ?1",
                    [name],
                    |r| r.get(0),
                )
                .optional()?
                .ok_or_else(|| InstallationError::Unknown(name.into()))?;
            connection.execute(
                "INSERT INTO options (name, value) VALUES (?1, ?2)
                 ON CONFLICT (name) DO UPDATE SET value = excluded.value",
                params![DEFAULT, id],
            )?;
        }
    }
    Ok(())
}

/// Installation `installation`'s join codes (ADR 45); the defaults for an
/// installation that is not there.
pub fn join_codes(db: &Database, installation: Id) -> Result<JoinCodes, InstallationError> {
    Ok(db
        .lock()
        .query_row(
            "SELECT join_template, rotate FROM installations WHERE id = ?1",
            [installation],
            |row| {
                Ok(JoinCodes {
                    template: row.get(0)?,
                    rotate: row.get(1)?,
                })
            },
        )
        .optional()?
        .unwrap_or_default())
}

/// Sets installation `name`'s join codes, once checked: the template as
/// [`check_template`] takes it, the turn at most [`MAX_ROTATE`] seconds.
pub fn set_join_codes(
    db: &Database,
    name: &str,
    codes: &JoinCodes,
) -> Result<(), InstallationError> {
    check_template(&codes.template).map_err(InstallationError::Join)?;
    if codes.rotate > MAX_ROTATE {
        return Err(InstallationError::Join(format!(
            "a turn takes at most {MAX_ROTATE} seconds"
        )));
    }
    let changed = db.lock().execute(
        "UPDATE installations SET join_template = ?2, rotate = ?3 WHERE name = ?1",
        params![name, codes.template, codes.rotate],
    )?;
    if changed == 0 {
        return Err(InstallationError::Unknown(name.into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_codes_are_kept_once_checked() {
        let db = Database::in_memory().unwrap();
        let hall = add(&db, "hall").unwrap();
        let foyer = add(&db, "foyer").unwrap();
        // A new installation: no template, the usual turn.
        assert_eq!(join_codes(&db, hall).unwrap(), JoinCodes::default());
        let codes = JoinCodes {
            template: "https://qr.example/render.png?content={url}&width={width}".into(),
            rotate: 30,
        };
        set_join_codes(&db, "hall", &codes).unwrap();
        assert_eq!(join_codes(&db, hall).unwrap(), codes);
        assert_eq!(join_codes(&db, foyer).unwrap(), JoinCodes::default());
        // The longest turn passes, a longer one or a wrong template not;
        // what was kept stays.
        let longest = JoinCodes {
            rotate: MAX_ROTATE,
            ..codes.clone()
        };
        set_join_codes(&db, "hall", &longest).unwrap();
        for wrong in [
            JoinCodes {
                rotate: MAX_ROTATE + 1,
                ..codes.clone()
            },
            JoinCodes {
                template: "http://qr.example/{url}".into(),
                ..codes.clone()
            },
            JoinCodes {
                template: "https://qr.example/{name}".into(),
                ..codes.clone()
            },
        ] {
            assert!(matches!(
                set_join_codes(&db, "hall", &wrong),
                Err(InstallationError::Join(_))
            ));
        }
        assert_eq!(join_codes(&db, hall).unwrap(), longest);
        // None, and no turns: fine. No such installation: told.
        let off = JoinCodes {
            template: String::new(),
            rotate: 0,
        };
        set_join_codes(&db, "hall", &off).unwrap();
        assert_eq!(join_codes(&db, hall).unwrap(), off);
        assert!(matches!(
            set_join_codes(&db, "cellar", &off),
            Err(InstallationError::Unknown(_))
        ));
        assert_eq!(join_codes(&db, 99).unwrap(), JoinCodes::default());
    }

    #[test]
    fn the_admins_choose_a_default_installation_or_none() {
        let db = Database::in_memory().unwrap();
        assert_eq!(default(&db).unwrap(), None);
        let hall = add(&db, "hall").unwrap();
        let foyer = add(&db, "foyer").unwrap();
        assert_eq!(default(&db).unwrap(), None);
        set_default(&db, Some("hall")).unwrap();
        assert_eq!(default(&db).unwrap(), Some(hall));
        set_default(&db, Some("foyer")).unwrap();
        assert_eq!(default(&db).unwrap(), Some(foyer));
        // An unknown one changes nothing.
        assert!(matches!(
            set_default(&db, Some("attic")),
            Err(InstallationError::Unknown(_))
        ));
        assert_eq!(default(&db).unwrap(), Some(foyer));
        set_default(&db, None).unwrap();
        assert_eq!(default(&db).unwrap(), None);
        set_default(&db, None).unwrap();
        // Other options stay apart.
        crate::dev::set_allowed(&db, true).unwrap();
        assert_eq!(default(&db).unwrap(), None);
    }

    #[test]
    fn a_removed_installation_takes_the_default_and_its_key_with_it() {
        let db = Database::in_memory().unwrap();
        let hall = add(&db, "hall").unwrap();
        let foyer = add(&db, "foyer").unwrap();
        register(&db, "hall", &[1; PUBLIC_KEY]).unwrap();
        set_default(&db, Some("hall")).unwrap();
        assert_eq!(remove(&db, "hall").unwrap(), hall);
        assert_eq!(default(&db).unwrap(), None);
        assert_eq!(by_key(&db, &[1; PUBLIC_KEY]).unwrap(), None);
        assert_eq!(list(&db).unwrap().into_keys().collect::<Vec<_>>(), [foyer]);
        // Another's default stays; the name is free again.
        set_default(&db, Some("foyer")).unwrap();
        add(&db, "cellar").unwrap();
        remove(&db, "cellar").unwrap();
        assert_eq!(default(&db).unwrap(), Some(foyer));
        assert!(matches!(
            remove(&db, "hall"),
            Err(InstallationError::Unknown(_))
        ));
        assert_ne!(add(&db, "hall").unwrap(), foyer);
    }

    #[test]
    fn a_key_has_a_name_trimmed_short_and_plain() {
        let db = Database::in_memory().unwrap();
        let hall = add(&db, "hall").unwrap();
        let foyer = add(&db, "foyer").unwrap();
        assert_eq!(key_names(&db).unwrap()[&hall], "");
        name_key(&db, "hall", "  laptop of the hall ").unwrap();
        name_key(&db, "foyer", &"ä".repeat(MAX_KEY_NAME)).unwrap();
        let names = key_names(&db).unwrap();
        assert_eq!(names[&hall], "laptop of the hall");
        assert_eq!(names[&foyer], "ä".repeat(MAX_KEY_NAME));
        // A new key leaves the name to the admin.
        register(&db, "hall", &[1; PUBLIC_KEY]).unwrap();
        assert_eq!(key_names(&db).unwrap()[&hall], "laptop of the hall");
        name_key(&db, "hall", "").unwrap();
        assert_eq!(key_names(&db).unwrap()[&hall], "");
        for bad in ["a".repeat(MAX_KEY_NAME + 1), "tab\there".into()] {
            assert!(matches!(
                name_key(&db, "hall", &bad),
                Err(InstallationError::KeyName)
            ));
        }
        assert!(matches!(
            name_key(&db, "attic", "x"),
            Err(InstallationError::Unknown(_))
        ));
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
}
