//! Keeping the cache within a size (ADR 44): each load marks its commit as
//! used; trimming removes commits, least recently used first, each with
//! its archive and every game taken from it, never those it is told to
//! keep.
//!
//! The marks:
//!
//! ```text
//! CACHE/used/OWNER/REPO/COMMIT   its modification time the last use
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use super::{Game, Loader, Reference};

/// How old a file left by a load that never finished has to be before it
/// is removed: no load takes that long.
pub const STALE: Duration = Duration::from_secs(3600);

/// A commit of a repository: what the cache keeps and removes as one.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Stowed {
    pub owner: String,
    pub repo: String,
    pub commit: String,
}

impl Stowed {
    /// The commit of `reference` at `commit`.
    pub fn of(reference: &Reference, commit: &str) -> Stowed {
        Stowed {
            owner: reference.owner.clone(),
            repo: reference.repo.clone(),
            commit: commit.to_string(),
        }
    }
}

impl Game {
    /// The commit of its repository it was taken from.
    pub fn stowed(&self) -> Stowed {
        Stowed::of(&self.reference, &self.commit)
    }
}

/// What trimming did.
#[derive(Debug, Default)]
pub struct Trimmed {
    /// The commits removed, least recently used first.
    pub removed: Vec<Stowed>,
    /// The cache's bytes afterwards.
    pub left: u64,
    /// What could not be removed, and why.
    pub failed: Vec<(PathBuf, io::Error)>,
}

/// What the cache holds of one commit.
#[derive(Default)]
struct Held {
    bytes: u64,
    used: Option<SystemTime>,
}

impl Loader {
    /// Marks `stowed` as used now. A mark that cannot be written leaves
    /// the commit counted as used longest ago; the load stands.
    pub(super) fn mark(&self, stowed: &Stowed) {
        let path = self.mark_path(stowed);
        let marked = path
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| {
                fs::OpenOptions::new()
                    .create(true)
                    .truncate(false)
                    .write(true)
                    .open(&path)
            })
            .and_then(|file| file.set_modified(SystemTime::now()));
        let _ = marked;
    }

    /// The commit a game's directory in the cache was taken from; none for
    /// a directory elsewhere.
    pub fn stowed_at(&self, dir: &Path) -> Option<Stowed> {
        let mut parts = dir.strip_prefix(self.cache.join("games")).ok()?.iter();
        let mut next = || parts.next().map(|p| p.to_string_lossy().into_owned());
        Some(Stowed {
            owner: next()?,
            repo: next()?,
            commit: next()?,
        })
    }

    /// Brings the cache within `limit` bytes: removes the commits not in
    /// `keep`, least recently used first, a commit without a mark first of
    /// all, until it is within, or nothing but what is kept is left. Files
    /// left by loads that ended unfinished more than [`STALE`] ago go
    /// first. A file that cannot be removed is told and skipped.
    pub fn trim(&self, limit: u64, keep: &BTreeSet<Stowed>) -> Trimmed {
        let mut trimmed = Trimmed::default();
        self.sweep(&mut trimmed);
        let held = self.held();
        let mut left: u64 = held.values().map(|h| h.bytes).sum();
        let mut order: Vec<(&Stowed, &Held)> = held
            .iter()
            .filter(|(stowed, _)| !keep.contains(*stowed))
            .collect();
        order.sort_by_key(|(stowed, held)| (held.used, *stowed));
        for (stowed, held) in order {
            if left <= limit {
                break;
            }
            let before = trimmed.failed.len();
            for path in [
                self.archive_of(stowed),
                self.games_of(stowed),
                self.mark_path(stowed),
            ] {
                remove(&path, &mut trimmed.failed);
            }
            if trimmed.failed.len() == before {
                left = left.saturating_sub(held.bytes);
                trimmed.removed.push(stowed.clone());
            }
        }
        for top in ["archives", "games", "used"] {
            prune(&self.cache.join(top), 0);
        }
        trimmed.left = left;
        trimmed
    }

    /// What the cache holds, by commit.
    fn held(&self) -> BTreeMap<Stowed, Held> {
        let mut held: BTreeMap<Stowed, Held> = BTreeMap::new();
        for (stowed, path) in self.commits("archives") {
            let Some(commit) = stowed.commit.strip_suffix(".tar.gz") else {
                continue;
            };
            let stowed = Stowed {
                commit: commit.to_string(),
                ..stowed
            };
            held.entry(stowed).or_default().bytes += size(&path);
        }
        for (stowed, path) in self.commits("games") {
            if path.is_dir() {
                held.entry(stowed).or_default().bytes += size(&path);
            }
        }
        for (stowed, path) in self.commits("used") {
            if let Some(entry) = held.get_mut(&stowed) {
                entry.used = fs::metadata(&path).and_then(|m| m.modified()).ok();
            } else {
                // A mark of a commit no longer held.
                let _ = fs::remove_file(&path);
            }
        }
        held
    }

    /// The entries three levels under `top`, as owner, repository and the
    /// name of the third, with their paths.
    fn commits(&self, top: &str) -> Vec<(Stowed, PathBuf)> {
        let mut found = Vec::new();
        for owner in entries(&self.cache.join(top)) {
            for repo in entries(&owner) {
                for commit in entries(&repo) {
                    let name = |path: &Path| {
                        path.file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    };
                    let stowed = Stowed {
                        owner: name(&owner),
                        repo: name(&repo),
                        commit: name(&commit),
                    };
                    found.push((stowed, commit));
                }
            }
        }
        found
    }

    /// Removes what loads that never finished left, once [`STALE`]: the
    /// partial archives and the games half taken.
    fn sweep(&self, trimmed: &mut Trimmed) {
        let now = SystemTime::now();
        let stale = |path: &Path| {
            fs::symlink_metadata(path)
                .and_then(|m| m.modified())
                .is_ok_and(|at| now.duration_since(at).is_ok_and(|age| age > STALE))
        };
        for (stowed, path) in self.commits("archives") {
            if stowed.commit.contains(".part-") && stale(&path) {
                remove(&path, &mut trimmed.failed);
            }
        }
        for (_, commit) in self.commits("games") {
            for game in entries(&commit) {
                let taking = game
                    .file_name()
                    .is_some_and(|n| n.to_string_lossy().contains(".taking-"));
                if taking && stale(&game) {
                    remove(&game, &mut trimmed.failed);
                }
            }
        }
    }

    fn archive_of(&self, stowed: &Stowed) -> PathBuf {
        self.cache
            .join("archives")
            .join(&stowed.owner)
            .join(&stowed.repo)
            .join(format!("{}.tar.gz", stowed.commit))
    }

    fn games_of(&self, stowed: &Stowed) -> PathBuf {
        self.cache
            .join("games")
            .join(&stowed.owner)
            .join(&stowed.repo)
            .join(&stowed.commit)
    }

    fn mark_path(&self, stowed: &Stowed) -> PathBuf {
        self.cache
            .join("used")
            .join(&stowed.owner)
            .join(&stowed.repo)
            .join(&stowed.commit)
    }
}

/// The entries of `dir`, none when it cannot be read.
fn entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(read) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = read.filter_map(|e| e.ok().map(|e| e.path())).collect();
    found.sort();
    found
}

/// The bytes of the files at `path`, a file or a directory, links not
/// followed.
fn size(path: &Path) -> u64 {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    if meta.is_dir() {
        entries(path).iter().map(|p| size(p)).sum()
    } else {
        meta.len()
    }
}

/// Removes the file or directory at `path`, if there is one; tells in
/// `failed` what could not be removed.
fn remove(path: &Path, failed: &mut Vec<(PathBuf, io::Error)>) {
    let removed = match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    };
    if let Err(e) = removed {
        failed.push((path.to_path_buf(), e));
    }
}

/// Removes the directories of owners and repositories left empty under
/// `dir`, `depth` levels down from the top.
fn prune(dir: &Path, depth: usize) {
    if depth >= 2 {
        return;
    }
    for entry in entries(dir) {
        if entry.is_dir() {
            prune(&entry, depth + 1);
            // `remove_dir` takes only an empty one.
            let _ = fs::remove_dir(&entry);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn cache() -> PathBuf {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "loader-trim-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn stowed(owner: &str, repo: &str, commit: &str) -> Stowed {
        Stowed {
            owner: owner.into(),
            repo: repo.into(),
            commit: commit.into(),
        }
    }

    fn ago(seconds: u64) -> SystemTime {
        SystemTime::now() - Duration::from_secs(seconds)
    }

    fn touch(path: &Path, at: SystemTime) {
        fs::File::open(path).unwrap().set_modified(at).unwrap();
    }

    fn file(path: &Path, bytes: usize) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, vec![7; bytes]).unwrap();
    }

    /// A commit in the cache: an archive of `archive` bytes and a game of
    /// `game` bytes (none for 0), used `used` seconds ago (never for none).
    fn stow(loader: &Loader, s: &Stowed, archive: usize, game: usize, used: Option<u64>) {
        if archive > 0 {
            file(&loader.archive_of(s), archive);
        }
        if game > 0 {
            file(&loader.games_of(s).join("~/main.luau"), game);
        }
        if let Some(seconds) = used {
            loader.mark(s);
            touch(&loader.mark_path(s), ago(seconds));
        }
    }

    fn held(loader: &Loader) -> Vec<Stowed> {
        loader.held().into_keys().collect()
    }

    #[test]
    fn the_least_recently_used_go_first_until_the_cache_is_within() {
        let cache = cache();
        let loader = Loader::new(cache.clone());
        let (a, b, c) = (
            stowed("anna", "games", "a1"),
            stowed("anna", "games", "b2"),
            stowed("bo", "race", "c3"),
        );
        stow(&loader, &a, 100, 100, Some(20));
        stow(&loader, &b, 100, 100, Some(10));
        stow(&loader, &c, 100, 100, Some(30));
        // Within already: nothing goes.
        let trimmed = loader.trim(600, &BTreeSet::new());
        assert!(trimmed.removed.is_empty());
        assert_eq!(trimmed.left, 600);
        // One over: the one used longest ago goes, with its archive, its
        // games, its mark, and its owner's directories, now empty.
        let trimmed = loader.trim(599, &BTreeSet::new());
        assert_eq!(trimmed.removed, [c]);
        assert_eq!(trimmed.left, 400);
        assert!(trimmed.failed.is_empty());
        assert_eq!(held(&loader), [a.clone(), b.clone()]);
        for top in ["archives", "games", "used"] {
            assert!(!cache.join(top).join("bo").exists(), "{top}");
            assert!(cache.join(top).join("anna/games").is_dir(), "{top}");
        }
        // Down to one: then the next oldest.
        let trimmed = loader.trim(250, &BTreeSet::new());
        assert_eq!(trimmed.removed, [a]);
        assert_eq!(trimmed.left, 200);
        assert_eq!(held(&loader), [b]);
    }

    #[test]
    fn what_is_kept_stays_over_the_limit_and_the_rest_goes() {
        let cache = cache();
        let loader = Loader::new(cache.clone());
        let (a, b, c) = (
            stowed("anna", "games", "a1"),
            stowed("anna", "games", "b2"),
            stowed("anna", "games", "c3"),
        );
        stow(&loader, &a, 100, 50, Some(30));
        stow(&loader, &b, 100, 50, Some(20));
        stow(&loader, &c, 100, 50, Some(10));
        let trimmed = loader.trim(0, &BTreeSet::from([a.clone()]));
        assert_eq!(trimmed.removed, [b, c]);
        assert_eq!(trimmed.left, 150);
        assert_eq!(held(&loader), [a]);
    }

    #[test]
    fn a_commit_without_a_mark_goes_first_and_a_lone_mark_goes() {
        let cache = cache();
        let loader = Loader::new(cache.clone());
        let (old, unmarked, gone) = (
            stowed("anna", "games", "a1"),
            stowed("anna", "games", "b2"),
            stowed("anna", "games", "c3"),
        );
        stow(&loader, &old, 100, 0, Some(1_000_000));
        // Only games, as from a cache older than the marks.
        stow(&loader, &unmarked, 0, 100, None);
        // Only a mark: nothing held.
        loader.mark(&gone);
        let trimmed = loader.trim(150, &BTreeSet::new());
        assert_eq!(trimmed.removed, [unmarked]);
        assert_eq!(trimmed.left, 100);
        assert!(!loader.mark_path(&gone).exists());
        assert_eq!(held(&loader), [old]);
    }

    #[test]
    fn leftovers_of_unfinished_loads_go_once_stale() {
        let cache = cache();
        let loader = Loader::new(cache.clone());
        let a = stowed("anna", "games", "a1");
        stow(&loader, &a, 100, 100, Some(10));
        let games = loader.games_of(&a);
        let archives = loader.archive_of(&a).with_file_name("");
        let stale_part = archives.join("a1.tar.part-1-0");
        let fresh_part = archives.join("a1.tar.part-1-1");
        let stale_taking = games.join("race.taking-1-0");
        let fresh_taking = games.join("race.taking-1-1");
        file(&stale_part, 10);
        file(&fresh_part, 10);
        file(&stale_taking.join("main.luau"), 10);
        file(&fresh_taking.join("main.luau"), 10);
        let old = ago(STALE.as_secs() + 60);
        touch(&stale_part, old);
        touch(&stale_taking, old);
        let trimmed = loader.trim(u64::MAX, &BTreeSet::new());
        assert!(trimmed.removed.is_empty() && trimmed.failed.is_empty());
        assert!(!stale_part.exists() && !stale_taking.exists());
        assert!(fresh_part.exists() && fresh_taking.exists());
        // The fresh game half taken counts with its commit.
        assert_eq!(trimmed.left, 210);
    }

    #[cfg(unix)]
    #[test]
    fn what_cannot_be_removed_is_told_and_the_next_goes() {
        use std::os::unix::fs::PermissionsExt;
        let cache = cache();
        let loader = Loader::new(cache.clone());
        let (locked, next) = (stowed("anna", "games", "a1"), stowed("bo", "race", "b2"));
        stow(&loader, &locked, 0, 100, Some(20));
        stow(&loader, &next, 0, 100, Some(10));
        let repo = cache.join("games/anna/games");
        fs::set_permissions(&repo, fs::Permissions::from_mode(0o555)).unwrap();
        let trimmed = loader.trim(0, &BTreeSet::new());
        fs::set_permissions(&repo, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(trimmed.removed, [next]);
        assert_eq!(trimmed.failed.len(), 1, "{:?}", trimmed.failed);
        assert_eq!(trimmed.failed[0].0, loader.games_of(&locked));
        assert_eq!(trimmed.left, 100);
    }

    #[test]
    fn a_games_directory_tells_its_commit() {
        let cache = cache();
        let loader = Loader::new(cache.clone());
        let a = stowed("anna", "games", "a1");
        assert_eq!(
            loader.stowed_at(&loader.games_of(&a).join("games~race")),
            Some(a.clone())
        );
        assert_eq!(loader.stowed_at(&loader.games_of(&a)), Some(a));
        assert_eq!(loader.stowed_at(&cache.join("games/anna/games")), None);
        assert_eq!(loader.stowed_at(Path::new("games/tracer")), None);
        assert_eq!(
            loader.stowed_at(&cache.join("archives/anna/games/a1")),
            None
        );
    }

    #[test]
    fn an_empty_or_missing_cache_trims_to_nothing() {
        let loader = Loader::new(cache());
        let trimmed = loader.trim(0, &BTreeSet::new());
        assert!(trimmed.removed.is_empty() && trimmed.failed.is_empty());
        assert_eq!(trimmed.left, 0);
    }
}
