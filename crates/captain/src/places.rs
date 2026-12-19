//! Where the captain keeps its key and its games' cache when no option
//! says, by the custom of each system (plan 0023 part 7): on Linux and
//! other Unix the XDG directories, on macOS `~/Library`, on Windows
//! `%LOCALAPPDATA%`.

use std::path::{Path, PathBuf};

/// The kind of system the places follow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    /// Linux and other Unix: `$XDG_STATE_HOME` or `~/.local/state`,
    /// `$XDG_CACHE_HOME` or `~/.cache`.
    Unix,
    /// `~/Library/Application Support` and `~/Library/Caches`.
    Mac,
    /// `%LOCALAPPDATA%` for both.
    Windows,
}

impl Os {
    /// The system this captain runs on.
    pub const HERE: Os = if cfg!(target_os = "macos") {
        Os::Mac
    } else if cfg!(windows) {
        Os::Windows
    } else {
        Os::Unix
    };
}

/// The directory for what the captain keeps, its key: `pixelgischt` in
/// the system's place for state. `var` reads an environment variable;
/// one that is empty counts as not set. None when the variables it needs
/// are not set.
pub fn state(os: Os, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let var = |name: &str| var(name).filter(|v| !v.is_empty());
    let base = match os {
        Os::Unix => var("XDG_STATE_HOME")
            .map(PathBuf::from)
            .or_else(|| var("HOME").map(|h| Path::new(&h).join(".local").join("state")))?,
        Os::Mac => Path::new(&var("HOME")?)
            .join("Library")
            .join("Application Support"),
        Os::Windows => PathBuf::from(var("LOCALAPPDATA")?),
    };
    Some(base.join("pixelgischt"))
}

/// The directory for what may go, the games' cache: `pixelgischt` in the
/// system's place for caches. As [`state`].
pub fn cache(os: Os, var: &dyn Fn(&str) -> Option<String>) -> Option<PathBuf> {
    let var = |name: &str| var(name).filter(|v| !v.is_empty());
    let base = match os {
        Os::Unix => var("XDG_CACHE_HOME")
            .map(PathBuf::from)
            .or_else(|| var("HOME").map(|h| Path::new(&h).join(".cache")))?,
        Os::Mac => Path::new(&var("HOME")?).join("Library").join("Caches"),
        Os::Windows => PathBuf::from(var("LOCALAPPDATA")?),
    };
    Some(base.join("pixelgischt"))
}

/// The environment of this process, for [`state`] and [`cache`].
pub fn env(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vars(set: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let set: Vec<(String, String)> = set
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        move |name| set.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
    }

    fn path(parts: &[&str]) -> PathBuf {
        parts.iter().collect()
    }

    #[test]
    fn unix_follows_xdg_then_home() {
        let all = vars(&[
            ("XDG_STATE_HOME", "/s"),
            ("XDG_CACHE_HOME", "/c"),
            ("HOME", "/home/anna"),
        ]);
        assert_eq!(state(Os::Unix, &all), Some(path(&["/s", "pixelgischt"])));
        assert_eq!(cache(Os::Unix, &all), Some(path(&["/c", "pixelgischt"])));
        let home = vars(&[("XDG_STATE_HOME", ""), ("HOME", "/home/anna")]);
        assert_eq!(
            state(Os::Unix, &home),
            Some(path(&["/home/anna", ".local", "state", "pixelgischt"]))
        );
        assert_eq!(
            cache(Os::Unix, &home),
            Some(path(&["/home/anna", ".cache", "pixelgischt"]))
        );
        let none = vars(&[("HOME", ""), ("LOCALAPPDATA", "C:\\x")]);
        assert_eq!(state(Os::Unix, &none), None);
        assert_eq!(cache(Os::Unix, &none), None);
    }

    #[test]
    fn macos_keeps_to_the_library() {
        // XDG is not the custom there.
        let all = vars(&[("XDG_CACHE_HOME", "/c"), ("HOME", "/Users/anna")]);
        assert_eq!(
            state(Os::Mac, &all),
            Some(path(&[
                "/Users/anna",
                "Library",
                "Application Support",
                "pixelgischt"
            ]))
        );
        assert_eq!(
            cache(Os::Mac, &all),
            Some(path(&["/Users/anna", "Library", "Caches", "pixelgischt"]))
        );
        assert_eq!(state(Os::Mac, &vars(&[])), None);
    }

    #[test]
    fn windows_keeps_to_local_app_data() {
        let all = vars(&[
            ("LOCALAPPDATA", "C:\\Users\\anna\\AppData\\Local"),
            ("HOME", "/h"),
        ]);
        let local = PathBuf::from("C:\\Users\\anna\\AppData\\Local").join("pixelgischt");
        assert_eq!(state(Os::Windows, &all), Some(local.clone()));
        assert_eq!(cache(Os::Windows, &all), Some(local));
        assert_eq!(cache(Os::Windows, &vars(&[("HOME", "/h")])), None);
    }
}
