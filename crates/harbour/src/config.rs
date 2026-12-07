//! Configuration: options on the command line, displays and their tokens in
//! a TOML file, so tokens stay out of process lists:
//!
//! ```toml
//! # Behind a reverse proxy that appends the client to X-Forwarded-For.
//! forwarded = true
//!
//! [displays.wall]
//! token_file = "/run/credentials/harbour.service/wall"
//!
//! [displays.test]
//! token = "at least sixteen characters"
//! ```

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use clap::Parser;
use serde::Deserialize;

/// Serves the web app for phones and brings them together with the
/// displays' gangways.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// Where to listen for HTTP, as HOST:PORT; HTTPS is done by a reverse
    /// proxy in front.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:8787")]
    pub listen: String,

    /// The file with the displays and their tokens.
    #[arg(long, value_name = "FILE")]
    pub config: PathBuf,
}

/// The shortest token taken.
pub const MIN_TOKEN: usize = 16;

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading {0}: {1}")]
    Read(PathBuf, std::io::Error),
    #[error("{0}: {1}")]
    Parse(PathBuf, toml::de::Error),
    #[error("display {0:?}: {1}")]
    Display(String, String),
    #[error("no displays")]
    NoDisplays,
}

/// What the file says, checked.
#[derive(Debug, PartialEq)]
pub struct Displays {
    /// Tokens by display.
    pub tokens: BTreeMap<String, String>,
    pub forwarded: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    forwarded: bool,
    #[serde(default)]
    displays: BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    token: Option<String>,
    token_file: Option<PathBuf>,
}

/// Reads and checks the file at `path`; token files are read as well.
pub fn load(path: &Path) -> Result<Displays, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|e| ConfigError::Read(path.into(), e))?;
    parse(&text, path)
}

/// Checks a file's text; `path` names it in errors.
pub fn parse(text: &str, path: &Path) -> Result<Displays, ConfigError> {
    let file: File = toml::from_str(text).map_err(|e| ConfigError::Parse(path.into(), e))?;
    if file.displays.is_empty() {
        return Err(ConfigError::NoDisplays);
    }
    let mut tokens = BTreeMap::new();
    for (name, entry) in file.displays {
        let fail = |why: String| ConfigError::Display(name.clone(), why);
        display_name(&name).map_err(fail)?;
        let token = match (entry.token, entry.token_file) {
            (Some(token), None) => token,
            (None, Some(file)) => std::fs::read_to_string(&file)
                .map_err(|e| fail(format!("reading {}: {e}", file.display())))?
                .trim()
                .to_string(),
            _ => return Err(fail("give either token or token_file".into())),
        };
        check_token(&token).map_err(fail)?;
        tokens.insert(name, token);
    }
    Ok(Displays {
        tokens,
        forwarded: file.forwarded,
    })
}

/// Checks a display's name: it goes into URLs.
pub fn display_name(name: &str) -> Result<(), String> {
    let fits = !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if fits {
        Ok(())
    } else {
        Err("names are lower-case letters, digits and -, 1 to 32 of them".into())
    }
}

/// Checks a gangway's token.
pub fn check_token(token: &str) -> Result<(), String> {
    if token.len() < MIN_TOKEN {
        Err(format!("the token is shorter than {MIN_TOKEN}"))
    } else if !token.bytes().all(|b| b.is_ascii_graphic()) {
        Err("the token has spaces or other characters".into())
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    const TOKEN: &str = "0123456789abcdef";

    fn args(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("harbour").chain(args.iter().copied()))
    }

    fn file(text: &str) -> Result<Displays, ConfigError> {
        parse(text, Path::new("harbour.toml"))
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn options() {
        assert_eq!(
            args(&["--config", "h.toml"]).unwrap(),
            Config {
                listen: "127.0.0.1:8787".into(),
                config: "h.toml".into(),
            }
        );
        assert_eq!(
            args(&["--config", "h.toml", "--listen", "[::]:80"])
                .unwrap()
                .listen,
            "[::]:80"
        );
        assert!(args(&[]).is_err());
    }

    #[test]
    fn displays_with_tokens() {
        let dir = std::env::temp_dir().join(format!("harbour-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let token_file = dir.join("wall");
        std::fs::write(&token_file, "fedcba9876543210\n").unwrap();
        let text = format!(
            "forwarded = true\n[displays.wall]\ntoken_file = {:?}\n[displays.test]\ntoken = \"{TOKEN}\"\n",
            token_file.display().to_string()
        );
        let displays = file(&text).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(displays.forwarded);
        assert_eq!(displays.tokens["wall"], "fedcba9876543210");
        assert_eq!(displays.tokens["test"], TOKEN);
        assert!(
            !file(&format!("[displays.a]\ntoken = \"{TOKEN}\""))
                .unwrap()
                .forwarded
        );
    }

    #[test]
    fn bad_files() {
        assert!(matches!(file(""), Err(ConfigError::NoDisplays)));
        assert!(matches!(file("nonsense"), Err(ConfigError::Parse(..))));
        assert!(matches!(
            file(&format!("other = 1\n[displays.a]\ntoken = \"{TOKEN}\"")),
            Err(ConfigError::Parse(..))
        ));
        let display = |text: &str| matches!(file(text), Err(ConfigError::Display(..)));
        assert!(display(&format!("[displays.Wall]\ntoken = \"{TOKEN}\"")));
        assert!(display("[displays.a]\ntoken = \"short\""));
        assert!(display("[displays.a]"));
        assert!(display(&format!(
            "[displays.a]\ntoken = \"{TOKEN}\"\ntoken_file = \"/x\""
        )));
        assert!(display("[displays.a]\ntoken_file = \"/does/not/exist\""));
    }

    #[test]
    fn display_names() {
        assert!(display_name("a").is_ok());
        assert!(display_name(&"a".repeat(32)).is_ok());
        assert!(display_name("").is_err());
        assert!(display_name(&"a".repeat(33)).is_err());
        assert!(display_name("Wall").is_err());
        assert!(display_name("a/b").is_err());
        assert!(display_name("a b").is_err());
    }

    #[test]
    fn tokens() {
        assert!(check_token(TOKEN).is_ok());
        assert!(check_token("short").is_err());
        assert!(check_token("0123456789 abcdef").is_err());
    }
}
