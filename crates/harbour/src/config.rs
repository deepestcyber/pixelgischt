//! Configuration: options on the command line, the rest in a TOML file:
//!
//! ```toml
//! # Behind a reverse proxy that appends the client to X-Forwarded-For.
//! forwarded = true
//! # The database (ADR 28), made at the first start.
//! database = "/var/lib/pixelgischt-harbour/harbour.sqlite"
//! ```
//!
//! How harbour runs behind its reverse proxy: `docs/harbour.md`.
//!
//! The displays are not configured here: the captain names them.
//! Installations are made with `harbour installation add NAME`, and their
//! captain's key registered with `harbour installation key NAME KEY`
//! (ADR 31).

use std::path::{Path, PathBuf};

use clap::{Parser, Subcommand};
use serde::Deserialize;

/// Serves the web app for phones and brings them together with the
/// installations' captains.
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
    /// Installations: each a captain with its crew.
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
    /// Makes an installation, without a key yet.
    Add { name: String },
    /// Registers the public key of an installation's captain, as
    /// `captain key` prints it, in place of the one it had.
    Key { name: String, key: String },
    /// Lists the installations.
    List,
}

#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("reading {0}: {1}")]
    Read(PathBuf, std::io::Error),
    #[error("{0}: {1}")]
    Parse(PathBuf, toml::de::Error),
}

/// What the file says.
#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct File {
    #[serde(default)]
    pub forwarded: bool,
    pub database: PathBuf,
}

/// Reads and checks the file at `path`.
pub fn load(path: &Path) -> Result<File, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|e| ConfigError::Read(path.into(), e))?;
    parse(&text, path)
}

/// Checks a file's text; `path` names it in errors.
pub fn parse(text: &str, path: &Path) -> Result<File, ConfigError> {
    toml::from_str(text).map_err(|e| ConfigError::Parse(path.into(), e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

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
            args(&[
                "--config",
                "h.toml",
                "installation",
                "key",
                "hall",
                "ed25519:00"
            ])
            .unwrap()
            .command,
            Some(Command::Installation {
                command: InstallationCommand::Key {
                    name: "hall".into(),
                    key: "ed25519:00".into()
                }
            })
        );
        assert!(args(&["--config", "h.toml", "installation", "key", "hall"]).is_err());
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
    fn the_database_and_whether_behind_a_proxy() {
        assert_eq!(
            file("forwarded = true\ndatabase = \"h.sqlite\"").unwrap(),
            File {
                forwarded: true,
                database: "h.sqlite".into(),
            }
        );
        assert!(!file("database = \"h.sqlite\"").unwrap().forwarded);
    }

    #[test]
    fn bad_files() {
        assert!(matches!(file("nonsense"), Err(ConfigError::Parse(..))));
        // The database is needed.
        assert!(matches!(
            file("forwarded = true"),
            Err(ConfigError::Parse(..))
        ));
        assert!(matches!(
            file("database = \"h\"\nother = 1"),
            Err(ConfigError::Parse(..))
        ));
        // Neither displays nor tokens are configured here.
        assert!(matches!(
            file("database = \"h\"\n[displays.a]\nx = 1"),
            Err(ConfigError::Parse(..))
        ));
        assert!(matches!(
            file("database = \"h\"\ntoken = \"0123456789abcdef\""),
            Err(ConfigError::Parse(..))
        ));
    }
}
