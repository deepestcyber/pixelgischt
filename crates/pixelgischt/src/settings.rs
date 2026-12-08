//! Game settings (ADR 27): what a game lets the opener of its lobby choose,
//! as the captain and the phones see it, and what was chosen. A choice
//! travels as its index; only the helm knows the values behind them.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Most settings a game may have.
pub const MAX_SETTINGS: usize = 8;

/// Most choices a setting may have.
pub const MAX_CHOICES: usize = 8;

/// A setting as the players see it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Setting {
    /// The name the game reads it by.
    pub name: String,
    pub label: String,
    pub choices: Vec<Choice>,
    /// The index of the choice taken when nobody chooses.
    pub default: u32,
}

/// One choice of a setting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    /// Its value as the manifest writes it, such as `2` or `large`.
    pub value: String,
    pub label: String,
}

/// What was chosen: by the setting's name, the index of its choice.
pub type Chosen = BTreeMap<String, u32>;

/// Every setting at its default.
pub fn defaults(settings: &[Setting]) -> Chosen {
    settings
        .iter()
        .map(|s| (s.name.clone(), s.default))
        .collect()
}

/// The index of the choice of setting `name` whose value is written
/// `value`, if the setting has one.
pub fn find(settings: &[Setting], name: &str, value: &str) -> Option<u32> {
    let setting = settings.iter().find(|s| s.name == name)?;
    let index = setting.choices.iter().position(|c| c.value == value)?;
    Some(index as u32)
}

/// Whether `settings` have a setting `name` with a choice `choice`.
pub fn has(settings: &[Setting], name: &str, choice: u32) -> bool {
    settings
        .iter()
        .any(|s| s.name == name && (choice as usize) < s.choices.len())
}

/// `chosen` made whole: every setting of `settings`, at its default where
/// `chosen` has nothing. Fails on a setting the game does not have or a
/// choice out of range.
pub fn complete(settings: &[Setting], chosen: &Chosen) -> Result<Chosen, String> {
    for (name, &choice) in chosen {
        if !settings.iter().any(|s| &s.name == name) {
            return Err(format!("the game has no setting {name:?}"));
        }
        if !has(settings, name, choice) {
            return Err(format!("setting {name:?} has no choice {choice}"));
        }
    }
    let mut whole = defaults(settings);
    whole.extend(chosen.iter().map(|(n, &c)| (n.clone(), c)));
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scale() -> Vec<Setting> {
        let choice = |value: &str, label: &str| Choice {
            value: value.into(),
            label: label.into(),
        };
        vec![
            Setting {
                name: "scale".into(),
                label: "Size".into(),
                choices: vec![choice("1", "Small"), choice("2", "Large")],
                default: 0,
            },
            Setting {
                name: "mode".into(),
                label: "Mode".into(),
                choices: vec![choice("calm", "Calm"), choice("storm", "Storm")],
                default: 1,
            },
        ]
    }

    #[test]
    fn defaults_take_each_settings_default() {
        let chosen = defaults(&scale());
        assert_eq!(
            chosen,
            Chosen::from([("scale".into(), 0), ("mode".into(), 1)])
        );
        assert_eq!(defaults(&[]), Chosen::new());
    }

    #[test]
    fn a_choice_is_found_by_its_value_as_written() {
        assert_eq!(find(&scale(), "scale", "2"), Some(1));
        assert_eq!(find(&scale(), "mode", "calm"), Some(0));
        assert_eq!(find(&scale(), "scale", "3"), None);
        assert_eq!(find(&scale(), "speed", "1"), None);
    }

    #[test]
    fn has_only_choices_in_range() {
        assert!(has(&scale(), "scale", 1));
        assert!(!has(&scale(), "scale", 2));
        assert!(!has(&scale(), "speed", 0));
    }

    #[test]
    fn complete_fills_in_defaults_and_refuses_what_the_game_lacks() {
        let whole = complete(&scale(), &Chosen::from([("scale".into(), 1)])).unwrap();
        assert_eq!(
            whole,
            Chosen::from([("scale".into(), 1), ("mode".into(), 1)])
        );
        assert_eq!(
            complete(&scale(), &Chosen::new()).unwrap(),
            defaults(&scale())
        );
        let error = complete(&scale(), &Chosen::from([("speed".into(), 0)])).unwrap_err();
        assert!(error.contains("no setting \"speed\""), "{error}");
        let error = complete(&scale(), &Chosen::from([("scale".into(), 2)])).unwrap_err();
        assert!(error.contains("no choice 2"), "{error}");
    }
}
