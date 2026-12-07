//! Command line options. The gangway's token comes from the environment
//! (`HARBOUR_TOKEN`), so it stays out of process lists.

use clap::Parser;

/// Serves the web app for phones and brings them together with the
/// display's gangway.
#[derive(Debug, PartialEq, Parser)]
#[command(version)]
pub struct Config {
    /// Where to listen for HTTP, as HOST:PORT; HTTPS is done by a reverse
    /// proxy in front.
    #[arg(long, value_name = "HOST:PORT", default_value = "127.0.0.1:8787")]
    pub listen: String,

    /// The display's name in the URL: lower-case letters, digits and `-`,
    /// at most 32.
    #[arg(long, value_name = "NAME", value_parser = display_name)]
    pub display: String,
}

/// The environment variable that holds the token the display's gangway logs
/// in with.
pub const TOKEN_VARIABLE: &str = "HARBOUR_TOKEN";

/// The shortest token taken.
pub const MIN_TOKEN: usize = 16;

/// Checks a display's name.
pub fn display_name(name: &str) -> Result<String, String> {
    let fits = !name.is_empty()
        && name.len() <= 32
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if fits {
        Ok(name.to_string())
    } else {
        Err("lower-case letters, digits and -, 1 to 32 of them".into())
    }
}

/// Checks the gangway's token.
pub fn token(token: Option<String>) -> Result<String, String> {
    match token {
        None => Err(format!("set {TOKEN_VARIABLE}")),
        Some(token) if token.len() < MIN_TOKEN => {
            Err(format!("{TOKEN_VARIABLE} is shorter than {MIN_TOKEN}"))
        }
        Some(token) if !token.bytes().all(|b| b.is_ascii_graphic()) => {
            Err(format!("{TOKEN_VARIABLE} has spaces or other characters"))
        }
        Some(token) => Ok(token),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory;

    fn parse(args: &[&str]) -> Result<Config, clap::Error> {
        Config::try_parse_from(std::iter::once("harbour").chain(args.iter().copied()))
    }

    #[test]
    fn command_definition_is_valid() {
        Config::command().debug_assert();
    }

    #[test]
    fn options() {
        assert_eq!(
            parse(&["--display", "wall-1"]).unwrap(),
            Config {
                listen: "127.0.0.1:8787".into(),
                display: "wall-1".into(),
            }
        );
        assert_eq!(
            parse(&["--display", "x", "--listen", "[::]:80"])
                .unwrap()
                .listen,
            "[::]:80"
        );
        assert!(parse(&[]).is_err());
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
        assert!(token(Some("0123456789abcdef".into())).is_ok());
        assert!(token(None).is_err());
        assert!(token(Some("short".into())).is_err());
        assert!(token(Some("0123456789 abcdef".into())).is_err());
    }
}
