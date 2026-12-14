//! The games from harbour, stowed: harbour lists the games on offer and the
//! figurehead (ADR 30, ADR 32), and a thread of their own loads them with
//! the loader of ADR 14 and hands them to the bridge, which offers them.
//!
//! A pinned entry names its commit and is loaded once. One that follows
//! its branch is loaded when it is listed, and again each time a lobby
//! opens for it, so that its game plays the branch as it is then; until the
//! new one is loaded, the one before stays on offer, and a game that runs
//! stays on the commit it started with. A game that does not load is left
//! out and tried again after [`RETRY`].

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use pixelgischt::games::{Games, Listed};
use pixelgischt::loader::{Game, Reference};
use pixelgischt::quarters::{About, Offering};

use crate::quarters::Berth;

/// Waits before trying again the games that did not load.
pub const RETRY: Duration = Duration::from_secs(30);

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

    /// Waits until there is something to load, `retry` has come or `stop`
    /// is set: the list, if there is one, and the entries to load anew.
    fn wait(&self, retry: Option<Instant>, stop: &AtomicBool) -> Option<(Games, BTreeSet<i64>)> {
        let mut inner = self.lock();
        loop {
            if stop.load(Ordering::Relaxed) {
                return None;
            }
            let due = retry.is_some_and(|at| Instant::now() >= at);
            if inner.listed.is_some() && (inner.fresh || !inner.refresh.is_empty() || due) {
                inner.fresh = false;
                let refresh = std::mem::take(&mut inner.refresh);
                return inner.listed.clone().map(|listed| (listed, refresh));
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
/// `retry` when GitHub failed.
pub fn run(
    stowage: &Stowage,
    load: &dyn Fn(&Reference) -> Result<Game, String>,
    retry_after: Duration,
    stop: &AtomicBool,
) {
    // The games loaded, by the reference harbour gave.
    let mut kept: HashMap<String, Game> = HashMap::new();
    let mut retry = None;
    while let Some((listed, refresh)) = stowage.wait(retry, stop) {
        let all: Vec<&Listed> = listed.games.iter().chain(&listed.figurehead).collect();
        // Following entries a lobby opened for are loaded anew.
        for listed in all.iter().filter(|l| refresh.contains(&l.id)) {
            if Reference::parse(&listed.reference).is_ok_and(|r| !r.is_commit()) {
                kept.remove(&listed.reference);
            }
        }
        kept.retain(|reference, _| all.iter().any(|l| l.reference == *reference));
        let mut failed = false;
        let mut get = |listed: &Listed| -> Option<Game> {
            if let Some(game) = kept.get(&listed.reference) {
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
                    kept.insert(listed.reference.clone(), game.clone());
                    Some(game)
                }
                Err(e) => {
                    eprintln!("captain: loading {}: {e}", listed.reference);
                    failed = true;
                    None
                }
            }
        };
        let berths = listed
            .games
            .iter()
            .filter_map(|listed| get(listed).map(|game| berth(listed.id, game)))
            .collect();
        let figurehead = listed.figurehead.as_ref().and_then(&mut get).map(|g| g.dir);
        retry = failed.then(|| Instant::now() + retry_after);
        stowage.lock().loaded = Some(Loaded { figurehead, berths });
    }
}

/// The game of entry `id` as the quartermaster offers it.
fn berth(id: i64, game: Game) -> Berth {
    let settings = game.manifest.offered_settings();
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
    /// the reference is to fail.
    #[derive(Default)]
    struct Github {
        loads: Mutex<HashMap<String, u32>>,
        failing: Mutex<BTreeSet<String>>,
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
            let dir = std::env::temp_dir()
                .join(format!("captain-stowage-{}", std::process::id()))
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

    /// Runs the stowage with `github` until the test ends.
    fn running(github: &Arc<Github>, retry: Duration) -> (Arc<Stowage>, Stop) {
        let stowage = Arc::new(Stowage::new());
        let stop = Arc::new(AtomicBool::new(false));
        let (s, g, halt) = (Arc::clone(&stowage), Arc::clone(github), Arc::clone(&stop));
        thread::spawn(move || run(&s, &|r| g.load(r), retry, &halt));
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
}
