//! Configuration: options on the command line, the rest in a TOML file:
//!
//! ```toml
//! # Behind a reverse proxy that appends the client to X-Forwarded-For.
//! forwarded = true
//! # The database (ADR 28), made at the first start.
//! database = "/var/lib/pixelgischt-harbour/harbour.sqlite"
//! # Only while the database has no installation: the token of the first,
//! # so that a gangway set up before the database docks as before.
//! # Or: token = "at least sixteen characters"
//! token_file = "/run/credentials/harbour.service/token"
//! ```
//!
//! The displays are not configured here: gangway names them, as its captain
//! does. Installations are made with `harbour installation add NAME`.

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use serde::Deserialize;

/// Serves the web app for phones and brings them together with the
/// installations' gangways.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// Where to listen for HTTP, as HOST:PORT; HTTPS is done by a reverse
    /// proxy in front.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:8787")]
    pub listen: String,

    /// The configuration file.
    #[arg(long, value_name = "FILE")]
    pub config: PathBuf,

    /// What to do instead of serving.
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum Command {
    /// Installations: each a captain with its crew and gangway.
    Installation {
        #[command(subcommand)]
        command: InstallationCommand,
    },
    /// Admins, who log in at /admin. The password comes on standard
    /// input, its first line.
    Admin {
        #[command(subcommand)]
        command: AdminCommand,
    },
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum AdminCommand {
    /// Makes an admin.
    Add { name: String },
    /// Sets an admin's password, ending their sessions.
    Password { name: String },
    /// Lists the admins.
    List,
}

#[derive(Debug, PartialEq, Subcommand)]
pub enum InstallationCommand {
    /// Makes an installation and prints its token, which is not kept.
    Add { name: String },
    /// Gives an installation a new token, which ends the old one, and
    /// prints it.
    Token { name: String },
    /// Lists the installations.
    List,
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
pub struct File {
    pub forwarded: bool,
    pub database: PathBuf,
    /// The token of the first installation, for a database without one.
    pub token: Option<Token>,
}

/// Where the token is. A file is read only when harbour serves, so that
/// its commands run where the file is not, outside its service.
#[derive(Debug, PartialEq)]
pub enum Token {
    Inline(String),
    File(PathBuf),
}

impl Token {
    /// The token, read and checked.
    pub fn read(&self) -> Result<String, ConfigError> {
        let token = match self {
            Token::Inline(token) => token.clone(),
            Token::File(file) => std::fs::read_to_string(file)
                .map_err(|e| ConfigError::Token(format!("reading {}: {e}", file.display())))?
                .trim()
                .to_string(),
        };
        check_token(&token).map_err(ConfigError::Token)?;
        Ok(token)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Written {
    #[serde(default)]
    forwarded: bool,
    database: PathBuf,
    token: Option<String>,
    token_file: Option<PathBuf>,
}

/// Reads and checks the file at `path`.
pub fn load(path: &Path) -> Result<File, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|e| ConfigError::Read(path.into(), e))?;
    parse(&text, path)
}

/// Checks a file's text; `path` names it in errors.
pub fn parse(text: &str, path: &Path) -> Result<File, ConfigError> {
    let written: Written = toml::from_str(text).map_err(|e| ConfigError::Parse(path.into(), e))?;
    let token = match (written.token, written.token_file) {
        (None, None) => None,
        (Some(token), None) => {
            check_token(&token).map_err(ConfigError::Token)?;
            Some(Token::Inline(token))
        }
        (None, Some(file)) => Some(Token::File(file)),
        _ => {
            return Err(ConfigError::Token(
                "give token or token_file, not both".into(),
            ));
        }
    };
    Ok(File {
        forwarded: written.forwarded,
        database: written.database,
        token,
    })
}

/// Checks a token of the configuration.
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

    fn file(text: &str) -> Result<File, ConfigError> {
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
                command: None,
            }
        );
        assert_eq!(
            args(&["--config", "h.toml", "--listen", "[::]:80"])
                .unwrap()
                .listen,
            "[::]:80"
        );
        assert!(args(&[]).is_err());
        assert_eq!(
            args(&["--config", "h.toml", "installation", "add", "hall"])
                .unwrap()
                .command,
            Some(Command::Installation {
                command: InstallationCommand::Add {
                    name: "hall".into()
                }
            })
        );
        assert_eq!(
            args(&["--config", "h.toml", "installation", "token", "hall"])
                .unwrap()
                .command,
            Some(Command::Installation {
                command: InstallationCommand::Token {
                    name: "hall".into()
                }
            })
        );
        assert!(args(&["--config", "h.toml", "installation", "add"]).is_err());
        assert_eq!(
            args(&["--config", "h.toml", "admin", "add", "anna"])
                .unwrap()
                .command,
            Some(Command::Admin {
                command: AdminCommand::Add {
                    name: "anna".into()
                }
            })
        );
        assert_eq!(
            args(&["--config", "h.toml", "admin", "password", "anna"])
                .unwrap()
                .command,
            Some(Command::Admin {
                command: AdminCommand::Password {
                    name: "anna".into()
                }
            })
        );
    }

    #[test]
    fn the_database_and_a_token_inline_or_from_a_file() {
        let dir = std::env::temp_dir().join(format!("harbour-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let token_file = dir.join("token");
        std::fs::write(&token_file, "fedcba9876543210\n").unwrap();
        let text = format!(
            "forwarded = true\ndatabase = \"h.sqlite\"\ntoken_file = {:?}\n",
            token_file.display().to_string()
        );
        let read = file(&text).unwrap();
        assert_eq!(
            read,
            File {
                forwarded: true,
                database: "h.sqlite".into(),
                token: Some(Token::File(token_file.clone())),
            }
        );
        assert_eq!(read.token.unwrap().read().unwrap(), "fedcba9876543210");
        std::fs::write(&token_file, "short").unwrap();
        assert!(matches!(
            Token::File(token_file).read(),
            Err(ConfigError::Token(..))
        ));
        std::fs::remove_dir_all(&dir).unwrap();
        let inline = file(&format!("database = \"h.sqlite\"\ntoken = \"{TOKEN}\"")).unwrap();
        assert_eq!(
            inline,
            File {
                forwarded: false,
                database: "h.sqlite".into(),
                token: Some(Token::Inline(TOKEN.into())),
            }
        );
        assert_eq!(inline.token.unwrap().read().unwrap(), TOKEN);
        // The token is no longer needed.
        assert_eq!(file("database = \"h.sqlite\"").unwrap().token, None);
    }

    #[test]
    fn bad_files() {
        assert!(matches!(file("nonsense"), Err(ConfigError::Parse(..))));
        // The database is needed.
        assert!(matches!(
            file(&format!("token = \"{TOKEN}\"")),
            Err(ConfigError::Parse(..))
        ));
        assert!(matches!(
            file("database = \"h\"\nother = 1"),
            Err(ConfigError::Parse(..))
        ));
        // Displays are no longer configured here.
        assert!(matches!(
            file("database = \"h\"\n[displays.a]\nx = 1"),
            Err(ConfigError::Parse(..))
        ));
        let token = |text: &str| {
            matches!(
                file(&format!("database = \"h\"\n{text}")),
                Err(ConfigError::Token(..))
            )
        };
        assert!(token("token = \"short\""));
        assert!(token(&format!("token = \"{TOKEN}\"\ntoken_file = \"/x\"")));
        // A missing token file only counts when harbour serves.
        assert!(!token("token_file = \"/does/not/exist\""));
        assert!(matches!(
            Token::File("/does/not/exist".into()).read(),
            Err(ConfigError::Token(..))
        ));
    }

    #[test]
    fn tokens() {
        assert!(check_token(TOKEN).is_ok());
        assert!(check_token("short").is_err());
        assert!(check_token("0123456789 abcdef").is_err());
    }
}
