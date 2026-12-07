//! A game's controller: the controls its players get on their phones, as the
//! manifest describes them (ADR 18). The web app draws them; no code of the
//! game runs on the phones.
//!
//! The same description goes from the helm to the captain, on to gangway
//! (postcard) and to the phones (JSON). Specified in
//! `docs/games/interface.md`.

use serde::{Deserialize, Serialize};

/// Controls in a controller, at most.
pub const MAX_CONTROLS: usize = 16;

/// The longest name of a control, in bytes.
pub const MAX_NAME: usize = 32;

/// The longest label of a control, in characters.
pub const MAX_LABEL: usize = 32;

/// How the phone is held.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Orientation {
    #[default]
    Landscape,
    Portrait,
}

/// What a control does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Pressed and released: value 1 for each press, 0 when let go.
    Button,
    /// Stays where it is left, within its range.
    Slider,
    /// The phone turned like a steering wheel, from −1 (left) to 1
    /// (right); a slider where the phone has no sensor.
    Wheel,
}

/// One control.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    /// The name the game sees in its input.
    pub name: String,
    pub kind: Kind,
    /// Shown on the control.
    #[serde(default)]
    pub label: String,
    /// `#rgb` or `#rrggbb`; the web app's own when empty.
    #[serde(default)]
    pub colour: String,
    /// Where it is on the screen: x, y, width and height in percent.
    pub area: [f32; 4],
    /// A slider's lowest and highest value.
    #[serde(default = "full")]
    pub range: [f32; 2],
}

fn full() -> [f32; 2] {
    [-1.0, 1.0]
}

/// The controls of a game, none when it describes none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Controller {
    #[serde(default)]
    pub orientation: Orientation,
    #[serde(default)]
    pub controls: Vec<Control>,
}

impl Controller {
    /// Checks the description: at most [`MAX_CONTROLS`] controls with plain,
    /// distinct names, short labels, colours as `#rgb` or `#rrggbb`, areas
    /// on the screen, ranges from low to high.
    pub fn check(&self) -> Result<(), String> {
        if self.controls.len() > MAX_CONTROLS {
            return Err(format!("more than {MAX_CONTROLS} controls"));
        }
        for (i, control) in self.controls.iter().enumerate() {
            let name = &control.name;
            let plain = !name.is_empty()
                && name.len() <= MAX_NAME
                && name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
            if !plain {
                return Err(format!(
                    "control name {name:?}: letters, digits, _ and -, 1 to {MAX_NAME} of them"
                ));
            }
            if self.controls[..i].iter().any(|c| &c.name == name) {
                return Err(format!("control {name:?} is there twice"));
            }
            let fail = |what: &str| Err(format!("control {name:?}: {what}"));
            if control.label.chars().count() > MAX_LABEL {
                return fail(&format!("label longer than {MAX_LABEL} characters"));
            }
            if !colour(&control.colour) {
                return fail("colour is not #rgb or #rrggbb");
            }
            let [x, y, w, h] = control.area;
            let on_screen = control.area.iter().all(|v| v.is_finite())
                && x >= 0.0
                && y >= 0.0
                && w > 0.0
                && h > 0.0
                && x + w <= 100.0
                && y + h <= 100.0;
            if !on_screen {
                return fail("area is not within the screen, [x, y, width, height] in percent");
            }
            let [low, high] = control.range;
            if !(low.is_finite() && high.is_finite() && low < high) {
                return fail("range is not [low, high]");
            }
        }
        Ok(())
    }

    /// The control called `name`.
    pub fn control(&self, name: &str) -> Option<&Control> {
        self.controls.iter().find(|c| c.name == name)
    }
}

/// Whether `text` is empty, `#rgb` or `#rrggbb`.
fn colour(text: &str) -> bool {
    let Some(hex) = text.strip_prefix('#') else {
        return text.is_empty();
    };
    matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{read_frame, write_frame};

    fn button(name: &str) -> Control {
        Control {
            name: name.into(),
            kind: Kind::Button,
            label: "Fire".into(),
            colour: "#c33".into(),
            area: [0.0, 50.0, 30.0, 50.0],
            range: full(),
        }
    }

    fn with(controls: Vec<Control>) -> Controller {
        Controller {
            orientation: Orientation::Landscape,
            controls,
        }
    }

    #[test]
    fn a_good_controller_passes() {
        let mut slider = button("sail");
        slider.kind = Kind::Slider;
        slider.range = [0.0, 1.0];
        slider.colour = "#12abEF".into();
        let mut wheel = button("rudder");
        wheel.kind = Kind::Wheel;
        wheel.colour = String::new();
        wheel.area = [30.0, 0.0, 70.0, 100.0];
        let controller = with(vec![button("port"), slider, wheel]);
        assert_eq!(controller.check(), Ok(()));
        assert_eq!(controller.control("sail").unwrap().range, [0.0, 1.0]);
        assert!(controller.control("mast").is_none());
        assert_eq!(Controller::default().check(), Ok(()));
    }

    #[test]
    fn bad_controllers_fail() {
        let bad = |change: fn(&mut Control)| {
            let mut control = button("port");
            change(&mut control);
            with(vec![control]).check().is_err()
        };
        assert!(bad(|c| c.name = String::new()));
        assert!(bad(|c| c.name = "a b".into()));
        assert!(bad(|c| c.name = "x".repeat(MAX_NAME + 1)));
        assert!(bad(|c| c.label = "x".repeat(MAX_LABEL + 1)));
        assert!(bad(|c| c.colour = "red".into()));
        assert!(bad(|c| c.colour = "#12345".into()));
        assert!(bad(|c| c.colour = "#ggg".into()));
        assert!(bad(|c| c.area = [-1.0, 0.0, 10.0, 10.0]));
        assert!(bad(|c| c.area = [95.0, 0.0, 10.0, 10.0]));
        assert!(bad(|c| c.area = [0.0, 0.0, 0.0, 10.0]));
        assert!(bad(|c| c.area = [0.0, f32::NAN, 10.0, 10.0]));
        assert!(bad(|c| c.range = [1.0, 1.0]));
        assert!(bad(|c| c.range = [0.0, f32::INFINITY]));
        // A label of 32 characters that are not all one byte is fine.
        let mut wide = button("port");
        wide.label = "ä".repeat(MAX_LABEL);
        assert_eq!(with(vec![wide]).check(), Ok(()));
        assert!(with(vec![button("a"), button("a")]).check().is_err());
        let many = (0..=MAX_CONTROLS)
            .map(|i| button(&format!("b{i}")))
            .collect();
        assert!(with(many).check().is_err());
    }

    #[test]
    fn survives_postcard_and_json() {
        let mut slider = button("sail");
        slider.kind = Kind::Slider;
        let controller = Controller {
            orientation: Orientation::Portrait,
            controls: vec![button("port"), slider],
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &controller).unwrap();
        assert_eq!(
            read_frame::<Controller>(&mut &wire[..]).unwrap(),
            Some(controller.clone())
        );
        let json = serde_json::to_string(&controller).unwrap();
        assert!(json.contains(r#""orientation":"portrait""#), "{json}");
        assert!(json.contains(r#""kind":"slider""#), "{json}");
        assert_eq!(
            serde_json::from_str::<Controller>(&json).unwrap(),
            controller
        );
    }
}
