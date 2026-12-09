//! Admins (ADR 28): accounts with a password, kept as an Argon2id hash, and
//! the sessions of those logged in. A session's token lives in a cookie;
//! the database keeps only its SHA-256 hash.

use std::collections::BTreeMap;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use argon2::Argon2;
use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use pixelgischt::display::check_name;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::db::{Database, DbError};

/// An admin's number in the database.
pub type Id = i64;

/// The shortest password taken.
pub const MIN_PASSWORD: usize = 12;

/// The longest password taken: Argon2 hashes any length, but there is no
/// need to let anyone make harbour hash megabytes.
pub const MAX_PASSWORD: usize = 256;

/// How long a session lasts, in seconds: a week.
pub const SESSION: i64 = 7 * 24 * 60 * 60;

#[derive(Debug, thiserror::Error)]
pub enum AdminError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("admin name {0:?}: lower-case letters, digits and -, 1 to 32 of them")]
    Name(String),
    #[error("there is an admin {0:?} already")]
    Taken(String),
    #[error("there is no admin {0:?}")]
    Unknown(String),
    #[error("a password has {MIN_PASSWORD} to {MAX_PASSWORD} characters")]
    Password,
    #[error("the last admin stays")]
    Last,
    #[error("hashing the password: {0}")]
    Hash(String),
}

impl From<rusqlite::Error> for AdminError {
    fn from(e: rusqlite::Error) -> Self {
        AdminError::Db(e.into())
    }
}

/// An admin logged in.
#[derive(Clone, Debug, PartialEq)]
pub struct Admin {
    pub id: Id,
    pub name: String,
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn check_password(password: &str) -> Result<(), AdminError> {
    let length = password.chars().count();
    if (MIN_PASSWORD..=MAX_PASSWORD).contains(&length) {
        Ok(())
    } else {
        Err(AdminError::Password)
    }
}

fn hash_password(password: &str) -> Result<String, AdminError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|e| AdminError::Hash(e.to_string()))
}

/// Whether `password` is the one hashed in `hash`.
fn verify(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

/// A hash to check passwords against for names nobody has, so that a
/// wrong name takes as long as a wrong password.
fn decoy() -> &'static str {
    static DECOY: OnceLock<String> = OnceLock::new();
    DECOY.get_or_init(|| {
        hash_password("no admin has this password").expect("Argon2 hashes with its defaults")
    })
}

/// Makes admin `name`.
pub fn add(db: &Database, name: &str, password: &str) -> Result<Id, AdminError> {
    if check_name(name).is_err() {
        return Err(AdminError::Name(name.into()));
    }
    check_password(password)?;
    let hash = hash_password(password)?;
    let connection = db.lock();
    let added = connection.execute(
        "INSERT INTO admins (name, password, created) VALUES (?1, ?2, ?3)
         ON CONFLICT (name) DO NOTHING",
        params![name, hash, now()],
    )?;
    if added == 0 {
        return Err(AdminError::Taken(name.into()));
    }
    Ok(connection.last_insert_rowid())
}

/// Sets the password of admin `name` and ends their sessions.
pub fn set_password(db: &Database, name: &str, password: &str) -> Result<(), AdminError> {
    check_password(password)?;
    let hash = hash_password(password)?;
    let mut connection = db.lock();
    let transaction = connection.transaction()?;
    let changed = transaction.execute(
        "UPDATE admins SET password = ?1 WHERE name = ?2",
        params![hash, name],
    )?;
    if changed == 0 {
        return Err(AdminError::Unknown(name.into()));
    }
    transaction.execute(
        "DELETE FROM sessions WHERE admin = (SELECT id FROM admins WHERE name = ?1)",
        [name],
    )?;
    transaction.commit()?;
    Ok(())
}

/// Removes admin `name`, with their sessions; not the last one.
pub fn remove(db: &Database, name: &str) -> Result<(), AdminError> {
    let mut connection = db.lock();
    let transaction = connection.transaction()?;
    let count: i64 = transaction.query_row("SELECT count(*) FROM admins", [], |r| r.get(0))?;
    let exists = transaction
        .query_row("SELECT 1 FROM admins WHERE name = ?1", [name], |_| Ok(()))
        .optional()?
        .is_some();
    if !exists {
        return Err(AdminError::Unknown(name.into()));
    }
    if count <= 1 {
        return Err(AdminError::Last);
    }
    transaction.execute("DELETE FROM admins WHERE name = ?1", [name])?;
    transaction.commit()?;
    Ok(())
}

/// The names of all admins, by id.
pub fn list(db: &Database) -> Result<BTreeMap<Id, String>, AdminError> {
    let connection = db.lock();
    let mut statement = connection.prepare("SELECT id, name FROM admins")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// The admin with this name and password, if any. Takes about as long for
/// a name nobody has.
pub fn check(db: &Database, name: &str, password: &str) -> Result<Option<Admin>, AdminError> {
    if password.chars().count() > MAX_PASSWORD {
        return Ok(None);
    }
    let found: Option<(Id, String)> = db
        .lock()
        .query_row(
            "SELECT id, password FROM admins WHERE name = ?1",
            [name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    match found {
        Some((id, hash)) if verify(password, &hash) => Ok(Some(Admin {
            id,
            name: name.into(),
        })),
        Some(_) => Ok(None),
        None => {
            verify(password, decoy());
            Ok(None)
        }
    }
}

fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// Starts a session of `admin`, lasting [`SESSION`]; returns its token.
pub fn login(db: &Database, admin: Id) -> Result<String, AdminError> {
    let token = crate::installations::token();
    let connection = db.lock();
    connection.execute("DELETE FROM sessions WHERE expires <= ?1", [now()])?;
    connection.execute(
        "INSERT INTO sessions (token_hash, admin, expires) VALUES (?1, ?2, ?3)",
        params![hash_token(&token), admin, now() + SESSION],
    )?;
    Ok(token)
}

/// The admin whose session has this token, while it lasts.
pub fn session(db: &Database, token: &str) -> Result<Option<Admin>, AdminError> {
    Ok(db
        .lock()
        .query_row(
            "SELECT admins.id, admins.name FROM sessions JOIN admins ON admins.id = sessions.admin
             WHERE sessions.token_hash = ?1 AND sessions.expires > ?2",
            params![hash_token(token), now()],
            |row| {
                Ok(Admin {
                    id: row.get(0)?,
                    name: row.get(1)?,
                })
            },
        )
        .optional()?)
}

/// Ends the session with this token.
pub fn logout(db: &Database, token: &str) -> Result<(), AdminError> {
    db.lock().execute(
        "DELETE FROM sessions WHERE token_hash = ?1",
        [hash_token(token)],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "correct horse battery";

    #[test]
    fn passwords_are_kept_as_argon2id_hashes_and_checked() {
        let db = Database::in_memory().unwrap();
        let id = add(&db, "anna", PASSWORD).unwrap();
        let kept: String = db
            .lock()
            .query_row("SELECT password FROM admins", [], |r| r.get(0))
            .unwrap();
        assert!(kept.starts_with("$argon2id$"), "{kept}");
        assert!(!kept.contains(PASSWORD));
        assert_eq!(
            check(&db, "anna", PASSWORD).unwrap(),
            Some(Admin {
                id,
                name: "anna".into()
            })
        );
        assert_eq!(check(&db, "anna", "wrong horse battery").unwrap(), None);
        assert_eq!(check(&db, "bert", PASSWORD).unwrap(), None);
        assert_eq!(
            check(&db, "anna", &"x".repeat(MAX_PASSWORD + 1)).unwrap(),
            None
        );
    }

    #[test]
    fn names_and_passwords_are_checked() {
        let db = Database::in_memory().unwrap();
        add(&db, "anna", PASSWORD).unwrap();
        assert!(matches!(
            add(&db, "anna", PASSWORD),
            Err(AdminError::Taken(_))
        ));
        assert!(matches!(
            add(&db, "Anna", PASSWORD),
            Err(AdminError::Name(_))
        ));
        assert!(matches!(
            add(&db, "bert", "short"),
            Err(AdminError::Password)
        ));
        assert!(matches!(
            add(&db, "bert", &"x".repeat(MAX_PASSWORD + 1)),
            Err(AdminError::Password)
        ));
        assert_eq!(list(&db).unwrap().len(), 1);
    }

    #[test]
    fn sessions_last_until_logout_or_a_new_password() {
        let db = Database::in_memory().unwrap();
        let anna = add(&db, "anna", PASSWORD).unwrap();
        let first = login(&db, anna).unwrap();
        let second = login(&db, anna).unwrap();
        assert_ne!(first, second);
        assert_eq!(session(&db, &first).unwrap().unwrap().name, "anna");
        assert_eq!(session(&db, "nothing").unwrap(), None);
        logout(&db, &first).unwrap();
        assert_eq!(session(&db, &first).unwrap(), None);
        assert!(session(&db, &second).unwrap().is_some());
        // A new password ends every session.
        set_password(&db, "anna", "another long password").unwrap();
        assert_eq!(session(&db, &second).unwrap(), None);
        assert!(check(&db, "anna", PASSWORD).unwrap().is_none());
        assert!(
            check(&db, "anna", "another long password")
                .unwrap()
                .is_some()
        );
        assert!(matches!(
            set_password(&db, "bert", PASSWORD),
            Err(AdminError::Unknown(_))
        ));
    }

    #[test]
    fn sessions_end_when_they_expire() {
        let db = Database::in_memory().unwrap();
        let anna = add(&db, "anna", PASSWORD).unwrap();
        let token = login(&db, anna).unwrap();
        db.lock()
            .execute("UPDATE sessions SET expires = ?1", [now() - 1])
            .unwrap();
        assert_eq!(session(&db, &token).unwrap(), None);
        // The next login clears it away.
        login(&db, anna).unwrap();
        let left: i64 = db
            .lock()
            .query_row("SELECT count(*) FROM sessions", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 1);
    }

    #[test]
    fn removing_an_admin_ends_their_sessions_but_the_last_stays() {
        let db = Database::in_memory().unwrap();
        let anna = add(&db, "anna", PASSWORD).unwrap();
        add(&db, "bert", PASSWORD).unwrap();
        let token = login(&db, anna).unwrap();
        remove(&db, "anna").unwrap();
        assert_eq!(session(&db, &token).unwrap(), None);
        assert!(matches!(remove(&db, "bert"), Err(AdminError::Last)));
        assert!(matches!(remove(&db, "anna"), Err(AdminError::Unknown(_))));
        assert_eq!(list(&db).unwrap().values().collect::<Vec<_>>(), ["bert"]);
    }
}
