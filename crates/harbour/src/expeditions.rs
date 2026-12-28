//! Expeditions and strikes (ADR 43): the stretches of time admins keep a
//! highscore for, each installation its own, and the sailor names and
//! gangs they keep out of the highscore. A strike leaves the numbers as
//! they are; lifted, the name ranks again.
//!
//! Times are in seconds since the Unix epoch; the office enters and shows
//! them as UTC, `YYYY-MM-DDTHH:MM` as a `datetime-local` field sends them.

use rusqlite::{OptionalExtension, params};
use serde::Serialize;

use pixelgischt::protocol::{check_gang, check_sailor_name};

use crate::db::Database;
use crate::installations::Id;

/// An expedition's name, at most, in characters.
pub const MAX_NAME: usize = 40;

/// Expeditions an installation keeps, at most.
pub const MAX_EXPEDITIONS: usize = 100;

#[derive(Debug, thiserror::Error)]
pub enum ExpeditionError {
    #[error(transparent)]
    Db(#[from] rusqlite::Error),
    #[error("{0}")]
    Checked(String),
    #[error("there is an expedition {0:?} already")]
    Taken(String),
    #[error("there is no such expedition")]
    Unknown,
    #[error("there are {MAX_EXPEDITIONS} expeditions already")]
    Full,
}

/// A stretch of time a highscore is kept for.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Expedition {
    pub id: i64,
    pub name: String,
    /// From `start` to before `end`, in seconds since the Unix epoch.
    pub start: u64,
    pub end: u64,
}

/// Installation `installation`'s expeditions, the latest first.
pub fn expeditions(db: &Database, installation: Id) -> rusqlite::Result<Vec<Expedition>> {
    let connection = db.lock();
    let mut statement = connection.prepare(
        "SELECT id, name, start, end FROM expeditions
         WHERE installation = ?1 ORDER BY start DESC, id DESC",
    )?;
    let rows = statement.query_map([installation], row)?;
    rows.collect()
}

/// Installation `installation`'s expedition `id`, if it has it.
pub fn expedition(
    db: &Database,
    installation: Id,
    id: i64,
) -> rusqlite::Result<Option<Expedition>> {
    db.lock()
        .query_row(
            "SELECT id, name, start, end FROM expeditions WHERE installation = ?1 AND id = ?2",
            params![installation, id],
            row,
        )
        .optional()
}

fn row(r: &rusqlite::Row) -> rusqlite::Result<Expedition> {
    Ok(Expedition {
        id: r.get(0)?,
        name: r.get(1)?,
        start: u64::try_from(r.get::<_, i64>(2)?).unwrap_or(0),
        end: u64::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
    })
}

/// Checks an expedition's name and stretch.
fn check(name: &str, start: u64, end: u64) -> Result<(), ExpeditionError> {
    let count = name.chars().count();
    if count == 0 || count > MAX_NAME || name.chars().any(char::is_control) {
        return Err(ExpeditionError::Checked(format!(
            "an expedition's name: 1 to {MAX_NAME} characters"
        )));
    }
    if start >= end {
        return Err(ExpeditionError::Checked(
            "an expedition ends after it starts".into(),
        ));
    }
    Ok(())
}

/// Adds expedition `name` from `start` to before `end` to installation
/// `installation`; its id.
pub fn add(
    db: &Database,
    installation: Id,
    name: &str,
    start: u64,
    end: u64,
) -> Result<i64, ExpeditionError> {
    let name = name.trim();
    check(name, start, end)?;
    let connection = db.lock();
    let kept: i64 = connection.query_row(
        "SELECT count(*) FROM expeditions WHERE installation = ?1",
        [installation],
        |r| r.get(0),
    )?;
    if usize::try_from(kept).unwrap_or(usize::MAX) >= MAX_EXPEDITIONS {
        return Err(ExpeditionError::Full);
    }
    match connection.execute(
        "INSERT INTO expeditions (installation, name, start, end) VALUES (?1, ?2, ?3, ?4)",
        params![installation, name, int(start), int(end)],
    ) {
        Ok(_) => Ok(connection.last_insert_rowid()),
        Err(e) if unique(&e) => Err(ExpeditionError::Taken(name.into())),
        Err(e) => Err(e.into()),
    }
}

/// Changes installation `installation`'s expedition `id`.
pub fn change(
    db: &Database,
    installation: Id,
    id: i64,
    name: &str,
    start: u64,
    end: u64,
) -> Result<(), ExpeditionError> {
    let name = name.trim();
    check(name, start, end)?;
    match db.lock().execute(
        "UPDATE expeditions SET name = ?3, start = ?4, end = ?5
         WHERE installation = ?1 AND id = ?2",
        params![installation, id, name, int(start), int(end)],
    ) {
        Ok(0) => Err(ExpeditionError::Unknown),
        Ok(_) => Ok(()),
        Err(e) if unique(&e) => Err(ExpeditionError::Taken(name.into())),
        Err(e) => Err(e.into()),
    }
}

/// Removes installation `installation`'s expedition `id`.
pub fn remove(db: &Database, installation: Id, id: i64) -> Result<(), ExpeditionError> {
    match db.lock().execute(
        "DELETE FROM expeditions WHERE installation = ?1 AND id = ?2",
        params![installation, id],
    )? {
        0 => Err(ExpeditionError::Unknown),
        _ => Ok(()),
    }
}

/// What a strike keeps out of the highscore.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A sailor name, in every gang.
    Sailor,
    /// A gang: out of the gangs' highscore, and its sailors out of the
    /// sailors'.
    Gang,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Kind::Sailor => "sailor",
            Kind::Gang => "gang",
        }
    }
}

/// A name struck from the highscore.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Strike {
    pub kind: Kind,
    pub name: String,
}

/// Installation `installation`'s strikes, sailors first, by name.
pub fn strikes(db: &Database, installation: Id) -> rusqlite::Result<Vec<Strike>> {
    let connection = db.lock();
    let mut statement = connection.prepare(
        "SELECT kind, name FROM strikes WHERE installation = ?1 ORDER BY kind DESC, name",
    )?;
    let rows = statement.query_map([installation], |r| {
        let kind: String = r.get(0)?;
        Ok(Strike {
            kind: if kind == "gang" {
                Kind::Gang
            } else {
                Kind::Sailor
            },
            name: r.get(1)?,
        })
    })?;
    rows.collect()
}

/// Strikes `name` of `kind` from installation `installation`'s highscore;
/// once is enough.
pub fn strike(
    db: &Database,
    installation: Id,
    kind: Kind,
    name: &str,
) -> Result<(), ExpeditionError> {
    let name = name.trim();
    match kind {
        Kind::Sailor => check_sailor_name(name),
        Kind::Gang if name.is_empty() => Err("a gang has a name".into()),
        Kind::Gang => check_gang(name),
    }
    .map_err(ExpeditionError::Checked)?;
    db.lock().execute(
        "INSERT OR IGNORE INTO strikes (installation, kind, name) VALUES (?1, ?2, ?3)",
        params![installation, kind.name(), name],
    )?;
    Ok(())
}

/// Lifts the strike of `name` of `kind`; nothing when there is none.
pub fn lift(db: &Database, installation: Id, kind: Kind, name: &str) -> rusqlite::Result<()> {
    db.lock().execute(
        "DELETE FROM strikes WHERE installation = ?1 AND kind = ?2 AND name = ?3",
        params![installation, kind.name(), name],
    )?;
    Ok(())
}

fn unique(e: &rusqlite::Error) -> bool {
    matches!(e, rusqlite::Error::SqliteFailure(f, _)
        if f.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE)
}

fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// `at`, in seconds since the Unix epoch, as harbour shows a time, ISO
/// date and 24 hours, in UTC: `2026-12-27 10:00`.
pub fn to_field(at: u64) -> String {
    let (days, seconds) = (at / 86_400, at % 86_400);
    let (year, month, day) = civil(i64::try_from(days).unwrap_or(0));
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}",
        seconds / 3600,
        seconds % 3600 / 60
    )
}

/// A time as entered, `YYYY-MM-DD HH:MM` with seconds or not, the
/// space also a `T`, as UTC, in seconds since the Unix epoch; none for
/// what is not a time from 1970 on.
pub fn from_field(field: &str) -> Option<u64> {
    let (date, time) = field.trim().split_once([' ', 'T'])?;
    let time = time.trim_start();
    let mut date = date.split('-');
    let year: i64 = date.next()?.parse().ok()?;
    let month: u32 = date.next()?.parse().ok()?;
    let day: u32 = date.next()?.parse().ok()?;
    if date.next().is_some() {
        return None;
    }
    let mut time = time.split(':');
    let hour: u64 = time.next()?.parse().ok()?;
    let minute: u64 = time.next()?.parse().ok()?;
    let second: u64 = time.next().map_or(Some(0), |s| s.parse().ok())?;
    if time.next().is_some() || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day)?;
    let days = u64::try_from(days).ok()?;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

/// The days since 1970-01-01 of a date, if it is one (Howard Hinnant's
/// algorithm).
fn days_from_civil(year: i64, month: u32, day: u32) -> Option<i64> {
    if !(1..=12).contains(&month) || day == 0 || day > days_in(year, month) {
        return None;
    }
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let month = i64::from(month);
    let of_year =
        (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + i64::from(day) - 1;
    let of_era_days = of_era * 365 + of_era / 4 - of_era / 100 + of_year;
    Some(era * 146_097 + of_era_days - 719_468)
}

/// The date of `days` since 1970-01-01.
fn civil(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let of_era = days.rem_euclid(146_097);
    let year_of_era = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * of_year + 2) / 153;
    let day = u32::try_from(of_year - (153 * m + 2) / 5 + 1).unwrap_or(1);
    let month = u32::try_from(if m < 10 { m + 3 } else { m - 9 }).unwrap_or(1);
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

fn days_in(year: i64, month: u32) -> u32 {
    match month {
        2 if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installations;

    fn db() -> (Database, Id, Id) {
        let db = Database::in_memory().unwrap();
        let hall = installations::add(&db, "hall").unwrap();
        let foyer = installations::add(&db, "foyer").unwrap();
        (db, hall, foyer)
    }

    #[test]
    fn expeditions_are_added_changed_and_removed_each_at_its_installation() {
        let (db, hall, foyer) = db();
        assert_eq!(expeditions(&db, hall).unwrap(), []);
        let day1 = add(&db, hall, " Day 1 ", 1000, 2000).unwrap();
        let day2 = add(&db, hall, "Day 2", 2000, 3000).unwrap();
        // The same name at another installation is another expedition.
        add(&db, foyer, "Day 1", 1000, 2000).unwrap();
        let names = |installation| -> Vec<String> {
            expeditions(&db, installation)
                .unwrap()
                .into_iter()
                .map(|e| e.name)
                .collect()
        };
        // The latest first; the name trimmed.
        assert_eq!(names(hall), ["Day 2", "Day 1"]);
        assert!(
            matches!(add(&db, hall, "Day 2", 0, 1), Err(ExpeditionError::Taken(n)) if n == "Day 2")
        );
        assert!(matches!(
            add(&db, hall, "", 0, 1),
            Err(ExpeditionError::Checked(_))
        ));
        assert!(matches!(
            add(&db, hall, &"x".repeat(MAX_NAME + 1), 0, 1),
            Err(ExpeditionError::Checked(_))
        ));
        assert!(matches!(
            add(&db, hall, "Night", 5, 5),
            Err(ExpeditionError::Checked(_))
        ));
        change(&db, hall, day1, "Opening", 500, 2000).unwrap();
        assert_eq!(
            expedition(&db, hall, day1).unwrap(),
            Some(Expedition {
                id: day1,
                name: "Opening".into(),
                start: 500,
                end: 2000
            })
        );
        assert!(matches!(
            change(&db, hall, day1, "Day 2", 500, 2000),
            Err(ExpeditionError::Taken(_))
        ));
        // Not the other installation's.
        assert!(matches!(
            change(&db, foyer, day1, "x", 1, 2),
            Err(ExpeditionError::Unknown)
        ));
        assert!(matches!(
            remove(&db, foyer, day2),
            Err(ExpeditionError::Unknown)
        ));
        assert_eq!(expedition(&db, foyer, day1).unwrap(), None);
        remove(&db, hall, day2).unwrap();
        assert_eq!(names(hall), ["Opening"]);
        assert!(matches!(
            remove(&db, hall, day2),
            Err(ExpeditionError::Unknown)
        ));
    }

    #[test]
    fn an_installation_keeps_its_most_expeditions() {
        let (db, hall, _) = db();
        for n in 0..MAX_EXPEDITIONS {
            add(&db, hall, &format!("e{n}"), 0, 1).unwrap();
        }
        assert!(matches!(
            add(&db, hall, "one more", 0, 1),
            Err(ExpeditionError::Full)
        ));
    }

    #[test]
    fn names_are_struck_once_and_lifted() {
        let (db, hall, foyer) = db();
        strike(&db, hall, Kind::Sailor, "anna").unwrap();
        strike(&db, hall, Kind::Sailor, "anna").unwrap();
        strike(&db, hall, Kind::Gang, "galley").unwrap();
        assert!(matches!(
            strike(&db, hall, Kind::Sailor, "<b>"),
            Err(ExpeditionError::Checked(_))
        ));
        assert!(matches!(
            strike(&db, hall, Kind::Gang, ""),
            Err(ExpeditionError::Checked(_))
        ));
        let struck = |kind, name: &str| Strike {
            kind,
            name: name.into(),
        };
        assert_eq!(
            strikes(&db, hall).unwrap(),
            [struck(Kind::Sailor, "anna"), struck(Kind::Gang, "galley")]
        );
        assert_eq!(strikes(&db, foyer).unwrap(), []);
        lift(&db, hall, Kind::Sailor, "anna").unwrap();
        lift(&db, hall, Kind::Sailor, "nobody").unwrap();
        assert_eq!(strikes(&db, hall).unwrap(), [struck(Kind::Gang, "galley")]);
    }

    #[test]
    fn times_go_to_and_from_the_fields_in_utc() {
        assert_eq!(to_field(0), "1970-01-01 00:00");
        // 2026-12-27 10:00 UTC.
        let at = 1_798_365_600;
        assert_eq!(to_field(at), "2026-12-27 10:00");
        assert_eq!(from_field("2026-12-27 10:00"), Some(at));
        assert_eq!(from_field(" 2026-12-27  10:00 "), Some(at));
        assert_eq!(from_field("2026-12-27T10:00"), Some(at));
        assert_eq!(from_field("2026-12-27 10:00:30"), Some(at + 30));
        assert_eq!(from_field("2026-12-27 9:05"), Some(at - 3300));
        assert_eq!(from_field("2024-02-29 00:00"), Some(1_709_164_800));
        assert_eq!(
            from_field("2000-03-01 00:00").map(to_field).as_deref(),
            Some("2000-03-01 00:00")
        );
        for bad in [
            "",
            "2026-12-27",
            "2026-13-01T00:00",
            "2025-02-29T00:00",
            "2026-12-27T24:00",
            "2026-12-27T10:60",
            "1969-12-31T23:59",
            "2026-12-27T10:00:00:00",
            "x-12-27T10:00",
            "12/27/2026 10:00 AM",
            "2026-12-27 10:00 PM",
            "27.12.2026 10:00",
            "2026-12-27 10",
        ] {
            assert_eq!(from_field(bad), None, "{bad}");
        }
        for at in [0, 59, 86_399, 951_782_400, 1_798_365_600, 4_102_444_800] {
            assert_eq!(from_field(&to_field(at)), Some(at - at % 60), "{at}");
        }
    }
}
