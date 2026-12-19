//! The GitHub loader (ADR 14): a game from a public repository, by a
//! reference `owner/repo[/path][@ref]`.
//!
//! The repository's archive for the reference comes in one request, from
//! `github.com/{owner}/{repo}/archive/{ref}.tar.gz`, not through GitHub's
//! REST API. GitHub writes the commit into the archive's pax header; the
//! archive is kept by that commit, and so is each game taken from it. A
//! game asked for by a commit already kept is not loaded again; a branch or
//! tag is, as it may have moved.
//!
//! Of a game's directory only its manifest, its Luau scripts and the
//! images the manifest names are taken, regular files only, within limits.
//! Nothing else of the repository is written, built or run.
//!
//! The cache:
//!
//! ```text
//! CACHE/archives/OWNER/REPO/COMMIT.tar.gz
//! CACHE/games/OWNER/REPO/COMMIT/KEY/...   KEY the path, `/` as `~`; `~` the root
//! CACHE/used/OWNER/REPO/COMMIT             the mark of its last use
//! ```
//!
//! The cache is kept within a size by [`Loader::trim`] (ADR 44).

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::manifest::{FILE, MAX_IMAGE_FILE, MAX_TEXT, Manifest, ManifestError};

mod trim;

pub use trim::{STALE, Stowed, Trimmed};

/// Where archives come from.
pub const GITHUB: &str = "https://github.com";

/// Most bytes of an archive, as it is downloaded.
pub const MAX_ARCHIVE: u64 = 32 << 20;

/// Most bytes an archive may unpack to: what is read of it, files of
/// other games included.
pub const MAX_UNPACKED: u64 = 256 << 20;

/// Most files taken for a game.
pub const MAX_FILES: usize = 512;

/// Most bytes of the files taken for a game, together.
pub const MAX_GAME: u64 = 32 << 20;

/// How long a download may take.
pub const TIMEOUT: Duration = Duration::from_secs(60);

/// Longest part of a reference, in bytes.
const MAX_PART: usize = 100;

/// A game in a GitHub repository: `owner/repo[/path][@ref]`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Reference {
    pub owner: String,
    pub repo: String,
    /// The game's directory in the repository; empty for its root.
    pub path: String,
    /// The branch, tag or commit; none for the default branch.
    pub at: Option<String>,
}

impl Reference {
    /// Reads `owner/repo[/path][@ref]`.
    pub fn parse(text: &str) -> Result<Reference, String> {
        let (place, at) = match text.split_once('@') {
            Some((place, at)) => (place, Some(at)),
            None => (text, None),
        };
        let mut parts = place.split('/');
        let owner = parts.next().unwrap_or_default();
        let repo = parts.next().unwrap_or_default();
        let path: Vec<&str> = parts.collect();
        let wrong = |what: &str| format!("{text:?}: {what}; expected owner/repo[/path][@ref]");
        if owner.is_empty()
            || owner.len() > MAX_PART
            || !owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(wrong("not a GitHub owner"));
        }
        if !plain_name(repo) {
            return Err(wrong("not a repository name"));
        }
        if path.iter().any(|p| !plain_name(p)) || path.join("/").len() > MAX_PART {
            return Err(wrong("not a path within the repository"));
        }
        if let Some(at) = at
            && !plain_ref(at)
        {
            return Err(wrong("not a branch, tag or commit"));
        }
        Ok(Reference {
            owner: owner.to_string(),
            repo: repo.to_string(),
            path: path.join("/"),
            at: at.map(str::to_string),
        })
    }

    /// The same game at `commit`.
    pub fn at_commit(&self, commit: &str) -> Reference {
        Reference {
            at: Some(commit.to_string()),
            ..self.clone()
        }
    }

    /// Whether it names a commit, not a branch or tag.
    pub fn is_commit(&self) -> bool {
        self.at.as_deref().is_some_and(is_commit)
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.owner, self.repo)?;
        if !self.path.is_empty() {
            write!(f, "/{}", self.path)?;
        }
        if let Some(at) = &self.at {
            write!(f, "@{at}")?;
        }
        Ok(())
    }
}

/// A name of a repository or of a directory in it: letters, digits, `.`,
/// `_` and `-`, not `.` or `..`.
fn plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_PART
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
}

/// A branch, tag or commit as a URL takes it plainly: letters, digits, `.`,
/// `_`, `-` and `/` between parts, no part `.` or `..` or starting with
/// `-`.
fn plain_ref(at: &str) -> bool {
    !at.is_empty()
        && at.len() <= MAX_PART
        && at.split('/').all(|part| {
            !part.is_empty()
                && part != "."
                && part != ".."
                && !part.starts_with('-')
                && part
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        })
}

/// Whether `at` is a full commit id: 40 hex digits, lower case.
fn is_commit(at: &str) -> bool {
    at.len() == 40 && at.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f'))
}

/// A game loaded: its reference, the commit it was taken at, the directory
/// it was taken to and its manifest.
#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub reference: Reference,
    pub commit: String,
    pub dir: PathBuf,
    pub manifest: Manifest,
}

impl Game {
    /// Where it comes from, for people: `owner/repo[/path]@` and the first
    /// seven characters of its commit.
    pub fn source(&self) -> String {
        let place = Reference {
            at: None,
            ..self.reference.clone()
        };
        format!("{place}@{}", &self.commit[..self.commit.len().min(7)])
    }
}

#[derive(Debug, thiserror::Error)]
pub enum LoaderError {
    #[error("downloading {0}: {1}")]
    Download(String, String),
    #[error("GitHub has no such repository, branch, tag or commit: {0}")]
    NotFound(String),
    #[error("GitHub answers {1} for {0}")]
    Status(String, u16),
    #[error("the archive of {0} has more than {MAX_ARCHIVE} bytes")]
    TooBig(String),
    #[error("the archive of {0} unpacks to more than {MAX_UNPACKED} bytes")]
    TooBigUnpacked(String),
    #[error("reading the archive of {0}: {1}")]
    Archive(String, io::Error),
    #[error("the archive of {0} names no commit")]
    NoCommit(String),
    #[error("{0} has no game: no {FILE}")]
    NoGame(String),
    #[error("{0}: {1}")]
    Manifest(String, ManifestError),
    #[error("{0}: {1}, a file the game needs, is missing or not a plain file")]
    Missing(String, String),
    #[error("{0}: more than {MAX_FILES} files")]
    TooManyFiles(String),
    #[error("{0}: {1} has more than the {2} bytes allowed")]
    FileTooBig(String, String, u64),
    #[error("{0}: more than {MAX_GAME} bytes")]
    GameTooBig(String),
    #[error("writing {0}: {1}")]
    Write(PathBuf, io::Error),
}

/// Loads games from GitHub into a cache.
#[derive(Clone, Debug)]
pub struct Loader {
    cache: PathBuf,
    site: String,
    agent: ureq::Agent,
}

impl Loader {
    /// A loader for GitHub that keeps what it loads in `cache`.
    pub fn new(cache: PathBuf) -> Loader {
        Loader::with_site(cache, GITHUB)
    }

    /// The same for archives from `site` instead of GitHub, as tests have
    /// it.
    pub fn with_site(cache: PathBuf, site: &str) -> Loader {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(TIMEOUT))
            .http_status_as_error(false)
            .build()
            .into();
        Loader {
            cache,
            site: site.trim_end_matches('/').to_string(),
            agent,
        }
    }

    /// Loads the game `reference` names: from the cache when it names a
    /// commit kept there, else from the repository's archive. Marks its
    /// commit as used.
    pub fn load(&self, reference: &Reference) -> Result<Game, LoaderError> {
        let game = self.fetch(reference)?;
        self.mark(&game.stowed());
        Ok(game)
    }

    fn fetch(&self, reference: &Reference) -> Result<Game, LoaderError> {
        if let Some(commit) = reference.at.as_deref().filter(|at| is_commit(at)) {
            let dir = self.game_dir(reference, commit);
            if dir.is_dir() {
                return self.found(reference, commit, dir);
            }
            let archive = self.archive_path(reference, commit);
            if let Ok(bytes) = fs::read(&archive) {
                return self.take(reference, commit, &bytes);
            }
        }
        let bytes = self.download(reference)?;
        let commit = commit_of(&bytes).map_err(|e| self.unpacking(reference, e))?;
        let commit = commit.ok_or_else(|| LoaderError::NoCommit(reference.to_string()))?;
        let archive = self.archive_path(reference, &commit);
        if !archive.exists() {
            write_atomically(&archive, &bytes)?;
        }
        let dir = self.game_dir(reference, &commit);
        if dir.is_dir() {
            return self.found(reference, &commit, dir);
        }
        self.take(reference, &commit, &bytes)
    }

    /// The repository's archive for `reference`, within [`MAX_ARCHIVE`].
    fn download(&self, reference: &Reference) -> Result<Vec<u8>, LoaderError> {
        let at = reference.at.as_deref().unwrap_or("HEAD");
        let url = format!(
            "{}/{}/{}/archive/{at}.tar.gz",
            self.site, reference.owner, reference.repo
        );
        let failed = |e: ureq::Error| LoaderError::Download(reference.to_string(), e.to_string());
        let mut response = self.agent.get(&url).call().map_err(failed)?;
        match response.status().as_u16() {
            200 => {}
            404 => return Err(LoaderError::NotFound(reference.to_string())),
            status => return Err(LoaderError::Status(reference.to_string(), status)),
        }
        response
            .body_mut()
            .with_config()
            .limit(MAX_ARCHIVE)
            .read_to_vec()
            .map_err(|e| match e {
                ureq::Error::BodyExceedsLimit(_) => LoaderError::TooBig(reference.to_string()),
                e => failed(e),
            })
    }

    /// The game `reference` names, taken from `bytes`, the archive at
    /// `commit`, into the cache.
    fn take(&self, reference: &Reference, commit: &str, bytes: &[u8]) -> Result<Game, LoaderError> {
        let name = reference.to_string();
        let prefix = Path::new(&reference.path);
        // First the manifest, which says what else to take.
        let manifest_text = files(bytes, prefix, |path| path == Path::new(FILE), MAX_TEXT)
            .map_err(|e| self.failed(reference, e))?
            .into_iter()
            .next()
            .ok_or(LoaderError::NoGame(name.clone()))?
            .1;
        let staging = self.staging(reference, commit);
        let _ = fs::remove_dir_all(&staging);
        let written = (|| {
            write(&staging.join(FILE), &manifest_text)?;
            let manifest =
                Manifest::read(&staging).map_err(|e| LoaderError::Manifest(name.clone(), e))?;
            let images: BTreeSet<PathBuf> = manifest
                .images
                .values()
                .map(|i| &i.file)
                .chain(&manifest.icon)
                .map(|f| normal(f))
                .collect();
            let changelog = manifest.changelog.as_deref().map(normal);
            let wanted = |path: &Path| {
                path.extension().is_some_and(|e| e == "luau")
                    || images.contains(path)
                    || path == normal(&manifest.entry)
                    || changelog.as_deref() == Some(path)
            };
            let taken = files(bytes, prefix, wanted, MAX_IMAGE_FILE.max(MAX_TEXT))
                .map_err(|e| self.failed(reference, e))?;
            for (path, content) in &taken {
                let limit = if images.contains(path) {
                    MAX_IMAGE_FILE
                } else {
                    MAX_TEXT
                };
                if content.len() as u64 > limit {
                    return Err(LoaderError::FileTooBig(
                        name.clone(),
                        path.display().to_string(),
                        limit,
                    ));
                }
                write(&staging.join(path), content)?;
            }
            // Everything the manifest names came.
            for file in std::iter::once(&manifest.entry)
                .chain(manifest.images.values().map(|i| &i.file))
                .chain(&manifest.icon)
                .chain(&manifest.changelog)
            {
                if !taken.iter().any(|(path, _)| *path == normal(file)) {
                    return Err(LoaderError::Missing(name.clone(), file.clone()));
                }
            }
            // The icon and the changelog are checked here, the images when
            // the game loads them.
            manifest
                .icon(&staging)
                .map_err(|e| LoaderError::Manifest(name.clone(), e))?;
            manifest
                .changelog(&staging)
                .map_err(|e| LoaderError::Manifest(name.clone(), e))?;
            Ok(manifest)
        })();
        let manifest = match written {
            Ok(manifest) => manifest,
            Err(e) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(e);
            }
        };
        let dir = self.game_dir(reference, commit);
        if let Some(parent) = dir.parent() {
            fs::create_dir_all(parent).map_err(|e| LoaderError::Write(parent.to_path_buf(), e))?;
        }
        if let Err(e) = fs::rename(&staging, &dir) {
            let _ = fs::remove_dir_all(&staging);
            // Taken meanwhile by another thread or process: theirs is the same.
            if !dir.is_dir() {
                return Err(LoaderError::Write(dir, e));
            }
        }
        Ok(Game {
            reference: reference.clone(),
            commit: commit.to_string(),
            dir,
            manifest,
        })
    }

    /// The game kept at `dir`.
    fn found(
        &self,
        reference: &Reference,
        commit: &str,
        dir: PathBuf,
    ) -> Result<Game, LoaderError> {
        let manifest =
            Manifest::read(&dir).map_err(|e| LoaderError::Manifest(reference.to_string(), e))?;
        Ok(Game {
            reference: reference.clone(),
            commit: commit.to_string(),
            dir,
            manifest,
        })
    }

    fn failed(&self, reference: &Reference, e: Taking) -> LoaderError {
        let name = reference.to_string();
        match e {
            Taking::Io(e) => self.unpacking(reference, e),
            Taking::TooMany => LoaderError::TooManyFiles(name),
            Taking::TooBig(path, limit) => {
                LoaderError::FileTooBig(name, path.display().to_string(), limit)
            }
            Taking::GameTooBig => LoaderError::GameTooBig(name),
        }
    }

    fn unpacking(&self, reference: &Reference, e: io::Error) -> LoaderError {
        if e.kind() == io::ErrorKind::FileTooLarge {
            LoaderError::TooBigUnpacked(reference.to_string())
        } else {
            LoaderError::Archive(reference.to_string(), e)
        }
    }

    fn archive_path(&self, reference: &Reference, commit: &str) -> PathBuf {
        self.cache
            .join("archives")
            .join(&reference.owner)
            .join(&reference.repo)
            .join(format!("{commit}.tar.gz"))
    }

    fn game_dir(&self, reference: &Reference, commit: &str) -> PathBuf {
        self.cache
            .join("games")
            .join(&reference.owner)
            .join(&reference.repo)
            .join(commit)
            .join(key(&reference.path))
    }

    /// A directory of its own to take a game into before it is renamed
    /// into place.
    fn staging(&self, reference: &Reference, commit: &str) -> PathBuf {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        self.game_dir(reference, commit)
            .with_extension(format!("taking-{}-{n}", std::process::id()))
    }
}

/// A game's path as a directory name: `/` as `~`, which a path has not;
/// `~` for the root.
fn key(path: &str) -> String {
    if path.is_empty() {
        "~".into()
    } else {
        path.replace('/', "~")
    }
}

/// `file` as the manifest names it, without `./`.
fn normal(file: &str) -> PathBuf {
    Path::new(file)
        .components()
        .filter(|c| !matches!(c, Component::CurDir))
        .collect()
}

/// Why taking files failed.
enum Taking {
    Io(io::Error),
    TooMany,
    TooBig(PathBuf, u64),
    GameTooBig,
}

impl From<io::Error> for Taking {
    fn from(e: io::Error) -> Taking {
        Taking::Io(e)
    }
}

/// Reads the archive `bytes` as gzip and tar, stopping past
/// [`MAX_UNPACKED`] bytes.
fn archive(bytes: &[u8]) -> tar::Archive<Bounded<flate2::read::GzDecoder<&[u8]>>> {
    tar::Archive::new(Bounded {
        inner: flate2::read::GzDecoder::new(bytes),
        left: MAX_UNPACKED,
    })
}

/// The commit GitHub wrote into the archive's global pax header, as
/// `comment`.
fn commit_of(bytes: &[u8]) -> io::Result<Option<String>> {
    let mut archive = archive(bytes);
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type() != tar::EntryType::XGlobalHeader {
            continue;
        }
        let mut records = Vec::new();
        entry.by_ref().take(64 * 1024).read_to_end(&mut records)?;
        for record in tar::PaxExtensions::new(&records) {
            let record = record?;
            if record.key() == Ok("comment")
                && let Ok(value) = record.value()
                && is_commit(value.trim())
            {
                return Ok(Some(value.trim().to_string()));
            }
        }
    }
    Ok(None)
}

/// The regular files under `prefix` in the archive `bytes`, its top
/// directory left out, whose path below `prefix` is `wanted`: each path and
/// content, at most `max` bytes a file, [`MAX_FILES`] files and
/// [`MAX_GAME`] bytes together.
fn files(
    bytes: &[u8],
    prefix: &Path,
    wanted: impl Fn(&Path) -> bool,
    max: u64,
) -> Result<Vec<(PathBuf, Vec<u8>)>, Taking> {
    let mut archive = archive(bytes);
    let mut taken = Vec::new();
    let mut total = 0;
    for entry in archive.entries()? {
        let mut entry = entry?;
        if entry.header().entry_type() != tar::EntryType::Regular {
            continue;
        }
        let path = entry.path()?.into_owned();
        // GitHub puts everything in one top directory, `repo-ref/`.
        let mut parts = path.components();
        if !matches!(parts.next(), Some(Component::Normal(_))) {
            continue;
        }
        let Ok(below) = parts.as_path().strip_prefix(prefix) else {
            continue;
        };
        let plain = below
            .components()
            .all(|c| matches!(c, Component::Normal(_)));
        if !plain || below.as_os_str().is_empty() || !wanted(below) {
            continue;
        }
        if taken.len() == MAX_FILES {
            return Err(Taking::TooMany);
        }
        let size = entry.header().size()?;
        if size > max {
            return Err(Taking::TooBig(below.to_path_buf(), max));
        }
        total += size;
        if total > MAX_GAME {
            return Err(Taking::GameTooBig);
        }
        let mut content = Vec::new();
        entry.by_ref().take(max).read_to_end(&mut content)?;
        taken.push((below.to_path_buf(), content));
    }
    Ok(taken)
}

/// A reader that fails with [`io::ErrorKind::FileTooLarge`] past `left`
/// bytes.
struct Bounded<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Bounded<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.left = self
            .left
            .checked_sub(n as u64)
            .ok_or_else(|| io::Error::new(io::ErrorKind::FileTooLarge, "unpacks too big"))?;
        Ok(n)
    }
}

/// Writes `content` to `path`, making its directory.
fn write(path: &Path, content: &[u8]) -> Result<(), LoaderError> {
    let made = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(path, content));
    made.map_err(|e| LoaderError::Write(path.to_path_buf(), e))
}

/// Writes `content` to `path` through a temporary file next to it, so that
/// a file there is whole.
fn write_atomically(path: &Path, content: &[u8]) -> Result<(), LoaderError> {
    static COUNT: AtomicU32 = AtomicU32::new(0);
    let n = COUNT.fetch_add(1, Ordering::Relaxed);
    let temporary = path.with_extension(format!("part-{}-{n}", std::process::id()));
    write(&temporary, content)?;
    fs::rename(&temporary, path).map_err(|e| {
        let _ = fs::remove_file(&temporary);
        LoaderError::Write(path.to_path_buf(), e)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Write;
    use std::sync::{Arc, Mutex};
    use std::thread;

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";
    const OTHER: &str = "fedcba9876543210fedcba9876543210fedcba98";

    /// A PNG of 2 x 1 pixels.
    fn png() -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, 2, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&[255, 0, 0, 255, 0, 255, 0, 255])
            .unwrap();
        drop(writer);
        out
    }

    /// An archive as GitHub makes it: a global pax header naming `commit`
    /// (none without), everything in `top/`.
    fn archive_of(commit: Option<&str>, top: &str, files: &[(&str, &[u8])]) -> Vec<u8> {
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        if let Some(commit) = commit {
            let record = format!("comment={commit}\n");
            // The length counts itself.
            let mut length = record.len() + 3;
            if format!("{length} {record}").len() != length {
                length += 1;
            }
            let data = format!("{length} {record}");
            let mut header = tar::Header::new_ustar();
            header.set_path("pax_global_header").unwrap();
            header.set_entry_type(tar::EntryType::XGlobalHeader);
            header.set_size(data.len() as u64);
            header.set_cksum();
            tar.append(&header, data.as_bytes()).unwrap();
        }
        for (path, content) in files {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o644);
            header.set_entry_type(tar::EntryType::Regular);
            tar.append_data(&mut header, format!("{top}/{path}"), *content)
                .unwrap();
        }
        tar.into_inner().unwrap().finish().unwrap()
    }

    const MANIFEST: &[u8] = b"name = \"Race\"\nentry = \"main.luau\"\nplayers = [1, 4]\n\
        [images.car]\nfile = \"./img/car.png\"\n";

    /// A repository with a game in `games/race`, one at its root, and
    /// things that are not taken.
    fn repository(commit: Option<&str>) -> Vec<u8> {
        let png = png();
        archive_of(
            commit,
            "games-main",
            &[
                ("README.md", b"# games"),
                (
                    "pixelgischt.toml",
                    b"name = \"Root\"\nentry = \"root.luau\"\n",
                ),
                ("root.luau", b"-- root"),
                ("games/race/pixelgischt.toml", MANIFEST),
                ("games/race/main.luau", b"-- race"),
                ("games/race/lib/helper.luau", b"-- helper"),
                ("games/race/img/car.png", &png),
                ("games/race/img/unused.png", &png),
                ("games/race/notes.txt", b"not taken"),
                (
                    "games/other/pixelgischt.toml",
                    b"name = \"Other\"\nentry = \"o.luau\"\n",
                ),
                ("games/other/o.luau", b"-- other"),
            ],
        )
    }

    /// A GitHub of archives by URL path, counting the requests for each.
    struct Site {
        base: String,
        asked: Arc<Mutex<HashMap<String, usize>>>,
    }

    impl Site {
        fn new(archives: Vec<(&str, Vec<u8>)>) -> Site {
            let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
            let base = format!("http://{}", server.server_addr().to_ip().unwrap());
            let archives: HashMap<String, Vec<u8>> = archives
                .into_iter()
                .map(|(path, bytes)| (path.to_string(), bytes))
                .collect();
            let asked = Arc::new(Mutex::new(HashMap::new()));
            {
                let asked = Arc::clone(&asked);
                thread::spawn(move || {
                    for request in server.incoming_requests() {
                        let url = request.url().to_string();
                        *asked.lock().unwrap().entry(url.clone()).or_insert(0) += 1;
                        let response = match archives.get(&url) {
                            Some(bytes) => tiny_http::Response::from_data(bytes.clone()),
                            None => {
                                tiny_http::Response::from_data(Vec::new()).with_status_code(404)
                            }
                        };
                        let _ = request.respond(response);
                    }
                });
            }
            Site { base, asked }
        }

        fn asked(&self, url: &str) -> usize {
            self.asked.lock().unwrap().get(url).copied().unwrap_or(0)
        }
    }

    fn cache() -> PathBuf {
        static COUNT: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "loader-test-{}-{}",
            std::process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    fn reference(text: &str) -> Reference {
        Reference::parse(text).unwrap()
    }

    #[test]
    fn references_are_read_and_written() {
        let r = reference("anna/games/race/fast@main");
        assert_eq!(
            r,
            Reference {
                owner: "anna".into(),
                repo: "games".into(),
                path: "race/fast".into(),
                at: Some("main".into()),
            }
        );
        assert_eq!(r.to_string(), "anna/games/race/fast@main");
        assert!(!r.is_commit());
        assert!(r.at_commit(COMMIT).is_commit());
        let plain = reference("anna/my.games_2");
        assert_eq!((plain.path.as_str(), plain.at.as_deref()), ("", None));
        assert_eq!(plain.to_string(), "anna/my.games_2");
        assert_eq!(
            reference("a/b@feature/x-1").at.as_deref(),
            Some("feature/x-1")
        );
        for wrong in [
            "",
            "anna",
            "anna/",
            "/games",
            "an na/games",
            "anna/games/../x",
            "anna/games/./x",
            "anna/games//x",
            "anna/..",
            "anna/games@",
            "anna/games@a..b/../c",
            "anna/games@-x",
            "anna/games@a b",
            "anna/games@x@y",
            "anna/games?x=1",
            "anna_x/games",
        ] {
            assert!(Reference::parse(wrong).is_err(), "{wrong:?}");
        }
        assert!(Reference::parse(&format!("anna/{}", "g".repeat(101))).is_err());
    }

    #[test]
    fn a_game_is_taken_from_the_archive_and_kept_by_its_commit() {
        let site = Site::new(vec![(
            "/anna/games/archive/main.tar.gz",
            repository(Some(COMMIT)),
        )]);
        let cache = cache();
        let loader = Loader::with_site(cache.clone(), &site.base);
        let game = loader
            .load(&reference("anna/games/games/race@main"))
            .unwrap();
        assert_eq!(game.commit, COMMIT);
        // Its source names the commit loaded, not the branch.
        assert_eq!(
            game.source(),
            format!("anna/games/games/race@{}", &COMMIT[..7])
        );
        assert_eq!(game.manifest.name, "Race");
        assert_eq!(game.manifest.players, [1, 4]);
        assert_eq!(
            game.dir,
            cache.join(format!("games/anna/games/{COMMIT}/games~race"))
        );
        // Its manifest, its scripts, the image it names; nothing else.
        let mut taken: Vec<_> = walk(&game.dir);
        taken.sort();
        assert_eq!(
            taken,
            [
                "img/car.png",
                "lib/helper.luau",
                "main.luau",
                "pixelgischt.toml"
            ]
        );
        assert_eq!(fs::read(game.dir.join("main.luau")).unwrap(), b"-- race");
        assert!(
            cache
                .join(format!("archives/anna/games/{COMMIT}.tar.gz"))
                .is_file()
        );
        // A branch is asked for again, as it may have moved.
        loader
            .load(&reference("anna/games/games/race@main"))
            .unwrap();
        assert_eq!(site.asked("/anna/games/archive/main.tar.gz"), 2);
        // A commit kept is not, nor another game of the same commit: the
        // archive is kept.
        let again = loader
            .load(&reference(&format!("anna/games/games/race@{COMMIT}")))
            .unwrap();
        assert_eq!(
            again,
            Game {
                reference: again.reference.clone(),
                ..game
            }
        );
        let root = loader
            .load(&reference(&format!("anna/games@{COMMIT}")))
            .unwrap();
        assert_eq!(root.manifest.name, "Root");
        let mut taken = walk(&root.dir);
        taken.sort();
        // The root game is the whole repository: every script in it.
        assert_eq!(
            taken,
            [
                "games/other/o.luau",
                "games/race/lib/helper.luau",
                "games/race/main.luau",
                "pixelgischt.toml",
                "root.luau"
            ]
        );
        assert_eq!(
            site.asked(&format!("/anna/games/archive/{COMMIT}.tar.gz")),
            0
        );
    }

    #[test]
    fn each_load_marks_its_commit_as_used() {
        let site = Site::new(vec![(
            "/anna/games/archive/main.tar.gz",
            repository(Some(COMMIT)),
        )]);
        let cache = cache();
        let loader = Loader::with_site(cache.clone(), &site.base);
        let mark = cache.join(format!("used/anna/games/{COMMIT}"));
        let used = || fs::metadata(&mark).unwrap().modified().unwrap();
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(3600);
        let set = |at| fs::File::open(&mark).unwrap().set_modified(at).unwrap();
        // From GitHub.
        let game = loader
            .load(&reference("anna/games/games/race@main"))
            .unwrap();
        assert_eq!(game.stowed().commit, COMMIT);
        assert!(used() > long_ago);
        // From the cache: the game kept, and another game of the commit,
        // taken from the archive kept.
        for again in ["games/race", ""] {
            set(long_ago);
            loader
                .load(&reference(
                    &format!("anna/games/{again}@{COMMIT}").replace("/@", "@"),
                ))
                .unwrap();
            assert!(used() > long_ago, "{again}");
        }
        // A load that fails marks nothing.
        let other = cache.join("used/anna/other");
        assert!(loader.load(&reference("anna/other@main")).is_err());
        assert!(!other.exists());
        // What is used is kept, and trimming takes what was used longest ago.
        let trimmed = loader.trim(0, &BTreeSet::from([game.stowed()]));
        assert!(trimmed.removed.is_empty(), "{trimmed:?}");
        let trimmed = loader.trim(0, &BTreeSet::new());
        assert_eq!(trimmed.removed, [game.stowed()]);
        assert!(!game.dir.exists() && !mark.exists());
    }

    /// The files under `dir`, relative, `/` between their parts.
    fn walk(dir: &Path) -> Vec<String> {
        let mut found = Vec::new();
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            if path.is_dir() {
                found.extend(walk(&path).into_iter().map(|f| format!("{name}/{f}")));
            } else {
                found.push(name);
            }
        }
        found
    }

    #[test]
    fn the_default_branch_is_head() {
        let site = Site::new(vec![(
            "/anna/games/archive/HEAD.tar.gz",
            repository(Some(OTHER)),
        )]);
        let game = Loader::with_site(cache(), &site.base)
            .load(&reference("anna/games/games/other"))
            .unwrap();
        assert_eq!(
            (game.commit.as_str(), game.manifest.name.as_str()),
            (OTHER, "Other")
        );
    }

    /// A square PNG of `side` pixels.
    fn square(side: u32) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, side, side);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        writer
            .write_image_data(&vec![255; (side * side * 4) as usize])
            .unwrap();
        drop(writer);
        out
    }

    #[test]
    fn the_changelog_is_taken_and_checked() {
        let manifest =
            b"name = \"Log\"\nentry = \"main.luau\"\nversion = \"1.1\"\nchangelog = \"CHANGELOG.md\"\n";
        let game = |name: &str, log: Option<&[u8]>| {
            let mut files: Vec<(&str, &[u8])> = vec![
                ("pixelgischt.toml", manifest),
                ("main.luau", b""),
                ("README.md", b"x"),
            ];
            if let Some(log) = log {
                files.push(("CHANGELOG.md", log));
            }
            (
                format!("/anna/{name}/archive/main.tar.gz"),
                archive_of(Some(COMMIT), name, &files),
            )
        };
        let sites = [
            game("log", Some(b"# 1.1\n- Faster.\n")),
            game("bell", Some(b"\x07")),
            game("none", None),
        ];
        let site = Site::new(sites.iter().map(|(p, a)| (p.as_str(), a.clone())).collect());
        let loader = Loader::with_site(cache(), &site.base);
        let loaded = loader.load(&reference("anna/log@main")).unwrap();
        let mut taken = walk(&loaded.dir);
        taken.sort();
        assert_eq!(taken, ["CHANGELOG.md", "main.luau", "pixelgischt.toml"]);
        let about = loaded.manifest.about(&loaded.dir).unwrap();
        assert_eq!(about.version.as_deref(), Some("1.1"));
        assert_eq!(about.changelog.as_deref(), Some("# 1.1\n- Faster."));
        assert!(matches!(
            loader.load(&reference("anna/bell@main")),
            Err(LoaderError::Manifest(_, ManifestError::Changelog { .. }))
        ));
        assert!(matches!(
            loader.load(&reference("anna/none@main")),
            Err(LoaderError::Missing(_, f)) if f == "CHANGELOG.md"
        ));
    }

    #[test]
    fn the_icon_is_taken_and_checked() {
        let manifest = b"name = \"Icon\"\nentry = \"main.luau\"\nicon = \"art/icon.png\"\n";
        let icon = square(16);
        let flat = png();
        let site = Site::new(vec![
            (
                "/anna/icon/archive/main.tar.gz",
                archive_of(
                    Some(COMMIT),
                    "i",
                    &[
                        ("pixelgischt.toml", manifest),
                        ("main.luau", b""),
                        ("art/icon.png", &icon),
                        ("art/other.png", &icon),
                    ],
                ),
            ),
            (
                "/anna/flat/archive/main.tar.gz",
                archive_of(
                    Some(COMMIT),
                    "f",
                    &[
                        ("pixelgischt.toml", manifest),
                        ("main.luau", b""),
                        ("art/icon.png", &flat),
                    ],
                ),
            ),
            (
                "/anna/none/archive/main.tar.gz",
                archive_of(
                    Some(COMMIT),
                    "n",
                    &[("pixelgischt.toml", manifest), ("main.luau", b"")],
                ),
            ),
        ]);
        let loader = Loader::with_site(cache(), &site.base);
        let game = loader.load(&reference("anna/icon@main")).unwrap();
        let mut taken = walk(&game.dir);
        taken.sort();
        assert_eq!(taken, ["art/icon.png", "main.luau", "pixelgischt.toml"]);
        assert_eq!(game.manifest.icon(&game.dir).unwrap(), Some(icon));
        assert!(matches!(
            loader.load(&reference("anna/flat@main")),
            Err(LoaderError::Manifest(_, ManifestError::Icon { .. }))
        ));
        assert!(matches!(
            loader.load(&reference("anna/none@main")),
            Err(LoaderError::Missing(_, f)) if f == "art/icon.png"
        ));
    }

    #[test]
    fn what_cannot_be_loaded_says_why() {
        let png = png();
        let big = vec![b'-'; MAX_TEXT as usize + 1];
        let site = Site::new(vec![
            ("/anna/games/archive/main.tar.gz", repository(Some(COMMIT))),
            ("/anna/games/archive/nocommit.tar.gz", repository(None)),
            ("/anna/broken/archive/main.tar.gz", b"not gzip".to_vec()),
            (
                "/anna/missing/archive/main.tar.gz",
                archive_of(
                    Some(COMMIT),
                    "m",
                    &[("pixelgischt.toml", MANIFEST), ("main.luau", b"")],
                ),
            ),
            (
                "/anna/bad/archive/main.tar.gz",
                archive_of(
                    Some(COMMIT),
                    "b",
                    &[("pixelgischt.toml", b"name = \"\"\nentry = \"m\"\n")],
                ),
            ),
            (
                "/anna/big/archive/main.tar.gz",
                archive_of(
                    Some(COMMIT),
                    "b",
                    &[
                        (
                            "pixelgischt.toml",
                            b"name = \"Big\"\nentry = \"main.luau\"\n",
                        ),
                        ("main.luau", &big),
                    ],
                ),
            ),
            (
                "/anna/escape/archive/main.tar.gz",
                archive_of(
                    Some(COMMIT),
                    "e",
                    &[
                        ("pixelgischt.toml", b"name = \"E\"\nentry = \"../x.luau\"\n"),
                        ("x.luau", &png),
                    ],
                ),
            ),
        ]);
        let loader = Loader::with_site(cache(), &site.base);
        let load = |r: &str| loader.load(&reference(r)).unwrap_err();
        assert!(matches!(
            load("anna/nothing@main"),
            LoaderError::NotFound(_)
        ));
        assert!(matches!(
            load("anna/games/no/game@main"),
            LoaderError::NoGame(_)
        ));
        assert!(matches!(
            load("anna/games@nocommit"),
            LoaderError::NoCommit(_)
        ));
        assert!(matches!(load("anna/broken@main"), LoaderError::Archive(..)));
        assert!(
            matches!(load("anna/missing@main"), LoaderError::Missing(_, f) if f == "./img/car.png")
        );
        assert!(matches!(
            load("anna/bad@main"),
            LoaderError::Manifest(_, ManifestError::NoName)
        ));
        assert!(matches!(load("anna/big@main"), LoaderError::FileTooBig(..)));
        assert!(matches!(
            load("anna/escape@main"),
            LoaderError::Manifest(_, ManifestError::Path(_))
        ));
        // Nothing half taken is left: a game that failed is not kept.
        let games = loader.cache.join("games");
        let kept = if games.exists() {
            walk(&games)
        } else {
            Vec::new()
        };
        assert!(kept.is_empty(), "{kept:?}");
        // Nobody answers.
        let gone = Loader::with_site(cache(), "http://127.0.0.1:1");
        assert!(matches!(
            gone.load(&reference("anna/games@main")),
            Err(LoaderError::Download(..))
        ));
    }

    #[test]
    fn a_huge_archive_is_cut_off() {
        // More than the download limit, made of noise that gzip cannot
        // shrink.
        let mut noise = Vec::with_capacity(MAX_ARCHIVE as usize + 1024);
        let mut x: u64 = 1;
        while noise.len() <= MAX_ARCHIVE as usize {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            noise.extend_from_slice(&x.to_le_bytes());
        }
        let site = Site::new(vec![("/anna/huge/archive/main.tar.gz", noise)]);
        let loader = Loader::with_site(cache(), &site.base);
        assert!(matches!(
            loader.load(&reference("anna/huge@main")),
            Err(LoaderError::TooBig(_))
        ));
    }

    #[test]
    fn an_archive_that_unpacks_too_big_is_stopped() {
        // Zeros pack small: a file of more than the unpacked limit.
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
        {
            let mut tar = tar::Builder::new(&mut gz);
            let mut header = tar::Header::new_gnu();
            header.set_size(MAX_UNPACKED + 1);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, "z/zeros", io::repeat(0).take(MAX_UNPACKED + 1))
                .unwrap();
            tar.finish().unwrap();
        }
        gz.flush().unwrap();
        let bomb = gz.finish().unwrap();
        assert!((bomb.len() as u64) < MAX_ARCHIVE);
        let site = Site::new(vec![("/anna/bomb/archive/main.tar.gz", bomb)]);
        let loader = Loader::with_site(cache(), &site.base);
        assert!(matches!(
            loader.load(&reference("anna/bomb@main")),
            Err(LoaderError::TooBigUnpacked(_))
        ));
    }

    /// Against GitHub itself: `cargo test -p pixelgischt -- --ignored`.
    /// GitHub's own example repository has no game, but its archive names
    /// its commit, and is kept by it.
    #[test]
    #[ignore = "needs GitHub"]
    fn reads_the_commit_of_an_archive_from_github() {
        let cache = cache();
        let loader = Loader::new(cache.clone());
        let failed = loader.load(&reference("octocat/Hello-World@master"));
        assert!(matches!(failed, Err(LoaderError::NoGame(_))), "{failed:?}");
        let kept = walk(&cache.join("archives/octocat/Hello-World"));
        assert_eq!(kept.len(), 1, "{kept:?}");
        assert!(is_commit(kept[0].trim_end_matches(".tar.gz")), "{kept:?}");
    }

    /// Against GitHub itself: `cargo test -p pixelgischt -- --ignored`.
    #[test]
    #[ignore = "needs GitHub"]
    fn loads_a_game_from_github() {
        let loader = Loader::new(cache());
        let game = loader
            .load(&reference("deepestcyber/pixelgischt/games/tracer@main"))
            .unwrap();
        assert!(is_commit(&game.commit));
        assert!(game.dir.join(&game.manifest.entry).is_file());
        let again = loader
            .load(&game.reference.at_commit(&game.commit))
            .unwrap();
        assert_eq!(again.dir, game.dir);
    }
}
