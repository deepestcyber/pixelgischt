//! The games from harbour, stowed: harbour lists the games on offer and the
//! figurehead (ADR 30, ADR 32), and a thread of their own loads them with
//! the loader of ADR 14 and hands them to the bridge, which offers them.
//!
//! A pinned entry names its commit and is loaded once. One that follows
//! its branch is loaded when it is listed, and again when a lobby opens for
//! it, at most once in [`REFRESH`], so that its game plays the branch as it
//! is then, but lobbies opened again and again do not load it each time;
//! until the new one is loaded, the one before stays on offer, also when
//! loading it anew fails, and a game that runs stays on the commit it
//! started with. A game that does not load is left out, or kept as it was,
//! and tried again after [`RETRY`].

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use pixelgischt::games::{Games, Listed};
use pixelgischt::loader::{Game, Loader, Reference};
use pixelgischt::quarters::{About, Offering};

use crate::quarters::Berth;

/// Waits before trying again the games that did not load.
pub const RETRY: Duration = Duration::from_secs(30);

/// Loads a game that follows its branch anew at most this often, however
/// often lobbies open for it.
pub const REFRESH: Duration = Duration::from_secs(60);

/// How often the stowage goes to GitHub, at most.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// Waits before trying again the games that did not load.
    pub retry: Duration,
    /// Loads a game that follows its branch anew at most this often.
    pub refresh: Duration,
}

impl Default for Pace {
    fn default() -> Pace {
        Pace {
            retry: RETRY,
            refresh: REFRESH,
        }
    }
}

/// How long the thread waits at most before it looks at `stop`.
const NAP: Duration = Duration::from_millis(200);

/// The games loaded, as the bridge offers them.
#[derive(Clone, Debug, PartialEq)]
pub struct Loaded {
    /// The figurehead's directory, if harbour names one and it loaded.
    pub figurehead: Option<PathBuf>,
    /// The games on offer that loaded, in harbour's order. Each game's id
    /// is harbour's number for its entry.
    pub berths: Vec<Berth>,
    /// Whether players may bring their own games, and the sources blocked
    /// (ADR 40).
    pub own: bool,
    pub blocked: Vec<String>,
}

/// A game a player brought, loaded or not (ADR 40).
#[derive(Clone, Debug, PartialEq)]
pub struct Brought {
    pub player: u32,
    /// The reference it was loaded by.
    pub reference: String,
    /// The game, its id its reference at its commit; or why it did not
    /// load.
    pub loaded: Result<Berth, String>,
}

/// Between the dock, which lists, the bridge, which takes what is loaded,
/// and the thread that loads.
#[derive(Default)]
pub struct Stowage {
    inner: Mutex<Inner>,
    changed: Condvar,
}

#[derive(Default)]
struct Inner {
    /// harbour's list, as it came last.
    listed: Option<Games>,
    /// Whether the list came since the thread last looked.
    fresh: bool,
    /// The entries to load anew, by id.
    refresh: BTreeSet<i64>,
    /// Loaded, not yet taken by the bridge.
    loaded: Option<Loaded>,
    /// Games players bring, to load, by whose they are.
    to_bring: Vec<(u32, Reference)>,
    /// Games players brought, loaded or not, not yet taken by the bridge.
    brought: Vec<Brought>,
    /// The directories of the games the bridge may run, as it said last
    /// (ADR 44).
    in_use: BTreeSet<PathBuf>,
    /// The directory of the game the bridge runs now.
    running: Option<PathBuf>,
    /// The directories of games brought that the bridge took since it last
    /// said what it uses.
    handed: Vec<PathBuf>,
}

/// What the thread is to do.
struct Work {
    /// harbour's list and the entries to load anew, if it is to be loaded.
    listed: Option<(Games, BTreeSet<i64>)>,
    /// Games players bring.
    bring: Vec<(u32, Reference)>,
}

impl Stowage {
    pub fn new() -> Stowage {
        Stowage::default()
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Plain data: still usable after a panic elsewhere.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// harbour lists `games` now.
    pub fn list(&self, games: Games) {
        let mut inner = self.lock();
        inner.listed = Some(games);
        inner.fresh = true;
        self.changed.notify_all();
    }

    /// A lobby opened for the game with id `id`: if it follows its branch,
    /// it is loaded anew.
    pub fn refresh(&self, id: &str) {
        if let Ok(id) = id.parse() {
            self.lock().refresh.insert(id);
            self.changed.notify_all();
        }
    }

    /// What was loaded since the last call, if anything.
    pub fn take(&self) -> Option<Loaded> {
        self.lock().loaded.take()
    }

    /// `player` brings the game at `reference`: it is loaded.
    pub fn bring(&self, player: u32, reference: Reference) {
        self.lock().to_bring.push((player, reference));
        self.changed.notify_all();
    }

    /// The games players brought since the last call, loaded or not.
    pub fn take_brought(&self) -> Vec<Brought> {
        let mut inner = self.lock();
        let brought = std::mem::take(&mut inner.brought);
        let dirs: Vec<PathBuf> = brought
            .iter()
            .filter_map(|b| b.loaded.as_ref().ok().map(|berth| berth.dir.clone()))
            .collect();
        inner.handed.extend(dirs);
        brought
    }

    /// The bridge may run the games in `dirs`: the cache keeps them, with
    /// what was loaded since and not yet taken (ADR 44).
    pub fn in_use(&self, dirs: BTreeSet<PathBuf>) {
        let mut inner = self.lock();
        inner.in_use = dirs;
        inner.handed.clear();
    }

    /// The bridge runs the game in `dir` now, or none.
    pub fn running(&self, dir: Option<PathBuf>) {
        self.lock().running = dir;
    }

    /// The directories the cache keeps: what the bridge may run, what it
    /// runs, what was loaded and not yet taken, and `kept`, the games loaded
    /// for harbour's list.
    fn keep<'a>(&self, kept: impl Iterator<Item = &'a Game>) -> BTreeSet<PathBuf> {
        let inner = self.lock();
        let loaded = inner.loaded.iter().flat_map(|loaded| {
            loaded
                .figurehead
                .iter()
                .chain(loaded.berths.iter().map(|b| &b.dir))
        });
        let brought = inner
            .brought
            .iter()
            .filter_map(|b| b.loaded.as_ref().ok().map(|berth| &berth.dir));
        inner
            .in_use
            .iter()
            .chain(&inner.running)
            .chain(&inner.handed)
            .chain(loaded)
            .chain(brought)
            .cloned()
            .chain(kept.map(|game| game.dir.clone()))
            .collect()
    }

    /// Waits until there is something to load, `retry` has come or `stop`
    /// is set: the list, if there is one, with the entries to load anew,
    /// and the games players bring.
    fn wait(&self, retry: Option<Instant>, stop: &AtomicBool) -> Option<Work> {
        let mut inner = self.lock();
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let due = retry.is_some_and(|at| Instant::now() >= at);
            let list = inner.listed.is_some() && (inner.fresh || !inner.refresh.is_empty() || due);
            if list || !inner.to_bring.is_empty() {
                let bring = std::mem::take(&mut inner.to_bring);
                let listed = if list {
                    inner.fresh = false;
                    let refresh = std::mem::take(&mut inner.refresh);
                    inner.listed.clone().map(|listed| (listed, refresh))
                } else {
                    None
                };
                return Some(Work { listed, bring });
            }
            inner = self
                .changed
                .wait_timeout(inner, NAP)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
    }
}

/// Loads what harbour lists into `stowage` with `load`, which loads a game
/// by its reference or says why not, until `stop` is set; tries again after
/// `retry` when GitHub failed. Has `trim` keep the cache within its limit
/// at the start and after loading, keeping the directories it is given
/// (ADR 44).
pub fn run(
    stowage: &Stowage,
    load: &dyn Fn(&Reference) -> Result<Game, String>,
    trim: &dyn Fn(&BTreeSet<PathBuf>),
    pace: Pace,
    stop: &AtomicBool,
) {
    // The games loaded, by the reference harbour gave, and when.
    let mut kept: HashMap<String, (Game, Instant)> = HashMap::new();
    // Following entries to load anew; until they are, the ones kept stay.
    let mut stale: BTreeSet<String> = BTreeSet::new();
    let mut retry = None;
    trim(&stowage.keep(std::iter::empty()));
    let loads = std::cell::Cell::new(0u32);
    let load = |reference: &Reference| {
        loads.set(loads.get() + 1);
        load(reference)
    };
    let load: &dyn Fn(&Reference) -> Result<Game, String> = &load;
    while let Some(work) = stowage.wait(retry, stop) {
        loads.set(0);
        for (player, reference) in work.bring {
            let brought = Brought {
                player,
                reference: reference.to_string(),
                loaded: bring(load, &reference),
            };
            stowage.lock().brought.push(brought);
        }
        let Some((listed, refresh)) = work.listed else {
            if loads.get() > 0 {
                trim(&stowage.keep(kept.values().map(|(game, _)| game)));
            }
            continue;
        };
        let all: Vec<&Listed> = listed.games.iter().chain(&listed.figurehead).collect();
        // Following entries a lobby opened for are loaded anew, unless they
        // were loaded lately.
        for listed in all.iter().filter(|l| refresh.contains(&l.id)) {
            let following = Reference::parse(&listed.reference).is_ok_and(|r| !r.is_commit());
            let lately = kept
                .get(&listed.reference)
                .is_some_and(|(_, at)| at.elapsed() < pace.refresh);
            if following && !lately {
                stale.insert(listed.reference.clone());
            }
        }
        kept.retain(|reference, _| all.iter().any(|l| l.reference == *reference));
        stale.retain(|reference| all.iter().any(|l| l.reference == *reference));
        let mut failed = false;
        let mut get = |listed: &Listed| -> Option<Game> {
            if let Some((game, _)) = kept.get(&listed.reference)
                && !stale.contains(&listed.reference)
            {
                return Some(game.clone());
            }
            let reference = match Reference::parse(&listed.reference) {
                Ok(reference) => reference,
                // Not tried again: it will not change.
                Err(e) => {
                    eprintln!("captain: harbour lists {}: {e}", listed.reference);
                    return None;
                }
            };
            match load(&reference) {
                Ok(game) => {
                    println!(
                        "captain: loaded {} from {} at {}",
                        game.manifest.name,
                        listed.reference,
                        &game.commit[..game.commit.len().min(7)]
                    );
                    kept.insert(listed.reference.clone(), (game.clone(), Instant::now()));
                    stale.remove(&listed.reference);
                    Some(game)
                }
                Err(e) => {
                    eprintln!("captain: loading {}: {e}", listed.reference);
                    failed = true;
                    // The one loaded before, if any, stays on offer.
                    kept.get(&listed.reference).map(|(game, _)| game.clone())
                }
            }
        };
        let berths = listed
            .games
            .iter()
            .filter_map(|listed| get(listed).map(|game| berth(listed.id, game)))
            .collect();
        let figurehead = listed.figurehead.as_ref().and_then(&mut get).map(|g| g.dir);
        retry = failed.then(|| Instant::now() + pace.retry);
        stowage.lock().loaded = Some(Loaded {
            figurehead,
            berths,
            own: listed.own,
            blocked: listed.blocked,
        });
        if loads.get() > 0 {
            trim(&stowage.keep(kept.values().map(|(game, _)| game)));
        }
    }
}

/// Brings `loader`'s cache within `limit` bytes, keeping the games in
/// `dirs`, and says what went (ADR 44). Returns how many commits went.
pub fn trim(loader: &Loader, limit: u64, dirs: &BTreeSet<PathBuf>) -> usize {
    let keep = dirs
        .iter()
        .filter_map(|dir| loader.stowed_at(dir))
        .collect();
    let trimmed = loader.trim(limit, &keep);
    for (path, e) in &trimmed.failed {
        eprintln!(
            "captain: removing {} from the games' cache: {e}",
            path.display()
        );
    }
    if !trimmed.removed.is_empty() {
        let removed: Vec<String> = trimmed
            .removed
            .iter()
            .map(|s| {
                format!(
                    "{}/{}@{}",
                    s.owner,
                    s.repo,
                    &s.commit[..s.commit.len().min(7)]
                )
            })
            .collect();
        println!(
            "captain: the games' cache was over {} MiB; removed {}; {} MiB left",
            limit >> 20,
            removed.join(", "),
            trimmed.left.div_ceil(1 << 20)
        );
    }
    trimmed.removed.len()
}

/// Loads the game a player brings from `reference` with `load`: as the
/// quartermaster offers it, its id its reference at its commit.
fn bring(
    load: &dyn Fn(&Reference) -> Result<Game, String>,
    reference: &Reference,
) -> Result<Berth, String> {
    let game = load(reference).inspect_err(|e| eprintln!("captain: bringing {reference}: {e}"))?;
    println!(
        "captain: brought {} from {reference} at {}",
        game.manifest.name,
        &game.commit[..game.commit.len().min(7)]
    );
    let id = game.reference.at_commit(&game.commit).to_string();
    Ok(berth(id, game))
}

/// The game of entry `id` as the quartermaster offers it.
fn berth(id: impl std::fmt::Display, game: Game) -> Berth {
    let settings = game.manifest.offered_settings();
    let source = Some(game.source());
    // The loader checked the icon already.
    let about = game.manifest.about(&game.dir).unwrap_or_else(|e| {
        eprintln!("captain: game {id}: {e}");
        About::default()
    });
    Berth {
        offering: Offering {
            id: id.to_string(),
            name: game.manifest.name,
            players: game.manifest.players,
            late: game.manifest.late,
            settings,
            source,
        },
        dir: game.dir,
        about,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::thread;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    /// A stand-in for GitHub: each load of a reference makes a game of its
    /// own, named after the reference and the count of its loads, unless
    /// the reference is to fail. Each stand-in writes its games into a
    /// folder of its own, as tests run side by side in one process.
    struct Github {
        loads: Mutex<HashMap<String, u32>>,
        failing: Mutex<BTreeSet<String>>,
        folder: PathBuf,
        /// What each trim of the cache was told to keep.
        trims: Mutex<Vec<BTreeSet<PathBuf>>>,
    }

    impl Default for Github {
        fn default() -> Self {
            static MADE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let made = MADE.fetch_add(1, Ordering::Relaxed);
            Github {
                loads: Mutex::default(),
                failing: Mutex::default(),
                trims: Mutex::default(),
                folder: std::env::temp_dir()
                    .join(format!("captain-stowage-{}-{made}", std::process::id())),
            }
        }
    }

    impl Github {
        fn load(&self, reference: &Reference) -> Result<Game, String> {
            let text = reference.to_string();
            if self.failing.lock().unwrap().contains(&text) {
                return Err("GitHub is away".into());
            }
            let n = {
                let mut loads = self.loads.lock().unwrap();
                let n = loads.entry(text.clone()).or_default();
                *n += 1;
                *n
            };
            let name = format!("{text} #{n}");
            let dir = self
                .folder
                .join(text.replace(['/', '@'], "_"))
                .join(n.to_string());
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(
                dir.join("pixelgischt.toml"),
                format!(
                    "name = \"{name}\"\nentry = \"main.luau\"\nplayers = [1, 3]\n\
                     description = \"Load {n}.\"\nauthors = [\"Anna\"]\n"
                ),
            )
            .unwrap();
            let manifest = pixelgischt::manifest::Manifest::read(&dir).unwrap();
            Ok(Game {
                reference: reference.clone(),
                commit: format!("{n:040}"),
                dir,
                manifest,
            })
        }

        fn trimmed(&self, keep: &BTreeSet<PathBuf>) {
            self.trims.lock().unwrap().push(keep.clone());
        }

        /// What the `n`th trim kept, counted from 1, once it came.
        fn trim(&self, n: usize) -> BTreeSet<PathBuf> {
            let until = Instant::now() + Duration::from_secs(5);
            loop {
                if let Some(keep) = self.trims.lock().unwrap().get(n - 1) {
                    return keep.clone();
                }
                assert!(Instant::now() < until, "no trim {n}");
                thread::sleep(Duration::from_millis(5));
            }
        }

        fn trims(&self) -> usize {
            self.trims.lock().unwrap().len()
        }

        fn loads(&self, text: &str) -> u32 {
            self.loads.lock().unwrap().get(text).copied().unwrap_or(0)
        }
    }

    fn listed(id: i64, reference: &str) -> Listed {
        Listed {
            id,
            reference: reference.into(),
            name: String::new(),
            players: [1, 3],
        }
    }

    fn games(games: Vec<Listed>, figurehead: Option<Listed>) -> Games {
        Games {
            version: String::new(),
            games,
            figurehead,
            ..Games::default()
        }
    }

    /// The next thing loaded.
    fn next(stowage: &Stowage) -> Loaded {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            if let Some(loaded) = stowage.take() {
                return loaded;
            }
            assert!(Instant::now() < until, "nothing loaded");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn names(loaded: &Loaded) -> Vec<(&str, &str)> {
        loaded
            .berths
            .iter()
            .map(|b| (b.offering.id.as_str(), b.offering.name.as_str()))
            .collect()
    }

    /// Runs the stowage with `github` until the test ends; a game that
    /// follows its branch loads anew for each lobby.
    fn running(github: &Arc<Github>, retry: Duration) -> (Arc<Stowage>, Stop) {
        running_every(github, retry, Duration::ZERO)
    }

    /// The same, loading anew at most once in `refresh`.
    fn running_every(
        github: &Arc<Github>,
        retry: Duration,
        refresh: Duration,
    ) -> (Arc<Stowage>, Stop) {
        let stowage = Arc::new(Stowage::new());
        let stop = Arc::new(AtomicBool::new(false));
        let (s, g, halt) = (Arc::clone(&stowage), Arc::clone(github), Arc::clone(&stop));
        let pace = Pace { retry, refresh };
        thread::spawn(move || run(&s, &|r| g.load(r), &|keep| g.trimmed(keep), pace, &halt));
        (stowage, Stop(stop))
    }

    /// Stops the thread when dropped.
    struct Stop(Arc<AtomicBool>);

    impl Drop for Stop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }

    #[test]
    fn loads_what_harbour_lists_and_pinned_games_once() {
        let github = Arc::new(Github::default());
        let (stowage, _stop) = running(&github, RETRY);
        let pinned = format!("anna/games/race@{COMMIT}");
        assert_eq!(stowage.take(), None);
        stowage.list(games(
            vec![listed(7, &pinned), listed(3, "anna/games/idle")],
            Some(listed(9, "anna/bow")),
        ));
        let loaded = next(&stowage);
        let race = format!("{pinned} #1");
        assert_eq!(
            names(&loaded),
            [("7", race.as_str()), ("3", "anna/games/idle #1")]
        );
        assert_eq!(loaded.berths[0].offering.players, [1, 3]);
        // Where each comes from: the commit loaded, pinned or following.
        let sources: Vec<_> = loaded
            .berths
            .iter()
            .map(|b| b.offering.source.as_deref())
            .collect();
        assert_eq!(
            sources,
            [
                Some("anna/games/race@0000000"),
                Some("anna/games/idle@0000000")
            ]
        );
        // What it says of itself, from the game loaded.
        assert_eq!(loaded.berths[0].about.description, "Load 1.");
        assert_eq!(loaded.berths[0].about.authors, ["Anna"]);
        assert!(loaded.figurehead.unwrap().ends_with("anna_bow/1"));
        // A new list loads only what is new.
        stowage.list(games(vec![listed(7, &pinned)], None));
        let loaded = next(&stowage);
        assert_eq!(names(&loaded), [("7", race.as_str())]);
        assert_eq!(loaded.figurehead, None);
        assert_eq!(github.loads(&pinned), 1);
        // A lobby for a pinned game loads nothing anew.
        stowage.refresh("7");
        assert_eq!(names(&next(&stowage)), [("7", race.as_str())]);
        assert_eq!(github.loads(&pinned), 1);
        // What harbour no longer lists is forgotten: listed again, it is
        // loaded again.
        stowage.list(games(vec![listed(3, "anna/games/idle")], None));
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/idle #2")]);
    }

    #[test]
    fn the_cache_keeps_what_is_offered_loaded_brought_and_running() {
        let github = Arc::new(Github::default());
        let (stowage, _stop) = running(&github, RETRY);
        // At the start, before anything loaded: nothing to keep.
        assert!(github.trim(1).is_empty());
        stowage.list(games(vec![listed(3, "anna/games/race@main")], None));
        let first = next(&stowage).berths[0].dir.clone();
        assert_eq!(github.trim(2), BTreeSet::from([first.clone()]));
        // The bridge offers it and runs it; a lobby loads it anew.
        stowage.in_use(BTreeSet::from([first.clone()]));
        stowage.running(Some(first.clone()));
        stowage.refresh("3");
        let second = next(&stowage).berths[0].dir.clone();
        assert_ne!(first, second);
        assert_eq!(
            github.trim(3),
            BTreeSet::from([first.clone(), second.clone()])
        );
        // The game ended and the new one is offered: the first goes. A game
        // brought is kept while the bridge has not taken it.
        stowage.in_use(BTreeSet::from([second.clone()]));
        stowage.running(None);
        stowage.bring(4, Reference::parse("bo/own@main").unwrap());
        let keep = github.trim(4);
        let own = keep.iter().find(|d| **d != second).unwrap().clone();
        assert_eq!(keep, BTreeSet::from([second.clone(), own.clone()]));
        // Taken, it stays kept until the bridge says what it uses.
        assert_eq!(stowage.take_brought().len(), 1);
        stowage.bring(5, Reference::parse("cy/other@main").unwrap());
        assert!(github.trim(5).contains(&own));
        // Its lobby closed: no longer kept.
        stowage.in_use(BTreeSet::from([second.clone()]));
        stowage.bring(6, Reference::parse("di/third@main").unwrap());
        let keep = github.trim(6);
        assert!(!keep.contains(&own) && keep.contains(&second), "{keep:?}");
    }

    #[test]
    fn nothing_loaded_trims_nothing() {
        let github = Arc::new(Github::default());
        let (stowage, _stop) = running(&github, RETRY);
        let pinned = format!("anna/games/race@{COMMIT}");
        stowage.list(games(vec![listed(7, &pinned)], None));
        let _ = next(&stowage);
        let _ = github.trim(2);
        // The same list again loads nothing: kept from before.
        stowage.list(games(vec![listed(7, &pinned)], None));
        let _ = next(&stowage);
        thread::sleep(Duration::from_millis(100));
        assert_eq!(github.trims(), 2);
        assert_eq!(github.loads(&pinned), 1);
    }

    #[test]
    fn trimming_the_cache_keeps_the_games_in_use() {
        let cache = std::env::temp_dir().join(format!("captain-trim-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&cache);
        let used = cache.join("games/anna/games/c1/~");
        let unused = cache.join("games/bo/race/c2/fast");
        for dir in [&used, &unused] {
            std::fs::create_dir_all(dir).unwrap();
            std::fs::write(dir.join("main.luau"), "-- game").unwrap();
        }
        let loader = Loader::new(cache.clone());
        assert_eq!(trim(&loader, 0, &BTreeSet::from([used.clone()])), 1);
        assert!(used.join("main.luau").is_file());
        assert!(!cache.join("games/bo").exists());
        // Within its limit: nothing goes.
        assert_eq!(trim(&loader, 1 << 20, &BTreeSet::new()), 0);
        assert!(used.is_dir());
        let _ = std::fs::remove_dir_all(&cache);
    }

    #[test]
    fn a_game_that_follows_its_branch_loads_anew_for_each_lobby() {
        let github = Arc::new(Github::default());
        let (stowage, _stop) = running(&github, RETRY);
        let following = listed(3, "anna/games/race@main");
        stowage.list(games(vec![following.clone()], Some(following)));
        let loaded = next(&stowage);
        assert_eq!(names(&loaded), [("3", "anna/games/race@main #1")]);
        assert!(loaded.figurehead.unwrap().ends_with("1"));
        stowage.refresh("3");
        let loaded = next(&stowage);
        assert_eq!(names(&loaded), [("3", "anna/games/race@main #2")]);
        // The figurehead is the same entry: loaded once with it.
        assert!(loaded.figurehead.unwrap().ends_with("2"));
        assert_eq!(github.loads("anna/games/race@main"), 2);
        // Ids that are none of harbour's change nothing.
        stowage.refresh("tracer");
        stowage.refresh("12");
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/race@main #2")]);
    }

    #[test]
    fn a_game_that_does_not_load_is_left_out_and_tried_again() {
        let github = Arc::new(Github::default());
        github
            .failing
            .lock()
            .unwrap()
            .insert("anna/games/race@main".into());
        let (stowage, _stop) = running(&github, Duration::from_millis(100));
        stowage.list(games(
            vec![
                listed(1, "anna/games/race@main"),
                listed(2, "anna/../nonsense"),
                listed(3, "anna/games/idle"),
            ],
            None,
        ));
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/idle #1")]);
        // Tried again while it fails, the others kept.
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/idle #1")]);
        github.failing.lock().unwrap().clear();
        let loaded = loop {
            let loaded = next(&stowage);
            if loaded.berths.len() == 2 {
                break loaded;
            }
        };
        assert_eq!(
            names(&loaded),
            [
                ("1", "anna/games/race@main #1"),
                ("3", "anna/games/idle #1")
            ]
        );
        // All loaded but the one that never will: no more tries.
        thread::sleep(Duration::from_millis(300));
        let _ = stowage.take();
        thread::sleep(Duration::from_millis(300));
        assert_eq!(stowage.take(), None);
        assert_eq!(github.loads("anna/games/idle"), 1);
    }

    #[test]
    fn lobbies_opened_again_and_again_load_the_game_once_in_a_while() {
        let github = Arc::new(Github::default());
        // Long enough for the five opens below, also on a busy machine.
        let every = Duration::from_secs(2);
        let (stowage, _stop) = running_every(&github, RETRY, every);
        stowage.list(games(vec![listed(3, "anna/games/lift@main")], None));
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/lift@main #1")]);
        // Open, leave, open again: loaded just now, it stays.
        for _ in 0..5 {
            stowage.refresh("3");
            assert_eq!(names(&next(&stowage)), [("3", "anna/games/lift@main #1")]);
        }
        assert_eq!(github.loads("anna/games/lift@main"), 1);
        // Once the time has passed, a lobby loads it anew.
        thread::sleep(every + Duration::from_millis(50));
        stowage.refresh("3");
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/lift@main #2")]);
    }

    #[test]
    fn a_game_that_does_not_load_anew_stays_on_offer_as_it_was() {
        let github = Arc::new(Github::default());
        let (stowage, _stop) = running(&github, Duration::from_millis(100));
        stowage.list(games(vec![listed(3, "anna/games/swim@main")], None));
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/swim@main #1")]);
        github
            .failing
            .lock()
            .unwrap()
            .insert("anna/games/swim@main".into());
        stowage.refresh("3");
        // GitHub is away: the one loaded before, still on offer, also when
        // tried again.
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/swim@main #1")]);
        assert_eq!(names(&next(&stowage)), [("3", "anna/games/swim@main #1")]);
        github.failing.lock().unwrap().clear();
        let loaded = loop {
            let loaded = next(&stowage);
            if names(&loaded) != [("3", "anna/games/swim@main #1")] {
                break loaded;
            }
        };
        assert_eq!(names(&loaded), [("3", "anna/games/swim@main #2")]);
    }

    /// The next games brought.
    fn next_brought(stowage: &Stowage) -> Vec<Brought> {
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let brought = stowage.take_brought();
            if !brought.is_empty() {
                return brought;
            }
            assert!(Instant::now() < until, "nothing brought");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn games_players_bring_are_loaded_without_harbours_list() {
        let github = Arc::new(Github::default());
        github.failing.lock().unwrap().insert("anna/none".into());
        let (stowage, _stop) = running(&github, RETRY);
        stowage.bring(4, Reference::parse("anna/games/race@main").unwrap());
        let brought = next_brought(&stowage);
        assert_eq!(brought.len(), 1);
        assert_eq!(
            (brought[0].player, brought[0].reference.as_str()),
            (4, "anna/games/race@main")
        );
        let berth = brought[0].loaded.as_ref().unwrap();
        // Its id is its reference at the commit it loaded.
        assert_eq!(berth.offering.id, format!("anna/games/race@{:040}", 1));
        assert!(berth.brought());
        assert_eq!(berth.offering.name, "anna/games/race@main #1");
        assert_eq!(
            berth.offering.source.as_deref(),
            Some("anna/games/race@0000000")
        );
        assert_eq!(berth.about.description, "Load 1.");
        stowage.bring(5, Reference::parse("anna/none").unwrap());
        let failed = next_brought(&stowage);
        assert_eq!(failed[0].player, 5);
        assert_eq!(failed[0].loaded, Err("GitHub is away".into()));
        // Nothing of harbour's list came of it.
        assert_eq!(stowage.take(), None);
    }

    #[test]
    fn harbours_list_says_whether_players_bring_games() {
        let github = Arc::new(Github::default());
        let (stowage, _stop) = running(&github, RETRY);
        stowage.list(Games {
            own: true,
            blocked: vec!["bo".into()],
            ..games(vec![listed(3, "anna/games/idle")], None)
        });
        let loaded = next(&stowage);
        assert!(loaded.own);
        assert_eq!(loaded.blocked, ["bo"]);
    }
}
