//! The games on offer as harbour lists them for an installation's captain
//! (ADR 30, ADR 32): GitHub references for the loader (ADR 14), with what
//! harbour read from their manifests, and the figurehead.

use serde::{Deserialize, Serialize};

/// The games an installation offers, and the list's version, which changes
/// with any change to it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Games {
    pub version: String,
    /// The entries on offer, the oldest first; hidden ones are left out.
    pub games: Vec<Listed>,
    /// The game shown while nothing is played, if an admin chose one; it
    /// may be hidden from the offer.
    pub figurehead: Option<Listed>,
    /// Whether players may bring their own games (ADR 40). Missing from
    /// a harbour from before, which allows none.
    #[serde(default)]
    pub own: bool,
    /// The sources no game may be brought from: owners and
    /// `owner/repo`, as [`source`] gives them.
    #[serde(default)]
    pub blocked: Vec<String>,
}

impl Games {
    /// Whether a game from repository `repo` of `owner` is blocked: its
    /// owner is, or the repository.
    pub fn blocks(&self, owner: &str, repo: &str) -> bool {
        blocks(&self.blocked, owner, repo)
    }
}

/// Whether `blocked`, as [`Games::blocked`], blocks repository `repo` of
/// `owner`.
pub fn blocks(blocked: &[String], owner: &str, repo: &str) -> bool {
    let (owner, repo) = (owner.to_ascii_lowercase(), repo.to_ascii_lowercase());
    blocked.iter().any(|b| match b.split_once('/') {
        Some((o, r)) => o == owner && r == repo,
        None => *b == owner,
    })
}

/// Longest owner or repository name, in bytes.
const MAX_NAME: usize = 100;

/// A source to block, `owner` or `owner/repo`, as harbour keeps it: in
/// lower case, as GitHub does not tell names apart by case; or why not.
pub fn source(text: &str) -> Result<String, String> {
    let text = text.trim();
    let (owner, repo) = match text.split_once('/') {
        Some((owner, repo)) => (owner, Some(repo)),
        None => (text, None),
    };
    let owner_ok = !owner.is_empty()
        && owner.len() <= MAX_NAME
        && owner.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !owner_ok {
        return Err(format!("{text:?} is not a GitHub owner, nor owner/repo"));
    }
    if let Some(repo) = repo {
        let repo_ok = !repo.is_empty()
            && repo.len() <= MAX_NAME
            && repo != "."
            && repo != ".."
            && repo
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
        if !repo_ok {
            return Err(format!("{text:?}: not a repository name after the owner"));
        }
    }
    Ok(text.to_ascii_lowercase())
}

/// A game on offer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Listed {
    /// harbour's number for the entry: it stays when the entry moves on to
    /// another commit.
    pub id: i64,
    /// What to load: `owner/repo[/path]@commit` for a pinned entry, the
    /// branch or tag as entered for one that follows.
    pub reference: String,
    /// The game's name and its fewest and most players, as its manifest
    /// said when harbour read it.
    pub name: String,
    pub players: [u32; 2],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_without_own_games_allows_none() {
        let games: Games = serde_json::from_str(
            r#"{"version":"1","games":[{"id":5,"reference":"anna/race@main","name":"Race","players":[1,3]}],"figurehead":null}"#,
        )
        .unwrap();
        assert!(!games.own);
        assert!(games.blocked.is_empty());
        assert_eq!(games.games[0].id, 5);
    }

    #[test]
    fn sources_are_owners_or_repositories_in_lower_case() {
        assert_eq!(source("Anna").unwrap(), "anna");
        assert_eq!(source(" anna/Games.v2 ").unwrap(), "anna/games.v2");
        for wrong in [
            "", "/x", "an na", "anna/", "anna/..", "anna/x/y", "anna_b", "a/b c",
        ] {
            assert!(source(wrong).is_err(), "{wrong:?}");
        }
        assert!(source(&"a".repeat(101)).is_err());
    }

    #[test]
    fn a_block_names_an_owner_or_one_repository() {
        let games = Games {
            blocked: vec!["anna".into(), "bo/race".into()],
            ..Games::default()
        };
        assert!(games.blocks("anna", "anything"));
        assert!(games.blocks("Anna", "x"));
        assert!(games.blocks("bo", "Race"));
        assert!(!games.blocks("bo", "racing"));
        assert!(!games.blocks("annabel", "x"));
        assert!(!games.blocks("bob", "race"));
        assert!(!Games::default().blocks("anna", "x"));
    }
}
