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
use serde::Serialize;

use pixelgischt::stats::{Ending, Sounded, Stats};

use crate::db::Database;
use crate::expeditions::{self, Expedition};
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
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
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

/// What the crew sent in a stretch of time: from `start`, in seconds
/// since the Unix epoch, the pixels and bytes, and the sailors active,
/// each name and gang once.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Sent {
    pub start: u64,
    pub pixels: u64,
    pub bytes: u64,
    pub sailors: u32,
}

/// Installation `installation`'s minutes from `from` to before `to`, in
/// seconds since the Unix epoch, summed in stretches of `bucket` seconds
/// from `from`; stretches without any are left out.
pub fn sent(
    db: &Database,
    installation: Id,
    from: u64,
    to: u64,
    bucket: u64,
) -> rusqlite::Result<Vec<Sent>> {
    let connection = db.lock();
    let mut statement = connection.prepare(
        "SELECT minute - (minute - ?2) % ?4 AS start, sum(pixels), sum(bytes),
             count(DISTINCT sailor || char(31) || gang)
         FROM minutes
         WHERE installation = ?1 AND minute >= ?2 AND minute < ?3
         GROUP BY start ORDER BY start",
    )?;
    let rows = statement.query_map(
        params![installation, int(from), int(to), int(bucket.max(1))],
        |r| {
            Ok(Sent {
                start: unsigned(r.get(0)?),
                pixels: unsigned(r.get(1)?),
                bytes: unsigned(r.get(2)?),
                sailors: u32::try_from(r.get::<_, i64>(3)?).unwrap_or(0),
            })
        },
    )?;
    rows.collect()
}

/// `minutes` as CSV, with a header: minute in seconds since the Unix
/// epoch, display, sailor, gang, pixels, bytes, sessions.
pub fn csv(minutes: &[Minute]) -> String {
    let mut csv = String::from("minute,display,sailor,gang,pixels,bytes,sessions\n");
    for m in minutes {
        csv.push_str(&format!(
            "{},{},{},{},{},{},{}\n",
            m.minute,
            quoted(&m.display),
            quoted(&m.sailor),
            quoted(&m.gang),
            m.pixels,
            m.bytes,
            m.sessions
        ));
    }
    csv
}

/// `field` for CSV: quoted when it holds what would break it.
fn quoted(field: &str) -> String {
    if field.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", field.replace('"', "\"\""))
    } else {
        field.to_string()
    }
}

/// A place in a highscore: a sailor name in its gang, or a gang with its
/// name empty, and the pixels sent.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Score {
    pub name: String,
    pub gang: String,
    pub pixels: u64,
}

/// The `limit` sailors, or gangs when `gangs`, that sent the most pixels
/// on installation `installation` from `from` to before `to`, in seconds
/// since the Unix epoch, the most first; a sailor apart in each gang, a
/// sailor in no gang no gang. Who sent nothing has no place, nor what the
/// installation struck: a sailor name in every gang, a gang with its
/// sailors.
pub fn highscore(
    db: &Database,
    installation: Id,
    from: u64,
    to: u64,
    gangs: bool,
    limit: u32,
) -> rusqlite::Result<Vec<Score>> {
    let connection = db.lock();
    let query = if gangs {
        "SELECT '', gang, sum(pixels) AS sent FROM minutes
         WHERE installation = ?1 AND minute >= ?2 AND minute < ?3 AND gang != ''
             AND gang NOT IN (SELECT name FROM strikes WHERE installation = ?1 AND kind = 'gang')
         GROUP BY gang HAVING sent > 0 ORDER BY sent DESC, gang LIMIT ?4"
    } else {
        "SELECT sailor, gang, sum(pixels) AS sent FROM minutes
         WHERE installation = ?1 AND minute >= ?2 AND minute < ?3
             AND NOT EXISTS (SELECT 1 FROM strikes s WHERE s.installation = ?1
                 AND ((s.kind = 'sailor' AND s.name = sailor) OR (s.kind = 'gang' AND s.name = gang)))
         GROUP BY sailor, gang HAVING sent > 0 ORDER BY sent DESC, sailor, gang LIMIT ?4"
    };
    let mut statement = connection.prepare(query)?;
    let rows = statement.query_map(params![installation, int(from), int(to), limit], |r| {
        Ok(Score {
            name: r.get(0)?,
            gang: r.get(1)?,
            pixels: unsigned(r.get(2)?),
        })
    })?;
    rows.collect()
}

/// The stretch of time a history looks back over.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, serde::Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Over {
    /// The last hour, by the minute.
    #[default]
    Hour,
    /// The last 24 hours, by the quarter hour.
    Day,
    /// An expedition, from its start to its end, in about 96 stretches;
    /// asked for by its id, not by this name.
    #[serde(skip_deserializing)]
    Expedition,
}

impl Over {
    pub fn name(self) -> &'static str {
        match self {
            Over::Hour => "hour",
            Over::Day => "day",
            Over::Expedition => "expedition",
        }
    }
}

/// Places in each highscore, at most.
pub const PLACES: u32 = 10;

/// An installation's history (ADR 43): what the crew sent, the reach of
/// the soundings beside the scene, the highscores and today's voyages.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct History {
    pub over: Over,
    /// When it was read, from and to, in seconds since the Unix epoch, and
    /// the seconds in each of `sent` and `scenes`.
    pub now: u64,
    pub from: u64,
    pub to: u64,
    pub bucket: u64,
    pub sent: Vec<Sent>,
    pub soundings: Vec<Sounded>,
    pub scenes: Vec<SceneOver>,
    /// The highscores of the last hour, of today (UTC) and of all time.
    pub hour: Board,
    pub today: Board,
    pub all: Board,
    /// Today's voyages, the earliest first, and per game how often and
    /// how long it was played today.
    pub voyages: Vec<Voyage>,
    pub games: Vec<Played>,
    /// The expedition looked back over, if one is.
    pub expedition: Option<Expedition>,
    /// The highscores of the latest expeditions that started, the latest
    /// first.
    pub expeditions: Vec<Voyaged>,
}

/// An expedition with its highscore.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Voyaged {
    pub expedition: Expedition,
    pub board: Board,
}

/// Expeditions whose highscores a history brings, at most.
pub const EXPEDITIONS_SHOWN: usize = 10;

/// Stretches an expedition's charts are summed in, about.
const EXPEDITION_BARS: u64 = 96;

/// The scene in a stretch: the mean of its minutes and their highest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SceneOver {
    pub start: u64,
    pub mean: u64,
    pub highest: u64,
}

/// A highscore of sailors and of gangs.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Board {
    pub sailors: Vec<Score>,
    pub gangs: Vec<Score>,
}

/// A game, how often and for how many seconds it was played.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Played {
    pub game: String,
    pub name: String,
    pub voyages: u32,
    pub seconds: u64,
}

/// Installation `installation`'s history over `over` up to `now`, in
/// seconds since the Unix epoch.
pub fn history(db: &Database, installation: Id, over: Over, now: u64) -> rusqlite::Result<History> {
    let (length, bucket) = match over {
        Over::Day => (86_400, 900),
        Over::Hour | Over::Expedition => (3600, 60),
    };
    // Whole stretches, the last one the one now.
    let to = now - now % bucket + bucket;
    let from = to.saturating_sub(length);
    let over = if over == Over::Expedition {
        Over::Hour
    } else {
        over
    };
    gather(db, installation, over, (from, to, bucket), None, now)
}

/// Installation `installation`'s history over its expedition `id`, from
/// its start to its end; none when it has no such expedition.
pub fn expedition_history(
    db: &Database,
    installation: Id,
    id: i64,
    now: u64,
) -> rusqlite::Result<Option<History>> {
    let Some(expedition) = expeditions::expedition(db, installation, id)? else {
        return Ok(None);
    };
    let length = expedition.end - expedition.start;
    let bucket = length.div_ceil(EXPEDITION_BARS).div_ceil(60).max(1) * 60;
    let stretch = (expedition.start, expedition.end, bucket);
    gather(
        db,
        installation,
        Over::Expedition,
        stretch,
        Some(expedition),
        now,
    )
    .map(Some)
}

/// The history over `from` to `to` in stretches of `bucket` seconds.
fn gather(
    db: &Database,
    installation: Id,
    over: Over,
    (from, to, bucket): (u64, u64, u64),
    expedition: Option<Expedition>,
    now: u64,
) -> rusqlite::Result<History> {
    let board = |from, to| -> rusqlite::Result<Board> {
        Ok(Board {
            sailors: highscore(db, installation, from, to, false, PLACES)?,
            gangs: highscore(db, installation, from, to, true, PLACES)?,
        })
    };
    let today = now - now % 86_400;
    let voyages = voyages(db, installation, today, u64::MAX, now)?;
    let mut expeditions = Vec::new();
    for e in expeditions::expeditions(db, installation)? {
        if e.start <= now && expeditions.len() < EXPEDITIONS_SHOWN {
            expeditions.push(Voyaged {
                board: board(e.start, e.end)?,
                expedition: e,
            });
        }
    }
    Ok(History {
        over,
        now,
        from,
        to,
        bucket,
        expedition,
        expeditions,
        sent: sent(db, installation, from, to, bucket)?,
        soundings: soundings(db, installation, from, to)?,
        scenes: scenes_over(&scenes(db, installation, from, to)?, from, bucket),
        hour: board(minute_of(now).saturating_sub(3600 - 60), u64::MAX)?,
        today: board(today, u64::MAX)?,
        all: board(0, u64::MAX)?,
        games: played(&voyages, now),
        voyages,
    })
}

/// `scenes`, by the minute, in stretches of `bucket` seconds from `from`.
fn scenes_over(scenes: &[Scene], from: u64, bucket: u64) -> Vec<SceneOver> {
    let mut over: Vec<(SceneOver, u64)> = Vec::new();
    for scene in scenes {
        let start = scene.minute - (scene.minute - from) % bucket;
        match over.last_mut() {
            Some((last, minutes)) if last.start == start => {
                // A running mean over the minutes.
                last.mean = (last.mean * *minutes + scene.mean) / (*minutes + 1);
                last.highest = last.highest.max(scene.highest);
                *minutes += 1;
            }
            _ => over.push((
                SceneOver {
                    start,
                    mean: scene.mean,
                    highest: scene.highest,
                },
                1,
            )),
        }
    }
    over.into_iter().map(|(scene, _)| scene).collect()
}

/// Per game in `voyages`, how often and how long it was played, the
/// longest first; one running counts up to `now`.
fn played(voyages: &[Voyage], now: u64) -> Vec<Played> {
    let mut games: Vec<Played> = Vec::new();
    for voyage in voyages {
        let seconds = voyage.ended.unwrap_or(now).saturating_sub(voyage.started);
        match games.iter_mut().find(|p| p.game == voyage.game) {
            Some(game) => {
                game.voyages += 1;
                game.seconds += seconds;
            }
            None => games.push(Played {
                game: voyage.game.clone(),
                name: voyage.name.clone(),
                voyages: 1,
                seconds,
            }),
        }
    }
    games.sort_by(|a, b| b.seconds.cmp(&a.seconds).then_with(|| a.name.cmp(&b.name)));
    games
}

/// The installation whose captain reported last, if any did.
pub fn latest_installation(db: &Database) -> rusqlite::Result<Option<Id>> {
    db.lock()
        .query_row(
            "SELECT installation FROM sailings ORDER BY last DESC, id LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()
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
    fn removing_an_installation_takes_its_statistics_with_it() {
        let (db, hall, foyer) = db();
        // Each its own sailing: one is never another installation's.
        for (installation, sailing) in [(hall, SAILING), (foyer, "fedcba9876543210")] {
            let all = Stats {
                voyages: vec![voyage(1, T, Some((T + 60, Ending::Over)))],
                soundings: vec![sounding(1, T, "wall", 2)],
                ..report(sailing, vec![total("wall", "anna", "galley", 500, 1)], 900)
            };
            assert!(record(&db, installation, &all, T + 5).unwrap());
            crate::expeditions::add(&db, installation, "day", T, T + 86_400).unwrap();
            crate::expeditions::strike(&db, installation, crate::expeditions::Kind::Sailor, "anna")
                .unwrap();
        }
        // Each table that holds an installation's rows: by its column
        // `installation`, or, without one, by its sailing's.
        let tables: Vec<(String, &str)> = {
            let connection = db.lock();
            let mut statement = connection
                .prepare(
                    "SELECT m.name, MAX(c.name = 'installation') FROM sqlite_master m,
                     pragma_table_info(m.name) c
                     WHERE m.type = 'table' AND c.name IN ('installation', 'sailing')
                     GROUP BY m.name",
                )
                .unwrap();
            statement
                .query_map([], |r| {
                    let by_installation: bool = r.get(1)?;
                    let by = if by_installation {
                        "installation"
                    } else {
                        "sailing"
                    };
                    Ok((r.get(0)?, by))
                })
                .unwrap()
                .collect::<Result<_, _>>()
                .unwrap()
        };
        assert!(tables.len() >= 9, "{tables:?}");
        assert!(
            tables.contains(&("sailing_counts".into(), "sailing")),
            "{tables:?}"
        );
        // Counted by the installation and its sailing, which are gone after.
        let count = |installation: Id, sailing: &str| -> Vec<(String, i64)> {
            let connection = db.lock();
            tables
                .iter()
                .map(|(t, by)| {
                    let sql = format!("SELECT COUNT(*) FROM {t} WHERE {by} = ?1");
                    let n = match *by {
                        "installation" => connection.query_row(&sql, [installation], |r| r.get(0)),
                        _ => connection.query_row(&sql, [sailing], |r| r.get(0)),
                    }
                    .unwrap();
                    (t.clone(), n)
                })
                .collect()
        };
        let foyers = || count(foyer, "fedcba9876543210");
        let halls = || count(hall, SAILING);
        let before = foyers();
        // All but the displays, which this test made none of, hold rows.
        for (table, n) in halls() {
            assert!(n > 0 || table == "displays", "{table}");
        }
        installations::remove(&db, "hall").unwrap();
        for (table, n) in halls() {
            assert_eq!(n, 0, "{table}");
        }
        assert_eq!(foyers(), before);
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

    /// Records `totals` as grown by `pixels` each, at `at`; the sailing's
    /// counts carry on from the report before.
    fn grow(db: &Database, installation: Id, sailing: &str, at: u64, totals: &[(&str, &str, u64)]) {
        let totals = totals
            .iter()
            .map(|&(name, gang, pixels)| total("wall", name, gang, pixels, 1))
            .collect();
        assert!(record(db, installation, &report(sailing, totals, 0), at).unwrap());
    }

    #[test]
    fn what_was_sent_is_summed_by_its_stretch_with_the_sailors_active() {
        let (db, hall, foyer) = db();
        // Minute 0: anna 10 and bo 20; minute 1: anna 15 more, bo in a
        // gang 5; minute 3: anna again.
        grow(&db, hall, SAILING, T, &[("anna", "", 10), ("bo", "", 20)]);
        grow(
            &db,
            hall,
            SAILING,
            T + 60,
            &[("anna", "", 25), ("bo", "", 20), ("bo", "galley", 5)],
        );
        grow(&db, hall, SAILING, T + 180, &[("anna", "", 26)]);
        let by_minute = sent(&db, hall, T, T + 240, 60).unwrap();
        let rows: Vec<_> = by_minute
            .iter()
            .map(|s| (s.start - T, s.pixels, s.sailors))
            .collect();
        // A minute without pixels is not there; bo came as a sailor of
        // no growth in minute 1.
        assert_eq!(rows, [(0, 30, 2), (60, 20, 3), (180, 1, 1)]);
        assert_eq!(by_minute[0].bytes, 600);
        let by_two = sent(&db, hall, T, T + 240, 120).unwrap();
        let rows: Vec<_> = by_two
            .iter()
            .map(|s| (s.start - T, s.pixels, s.sailors))
            .collect();
        assert_eq!(rows, [(0, 50, 3), (120, 1, 1)]);
        assert_eq!(sent(&db, hall, T + 60, T + 120, 60).unwrap().len(), 1);
        assert_eq!(sent(&db, foyer, T, T + 240, 60).unwrap(), []);
    }

    #[test]
    fn the_highscore_ranks_sailors_in_their_gangs_and_gangs() {
        let (db, hall, _) = db();
        grow(
            &db,
            hall,
            SAILING,
            T,
            &[
                ("anna", "", 10),
                ("bo", "galley", 30),
                ("cy", "galley", 5),
                ("bo", "", 7),
            ],
        );
        grow(
            &db,
            hall,
            SAILING,
            T + 60,
            &[
                ("anna", "", 50),
                ("bo", "galley", 30),
                ("cy", "galley", 5),
                ("bo", "", 7),
                ("dee", "deck", 1),
            ],
        );
        let score = |name: &str, gang: &str, pixels| Score {
            name: name.into(),
            gang: gang.into(),
            pixels,
        };
        assert_eq!(
            highscore(&db, hall, 0, u64::MAX, false, 10).unwrap(),
            [
                score("anna", "", 50),
                score("bo", "galley", 30),
                score("bo", "", 7),
                score("cy", "galley", 5),
                score("dee", "deck", 1),
            ]
        );
        assert_eq!(
            highscore(&db, hall, 0, u64::MAX, false, 2).unwrap().len(),
            2
        );
        // Logged in, but sent nothing since: no place.
        grow(&db, hall, "fedcba9876543210", T + 120, &[("anna", "", 0)]);
        assert_eq!(
            highscore(&db, hall, T + 120, u64::MAX, false, 10).unwrap(),
            []
        );
        assert_eq!(
            highscore(&db, hall, 0, u64::MAX, true, 10).unwrap(),
            [score("", "galley", 35), score("", "deck", 1)]
        );
        // Only the stretch asked for.
        assert_eq!(
            highscore(&db, hall, T + 60, u64::MAX, false, 1).unwrap(),
            [score("anna", "", 40)]
        );
    }

    #[test]
    fn struck_names_and_gangs_have_no_place_but_keep_their_numbers() {
        use crate::expeditions::{Kind, lift, strike};
        let (db, hall, foyer) = db();
        grow(
            &db,
            hall,
            SAILING,
            T,
            &[
                ("anna", "", 50),
                ("anna", "deck", 40),
                ("bo", "galley", 30),
                ("cy", "galley", 5),
                ("dee", "", 1),
            ],
        );
        let board = |gangs| -> Vec<(String, String)> {
            highscore(&db, hall, 0, u64::MAX, gangs, 10)
                .unwrap()
                .into_iter()
                .map(|s| (s.name, s.gang))
                .collect()
        };
        let place = |name: &str, gang: &str| (name.to_string(), gang.to_string());
        strike(&db, hall, Kind::Sailor, "anna").unwrap();
        strike(&db, hall, Kind::Gang, "galley").unwrap();
        // anna in every gang; galley's sailors with it.
        assert_eq!(board(false), [place("dee", "")]);
        assert_eq!(board(true), [place("", "deck")]);
        // Another installation's strikes are its own.
        strike(&db, foyer, Kind::Sailor, "dee").unwrap();
        assert_eq!(board(false), [place("dee", "")]);
        // The numbers stay.
        assert_eq!(sent(&db, hall, T, T + 60, 60).unwrap()[0].pixels, 126);
        lift(&db, hall, Kind::Sailor, "anna").unwrap();
        lift(&db, hall, Kind::Gang, "galley").unwrap();
        assert_eq!(board(false).len(), 5);
        assert_eq!(board(true), [place("", "deck"), place("", "galley")]);
    }

    #[test]
    fn an_expedition_has_its_own_highscore_and_history() {
        use crate::expeditions::add;
        let (db, hall, foyer) = db();
        let now = T + 86_400;
        grow(&db, hall, SAILING, T, &[("anna", "", 10)]);
        grow(
            &db,
            hall,
            SAILING,
            T + 3600,
            &[("anna", "", 10), ("bo", "", 7)],
        );
        grow(&db, hall, SAILING, now, &[("anna", "", 30), ("bo", "", 7)]);
        let first = add(&db, hall, "First hour", T, T + 3600).unwrap();
        let second = add(&db, hall, "Second hour", T + 3600, T + 7200).unwrap();
        // Not yet started: no highscore of it.
        add(&db, hall, "Tomorrow", now + 3600, now + 7200).unwrap();
        let history = history(&db, hall, Over::Hour, now).unwrap();
        let boards: Vec<_> = history
            .expeditions
            .iter()
            .map(|v| {
                (
                    v.expedition.name.as_str(),
                    v.board
                        .sailors
                        .iter()
                        .map(|s| (s.name.as_str(), s.pixels))
                        .collect::<Vec<_>>(),
                )
            })
            .collect();
        assert_eq!(
            boards,
            [
                ("Second hour", vec![("bo", 7)]),
                ("First hour", vec![("anna", 10)]),
            ]
        );
        assert_eq!(history.expedition, None);
        let over = expedition_history(&db, hall, first, now).unwrap().unwrap();
        assert_eq!(over.over, Over::Expedition);
        assert_eq!((over.from, over.to), (T, T + 3600));
        // An hour in 96 stretches: a minute each.
        assert_eq!(over.bucket, 60);
        assert_eq!(over.sent.iter().map(|s| s.pixels).collect::<Vec<_>>(), [10]);
        assert_eq!(over.expedition.as_ref().map(|e| e.id), Some(first));
        // A day in 96: a quarter hour; four days: an hour.
        let day = add(&db, hall, "Day", T, T + 86_400).unwrap();
        assert_eq!(
            expedition_history(&db, hall, day, now)
                .unwrap()
                .unwrap()
                .bucket,
            900
        );
        let event = add(&db, hall, "Event", T, T + 4 * 86_400).unwrap();
        assert_eq!(
            expedition_history(&db, hall, event, now)
                .unwrap()
                .unwrap()
                .bucket,
            3600
        );
        // Another installation's, or none.
        assert_eq!(expedition_history(&db, foyer, second, now).unwrap(), None);
        assert_eq!(expedition_history(&db, hall, 999, now).unwrap(), None);
    }

    #[test]
    fn a_history_brings_it_all_over_its_stretch() {
        let (db, hall, _) = db();
        let now = T + 3600 * 2 + 30;
        // Yesterday, an hour ago and now.
        grow(&db, hall, SAILING, now - 86_400, &[("anna", "", 100)]);
        grow(
            &db,
            hall,
            SAILING,
            now - 3600,
            &[("anna", "", 110), ("bo", "galley", 4)],
        );
        grow(
            &db,
            hall,
            SAILING,
            now,
            &[("anna", "", 111), ("bo", "galley", 4)],
        );
        let started = now - now % 86_400 + 60;
        let stats = Stats {
            voyages: vec![
                voyage(1, started, Some((started + 100, Ending::Over))),
                voyage(2, started + 200, None),
            ],
            soundings: vec![sounding(1, now - 10, "wall", 1)],
            numbers: Numbers {
                scene: 900,
                ..Numbers::default()
            },
            ..report(SAILING, vec![], 900)
        };
        assert!(record(&db, hall, &stats, now).unwrap());
        let hour = history(&db, hall, Over::Hour, now).unwrap();
        assert_eq!((hour.to, hour.bucket), (minute_of(now) + 60, 60));
        assert_eq!(hour.from, hour.to - 3600);
        // An hour ago is just outside.
        assert_eq!(hour.sent.iter().map(|s| s.pixels).collect::<Vec<_>>(), [1]);
        assert_eq!(hour.soundings.len(), 1);
        assert_eq!(
            hour.scenes,
            [SceneOver {
                start: minute_of(now),
                // With the report of scene 0 that grew the counts.
                mean: 450,
                highest: 900
            }]
        );
        assert_eq!(hour.hour.sailors.len(), 1);
        assert_eq!(hour.all.sailors[0].pixels, 111);
        assert_eq!(hour.all.gangs[0].gang, "galley");
        assert_eq!(hour.voyages.len(), 2);
        assert_eq!(
            hour.games,
            [Played {
                game: "anna/games/pirates@0123456".into(),
                name: "Pixel Pirates".into(),
                voyages: 2,
                // 100 s, and the one running so far.
                seconds: 100 + (now - started - 200),
            }]
        );
        let day = history(&db, hall, Over::Day, now).unwrap();
        assert_eq!(day.bucket, 900);
        assert_eq!(day.sent.iter().map(|s| s.pixels).sum::<u64>(), 15);
        let json = serde_json::to_string(&day).unwrap();
        assert!(json.starts_with(r#"{"over":"day","now":"#), "{json}");
    }

    #[test]
    fn the_scene_over_a_stretch_is_the_mean_of_its_minutes() {
        let scene = |minute, mean, highest| Scene {
            minute,
            display: "wall".into(),
            mean,
            highest,
        };
        let over = scenes_over(
            &[
                scene(T, 100, 150),
                scene(T + 60, 200, 400),
                scene(T + 900, 50, 50),
            ],
            T,
            900,
        );
        assert_eq!(
            over,
            [
                SceneOver {
                    start: T,
                    mean: 150,
                    highest: 400
                },
                SceneOver {
                    start: T + 900,
                    mean: 50,
                    highest: 50
                },
            ]
        );
    }

    #[test]
    fn the_installation_that_reported_last_is_found() {
        let (db, hall, foyer) = db();
        assert_eq!(latest_installation(&db).unwrap(), None);
        grow(&db, hall, SAILING, T, &[]);
        grow(&db, foyer, "fedcba9876543210", T + 5, &[]);
        assert_eq!(latest_installation(&db).unwrap(), Some(foyer));
        grow(&db, hall, SAILING, T + 10, &[]);
        assert_eq!(latest_installation(&db).unwrap(), Some(hall));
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
