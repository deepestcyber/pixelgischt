//! A game's controller: the layouts of controls its players get on their
//! phones, as the manifest describes them, and what the game shows on them
//! while it runs (ADRs 18 and 22). The web app draws them; no code of the
//! game runs on the phones.
//!
//! The same description goes from the helm to the captain, on to gangway
//! (postcard) and to the phones (JSON). Specified in
//! `docs/games/interface.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Layouts in a controller, at most.
pub const MAX_LAYOUTS: usize = 8;

/// Controls in a layout, at most.
pub const MAX_CONTROLS: usize = 16;

/// The longest name of a control or a layout, in bytes.
pub const MAX_NAME: usize = 32;

/// The longest label of a control, in characters.
pub const MAX_LABEL: usize = 32;

/// The longest text a game shows, in characters.
pub const MAX_TEXT: usize = 256;

/// Items in a list, at most.
pub const MAX_ITEMS: usize = 64;

/// Bytes of the images a game shows on the phones, at most, together.
pub const MAX_PICTURES: usize = 256 * 1024;

/// The longest cooldown, in seconds.
pub const MAX_COOLDOWN: f32 = 3600.0;

/// The input control that tells the game whether a player's phone has a
/// motion sensor: 1 when it has, 0 when not. No control may be called so.
pub const MOTION: &str = "motion";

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
    /// Stays where it is left, within its range; with `spring`, goes back
    /// to the middle when let go.
    Slider,
    /// The phone turned like a steering wheel, from −1 (left) to 1
    /// (right); needs a motion sensor.
    Wheel,
    /// Two halves: −1 while the left is held, 1 while the right, else 0.
    Rocker,
    /// Shows a text the game sets.
    Text,
    /// Shows a bar filled from 0 to 1, as the game sets it.
    Bar,
    /// Shows an arrow pointing in a direction the game sets, in degrees
    /// clockwise from up.
    Direction,
    /// Shows a list of items, each with a picture, a text and a colour.
    List,
    /// Shows one frame of one of the game's images.
    Image,
}

/// What the controls of a name have in common across layouts: a name means
/// the same in each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Button,
    /// Slider, wheel, rocker: a value that stands.
    Axis,
    /// A kind that only shows.
    Output(Kind),
}

impl Kind {
    pub fn class(self) -> Class {
        match self {
            Kind::Button => Class::Button,
            Kind::Slider | Kind::Wheel | Kind::Rocker => Class::Axis,
            other => Class::Output(other),
        }
    }

    /// Whether the player works it, rather than only looking at it.
    pub fn input(self) -> bool {
        !matches!(self.class(), Class::Output(_))
    }
}

/// One control.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Control {
    /// The name the game sees in its input and sets values by.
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
    /// A slider that goes back to the middle when let go.
    #[serde(default)]
    pub spring: bool,
}

fn full() -> [f32; 2] {
    [-1.0, 1.0]
}

impl Control {
    /// The lowest and highest value of an axis.
    pub fn bounds(&self) -> [f32; 2] {
        match self.kind {
            Kind::Slider => self.range,
            _ => full(),
        }
    }
}

/// One layout: the controls the phone shows at a time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub name: String,
    pub orientation: Orientation,
    /// The layout a phone without a motion sensor gets in place of this
    /// one, which has a wheel.
    pub fallback: Option<String>,
    pub controls: Vec<Control>,
}

impl Layout {
    /// Whether the layout has a control that needs a motion sensor.
    pub fn needs_motion(&self) -> bool {
        self.controls.iter().any(|c| c.kind == Kind::Wheel)
    }

    /// The control called `name`.
    pub fn control(&self, name: &str) -> Option<&Control> {
        self.controls.iter().find(|c| c.name == name)
    }
}

/// The layouts of a game, the first where every player starts; none when it
/// describes none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Controller {
    pub layouts: Vec<Layout>,
}

impl Controller {
    /// Checks the description: at most [`MAX_LAYOUTS`] layouts with plain,
    /// distinct names, fallbacks that are other layouts without a wheel; in
    /// each at most [`MAX_CONTROLS`] controls with plain, distinct names,
    /// short labels, colours as `#rgb` or `#rrggbb`, areas on the screen,
    /// ranges from low to high; a name of the same class in every layout.
    pub fn check(&self) -> Result<(), String> {
        if self.layouts.len() > MAX_LAYOUTS {
            return Err(format!("more than {MAX_LAYOUTS} layouts"));
        }
        let mut classes: BTreeMap<&str, Class> = BTreeMap::new();
        for (i, layout) in self.layouts.iter().enumerate() {
            let name = &layout.name;
            if !plain(name) {
                return Err(format!(
                    "layout name {name:?}: letters, digits, _ and -, 1 to {MAX_NAME} of them"
                ));
            }
            if self.layouts[..i].iter().any(|l| &l.name == name) {
                return Err(format!("layout {name:?} is there twice"));
            }
            if let Some(fallback) = &layout.fallback {
                match self.layout(fallback) {
                    _ if fallback == name => {
                        return Err(format!("layout {name:?} falls back to itself"));
                    }
                    None => {
                        return Err(format!(
                            "layout {name:?} falls back to {fallback:?}, which is not there"
                        ));
                    }
                    Some(other) if other.needs_motion() => {
                        return Err(format!(
                            "layout {name:?} falls back to {fallback:?}, which has a wheel too"
                        ));
                    }
                    Some(_) => {}
                }
            }
            check_controls(layout).map_err(|e| format!("layout {name:?}: {e}"))?;
            for control in &layout.controls {
                let class = control.kind.class();
                match classes.insert(&control.name, class) {
                    Some(before) if before != class => {
                        return Err(format!(
                            "control {:?} is of another kind in layout {name:?} than before",
                            control.name
                        ));
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    /// The layout called `name`.
    pub fn layout(&self, name: &str) -> Option<&Layout> {
        self.layouts.iter().find(|l| l.name == name)
    }

    /// The first control called `name`, in any layout.
    pub fn control(&self, name: &str) -> Option<&Control> {
        self.layouts.iter().find_map(|l| l.control(name))
    }
}

fn check_controls(layout: &Layout) -> Result<(), String> {
    if layout.controls.len() > MAX_CONTROLS {
        return Err(format!("more than {MAX_CONTROLS} controls"));
    }
    for (i, control) in layout.controls.iter().enumerate() {
        let name = &control.name;
        if !plain(name) {
            return Err(format!(
                "control name {name:?}: letters, digits, _ and -, 1 to {MAX_NAME} of them"
            ));
        }
        if name == MOTION {
            return Err(format!("no control may be called {MOTION:?}"));
        }
        if layout.controls[..i].iter().any(|c| &c.name == name) {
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
        if control.spring && control.kind != Kind::Slider {
            return fail("only a slider springs");
        }
    }
    Ok(())
}

/// Whether `name` is 1 to [`MAX_NAME`] letters, digits, `_` and `-`.
pub fn plain(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Whether `text` is empty, `#rgb` or `#rrggbb`.
pub fn colour(text: &str) -> bool {
    let Some(hex) = text.strip_prefix('#') else {
        return text.is_empty();
    };
    matches!(hex.len(), 3 | 6) && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

/// An image of the game the phones may show: its PNG file as it is, with
/// its frames side by side.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    pub name: String,
    pub frames: u32,
    pub png: Vec<u8>,
}

/// What a control shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Value {
    /// A bar's fill, a direction's degrees.
    Number(f32),
    Text(String),
    Image(Item),
    List(Vec<Item>),
}

/// A picture with a text, in a list or alone; the picture's name empty for
/// none.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub image: String,
    pub frame: u32,
    pub text: String,
    pub colour: String,
}

/// A wait on a control, `seconds` long from when it was set; `n` tells one
/// from the next.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cooldown {
    pub seconds: f32,
    pub n: u64,
}

/// What the game set on a control; what it did not set is `None`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub value: Option<Value>,
    pub shown: Option<bool>,
    pub enabled: Option<bool>,
    pub cooldown: Option<Cooldown>,
}

impl Setting {
    /// Takes what `other` sets.
    pub fn merge(&mut self, other: &Setting) {
        if other.value.is_some() {
            self.value.clone_from(&other.value);
        }
        if other.shown.is_some() {
            self.shown = other.shown;
        }
        if other.enabled.is_some() {
            self.enabled = other.enabled;
        }
        if other.cooldown.is_some() {
            self.cooldown = other.cooldown;
        }
    }

    /// Forgets what `other` sets.
    fn forget(&mut self, other: &Setting) {
        if other.value.is_some() {
            self.value = None;
        }
        if other.shown.is_some() {
            self.shown = None;
        }
        if other.enabled.is_some() {
            self.enabled = None;
        }
        if other.cooldown.is_some() {
            self.cooldown = None;
        }
    }

    /// Whether nothing is set.
    pub fn is_empty(&self) -> bool {
        *self == Setting::default()
    }

    /// Whether the player can work the control: shown and enabled.
    pub fn usable(&self) -> bool {
        self.shown != Some(false) && self.enabled != Some(false)
    }
}

/// What a game changes on its players' controllers while it runs; for one
/// player, or with `player` `None` for everyone, also those who come later.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Change {
    /// Shows the layout called `name`.
    Layout { player: Option<u32>, name: String },
    /// Sets what `setting` sets on control `control`.
    Set {
        player: Option<u32>,
        control: String,
        setting: Setting,
    },
}

/// What the game set on its players' controllers, from its start: the
/// layouts and settings for everyone, and those for single players. What is
/// set for everyone overrides what was set for single players before.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Rig {
    pub layout: Option<String>,
    pub layouts: BTreeMap<u32, String>,
    pub settings: BTreeMap<String, Setting>,
    pub players: BTreeMap<u32, BTreeMap<String, Setting>>,
}

impl Rig {
    pub fn apply(&mut self, change: &Change) {
        match change {
            Change::Layout { player: None, name } => {
                self.layout = Some(name.clone());
                self.layouts.clear();
            }
            Change::Layout {
                player: Some(player),
                name,
            } => {
                self.layouts.insert(*player, name.clone());
            }
            Change::Set {
                player: None,
                control,
                setting,
            } => {
                self.settings
                    .entry(control.clone())
                    .or_default()
                    .merge(setting);
                for settings in self.players.values_mut() {
                    if let Some(own) = settings.get_mut(control) {
                        own.forget(setting);
                        if own.is_empty() {
                            settings.remove(control);
                        }
                    }
                }
                self.players.retain(|_, s| !s.is_empty());
            }
            Change::Set {
                player: Some(player),
                control,
                setting,
            } => {
                self.players
                    .entry(*player)
                    .or_default()
                    .entry(control.clone())
                    .or_default()
                    .merge(setting);
            }
        }
    }

    /// The name of the layout `player` is to see, before any fallback: their
    /// own, else everyone's, else the first of `controller`.
    pub fn layout_of<'a>(&'a self, player: u32, controller: &'a Controller) -> Option<&'a str> {
        self.layouts
            .get(&player)
            .or(self.layout.as_ref())
            .map(String::as_str)
            .or_else(|| controller.layouts.first().map(|l| l.name.as_str()))
    }

    /// The settings for `player`: everyone's, with their own over them.
    pub fn settings_of(&self, player: u32) -> BTreeMap<String, Setting> {
        let mut settings = self.settings.clone();
        for (control, own) in self.players.get(&player).into_iter().flatten() {
            settings.entry(control.clone()).or_default().merge(own);
        }
        settings
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::{read_frame, write_frame};

    fn control(name: &str, kind: Kind) -> Control {
        Control {
            name: name.into(),
            kind,
            label: "Fire".into(),
            colour: "#c33".into(),
            area: [0.0, 50.0, 30.0, 50.0],
            range: full(),
            spring: false,
        }
    }

    fn layout(name: &str, controls: Vec<Control>) -> Layout {
        Layout {
            name: name.into(),
            orientation: Orientation::Landscape,
            fallback: None,
            controls,
        }
    }

    fn with(controls: Vec<Control>) -> Controller {
        Controller {
            layouts: vec![layout("main", controls)],
        }
    }

    #[test]
    fn a_good_controller_passes() {
        let mut slider = control("sail", Kind::Slider);
        slider.range = [0.0, 1.0];
        slider.colour = "#12abEF".into();
        slider.spring = true;
        let mut wheel = control("rudder", Kind::Wheel);
        wheel.colour = String::new();
        wheel.area = [30.0, 0.0, 70.0, 100.0];
        let mut battle = layout(
            "battle",
            vec![
                control("port", Kind::Button),
                slider,
                wheel,
                control("hull", Kind::Bar),
            ],
        );
        battle.fallback = Some("touch".into());
        let touch = layout(
            "touch",
            vec![
                control("port", Kind::Button),
                control("rudder", Kind::Rocker),
                control("players", Kind::List),
            ],
        );
        let controller = Controller {
            layouts: vec![battle, touch],
        };
        assert_eq!(controller.check(), Ok(()));
        assert_eq!(controller.control("sail").unwrap().bounds(), [0.0, 1.0]);
        assert_eq!(controller.control("rudder").unwrap().bounds(), [-1.0, 1.0]);
        assert!(controller.control("mast").is_none());
        assert!(controller.layout("battle").unwrap().needs_motion());
        assert!(!controller.layout("touch").unwrap().needs_motion());
        assert_eq!(Controller::default().check(), Ok(()));
    }

    #[test]
    fn bad_controls_fail() {
        let bad = |change: fn(&mut Control)| {
            let mut c = control("port", Kind::Button);
            change(&mut c);
            with(vec![c]).check().is_err()
        };
        assert!(bad(|c| c.name = String::new()));
        assert!(bad(|c| c.name = "a b".into()));
        assert!(bad(|c| c.name = "x".repeat(MAX_NAME + 1)));
        assert!(bad(|c| c.name = MOTION.into()));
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
        assert!(bad(|c| c.spring = true));
        // A label of 32 characters that are not all one byte is fine.
        let mut wide = control("port", Kind::Button);
        wide.label = "ä".repeat(MAX_LABEL);
        assert_eq!(with(vec![wide]).check(), Ok(()));
        let twice = vec![control("a", Kind::Button), control("a", Kind::Button)];
        assert!(with(twice).check().is_err());
        let many = (0..=MAX_CONTROLS)
            .map(|i| control(&format!("b{i}"), Kind::Button))
            .collect();
        assert!(with(many).check().is_err());
    }

    #[test]
    fn bad_layouts_fail() {
        let check = |layouts: Vec<Layout>| Controller { layouts }.check();
        let wheel = || layout("wheel", vec![control("rudder", Kind::Wheel)]);
        let falls = |to: &str| {
            let mut l = wheel();
            l.fallback = Some(to.into());
            l
        };
        assert!(check(vec![layout("a b", vec![])]).is_err());
        assert!(check(vec![layout("a", vec![]), layout("a", vec![])]).is_err());
        assert!(check(vec![falls("wheel")]).is_err());
        assert!(check(vec![falls("none")]).is_err());
        let mut other = wheel();
        other.name = "other".into();
        assert!(check(vec![falls("other"), other]).is_err());
        assert_eq!(check(vec![falls("plain"), layout("plain", vec![])]), Ok(()));
        // A name is of one class in every layout.
        let a = layout("a", vec![control("x", Kind::Button)]);
        let b = layout("b", vec![control("x", Kind::Slider)]);
        assert!(check(vec![a.clone(), b]).is_err());
        let c = layout("c", vec![control("x", Kind::Bar)]);
        assert!(check(vec![a, c]).is_err());
        let many = (0..=MAX_LAYOUTS)
            .map(|i| layout(&format!("l{i}"), vec![]))
            .collect();
        assert!(check(many).is_err());
    }

    #[test]
    fn survives_postcard_and_json() {
        let mut slider = control("sail", Kind::Slider);
        slider.spring = true;
        let mut first = layout("main", vec![control("port", Kind::Button), slider]);
        first.orientation = Orientation::Portrait;
        first.fallback = Some("touch".into());
        let controller = Controller {
            layouts: vec![first, layout("touch", vec![control("hull", Kind::Bar)])],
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
        assert!(json.contains(r#""fallback":null"#), "{json}");
        assert_eq!(
            serde_json::from_str::<Controller>(&json).unwrap(),
            controller
        );
        let setting = Setting {
            value: Some(Value::List(vec![Item {
                image: "ship".into(),
                frame: 2,
                text: "Anna".into(),
                colour: "#c33".into(),
            }])),
            shown: None,
            enabled: Some(false),
            cooldown: Some(Cooldown { seconds: 2.5, n: 7 }),
        };
        let mut wire = Vec::new();
        write_frame(&mut wire, &setting).unwrap();
        assert_eq!(
            read_frame::<Setting>(&mut &wire[..]).unwrap(),
            Some(setting.clone())
        );
        let json = serde_json::to_string(&setting).unwrap();
        assert!(
            json.starts_with(r#"{"value":{"list":[{"image":"ship","frame":2"#),
            "{json}"
        );
        let json = serde_json::to_string(&Value::Number(0.5)).unwrap();
        assert_eq!(json, r#"{"number":0.5}"#);
    }

    fn set(player: Option<u32>, control: &str, setting: Setting) -> Change {
        Change::Set {
            player,
            control: control.into(),
            setting,
        }
    }

    fn number(v: f32) -> Setting {
        Setting {
            value: Some(Value::Number(v)),
            ..Setting::default()
        }
    }

    fn hidden() -> Setting {
        Setting {
            shown: Some(false),
            ..Setting::default()
        }
    }

    #[test]
    fn the_rig_keeps_what_was_set_last() {
        let controller = Controller {
            layouts: vec![layout("lobby", vec![]), layout("battle", vec![])],
        };
        let mut rig = Rig::default();
        assert_eq!(rig.layout_of(1, &controller), Some("lobby"));
        assert_eq!(rig.layout_of(1, &Controller::default()), None);
        rig.apply(&Change::Layout {
            player: Some(2),
            name: "battle".into(),
        });
        assert_eq!(rig.layout_of(1, &controller), Some("lobby"));
        assert_eq!(rig.layout_of(2, &controller), Some("battle"));
        // Everyone's layout overrides single players'.
        rig.apply(&Change::Layout {
            player: None,
            name: "lobby".into(),
        });
        assert_eq!(rig.layout_of(2, &controller), Some("lobby"));

        rig.apply(&set(None, "hull", number(1.0)));
        rig.apply(&set(Some(2), "hull", number(0.5)));
        rig.apply(&set(Some(2), "hull", hidden()));
        assert_eq!(rig.settings_of(1)["hull"], number(1.0));
        let mut own = number(0.5);
        own.shown = Some(false);
        assert_eq!(rig.settings_of(2)["hull"], own);
        // Everyone's value overrides player 2's; their hiding stays.
        rig.apply(&set(None, "hull", number(0.8)));
        let mut own = number(0.8);
        own.shown = Some(false);
        assert_eq!(rig.settings_of(2)["hull"], own);
        rig.apply(&set(None, "hull", hidden()));
        assert!(rig.players.is_empty(), "{rig:?}");
        assert!(!rig.settings_of(2)["hull"].usable());
    }
}
