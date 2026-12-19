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
//!
//! The captain sends its latest voyages, the games played, with each
//! report; the yeoman keeps each by its sailing and number, as last
//! reported. A voyage without an end whose sailing went silent ends with
//! the sailing's last report. Its latest soundings come along too; each
//! is kept once.

use rusqlite::{OptionalExtension, Transaction, params};

use pixelgischt::stats::{Ending, Sounded, Stats};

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

/// A game played, as the captain last reported it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Voyage {
    pub sailing: String,
    pub n: u64,
    pub game: String,
    pub name: String,
    pub source: Option<String>,
    pub display: String,
    /// In seconds since the Unix epoch; no end while it runs.
    pub started: u64,
    pub ended: Option<u64>,
    /// How it ended; none while it runs or when its sailing went silent.
    pub ending: Option<Ending>,
    pub most: u32,
    pub players: u32,
}

/// How long a sailing reports nothing before it counts as silent, in
/// seconds: the captain reports every 5.
pub const SILENT: u64 = 60;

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
    for sounded in &stats.soundings {
        transaction.execute(
            "INSERT INTO soundings (sailing, n, installation, display, at, threshold, steps,
                 reach, pixels, rate, sailors)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT (sailing, n) DO NOTHING",
            params![
                stats.sailing,
                int(sounded.n),
                installation,
                sounded.display,
                int(sounded.at),
                f64::from(sounded.threshold),
                serde_json::to_string(&sounded.steps).expect("steps are JSON"),
                sounded
                    .reach
                    .map(|reach| serde_json::to_string(&reach).expect("a reach is JSON")),
                int(sounded.pixels),
                int(sounded.rate),
                sounded.sailors,
            ],
        )?;
    }
    for voyage in &stats.voyages {
        transaction.execute(
            "INSERT INTO voyages (sailing, n, installation, game, name, source, display,
                 started, ended, ending, most, players)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT (sailing, n) DO UPDATE SET
                 game = excluded.game, name = excluded.name, source = excluded.source,
                 display = excluded.display, started = excluded.started,
                 ended = excluded.ended, ending = excluded.ending,
                 most = excluded.most, players = excluded.players",
            params![
                stats.sailing,
                int(voyage.n),
                installation,
                voyage.game,
                voyage.name,
                voyage.source,
                voyage.display,
                int(voyage.started),
                voyage.ended.map(int),
                voyage.ending.map(Ending::name),
                voyage.most,
                voyage.players,
            ],
        )?;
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

/// Installation `installation`'s voyages that started from `from` to
/// before `to`, in seconds since the Unix epoch, the earliest first; one
/// left open by a sailing silent at `now` ends with its last report.
pub fn voyages(
    db: &Database,
    installation: Id,
    from: u64,
    to: u64,
    now: u64,
) -> rusqlite::Result<Vec<Voyage>> {
    let connection = db.lock();
    let mut statement = connection.prepare(
        "SELECT v.sailing, v.n, v.game, v.name, v.source, v.display, v.started,
             coalesce(v.ended, CASE WHEN s.last < ?4 THEN s.last END), v.ending,
             v.most, v.players
         FROM voyages v JOIN sailings s ON s.id = v.sailing
         WHERE v.installation = ?1 AND v.started >= ?2 AND v.started < ?3
         ORDER BY v.started, v.sailing, v.n",
    )?;
    let silent = int(now.saturating_sub(SILENT));
    let rows = statement.query_map(params![installation, int(from), int(to), silent], |r| {
        let ending: Option<String> = r.get(8)?;
        Ok(Voyage {
            sailing: r.get(0)?,
            n: unsigned(r.get(1)?),
            game: r.get(2)?,
            name: r.get(3)?,
            source: r.get(4)?,
            display: r.get(5)?,
            started: unsigned(r.get(6)?),
            ended: r.get::<_, Option<i64>>(7)?.map(unsigned),
            ending: ending.as_deref().and_then(ending_named),
            most: r.get(9)?,
            players: r.get(10)?,
        })
    })?;
    rows.collect()
}

/// Installation `installation`'s soundings taken from `from` to before
/// `to`, in seconds since the Unix epoch, the earliest first. The sailing's
/// number of each is in `n`; one whose steps or reach cannot be read, as
/// written by no harbour, has none.
pub fn soundings(
    db: &Database,
    installation: Id,
    from: u64,
    to: u64,
) -> rusqlite::Result<Vec<Sounded>> {
    let connection = db.lock();
    let mut statement = connection.prepare(
        "SELECT n, at, display, threshold, steps, reach, pixels, rate, sailors
         FROM soundings
         WHERE installation = ?1 AND at >= ?2 AND at < ?3
         ORDER BY at, sailing, n",
    )?;
    let rows = statement.query_map(params![installation, int(from), int(to)], |r| {
        let steps: String = r.get(4)?;
        let reach: Option<String> = r.get(5)?;
        Ok(Sounded {
            n: unsigned(r.get(0)?),
            at: unsigned(r.get(1)?),
            display: r.get(2)?,
            threshold: r.get::<_, f64>(3)? as f32,
            steps: serde_json::from_str(&steps).unwrap_or_default(),
            reach: reach.and_then(|reach| serde_json::from_str(&reach).ok()),
            pixels: unsigned(r.get(6)?),
            rate: unsigned(r.get(7)?),
            sailors: r.get(8)?,
        })
    })?;
    rows.collect()
}

/// The ending of `name`, as kept.
fn ending_named(name: &str) -> Option<Ending> {
    [
        Ending::Over,
        Ending::Closed,
        Ending::Restarted,
        Ending::Failed,
    ]
    .into_iter()
    .find(|e| e.name() == name)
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
    use pixelgischt::stats::{Numbers, Total, Voyage as Reported};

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

    fn voyage(n: u64, started: u64, end: Option<(u64, Ending)>) -> Reported {
        Reported {
            n,
            game: "anna/games/pirates@0123456".into(),
            name: "Pixel Pirates".into(),
            source: Some("anna/games/pirates@0123456".into()),
            display: "wall".into(),
            started,
            ended: end.map(|(at, _)| at),
            ending: end.map(|(_, ending)| ending),
            most: 2,
            players: 3,
        }
    }

    fn sailed(sailing: &str, voyages: Vec<Reported>) -> Stats {
        Stats {
            voyages,
            ..report(sailing, vec![], 0)
        }
    }

    /// The voyages as (n, started, ended, ending).
    fn kept(
        db: &Database,
        installation: Id,
        now: u64,
    ) -> Vec<(u64, u64, Option<u64>, Option<Ending>)> {
        voyages(db, installation, 0, u64::MAX, now)
            .unwrap()
            .into_iter()
            .map(|v| (v.n, v.started, v.ended, v.ending))
            .collect()
    }

    #[test]
    fn a_voyage_is_kept_as_last_reported_and_twice_is_once() {
        let (db, hall, foyer) = db();
        let running = sailed(SAILING, vec![voyage(1, T, None)]);
        assert!(record(&db, hall, &running, T + 5).unwrap());
        assert!(record(&db, hall, &running, T + 10).unwrap());
        assert_eq!(kept(&db, hall, T + 10), [(1, T, None, None)]);
        let ended = sailed(
            SAILING,
            vec![
                voyage(1, T, Some((T + 50, Ending::Over))),
                voyage(2, T + 60, Some((T + 70, Ending::Closed))),
                voyage(3, T + 80, Some((T + 85, Ending::Restarted))),
                voyage(4, T + 85, Some((T + 90, Ending::Failed))),
            ],
        );
        assert!(record(&db, hall, &ended, T + 90).unwrap());
        assert_eq!(
            kept(&db, hall, T + 90),
            [
                (1, T, Some(T + 50), Some(Ending::Over)),
                (2, T + 60, Some(T + 70), Some(Ending::Closed)),
                (3, T + 80, Some(T + 85), Some(Ending::Restarted)),
                (4, T + 85, Some(T + 90), Some(Ending::Failed)),
            ]
        );
        let first = &voyages(&db, hall, 0, T + 1, T + 90).unwrap()[0];
        assert_eq!(
            *first,
            Voyage {
                sailing: SAILING.into(),
                n: 1,
                game: "anna/games/pirates@0123456".into(),
                name: "Pixel Pirates".into(),
                source: Some("anna/games/pirates@0123456".into()),
                display: "wall".into(),
                started: T,
                ended: Some(T + 50),
                ending: Some(Ending::Over),
                most: 2,
                players: 3,
            }
        );
        // Read by when they started.
        assert_eq!(voyages(&db, hall, T + 60, T + 81, T + 90).unwrap().len(), 2);
        assert_eq!(kept(&db, foyer, T + 90), []);
        // Another installation's sailing keeps none.
        assert!(!record(&db, foyer, &ended, T + 95).unwrap());
        assert_eq!(kept(&db, foyer, T + 95), []);
    }

    #[test]
    fn a_voyage_of_a_sailing_gone_silent_ends_with_its_last_report() {
        let (db, hall, _) = db();
        let running = sailed(SAILING, vec![voyage(1, T, None)]);
        assert!(record(&db, hall, &running, T + 30).unwrap());
        assert_eq!(kept(&db, hall, T + 30 + SILENT), [(1, T, None, None)]);
        assert_eq!(
            kept(&db, hall, T + 31 + SILENT),
            [(1, T, Some(T + 30), None)]
        );
        // A voyage of the captain started again runs on.
        let again = sailed("fedcba9876543210", vec![voyage(1, T + 100, None)]);
        assert!(record(&db, hall, &again, T + 105).unwrap());
        assert_eq!(
            kept(&db, hall, T + 106),
            [(1, T, Some(T + 30), None), (1, T + 100, None, None)]
        );
    }

    fn sounding(n: u64, at: u64, display: &str, sailors: u32) -> Sounded {
        use pixelgischt::telemetry::{Reach, Step};
        let steps = if sailors == 0 {
            vec![]
        } else {
            vec![
                Step {
                    pixels: 768,
                    share: 0.75,
                },
                Step {
                    pixels: 2048,
                    share: 0.25,
                },
            ]
        };
        Sounded {
            n,
            at,
            display: display.into(),
            threshold: 0.35,
            reach: (sailors > 0).then_some(Reach::About(1500)),
            steps,
            pixels: 2_073_600,
            rate: u64::from(sailors) * 40_000,
            sailors,
        }
    }

    fn sounded(sailing: &str, soundings: Vec<Sounded>) -> Stats {
        Stats {
            soundings,
            ..report(sailing, vec![], 0)
        }
    }

    #[test]
    fn each_sounding_is_kept_once_with_its_steps_rate_and_sailors() {
        let (db, hall, foyer) = db();
        let first = sounding(1, T, "wall", 2);
        assert!(record(&db, hall, &sounded(SAILING, vec![first.clone()]), T + 5).unwrap());
        // Sent along again, and once more changed: kept as it came first.
        let second = sounding(2, T + 60, "floor", 0);
        let again = sounded(
            SAILING,
            vec![
                Sounded {
                    rate: 1,
                    ..first.clone()
                },
                second.clone(),
            ],
        );
        assert!(record(&db, hall, &again, T + 65).unwrap());
        assert!(record(&db, hall, &again, T + 70).unwrap());
        assert_eq!(
            soundings(&db, hall, 0, u64::MAX).unwrap(),
            [first.clone(), second.clone()]
        );
        // Read by when they were taken; each display apart is the caller's.
        assert_eq!(soundings(&db, hall, T + 1, T + 61).unwrap(), [second]);
        // Another sailing numbers its own.
        let other = sounding(1, T + 120, "wall", 1);
        let sailing = "fedcba9876543210";
        assert!(record(&db, hall, &sounded(sailing, vec![other.clone()]), T + 125).unwrap());
        assert_eq!(soundings(&db, hall, T + 100, u64::MAX).unwrap(), [other]);
        assert_eq!(soundings(&db, foyer, 0, u64::MAX).unwrap(), []);
        // Another installation's sailing keeps none.
        assert!(!record(&db, foyer, &sounded(SAILING, vec![first]), T + 130).unwrap());
        assert_eq!(soundings(&db, foyer, 0, u64::MAX).unwrap(), []);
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
