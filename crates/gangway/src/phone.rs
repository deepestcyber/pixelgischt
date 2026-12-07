//! One player's phone: what it says on its channels, and how its controls
//! become input for the game (ADR 19).
//!
//! The page opens two channels: `ctl`, reliable and ordered, for greeting
//! and state; `input`, unreliable and unordered, for the state of its
//! controls on every frame. Messages are JSON.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::Duration;

use pixelgischt::game::Input;
use pixelgischt::gangway::Hail;
use serde::{Deserialize, Serialize};
use str0m::channel::ChannelId;

use crate::link::{Happening, Link, LinkError};

/// The version of the messages between page and gangway. The page sends its
/// own in `hello`.
pub const VERSION: u32 = 1;

/// Controls in one state message, at most.
pub const MAX_CONTROLS: usize = 16;

/// The longest name of a control.
pub const MAX_NAME: usize = 32;

/// Presses of one button taken from one message, at most.
pub const MAX_PRESSES: u32 = 10;

/// The label of the reliable channel.
pub const CONTROL: &str = "ctl";

/// The label of the unreliable channel for the controls' state.
pub const INPUT: &str = "input";

/// From phone to gangway, on `ctl`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FromPhone {
    Hello { version: u32 },
}

/// From gangway to phone, on `ctl`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToPhone {
    Welcome { player: u32 },
    Refused { reason: String },
}

/// The state of a phone's controls, on `input`: buttons as counters of
/// presses since the page loaded.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub seq: u64,
    #[serde(default)]
    pub buttons: BTreeMap<String, u32>,
}

/// A phone's controls as they last stood.
#[derive(Debug)]
pub struct Controls {
    player: u32,
    /// The newest message taken.
    newest: Option<u64>,
    buttons: BTreeMap<String, u32>,
}

impl Controls {
    pub fn new(player: u32) -> Controls {
        Controls {
            player,
            newest: None,
            buttons: BTreeMap::new(),
        }
    }

    /// Takes a state message and returns the input it brings: a press, value
    /// 1, for each step of a button's counter. Messages older than the newest
    /// taken, and messages that break the limits, bring nothing.
    pub fn take(&mut self, state: State) -> Vec<Input> {
        if self.newest.is_some_and(|newest| state.seq <= newest) {
            return Vec::new();
        }
        if state.buttons.len() > MAX_CONTROLS || state.buttons.keys().any(|k| k.len() > MAX_NAME) {
            return Vec::new();
        }
        self.newest = Some(state.seq);
        let mut input = Vec::new();
        for (name, count) in state.buttons {
            let before = self.buttons.get(&name).copied().unwrap_or(0);
            let presses = count.saturating_sub(before).min(MAX_PRESSES);
            for _ in 0..presses {
                input.push(Input {
                    player: self.player,
                    control: name.clone(),
                    value: 1.0,
                });
            }
            self.buttons.insert(name, count);
        }
        input
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PhoneError {
    #[error(transparent)]
    Link(#[from] LinkError),
}

/// Serves a phone opened at `display` as player `player` until it goes, the
/// captain is gone (`hails` closed) or `stop` is set. Once greeted, the
/// player comes aboard; then its presses follow.
pub fn serve(
    mut link: Link,
    player: u32,
    display: &str,
    hails: &Sender<Hail>,
    stop: &AtomicBool,
) -> Result<(), PhoneError> {
    let mut ctl: Option<ChannelId> = None;
    let mut state: Option<ChannelId> = None;
    let mut welcomed = false;
    let mut controls = Controls::new(player);
    while !stop.load(Ordering::Relaxed) {
        for happening in link.poll(Duration::from_millis(100))? {
            match happening {
                Happening::Open { id, label } if label == CONTROL => ctl = Some(id),
                Happening::Open { id, label } if label == INPUT => state = Some(id),
                Happening::Open { .. } => {}
                Happening::Data { id, data } if Some(id) == ctl => {
                    let Ok(FromPhone::Hello { version }) = serde_json::from_slice(&data) else {
                        continue;
                    };
                    let aboard = version == VERSION && !welcomed;
                    let reply = if version == VERSION {
                        welcomed = true;
                        ToPhone::Welcome { player }
                    } else {
                        ToPhone::Refused {
                            reason: "this page is out of date: reload it".into(),
                        }
                    };
                    let text = serde_json::to_vec(&reply).expect("plain enums encode");
                    link.send(id, &text)?;
                    if aboard {
                        let aboard = Hail::Aboard {
                            player,
                            display: display.to_string(),
                        };
                        if hails.send(aboard).is_err() {
                            return Ok(());
                        }
                    }
                }
                Happening::Data { id, data } if Some(id) == state && welcomed => {
                    let Ok(message) = serde_json::from_slice::<State>(&data) else {
                        continue;
                    };
                    for event in controls.take(message) {
                        if hails.send(Hail::Input(event)).is_err() {
                            return Ok(());
                        }
                    }
                }
                Happening::Data { .. } => {}
                Happening::Closed(id) if Some(id) == ctl => return Ok(()),
                Happening::Closed(_) => {}
                Happening::Gone => return Ok(()),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(seq: u64, buttons: &[(&str, u32)]) -> State {
        State {
            seq,
            buttons: buttons.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        }
    }

    fn presses(input: &[Input]) -> Vec<(&str, f32)> {
        input
            .iter()
            .map(|i| (i.control.as_str(), i.value))
            .collect()
    }

    #[test]
    fn a_press_for_each_step() {
        let mut controls = Controls::new(3);
        assert!(controls.take(state(0, &[("turn", 0)])).is_empty());
        let input = controls.take(state(1, &[("turn", 2), ("go", 1)]));
        assert_eq!(presses(&input), [("go", 1.0), ("turn", 1.0), ("turn", 1.0)]);
        assert!(input.iter().all(|i| i.player == 3));
        assert!(
            controls
                .take(state(2, &[("turn", 2), ("go", 1)]))
                .is_empty()
        );
    }

    #[test]
    fn presses_before_the_first_message_count() {
        let mut controls = Controls::new(1);
        let input = controls.take(state(5, &[("turn", 1)]));
        assert_eq!(presses(&input), [("turn", 1.0)]);
    }

    #[test]
    fn a_lost_message_loses_no_press() {
        let mut controls = Controls::new(1);
        controls.take(state(0, &[("turn", 0)]));
        // 1 and 2 were lost; 3 carries both presses.
        let input = controls.take(state(3, &[("turn", 2)]));
        assert_eq!(input.len(), 2);
    }

    #[test]
    fn stale_messages_bring_nothing() {
        let mut controls = Controls::new(1);
        controls.take(state(5, &[("turn", 1)]));
        assert!(controls.take(state(4, &[("turn", 3)])).is_empty());
        assert!(controls.take(state(5, &[("turn", 3)])).is_empty());
        assert_eq!(controls.take(state(6, &[("turn", 3)])).len(), 2);
    }

    #[test]
    fn a_counter_going_back_is_a_new_start() {
        let mut controls = Controls::new(1);
        controls.take(state(0, &[("turn", 5)]));
        assert!(controls.take(state(1, &[("turn", 0)])).is_empty());
        assert_eq!(controls.take(state(2, &[("turn", 1)])).len(), 1);
    }

    #[test]
    fn limits() {
        let mut controls = Controls::new(1);
        assert_eq!(
            controls.take(state(0, &[("turn", 1000)])).len(),
            MAX_PRESSES as usize
        );
        let long = "x".repeat(MAX_NAME + 1);
        assert!(controls.take(state(1, &[(&long, 1)])).is_empty());
        let many: Vec<(String, u32)> = (0..=MAX_CONTROLS).map(|i| (format!("b{i}"), 1)).collect();
        let many: Vec<(&str, u32)> = many.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        assert!(controls.take(state(2, &many)).is_empty());
    }

    #[test]
    fn messages_as_the_page_writes_them() {
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"hello":{"version":1}}"#).unwrap(),
            FromPhone::Hello { version: 1 }
        );
        assert_eq!(
            serde_json::to_string(&ToPhone::Welcome { player: 2 }).unwrap(),
            r#"{"welcome":{"player":2}}"#
        );
        assert_eq!(
            serde_json::from_str::<State>(r#"{"seq":4,"buttons":{"turn":1}}"#).unwrap(),
            state(4, &[("turn", 1)])
        );
        assert_eq!(
            serde_json::from_str::<State>(r#"{"seq":4}"#).unwrap(),
            state(4, &[])
        );
        assert!(serde_json::from_str::<State>(r#"{"buttons":{}}"#).is_err());
        assert!(serde_json::from_str::<State>(r#"{"seq":1,"buttons":{"turn":-1}}"#).is_err());
    }
}
