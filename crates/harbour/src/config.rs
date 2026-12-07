//! Configuration: options on the command line, gangway's token in a TOML
//! file, so it stays out of process lists:
//!
//! ```toml
//! # Behind a reverse proxy that appends the client to X-Forwarded-For.
//! forwarded = true
//! # Or: token = "at least sixteen characters"
//! token_file = "/run/credentials/harbour.service/token"
//! ```
//!
//! The displays are not configured here: gangway names them, as its captain
//! does.

use std::path::{Path, PathBuf};

use clap::Parser;
use serde::Deserialize;

/// Serves the web app for phones and brings them together with the
/// installation's gangway.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// Where to listen for HTTP, as HOST:PORT; HTTPS is done by a reverse
    /// proxy in front.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:8787")]
    pub listen: String,

    /// The file with gangway's token.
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
    #[error("{0}")]
    Token(String),
}

/// What the file says, checked.
#[derive(Debug, PartialEq)]
pub struct Installation {
    /// The token gangway logs in with.
    pub token: String,
    pub forwarded: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(default)]
    forwarded: bool,
    token: Option<String>,
    token_file: Option<PathBuf>,
}

/// Reads and checks the file at `path`; the token file is read as well.
pub fn load(path: &Path) -> Result<Installation, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|e| ConfigError::Read(path.into(), e))?;
    parse(&text, path)
}

/// Checks a file's text; `path` names it in errors.
pub fn parse(text: &str, path: &Path) -> Result<Installation, ConfigError> {
    let file: File = toml::from_str(text).map_err(|e| ConfigError::Parse(path.into(), e))?;
    let token = match (file.token, file.token_file) {
        (Some(token), None) => token,
        (None, Some(file)) => std::fs::read_to_string(&file)
            .map_err(|e| ConfigError::Token(format!("reading {}: {e}", file.display())))?
            .trim()
            .to_string(),
        _ => return Err(ConfigError::Token("give either token or token_file".into())),
    };
    check_token(&token).map_err(ConfigError::Token)?;
    Ok(Installation {
        token,
        forwarded: file.forwarded,
    })
}

/// Checks gangway's token.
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

    fn file(text: &str) -> Result<Installation, ConfigError> {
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
    fn tokens_inline_or_from_a_file() {
        let dir = std::env::temp_dir().join(format!("harbour-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let token_file = dir.join("token");
        std::fs::write(&token_file, "fedcba9876543210\n").unwrap();
        let text = format!(
            "forwarded = true\ntoken_file = {:?}\n",
            token_file.display().to_string()
        );
        let installation = file(&text).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(
            installation,
            Installation {
                token: "fedcba9876543210".into(),
                forwarded: true
            }
        );
        assert_eq!(
            file(&format!("token = \"{TOKEN}\"")).unwrap(),
            Installation {
                token: TOKEN.into(),
                forwarded: false
            }
        );
    }

    #[test]
    fn bad_files() {
        assert!(matches!(file("nonsense"), Err(ConfigError::Parse(..))));
        assert!(matches!(
            file(&format!("token = \"{TOKEN}\"\nother = 1")),
            Err(ConfigError::Parse(..))
        ));
        // Displays are no longer configured here.
        assert!(matches!(
            file(&format!("[displays.a]\ntoken = \"{TOKEN}\"")),
            Err(ConfigError::Parse(..))
        ));
        let token = |text: &str| matches!(file(text), Err(ConfigError::Token(..)));
        assert!(token(""));
        assert!(token("token = \"short\""));
        assert!(token(&format!("token = \"{TOKEN}\"\ntoken_file = \"/x\"")));
        assert!(token("token_file = \"/does/not/exist\""));
    }

    #[test]
    fn tokens() {
        assert!(check_token(TOKEN).is_ok());
        assert!(check_token("short").is_err());
        assert!(check_token("0123456789 abcdef").is_err());
    }
}
