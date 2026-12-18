//! The yeoman keeps the installations' statistics over time (ADR 43): the
//! captains' sailings, the sailors' pixels by the minute and the scene
//! by the minute.
//!
//! A captain reports, every few seconds, its totals per display, sailor
//! name and gang since it started, with the id of its sailing. The yeoman
//! keeps the sailing's last totals and adds what grew since to the minute
//! the report came in: a report repeated adds nothing, a lost one adds
//! with the next, a harbour started again adds nothing twice, and a new
//! sailing starts from nothing.

use rusqlite::{OptionalExtension, Transaction, params};

use pixelgischt::stats::Stats;

use crate::db::Database;
use crate::installations::Id;

/// A captain's sailing: one start of it, until it ends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Sailing {
    pub id: String,
    /// The captain's release.
    pub version: String,
    /// When harbour heard of it first and last, in seconds since the Unix
    /// epoch.
    pub started: u64,
    pub last: u64,
}

/// What a sailor name and gang sent on a display in a minute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Minute {
    /// The minute's start, in seconds since the Unix epoch.
    pub minute: u64,
    pub display: String,
    pub sailor: String,
    /// Empty for none.
    pub gang: String,
    pub pixels: u64,
    pub bytes: u64,
    /// The most sailors of that name and gang logged in at once.
    pub sessions: u32,
}

/// The scene on a display in a minute: its mean and its highest over
/// the reports of that minute.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scene {
    pub minute: u64,
    pub display: String,
    pub mean: u64,
    pub highest: u64,
}

/// The start of the minute of `at`, both in seconds since the Unix epoch.
pub fn minute_of(at: u64) -> u64 {
    at - at % 60
}

/// Keeps what installation `installation`'s captain reported in `stats`
/// at `now`, in seconds since the Unix epoch. False, and nothing kept,
/// for a sailing that is another installation's.
pub fn record(db: &Database, installation: Id, stats: &Stats, now: u64) -> rusqlite::Result<bool> {
    let mut connection = db.lock();
    let transaction = connection.transaction()?;
    let owner: Option<Id> = transaction
        .query_row(
            "SELECT installation FROM sailings WHERE id = ?1",
            [&stats.sailing],
            |r| r.get(0),
        )
        .optional()?;
    if owner.is_some_and(|owner| owner != installation) {
        return Ok(false);
    }
    transaction.execute(
        "INSERT INTO sailings (id, installation, version, started, last)
         VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT (id) DO UPDATE SET version = excluded.version, last = excluded.last",
        params![stats.sailing, installation, stats.version, int(now)],
    )?;
    let minute = int(minute_of(now));
    for total in &stats.totals {
        count(&transaction, installation, &stats.sailing, minute, total)?;
    }
    if !stats.display.is_empty() {
        let scene = int(stats.numbers.scene);
        transaction.execute(
            "INSERT INTO scenes (installation, display, minute, total, reports, highest)
             VALUES (?1, ?2, ?3, ?4, 1, ?4)
             ON CONFLICT (installation, minute, display) DO UPDATE SET
                 total = total + excluded.total,
                 reports = reports + 1,
                 highest = max(highest, excluded.highest)",
            params![installation, stats.display, minute, scene],
        )?;
    }
    transaction.commit()?;
    Ok(true)
}

/// Adds what `total` grew by since the sailing's last report to `minute`.
/// A total smaller than before is taken as counted anew from nothing.
fn count(
    transaction: &Transaction,
    installation: Id,
    sailing: &str,
    minute: i64,
    total: &pixelgischt::stats::Total,
) -> rusqlite::Result<()> {
    let before: Option<(i64, i64)> = transaction
        .query_row(
            "SELECT pixels, bytes FROM sailing_counts
             WHERE sailing = ?1 AND display = ?2 AND sailor = ?3 AND gang = ?4",
            params![sailing, total.display, total.name, total.gang],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    let (pixels, bytes) = (int(total.pixels), int(total.bytes));
    let grown = |now: i64, before: i64| if now < before { now } else { now - before };
    let (more_pixels, more_bytes) = match before {
        Some((p, b)) => (grown(pixels, p), grown(bytes, b)),
        None => (pixels, bytes),
    };
    transaction.execute(
        "INSERT INTO sailing_counts (sailing, display, sailor, gang, pixels, bytes)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
         ON CONFLICT (sailing, display, sailor, gang) DO UPDATE SET
             pixels = excluded.pixels, bytes = excluded.bytes",
        params![
            sailing,
            total.display,
            total.name,
            total.gang,
            pixels,
            bytes
        ],
    )?;
    // A sailor that reports is there, whether or not it sent anything.
    if more_pixels == 0 && more_bytes == 0 && total.sessions == 0 {
        return Ok(());
    }
    transaction.execute(
        "INSERT INTO minutes
             (installation, display, minute, sailor, gang, pixels, bytes, sessions)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
         ON CONFLICT (installation, minute, display, sailor, gang) DO UPDATE SET
             pixels = pixels + excluded.pixels,
             bytes = bytes + excluded.bytes,
             sessions = max(sessions, excluded.sessions)",
        params![
            installation,
            total.display,
            minute,
            total.name,
            total.gang,
            more_pixels,
            more_bytes,
            total.sessions
        ],
    )?;
    Ok(())
}

/// Installation `installation`'s last `limit` sailings, the latest first.
pub fn sailings(db: &Database, installation: Id, limit: u32) -> rusqlite::Result<Vec<Sailing>> {
    let connection = db.lock();
    let mut statement = connection.prepare(
        "SELECT id, version, started, last FROM sailings
         WHERE installation = ?1 ORDER BY started DESC, id LIMIT ?2",
    )?;
    let rows = statement.query_map(params![installation, limit], |r| {
        Ok(Sailing {
            id: r.get(0)?,
            version: r.get(1)?,
            started: unsigned(r.get(2)?),
            last: unsigned(r.get(3)?),
        })
    })?;
    rows.collect()
}

/// Installation `installation`'s minutes from `from` to before `to`, in
/// seconds since the Unix epoch, by minute, display, sailor and gang.
pub fn minutes(
    db: &Database,
    installation: Id,
    from: u64,
    to: u64,
) -> rusqlite::Result<Vec<Minute>> {
    let connection = db.lock();
    let mut statement = connection.prepare(
        "SELECT minute, display, sailor, gang, pixels, bytes, sessions FROM minutes
         WHERE installation = ?1 AND minute >= ?2 AND minute < ?3
         ORDER BY minute, display, sailor, gang",
    )?;
    let rows = statement.query_map(params![installation, int(from), int(to)], |r| {
        Ok(Minute {
            minute: unsigned(r.get(0)?),
            display: r.get(1)?,
            sailor: r.get(2)?,
            gang: r.get(3)?,
            pixels: unsigned(r.get(4)?),
            bytes: unsigned(r.get(5)?),
            sessions: u32::try_from(r.get::<_, i64>(6)?).unwrap_or(0),
        })
    })?;
    rows.collect()
}

/// Installation `installation`'s scenes from `from` to before `to`, by
/// minute and display.
pub fn scenes(db: &Database, installation: Id, from: u64, to: u64) -> rusqlite::Result<Vec<Scene>> {
    let connection = db.lock();
    let mut statement = connection.prepare(
        "SELECT minute, display, total / reports, highest FROM scenes
         WHERE installation = ?1 AND minute >= ?2 AND minute < ?3
         ORDER BY minute, display",
    )?;
    let rows = statement.query_map(params![installation, int(from), int(to)], |r| {
        Ok(Scene {
            minute: unsigned(r.get(0)?),
            display: r.get(1)?,
            mean: unsigned(r.get(2)?),
            highest: unsigned(r.get(3)?),
        })
    })?;
    rows.collect()
}

/// A count for SQLite, which keeps signed 64 bits; what is larger is
/// held at the largest.
fn int(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

fn unsigned(n: i64) -> u64 {
    u64::try_from(n).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::installations;
    use pixelgischt::stats::{Numbers, Total};

    const SAILING: &str = "0123456789abcdef";
    /// A minute's start.
    const T: u64 = 1_765_000_020;

    fn db() -> (Database, Id, Id) {
        let db = Database::in_memory().unwrap();
        let hall = installations::add(&db, "hall").unwrap();
        let foyer = installations::add(&db, "foyer").unwrap();
        (db, hall, foyer)
    }

    fn total(display: &str, name: &str, gang: &str, pixels: u64, sessions: u32) -> Total {
        Total {
            display: display.into(),
            name: name.into(),
            gang: gang.into(),
            pixels,
            bytes: pixels * 20,
            sessions,
            first: 1,
            last: 2,
        }
    }

    fn report(sailing: &str, totals: Vec<Total>, scene: u64) -> Stats {
        Stats {
            sailing: sailing.into(),
            version: "0.1.0".into(),
            display: "wall".into(),
            totals,
            numbers: Numbers {
                scene,
                ..Numbers::default()
            },
            ..Stats::default()
        }
    }

    /// The minutes as (minute after T, display, sailor, gang, pixels,
    /// sessions).
    fn rows(db: &Database, installation: Id) -> Vec<(u64, String, String, String, u64, u32)> {
        minutes(db, installation, 0, u64::MAX)
            .unwrap()
            .into_iter()
            .map(|m| {
                assert_eq!(m.bytes, m.pixels * 20);
                (
                    m.minute - minute_of(T),
                    m.display,
                    m.sailor,
                    m.gang,
                    m.pixels,
                    m.sessions,
                )
            })
            .collect()
    }

    fn row(
        after: u64,
        display: &str,
        sailor: &str,
        gang: &str,
        pixels: u64,
        sessions: u32,
    ) -> (u64, String, String, String, u64, u32) {
        (
            after,
            display.into(),
            sailor.into(),
            gang.into(),
            pixels,
            sessions,
        )
    }

    #[test]
    fn what_grew_goes_to_the_minute_it_came_in() {
        let (db, hall, _) = db();
        let at = |pixels| report(SAILING, vec![total("wall", "anna", "galley", pixels, 1)], 0);
        assert!(record(&db, hall, &at(100), T).unwrap());
        assert!(record(&db, hall, &at(150), T + 5).unwrap());
        // Repeated: nothing more.
        assert!(record(&db, hall, &at(150), T + 10).unwrap());
        // The next minute; a lost report counts with the next.
        assert!(record(&db, hall, &at(400), T + 60).unwrap());
        assert_eq!(
            rows(&db, hall),
            [
                row(0, "wall", "anna", "galley", 150, 1),
                row(60, "wall", "anna", "galley", 250, 1)
            ]
        );
    }

    #[test]
    fn a_new_sailing_starts_from_nothing_and_harbour_started_again_counts_nothing_twice() {
        let (db, hall, _) = db();
        let at =
            |sailing: &str, pixels| report(sailing, vec![total("wall", "anna", "", pixels, 1)], 0);
        record(&db, hall, &at(SAILING, 500), T).unwrap();
        // The captain starts again: counting from nothing.
        record(&db, hall, &at("fedcba9876543210", 30), T + 10).unwrap();
        // harbour starts again: what it kept is in the database.
        record(&db, hall, &at(SAILING, 520), T + 20).unwrap();
        assert_eq!(rows(&db, hall), [row(0, "wall", "anna", "", 550, 1)]);
        let sailings = sailings(&db, hall, 10).unwrap();
        assert_eq!(sailings.len(), 2);
        assert_eq!(
            sailings[0],
            Sailing {
                id: "fedcba9876543210".into(),
                version: "0.1.0".into(),
                started: T + 10,
                last: T + 10,
            }
        );
        assert_eq!((sailings[1].started, sailings[1].last), (T, T + 20));
    }

    #[test]
    fn counts_that_shrink_start_anew() {
        let (db, hall, _) = db();
        let at = |pixels| report(SAILING, vec![total("wall", "anna", "", pixels, 1)], 0);
        record(&db, hall, &at(500), T).unwrap();
        record(&db, hall, &at(20), T + 5).unwrap();
        record(&db, hall, &at(25), T + 10).unwrap();
        assert_eq!(rows(&db, hall), [row(0, "wall", "anna", "", 525, 1)]);
    }

    #[test]
    fn displays_names_and_gangs_count_apart_and_a_sailor_there_counts_without_pixels() {
        let (db, hall, _) = db();
        let stats = report(
            SAILING,
            vec![
                total("wall", "anna", "galley", 10, 2),
                total("wall", "anna", "", 20, 1),
                total("hall", "anna", "galley", 30, 0),
                total("wall", "bo", "galley", 0, 1),
                // Gone, and nothing new: not there.
                total("wall", "cy", "", 0, 0),
            ],
            0,
        );
        record(&db, hall, &stats, T).unwrap();
        assert_eq!(
            rows(&db, hall),
            [
                row(0, "hall", "anna", "galley", 30, 0),
                row(0, "wall", "anna", "", 20, 1),
                row(0, "wall", "anna", "galley", 10, 2),
                row(0, "wall", "bo", "galley", 0, 1),
            ]
        );
    }

    #[test]
    fn sessions_are_the_most_at_once_in_the_minute() {
        let (db, hall, _) = db();
        let at = |pixels, sessions| {
            report(
                SAILING,
                vec![total("wall", "anna", "", pixels, sessions)],
                0,
            )
        };
        record(&db, hall, &at(10, 1), T).unwrap();
        record(&db, hall, &at(20, 3), T + 5).unwrap();
        record(&db, hall, &at(30, 2), T + 10).unwrap();
        assert_eq!(rows(&db, hall), [row(0, "wall", "anna", "", 30, 3)]);
    }

    #[test]
    fn the_scene_is_kept_as_its_mean_and_highest_per_minute() {
        let (db, hall, _) = db();
        for (after, scene) in [(0, 1000), (5, 3000), (10, 2000), (60, 500)] {
            record(&db, hall, &report(SAILING, vec![], scene), T + after).unwrap();
        }
        let scenes: Vec<_> = scenes(&db, hall, 0, u64::MAX)
            .unwrap()
            .into_iter()
            .map(|s| (s.minute - minute_of(T), s.display, s.mean, s.highest))
            .collect();
        assert_eq!(
            scenes,
            [
                (0, "wall".into(), 2000, 3000),
                (60, "wall".into(), 500, 500)
            ]
        );
    }

    #[test]
    fn a_sailing_of_another_installation_is_not_kept() {
        let (db, hall, foyer) = db();
        let stats = report(SAILING, vec![total("wall", "anna", "", 10, 1)], 0);
        assert!(record(&db, hall, &stats, T).unwrap());
        assert!(!record(&db, foyer, &stats, T + 5).unwrap());
        assert_eq!(rows(&db, foyer), []);
        assert_eq!(sailings(&db, foyer, 10).unwrap(), []);
        assert_eq!(rows(&db, hall).len(), 1);
    }

    #[test]
    fn the_minutes_are_read_by_their_stretch() {
        let (db, hall, _) = db();
        let at = |pixels| report(SAILING, vec![total("wall", "anna", "", pixels, 1)], 0);
        for (i, after) in [0, 60, 120].into_iter().enumerate() {
            record(&db, hall, &at(10 * (i as u64 + 1)), T + after).unwrap();
        }
        let start = minute_of(T);
        let read = minutes(&db, hall, start + 60, start + 120).unwrap();
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].minute, start + 60);
    }

    #[test]
    fn four_days_of_twenty_sailors_fit() {
        let (db, hall, _) = db();
        let mut pixels = 0;
        // Every minute, as a captain reporting each 5 s would fill them.
        for m in 0..4 * 24 * 60 {
            pixels += 1000;
            let totals = (0..20)
                .map(|s| total("wall", &format!("s{s}"), &format!("g{}", s % 3), pixels, 1))
                .collect();
            record(&db, hall, &report(SAILING, totals, 100), T + 60 * m).unwrap();
        }
        let minutes = minutes(&db, hall, 0, u64::MAX).unwrap();
        assert_eq!(minutes.len(), 4 * 24 * 60 * 20);
        assert!(minutes.iter().all(|m| m.pixels == 1000));
    }

    #[test]
    fn minutes_start_on_the_minute() {
        assert_eq!(minute_of(1_765_000_000), 1_764_999_960);
        assert_eq!(minute_of(1_764_999_960), 1_764_999_960);
        assert_eq!(minute_of(59), 0);
    }
}
