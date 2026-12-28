//! Displays (ADR 32): admins enter them in harbour, per installation, and
//! the installation's captain fetches the list. Each has a name, unique
//! across installations, which its QR code links to (`/d/NAME`); a
//! Pixelflut address, `HOST:PORT`, that only means something in the
//! captain's network and that harbour checks but never resolves; a title,
//! such as "Foyer im 1. OG"; and a description, more plain text, which may
//! be empty. Title and description are public: the phones' page and the
//! list of displays show them.

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use pixelgischt::display::{Listed, Listing, check_address, check_name};
use pixelgischt::join::JoinCodes;
use pixelgischt::login::hex;
use rusqlite::{OptionalExtension, params};
use sha2::{Digest, Sha256};

use crate::db::{Database, DbError};
use crate::installations::{self, Id};

/// The longest title, in characters.
pub const MAX_TITLE: usize = 64;

/// The longest description, in characters.
pub const MAX_DESCRIPTION: usize = 1000;

/// Displays of one installation, at most.
pub const MAX_DISPLAYS: usize = 64;

#[derive(Debug, thiserror::Error)]
pub enum DisplayError {
    #[error(transparent)]
    Db(#[from] DbError),
    #[error("{0}")]
    Checked(String),
    #[error("there is a display {0:?} already")]
    Taken(String),
    #[error("there is no display {0:?}")]
    Unknown(String),
    #[error("there is no installation {0:?}")]
    NoInstallation(String),
    #[error("installation {0:?} has {MAX_DISPLAYS} displays already")]
    Full(String),
}

impl From<rusqlite::Error> for DisplayError {
    fn from(e: rusqlite::Error) -> Self {
        DisplayError::Db(e.into())
    }
}

/// A display as an admin enters it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Fields {
    pub name: String,
    pub address: String,
    pub title: String,
    pub description: String,
}

/// A display as harbour keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Display {
    pub name: String,
    pub installation: Id,
    pub address: String,
    pub title: String,
    pub description: String,
    /// Left out of harbour's front page; all else stays as for any
    /// display.
    pub hidden: bool,
}

impl Display {
    fn listed(self) -> Listed {
        Listed {
            name: self.name,
            address: self.address,
            title: self.title,
            description: self.description,
        }
    }
}

/// Checks what an admin entered: proper name and address, a title of one
/// line, 1 to [`MAX_TITLE`] characters, a description of at most
/// [`MAX_DESCRIPTION`]; both without control characters but the
/// description's line breaks. Gives them back tidied: spaces around trimmed,
/// line breaks as `\n`.
pub fn check(fields: &Fields) -> Result<Fields, DisplayError> {
    let wrong = |text: String| Err(DisplayError::Checked(text));
    let name = fields.name.trim();
    if let Err(e) = check_name(name) {
        return wrong(e);
    }
    let address = fields.address.trim();
    if let Err(e) = check_address(address) {
        return wrong(e);
    }
    let title = fields.title.trim();
    if title.is_empty() || title.chars().count() > MAX_TITLE {
        return wrong(format!("the title takes 1 to {MAX_TITLE} characters"));
    }
    if title.chars().any(char::is_control) {
        return wrong("the title is one line of text".into());
    }
    let description = fields.description.replace("\r\n", "\n");
    let description = description.trim();
    if description.chars().count() > MAX_DESCRIPTION {
        return wrong(format!(
            "the description takes at most {MAX_DESCRIPTION} characters"
        ));
    }
    if description.chars().any(|c| c.is_control() && c != '\n') {
        return wrong("the description is plain text".into());
    }
    Ok(Fields {
        name: name.into(),
        address: address.into(),
        title: title.into(),
        description: description.into(),
    })
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

/// Whether `e` is the database refusing a second display of that name.
fn taken(e: &rusqlite::Error) -> bool {
    matches!(
        e,
        rusqlite::Error::SqliteFailure(f, _)
            if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE
    )
}

/// Adds a display to installation `installation`, after [`check`].
pub fn add(db: &Database, installation: &str, fields: &Fields) -> Result<(), DisplayError> {
    let fields = check(fields)?;
    let connection = db.lock();
    let id: Id = connection
        .query_row(
            "SELECT id FROM installations WHERE name = ?1",
            [installation],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| DisplayError::NoInstallation(installation.into()))?;
    let count: i64 = connection.query_row(
        "SELECT count(*) FROM displays WHERE installation = ?1",
        [id],
        |r| r.get(0),
    )?;
    if count as usize >= MAX_DISPLAYS {
        return Err(DisplayError::Full(installation.into()));
    }
    connection
        .execute(
            "INSERT INTO displays (name, installation, address, title, description, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                fields.name,
                id,
                fields.address,
                fields.title,
                fields.description,
                now()
            ],
        )
        .map_err(|e| {
            if taken(&e) {
                DisplayError::Taken(fields.name.clone())
            } else {
                e.into()
            }
        })?;
    Ok(())
}

/// Changes display `name` to `fields`, after [`check`]; a new name renames
/// it, which breaks its QR code. It stays with its installation and keeps
/// its place in the list.
pub fn change(db: &Database, name: &str, fields: &Fields) -> Result<(), DisplayError> {
    let fields = check(fields)?;
    let changed = db
        .lock()
        .execute(
            "UPDATE displays SET name = ?1, address = ?2, title = ?3, description = ?4
             WHERE name = ?5",
            params![
                fields.name,
                fields.address,
                fields.title,
                fields.description,
                name
            ],
        )
        .map_err(|e| {
            if taken(&e) {
                DisplayError::Taken(fields.name.clone())
            } else {
                DisplayError::from(e)
            }
        })?;
    if changed == 0 {
        return Err(DisplayError::Unknown(name.into()));
    }
    Ok(())
}

/// Hides display `name` from harbour's front page, or shows it there
/// again. Its page, its captain and its statistics stay.
pub fn hide(db: &Database, name: &str, hidden: bool) -> Result<(), DisplayError> {
    let changed = db.lock().execute(
        "UPDATE displays SET hidden = ?2 WHERE name = ?1",
        params![name, hidden],
    )?;
    if changed == 0 {
        return Err(DisplayError::Unknown(name.into()));
    }
    Ok(())
}

/// Removes display `name`.
pub fn remove(db: &Database, name: &str) -> Result<(), DisplayError> {
    let removed = db
        .lock()
        .execute("DELETE FROM displays WHERE name = ?1", [name])?;
    if removed == 0 {
        return Err(DisplayError::Unknown(name.into()));
    }
    Ok(())
}

const COLUMNS: &str =
    "SELECT name, installation, address, title, description, hidden FROM displays";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Display> {
    Ok(Display {
        name: r.get(0)?,
        installation: r.get(1)?,
        address: r.get(2)?,
        title: r.get(3)?,
        description: r.get(4)?,
        hidden: r.get(5)?,
    })
}

/// All displays, oldest first.
pub fn all(db: &Database) -> Result<Vec<Display>, DisplayError> {
    let connection = db.lock();
    let mut statement = connection.prepare(&format!("{COLUMNS} ORDER BY id"))?;
    let rows = statement.query_map([], row)?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// Display `name`, if there is one.
pub fn get(db: &Database, name: &str) -> Result<Option<Display>, DisplayError> {
    let connection = db.lock();
    Ok(connection
        .query_row(&format!("{COLUMNS} WHERE name = ?1"), [name], row)
        .optional()?)
}

/// Each display's installation, by name.
pub fn homes(db: &Database) -> Result<BTreeMap<String, Id>, DisplayError> {
    Ok(all(db)?
        .into_iter()
        .map(|d| (d.name, d.installation))
        .collect())
}

/// The displays of `installation`, oldest first, as its captain gets them,
/// with their version.
pub fn listing(db: &Database, installation: Id) -> Result<Listing, DisplayError> {
    let displays: Vec<Listed> = all(db)?
        .into_iter()
        .filter(|d| d.installation == installation)
        .map(Display::listed)
        .collect();
    let join = installations::join_codes(db, installation).map_err(|e| match e {
        installations::InstallationError::Db(e) => DisplayError::Db(e),
        e => DisplayError::Checked(e.to_string()),
    })?;
    Ok(Listing {
        version: version(&displays, &join),
        displays,
        join,
    })
}

/// The version of a list with its join codes: the first 16 bytes of their
/// SHA-256, in hex. It changes with any change to either, and is the same
/// after harbour starts again.
pub fn version(displays: &[Listed], join: &JoinCodes) -> String {
    let json = serde_json::to_vec(&(displays, join)).expect("plain structs encode");
    hex(&Sha256::digest(&json)[..16])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fields(name: &str, address: &str, title: &str) -> Fields {
        Fields {
            name: name.into(),
            address: address.into(),
            title: title.into(),
            description: String::new(),
        }
    }

    fn two() -> (Database, Id, Id) {
        let db = Database::in_memory().unwrap();
        let hall = installations::add(&db, "hall").unwrap();
        let foyer = installations::add(&db, "foyer").unwrap();
        (db, hall, foyer)
    }

    #[test]
    fn displays_are_kept_oldest_first_with_their_installation() {
        let (db, hall, foyer) = two();
        add(&db, "hall", &fields("b", "10.0.0.5:1337", "Hall")).unwrap();
        add(&db, "foyer", &fields("c", "[fd00::5]:1337", "Foyer")).unwrap();
        add(&db, "hall", &fields("a", "wall.lan:1337", "Wall")).unwrap();
        let names: Vec<_> = all(&db).unwrap().into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["b", "c", "a"]);
        let listed = listing(&db, hall).unwrap();
        let names: Vec<_> = listed.displays.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["b", "a"]);
        assert_eq!(listed.displays[1].address, "wall.lan:1337");
        assert_eq!(listing(&db, foyer).unwrap().displays[0].title, "Foyer");
        assert_eq!(
            homes(&db).unwrap(),
            BTreeMap::from([("a".into(), hall), ("b".into(), hall), ("c".into(), foyer)])
        );
        assert_eq!(get(&db, "c").unwrap().unwrap().installation, foyer);
        assert_eq!(get(&db, "d").unwrap(), None);
        // They go with their installation.
        db.lock()
            .execute("DELETE FROM installations WHERE id = ?1", [hall])
            .unwrap();
        assert_eq!(all(&db).unwrap().len(), 1);
    }

    #[test]
    fn names_are_unique_across_installations() {
        let (db, ..) = two();
        add(&db, "hall", &fields("a", "10.0.0.5:1337", "A")).unwrap();
        assert!(matches!(
            add(&db, "foyer", &fields("a", "10.0.0.6:1337", "A")),
            Err(DisplayError::Taken(_))
        ));
        assert!(matches!(
            add(&db, "cellar", &fields("b", "10.0.0.6:1337", "B")),
            Err(DisplayError::NoInstallation(_))
        ));
        add(&db, "foyer", &fields("b", "10.0.0.6:1337", "B")).unwrap();
        assert!(matches!(
            change(&db, "b", &fields("a", "10.0.0.6:1337", "B")),
            Err(DisplayError::Taken(_))
        ));
    }

    #[test]
    fn a_display_is_changed_renamed_and_removed_in_its_place() {
        let (db, hall, _) = two();
        add(&db, "hall", &fields("a", "10.0.0.5:1337", "A")).unwrap();
        add(&db, "hall", &fields("b", "10.0.0.6:1337", "B")).unwrap();
        let before = listing(&db, hall).unwrap().version;
        let mut new = fields("z", "[fd00::7]:1234", "Foyer im 1. OG");
        new.description = "Left of the stairs.\r\nAsk at the desk.".into();
        change(&db, "a", &new).unwrap();
        let listed = listing(&db, hall).unwrap();
        assert_ne!(listed.version, before);
        assert_eq!(
            listed.displays[0],
            Listed {
                name: "z".into(),
                address: "[fd00::7]:1234".into(),
                title: "Foyer im 1. OG".into(),
                description: "Left of the stairs.\nAsk at the desk.".into(),
            }
        );
        assert!(matches!(
            change(&db, "a", &new),
            Err(DisplayError::Unknown(_))
        ));
        remove(&db, "z").unwrap();
        assert!(matches!(remove(&db, "z"), Err(DisplayError::Unknown(_))));
        let names: Vec<_> = all(&db).unwrap().into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["b"]);
    }

    #[test]
    fn a_hidden_display_stays_in_its_captains_list() {
        let db = Database::in_memory().unwrap();
        let hall = installations::add(&db, "hall").unwrap();
        add(&db, "hall", &fields("foyer", "10.0.0.5:1337", "Foyer")).unwrap();
        add(&db, "hall", &fields("attic", "10.0.0.6:1337", "Attic")).unwrap();
        let before = listing(&db, hall).unwrap();
        assert!(!get(&db, "attic").unwrap().unwrap().hidden);
        hide(&db, "attic", true).unwrap();
        assert!(get(&db, "attic").unwrap().unwrap().hidden);
        assert!(!get(&db, "foyer").unwrap().unwrap().hidden);
        // The captain's list, and its version, do not change.
        assert_eq!(listing(&db, hall).unwrap(), before);
        // Changing its fields keeps it hidden.
        change(&db, "attic", &fields("attic", "10.0.0.7:1337", "Attic")).unwrap();
        assert!(get(&db, "attic").unwrap().unwrap().hidden);
        hide(&db, "attic", false).unwrap();
        assert!(!get(&db, "attic").unwrap().unwrap().hidden);
        assert!(matches!(
            hide(&db, "cellar", true),
            Err(DisplayError::Unknown(_))
        ));
    }

    #[test]
    fn an_installation_has_so_many_displays() {
        let (db, ..) = two();
        for i in 0..MAX_DISPLAYS {
            add(&db, "hall", &fields(&format!("d{i}"), "10.0.0.5:1337", "D")).unwrap();
        }
        assert!(matches!(
            add(&db, "hall", &fields("more", "10.0.0.5:1337", "D")),
            Err(DisplayError::Full(_))
        ));
        add(&db, "foyer", &fields("more", "10.0.0.5:1337", "D")).unwrap();
    }

    #[test]
    fn what_admins_enter_is_checked_and_tidied() {
        let tidy = check(&Fields {
            name: " hall ".into(),
            address: " 10.0.0.5:1337 ".into(),
            title: "  Foyer im 1. OG ".into(),
            description: "  Line one\r\nLine two \n".into(),
        })
        .unwrap();
        assert_eq!(
            tidy,
            Fields {
                name: "hall".into(),
                address: "10.0.0.5:1337".into(),
                title: "Foyer im 1. OG".into(),
                description: "Line one\nLine two".into(),
            }
        );
        let fails = |f: Fields| matches!(check(&f), Err(DisplayError::Checked(_)));
        let good = fields("hall", "10.0.0.5:1337", "Hall");
        assert!(!fails(good.clone()));
        assert!(fails(Fields {
            name: "Hall".into(),
            ..good.clone()
        }));
        assert!(fails(Fields {
            address: "[fe80::1]:1337".into(),
            ..good.clone()
        }));
        assert!(fails(Fields {
            title: " ".into(),
            ..good.clone()
        }));
        assert!(!fails(Fields {
            title: "ä".repeat(MAX_TITLE),
            ..good.clone()
        }));
        assert!(fails(Fields {
            title: "ä".repeat(MAX_TITLE + 1),
            ..good.clone()
        }));
        assert!(fails(Fields {
            title: "two\nlines".into(),
            ..good.clone()
        }));
        assert!(!fails(Fields {
            description: "ö".repeat(MAX_DESCRIPTION),
            ..good.clone()
        }));
        assert!(fails(Fields {
            description: "ö".repeat(MAX_DESCRIPTION + 1),
            ..good.clone()
        }));
        assert!(fails(Fields {
            description: "a\u{1b}[31m".into(),
            ..good
        }));
    }

    #[test]
    fn the_version_follows_the_list() {
        let one = vec![Listed {
            name: "a".into(),
            address: "10.0.0.5:1337".into(),
            title: "A".into(),
            description: String::new(),
        }];
        let mut other = one.clone();
        other[0].description = "x".into();
        let join = JoinCodes::default();
        assert_eq!(version(&one, &join), version(&one.clone(), &join));
        assert_ne!(version(&one, &join), version(&other, &join));
        assert_ne!(version(&one, &join), version(&[], &join));
        assert_eq!(version(&one, &join).len(), 32);
        // The join codes count too.
        let template = JoinCodes {
            template: "https://qr.example/{url}".into(),
            ..join.clone()
        };
        let rotate = JoinCodes {
            rotate: 0,
            ..join.clone()
        };
        assert_ne!(version(&one, &join), version(&one, &template));
        assert_ne!(version(&one, &join), version(&one, &rotate));
    }

    #[test]
    fn the_captains_list_carries_the_join_codes() {
        let (db, hall, foyer) = two();
        add(&db, "hall", &fields("main", "10.0.0.5:1337", "Main")).unwrap();
        let before = listing(&db, hall).unwrap();
        assert_eq!(before.join, JoinCodes::default());
        let codes = JoinCodes {
            template: "https://qr.example/{url}".into(),
            rotate: 20,
        };
        installations::set_join_codes(&db, "hall", &codes).unwrap();
        let after = listing(&db, hall).unwrap();
        assert_eq!(after.join, codes);
        assert_eq!(after.displays, before.displays);
        assert_ne!(after.version, before.version);
        assert_eq!(listing(&db, foyer).unwrap().join, JoinCodes::default());
    }
}
