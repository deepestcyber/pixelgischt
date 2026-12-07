//! One player's phone: what it says on its channels, and how its controls
//! become input for the game (ADR 19).
//!
//! The page opens two channels: `ctl`, reliable and ordered, for greeting,
//! the controller and state; `input`, unreliable and unordered, for the
//! state of its controls on every frame. Messages are JSON. Once per tick
//! of the game, gangway turns the newest state into input.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use pixelgischt::controller::{Controller, Kind, MAX_CONTROLS, MAX_NAME};
use pixelgischt::game::Input;
use pixelgischt::gangway::Hail;
use serde::{Deserialize, Serialize};
use str0m::channel::ChannelId;

use crate::board::{Board, Seats};
use crate::link::{Happening, Link, LinkError};

/// The version of the messages between page and gangway. The page sends its
/// own in `hello`.
pub const VERSION: u32 = 1;

/// Presses of one button turned into input in one tick, at most.
pub const MAX_PRESSES: u32 = 10;

/// The label of the reliable channel.
pub const CONTROL: &str = "ctl";

/// The label of the unreliable channel for the controls' state.
pub const INPUT: &str = "input";

/// From phone to gangway, on `ctl`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FromPhone {
    /// The page's version, and the seat token it keeps, so that it is the
    /// same player when it comes back.
    Hello { version: u32, seat: String },
}

/// From gangway to phone, on `ctl`.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToPhone {
    Welcome {
        player: u32,
    },
    Refused {
        reason: String,
    },
    /// The controls to show, after `welcome` and when another game starts.
    Controller(Controller),
}

/// The state of a phone's controls, on `input`: buttons as counters of
/// presses since the page loaded and whether they are held, axes as their
/// values.
#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct State {
    pub seq: u64,
    #[serde(default)]
    pub buttons: BTreeMap<String, (u32, bool)>,
    #[serde(default)]
    pub axes: BTreeMap<String, f32>,
}

/// A phone's controls: the newest state, and what was turned into input.
#[derive(Debug)]
pub struct Controls {
    player: u32,
    newest: Option<State>,
    /// Counters and held, as last turned into input.
    buttons: BTreeMap<String, (u32, bool)>,
    /// Axes, as last turned into input.
    axes: BTreeMap<String, f32>,
}

impl Controls {
    pub fn new(player: u32) -> Controls {
        Controls {
            player,
            newest: None,
            buttons: BTreeMap::new(),
            axes: BTreeMap::new(),
        }
    }

    /// Takes a state message, unless it is not newer than the newest taken
    /// or breaks the limits; whether it was taken.
    pub fn receive(&mut self, state: State) -> bool {
        if self.newest.as_ref().is_some_and(|n| state.seq <= n.seq) {
            return false;
        }
        let names = state.buttons.keys().chain(state.axes.keys());
        if state.buttons.len() + state.axes.len() > MAX_CONTROLS
            || names.into_iter().any(|k| k.len() > MAX_NAME)
        {
            return false;
        }
        self.newest = Some(state);
        true
    }

    /// The input since the last tick, for the controls of `controller`: for
    /// a button, value 1 for each step of its counter and 0 when it is let
    /// go; for a slider or wheel its value, within its range, when it
    /// changed. Controls the controller does not have bring nothing.
    pub fn tick(&mut self, controller: &Controller) -> Vec<Input> {
        let Some(state) = &self.newest else {
            return Vec::new();
        };
        let mut input = Vec::new();
        let mut event = |control: &str, value: f32| {
            input.push(Input {
                player: self.player,
                control: control.to_string(),
                value,
            });
        };
        for control in &controller.controls {
            let name = control.name.as_str();
            match control.kind {
                Kind::Button => {
                    let Some(&(count, held)) = state.buttons.get(name) else {
                        continue;
                    };
                    let (before, was_held) = self.buttons.get(name).copied().unwrap_or_default();
                    // A counter going back is a new start, without presses.
                    let presses = count.saturating_sub(before).min(MAX_PRESSES);
                    for _ in 0..presses {
                        event(name, 1.0);
                    }
                    if !held && (was_held || presses > 0) {
                        event(name, 0.0);
                    }
                    self.buttons.insert(name.to_string(), (count, held));
                }
                Kind::Slider | Kind::Wheel => {
                    let Some(&value) = state.axes.get(name) else {
                        continue;
                    };
                    if !value.is_finite() {
                        continue;
                    }
                    let [low, high] = match control.kind {
                        Kind::Wheel => [-1.0, 1.0],
                        _ => control.range,
                    };
                    let value = value.clamp(low, high);
                    if self.axes.get(name) != Some(&value) {
                        event(name, value);
                        self.axes.insert(name.to_string(), value);
                    }
                }
            }
        }
        input
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PhoneError {
    #[error(transparent)]
    Link(#[from] LinkError),
}

/// Serves a phone opened at `display` until it goes, the captain is gone
/// (`hails` closed) or `stop` is set. Its hello names its seat, which
/// makes it a player and brings it aboard; then it gets the controller of
/// the game on `board`, anew when it changes, and once per tick of the game
/// its controls become input.
pub fn serve(
    mut link: Link,
    display: &str,
    board: &Board,
    seats: &Seats,
    hails: &Sender<Hail>,
    stop: &AtomicBool,
) -> Result<(), PhoneError> {
    let mut ctl: Option<ChannelId> = None;
    let mut state: Option<ChannelId> = None;
    let mut controls: Option<Controls> = None;
    // The controller shown, with the counter of changes it came with.
    let mut shown: Option<(u64, Controller)> = None;
    let mut next = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        let wait = next
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        for happening in link.poll(wait)? {
            match happening {
                Happening::Open { id, label } if label == CONTROL => ctl = Some(id),
                Happening::Open { id, label } if label == INPUT => state = Some(id),
                Happening::Open { .. } => {}
                Happening::Data { id, data } if Some(id) == ctl => {
                    let Ok(FromPhone::Hello { version, seat }) = serde_json::from_slice(&data)
                    else {
                        continue;
                    };
                    let player = seats.take(&seat);
                    let reply = match (version == VERSION, player) {
                        (false, _) => ToPhone::Refused {
                            reason: "this page is out of date: reload it".into(),
                        },
                        (true, None) => ToPhone::Refused {
                            reason: "the page's seat is not one".into(),
                        },
                        (true, Some(player)) => ToPhone::Welcome { player },
                    };
                    send(&mut link, id, &reply)?;
                    let Some(player) = player.filter(|_| version == VERSION) else {
                        continue;
                    };
                    // Aboard once; a second hello changes nothing.
                    if controls.is_none() {
                        println!("gangway: player {player} is aboard at display {display}");
                        controls = Some(Controls::new(player));
                        let aboard = Hail::Aboard {
                            player,
                            display: display.to_string(),
                        };
                        if hails.send(aboard).is_err() {
                            return Ok(());
                        }
                    }
                    // The controller follows the welcome.
                    shown = None;
                }
                Happening::Data { id, data } if Some(id) == state => {
                    if let (Some(controls), Ok(message)) =
                        (controls.as_mut(), serde_json::from_slice::<State>(&data))
                    {
                        controls.receive(message);
                    }
                }
                Happening::Data { .. } => {}
                Happening::Closed(id) if Some(id) == ctl => return Ok(()),
                Happening::Closed(_) => {}
                Happening::Gone => return Ok(()),
            }
        }
        if Instant::now() < next {
            continue;
        }
        next = Instant::now() + Duration::from_secs(1) / board.rate();
        let (Some(controls), Some(ctl)) = (controls.as_mut(), ctl) else {
            continue;
        };
        if shown
            .as_ref()
            .is_none_or(|(seen, _)| *seen != board.changes())
        {
            let posted = board.controller();
            send(&mut link, ctl, &ToPhone::Controller(posted.1.clone()))?;
            shown = Some(posted);
        }
        let controller = &shown.as_ref().expect("shown above").1;
        for event in controls.tick(controller) {
            if hails.send(Hail::Input(event)).is_err() {
                return Ok(());
            }
        }
    }
    Ok(())
}

fn send(link: &mut Link, id: ChannelId, message: &ToPhone) -> Result<(), PhoneError> {
    let text = serde_json::to_vec(message).expect("plain messages encode");
    link.send(id, &text)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::controller::Control;

    fn control(name: &str, kind: Kind, range: [f32; 2]) -> Control {
        Control {
            name: name.into(),
            kind,
            label: String::new(),
            colour: String::new(),
            area: [0.0, 0.0, 10.0, 10.0],
            range,
        }
    }

    /// Buttons `turn` and `go`, slider `sail` from 0 to 1, wheel `rudder`.
    fn controller() -> Controller {
        Controller {
            controls: vec![
                control("turn", Kind::Button, [-1.0, 1.0]),
                control("go", Kind::Button, [-1.0, 1.0]),
                control("sail", Kind::Slider, [0.0, 1.0]),
                control("rudder", Kind::Wheel, [-1.0, 1.0]),
            ],
            ..Controller::default()
        }
    }

    fn state(seq: u64, buttons: &[(&str, u32, bool)], axes: &[(&str, f32)]) -> State {
        State {
            seq,
            buttons: buttons
                .iter()
                .map(|(k, n, h)| (k.to_string(), (*n, *h)))
                .collect(),
            axes: axes.iter().map(|(k, v)| (k.to_string(), *v)).collect(),
        }
    }

    fn events(input: &[Input]) -> Vec<(&str, f32)> {
        input
            .iter()
            .map(|i| (i.control.as_str(), i.value))
            .collect()
    }

    /// Takes `state` and ticks.
    fn tick(controls: &mut Controls, state: State) -> Vec<Input> {
        controls.receive(state);
        controls.tick(&controller())
    }

    #[test]
    fn a_press_for_each_step_and_a_release() {
        let mut controls = Controls::new(3);
        assert!(tick(&mut controls, state(0, &[("turn", 0, false)], &[])).is_empty());
        let input = tick(
            &mut controls,
            state(1, &[("turn", 2, true), ("go", 1, false)], &[]),
        );
        // Controls in the controller's order; go was pressed and let go
        // within the tick.
        assert_eq!(
            events(&input),
            [("turn", 1.0), ("turn", 1.0), ("go", 1.0), ("go", 0.0)]
        );
        assert!(input.iter().all(|i| i.player == 3));
        // Still held: nothing new. Then let go.
        assert!(tick(&mut controls, state(2, &[("turn", 2, true)], &[])).is_empty());
        let input = tick(&mut controls, state(3, &[("turn", 2, false)], &[]));
        assert_eq!(events(&input), [("turn", 0.0)]);
        assert!(tick(&mut controls, state(4, &[("turn", 2, false)], &[])).is_empty());
    }

    #[test]
    fn presses_before_the_first_message_count() {
        let mut controls = Controls::new(1);
        let input = tick(&mut controls, state(5, &[("turn", 1, true)], &[]));
        assert_eq!(events(&input), [("turn", 1.0)]);
    }

    #[test]
    fn once_per_tick_from_the_newest_state() {
        let mut controls = Controls::new(1);
        // Three messages within a tick: the newest counts, no press lost.
        assert!(controls.receive(state(0, &[("turn", 1, true)], &[("sail", 0.2)])));
        assert!(controls.receive(state(1, &[("turn", 2, true)], &[("sail", 0.3)])));
        // 2 was lost; 3 carries all.
        assert!(controls.receive(state(3, &[("turn", 3, false)], &[("sail", 0.4)])));
        assert_eq!(
            events(&controls.tick(&controller())),
            [
                ("turn", 1.0),
                ("turn", 1.0),
                ("turn", 1.0),
                ("turn", 0.0),
                ("sail", 0.4)
            ]
        );
        // No new message: the last state holds, and brings nothing new.
        assert!(controls.tick(&controller()).is_empty());
    }

    #[test]
    fn axes_when_they_change_within_their_range() {
        let mut controls = Controls::new(1);
        let input = tick(
            &mut controls,
            state(0, &[], &[("sail", 2.0), ("rudder", -0.5)]),
        );
        assert_eq!(events(&input), [("sail", 1.0), ("rudder", -0.5)]);
        let input = tick(
            &mut controls,
            state(1, &[], &[("sail", 1.0), ("rudder", -3.0)]),
        );
        assert_eq!(events(&input), [("rudder", -1.0)]);
        let input = tick(
            &mut controls,
            state(2, &[], &[("sail", f32::NAN), ("rudder", -1.0)]),
        );
        assert!(input.is_empty());
    }

    #[test]
    fn controls_not_in_the_controller_bring_nothing() {
        let mut controls = Controls::new(1);
        let input = tick(
            &mut controls,
            state(
                0,
                &[("fire", 1, false), ("sail", 1, false)],
                &[("turn", 1.0)],
            ),
        );
        assert!(input.is_empty(), "{input:?}");
    }

    #[test]
    fn stale_messages_are_not_taken() {
        let mut controls = Controls::new(1);
        assert!(controls.receive(state(5, &[("turn", 1, false)], &[])));
        assert!(!controls.receive(state(4, &[("turn", 3, false)], &[])));
        assert!(!controls.receive(state(5, &[("turn", 3, false)], &[])));
        assert_eq!(controls.tick(&controller()).len(), 2);
    }

    #[test]
    fn a_counter_going_back_is_a_new_start() {
        let mut controls = Controls::new(1);
        tick(&mut controls, state(0, &[("turn", 5, false)], &[]));
        assert!(tick(&mut controls, state(1, &[("turn", 0, false)], &[])).is_empty());
        assert_eq!(
            events(&tick(&mut controls, state(2, &[("turn", 1, false)], &[]))),
            [("turn", 1.0), ("turn", 0.0)]
        );
    }

    #[test]
    fn limits() {
        let mut controls = Controls::new(1);
        let input = tick(&mut controls, state(0, &[("turn", 1000, true)], &[]));
        assert_eq!(input.len(), MAX_PRESSES as usize);
        let long = "x".repeat(MAX_NAME + 1);
        assert!(!controls.receive(state(1, &[(&long, 1, false)], &[])));
        assert!(!controls.receive(state(1, &[], &[(&long, 1.0)])));
        let names: Vec<String> = (0..=MAX_CONTROLS).map(|i| format!("b{i}")).collect();
        let many: Vec<(&str, u32, bool)> = names.iter().map(|k| (k.as_str(), 1, false)).collect();
        assert!(!controls.receive(state(2, &many, &[])));
    }

    #[test]
    fn messages_as_the_page_writes_them() {
        assert_eq!(
            serde_json::from_str::<FromPhone>(r#"{"hello":{"version":1,"seat":"abc"}}"#).unwrap(),
            FromPhone::Hello {
                version: 1,
                seat: "abc".into()
            }
        );
        assert!(serde_json::from_str::<FromPhone>(r#"{"hello":{"version":1}}"#).is_err());
        assert_eq!(
            serde_json::to_string(&ToPhone::Welcome { player: 2 }).unwrap(),
            r#"{"welcome":{"player":2}}"#
        );
        assert!(
            serde_json::to_string(&ToPhone::Controller(Controller::default()))
                .unwrap()
                .starts_with(r#"{"controller":{"orientation":"landscape""#)
        );
        assert_eq!(
            serde_json::from_str::<State>(
                r#"{"seq":4,"buttons":{"turn":[1,true]},"axes":{"sail":0.5}}"#
            )
            .unwrap(),
            state(4, &[("turn", 1, true)], &[("sail", 0.5)])
        );
        assert_eq!(
            serde_json::from_str::<State>(r#"{"seq":4}"#).unwrap(),
            state(4, &[], &[])
        );
        assert!(serde_json::from_str::<State>(r#"{"buttons":{}}"#).is_err());
        assert!(serde_json::from_str::<State>(r#"{"seq":1,"buttons":{"turn":1}}"#).is_err());
        assert!(
            serde_json::from_str::<State>(r#"{"seq":1,"buttons":{"turn":[-1,false]}}"#).is_err()
        );
    }
}
