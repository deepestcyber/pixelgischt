//! A game: its Luau script in a sandbox, with the interface of
//! `docs/games/interface.md` as the global `pg`.
//!
//! The script sees no files, no network and no operating system. `require`
//! loads only the game's own scripts. Every call into the script has a time
//! limit, and the whole script a memory limit (ADR 13).

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{
    AnyUserData, Function, Lua, LuaOptions, StdLib, Table, UserData, UserDataFields,
    UserDataMethods, Value, VmState,
};
use pixelgischt::controller::{
    self, Change, Controller, Cooldown, Item, Kind, MOTION, Picture as Phone, Setting,
};
use pixelgischt::game::{Event, Input, JoinCode, Outcome, Player as Seat, Weights};
use pixelgischt::protocol::{End, MAX_CELLS, Order};
use pixelgischt::settings::Chosen;
use pixelgischt::stats::Numbers;
use pixelgischt::telemetry::Reach;
use pixelgischt::{Image, ImageError};

use crate::deck::{Deck, Light, Limits, Picture, Spec};
use pixelgischt::manifest::{self, JOIN_IMAGE, Manifest, ManifestError, SettingValue};

/// How long one call into the script may take.
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    /// For loading the script and its `start`.
    pub start: Duration,
    /// For each `tick`.
    pub tick: Duration,
    /// Memory for the script, in bytes.
    pub memory: usize,
    pub deck: Limits,
}

impl Default for Budget {
    fn default() -> Budget {
        Budget {
            start: Duration::from_secs(2),
            tick: Duration::from_millis(100),
            memory: 64 << 20,
            deck: Limits::default(),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum GameError {
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    #[error("{0}")]
    Script(#[from] mlua::Error),
    #[error("the script must return a table with a function `tick`")]
    NoTick,
    #[error("the join code from the captain: {0}")]
    Join(ImageError),
}

/// What a game starts with: the display's size, the captain's time `t` at
/// which it starts, the players seated in it, the settings chosen in its
/// lobby, the crew's numbers, and for the figurehead its display's join
/// code (ADR 45), as [`pixelgischt::game::Command::Start`] says.
#[derive(Clone, Copy, Debug)]
pub struct Start<'a> {
    pub size: (u32, u32),
    pub t: u64,
    pub players: &'a [Seat],
    pub settings: &'a Chosen,
    pub crew: Numbers,
    pub join: Option<&'a JoinCode>,
}

/// A sprite as the script holds it.
struct Sprite {
    id: u32,
    deck: Rc<RefCell<Deck>>,
}

impl UserData for Sprite {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method(
            "move",
            |_, s, (x, y, vx, vy): (f64, f64, Option<f64>, Option<f64>)| {
                let steered =
                    s.deck
                        .borrow_mut()
                        .steer(s.id, x, y, vx.unwrap_or(0.0), vy.unwrap_or(0.0));
                steered.map_err(mlua::Error::external)
            },
        );
        methods.add_method("frame", |_, s, frame: i64| {
            s.deck
                .borrow_mut()
                .frame(s.id, frame)
                .map_err(mlua::Error::external)
        });
        methods.add_method("animate", |_, s, (fps, end): (f64, Option<String>)| {
            let end = match end.as_deref() {
                None | Some("remove") => End::Remove,
                Some("loop") => End::Loop,
                Some("hold") => End::Hold,
                Some("drop") => End::Drop,
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "an animation ends with \"remove\", \"loop\", \"hold\" or \"drop\", \
                         not {other:?}"
                    )));
                }
            };
            s.deck
                .borrow_mut()
                .animate(s.id, fps, end)
                .map_err(mlua::Error::external)
        });
        methods.add_method("expire", |_, s, (seconds, how): (f64, Option<String>)| {
            let drop = match how.as_deref() {
                None | Some("remove") => false,
                Some("drop") => true,
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "a sprite expires with \"remove\" or \"drop\", not {other:?}"
                    )));
                }
            };
            s.deck
                .borrow_mut()
                .expire(s.id, seconds, drop)
                .map_err(mlua::Error::external)
        });
        methods.add_method("remove", |_, s, ()| {
            s.deck
                .borrow_mut()
                .remove(s.id)
                .map_err(mlua::Error::external)
        });
        // Two values, x and y; nil for a sprite that is gone.
        methods.add_method("position", |_, s, ()| {
            Ok(match s.deck.borrow().position(s.id) {
                Some((x, y)) => (Some(x), Some(y)),
                None => (None, None),
            })
        });
        methods.add_method("alive", |_, s, ()| Ok(s.deck.borrow().alive(s.id)));
        methods.add_method("id", |_, s, ()| Ok(s.id));
    }
}

/// A lantern as the script holds it.
struct Lantern {
    id: u32,
    deck: Rc<RefCell<Deck>>,
}

impl UserData for Lantern {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method(
            "move",
            |_, l, (x, y, vx, vy): (f64, f64, Option<f64>, Option<f64>)| {
                let steered = l.deck.borrow_mut().steer_lantern(
                    l.id,
                    x,
                    y,
                    vx.unwrap_or(0.0),
                    vy.unwrap_or(0.0),
                );
                steered.map_err(mlua::Error::external)
            },
        );
        methods.add_method("strength", |_, l, strength: f64| {
            l.deck
                .borrow_mut()
                .strength(l.id, strength)
                .map_err(mlua::Error::external)
        });
        methods.add_method("expire", |_, l, seconds: f64| {
            l.deck
                .borrow_mut()
                .expire_lantern(l.id, seconds)
                .map_err(mlua::Error::external)
        });
        methods.add_method("remove", |_, l, ()| {
            l.deck
                .borrow_mut()
                .douse(l.id)
                .map_err(mlua::Error::external)
        });
        methods.add_method("alive", |_, l, ()| Ok(l.deck.borrow().burns(l.id)));
    }
}

/// The map as the script holds it: whichever map is laid now.
struct Chart {
    deck: Rc<RefCell<Deck>>,
}

impl UserData for Chart {
    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method(
            "set",
            |_, m, (column, row, frame): (i64, i64, Option<i64>)| {
                m.deck
                    .borrow_mut()
                    .set_tile(column, row, frame.unwrap_or(-1))
                    .map_err(mlua::Error::external)
            },
        );
        methods.add_method("get", |_, m, (column, row): (i64, i64)| {
            Ok(m.deck.borrow().tile(column, row))
        });
    }
}

/// Changes to the controllers in one call, at most.
pub const MAX_CHANGES: usize = 1000;

/// What the game changes on its players' controllers, and what it knows
/// of their phones.
struct Panel {
    controller: Controller,
    /// The images the phones may show, with their frames.
    pictures: HashMap<String, u32>,
    /// Changes of the current call.
    changes: Vec<Change>,
    /// Whether a player's phone has a motion sensor, as its input said.
    motion: HashMap<u32, bool>,
    /// Cooldowns set so far.
    cooldowns: u64,
    /// The players seated, by number, with their names.
    players: BTreeMap<u32, String>,
    /// How many players wait for a seat (ADR 25).
    waiting: u32,
    /// The crew's numbers as the captain last counted them (ADR 41).
    crew: Numbers,
    /// The players the game lets go in the current call.
    leaving: Vec<u32>,
    /// How the game ended, once the script said so.
    over: Option<Outcome>,
}

type Shared = Rc<RefCell<Panel>>;

impl Panel {
    fn change(&mut self, change: Change) -> mlua::Result<()> {
        if self.changes.len() >= MAX_CHANGES {
            return Err(mlua::Error::runtime(format!(
                "more than {MAX_CHANGES} changes to the controllers in one call"
            )));
        }
        self.changes.push(change);
        Ok(())
    }

    /// `pg.over(text)` or `pg.over{ text = …, list = { items } }`.
    fn over(&mut self, value: Value) -> mlua::Result<()> {
        let fail = |what: &str| Err(mlua::Error::runtime(format!("pg.over: {what}")));
        let (text, list) = match value {
            Value::Nil => (None, None),
            Value::String(s) => (Some(s.to_str()?.to_string()), None),
            Value::Table(t) => (
                t.get::<Option<String>>("text")?,
                t.get::<Option<Table>>("list")?,
            ),
            _ => return fail("takes a text or { text, list }"),
        };
        let text = text.unwrap_or_default();
        if text.chars().count() > controller::MAX_TEXT {
            return fail(&format!(
                "a text of more than {} characters",
                controller::MAX_TEXT
            ));
        }
        let mut items = Vec::new();
        if let Some(list) = list {
            for item in list.sequence_values::<Table>() {
                items.push(self.read_item(&item?)?);
            }
        }
        if items.len() > controller::MAX_ITEMS {
            return fail(&format!(
                "a list of more than {} items",
                controller::MAX_ITEMS
            ));
        }
        self.over = Some(Outcome { text, items });
        Ok(())
    }

    fn layout(&mut self, player: Option<u32>, name: String) -> mlua::Result<()> {
        if self.controller.layout(&name).is_none() {
            return Err(mlua::Error::runtime(format!(
                "the controller has no layout {name:?}"
            )));
        }
        self.change(Change::Layout { player, name })
    }

    fn set(&mut self, lua: &Lua, player: Option<u32>, values: Table) -> mlua::Result<()> {
        // By name: a table's order is not the script's.
        let mut pairs = values
            .pairs::<String, Value>()
            .collect::<mlua::Result<Vec<_>>>()?;
        pairs.sort_by(|a, b| a.0.cmp(&b.0));
        for (control, value) in pairs {
            let setting = self.setting(lua, &control, value)?;
            self.change(Change::Set {
                player,
                control,
                setting,
            })?;
        }
        Ok(())
    }

    /// What `value` sets on control `name`: a value, or a table of `value`,
    /// `shown`, `enabled` and `cooldown`.
    fn setting(&mut self, lua: &Lua, name: &str, value: Value) -> mlua::Result<Setting> {
        let kind = self
            .controller
            .control(name)
            .ok_or_else(|| mlua::Error::runtime(format!("the controller has no control {name:?}")))?
            .kind;
        let fail = |what: String| Err(mlua::Error::runtime(format!("control {name:?}: {what}")));
        let options = match &value {
            Value::Table(t) => options(t)?,
            _ => false,
        };
        if !options {
            return Ok(Setting {
                value: Some(self.value(lua, name, kind, value)?),
                ..Setting::default()
            });
        }
        let Value::Table(t) = value else {
            unreachable!("options are a table")
        };
        let mut setting = Setting {
            shown: t.get("shown")?,
            enabled: t.get("enabled")?,
            ..Setting::default()
        };
        let value: Value = t.get("value")?;
        if !value.is_nil() {
            setting.value = Some(self.value(lua, name, kind, value)?);
        }
        if let Some(seconds) = t.get::<Option<f32>>("cooldown")? {
            if !(seconds > 0.0 && seconds <= controller::MAX_COOLDOWN) {
                return fail(format!(
                    "a cooldown lasts more than 0 and at most {} seconds",
                    controller::MAX_COOLDOWN
                ));
            }
            if !kind.input() {
                return fail("only a control the player works has a cooldown".into());
            }
            self.cooldowns += 1;
            setting.cooldown = Some(Cooldown {
                seconds,
                n: self.cooldowns,
            });
        }
        Ok(setting)
    }

    fn value(
        &self,
        lua: &Lua,
        name: &str,
        kind: Kind,
        value: Value,
    ) -> mlua::Result<controller::Value> {
        let fail = |what: &str| -> mlua::Result<controller::Value> {
            Err(mlua::Error::runtime(format!("control {name:?}: {what}")))
        };
        let number = |value: Value| -> mlua::Result<f32> {
            let n: f32 = match value {
                Value::Integer(_) | Value::Number(_) => lua.unpack(value)?,
                _ => {
                    return Err(mlua::Error::runtime(format!(
                        "control {name:?}: a number, not {}",
                        value.type_name()
                    )));
                }
            };
            if n.is_finite() {
                Ok(n)
            } else {
                Err(mlua::Error::runtime(format!(
                    "control {name:?}: a number, not {n}"
                )))
            }
        };
        match kind {
            Kind::Text => {
                let text = match value {
                    Value::String(s) => s.to_str()?.to_string(),
                    Value::Integer(i) => i.to_string(),
                    Value::Number(n) => n.to_string(),
                    _ => return fail("a text shows a string or a number"),
                };
                if text.chars().count() > controller::MAX_TEXT {
                    return fail(&format!(
                        "a text of more than {} characters",
                        controller::MAX_TEXT
                    ));
                }
                Ok(controller::Value::Text(text))
            }
            Kind::Bar => Ok(controller::Value::Number(number(value)?.clamp(0.0, 1.0))),
            Kind::Direction => Ok(controller::Value::Number(number(value)?.rem_euclid(360.0))),
            Kind::Image => match value {
                Value::String(s) => self
                    .item(Item {
                        image: s.to_str()?.to_string(),
                        ..Item::default()
                    })
                    .map(controller::Value::Image),
                Value::Table(t) => Ok(controller::Value::Image(self.read_item(&t)?)),
                _ => fail("an image shows an image's name or { image, frame }"),
            },
            Kind::List => {
                let Value::Table(t) = value else {
                    return fail("a list shows a list of items");
                };
                let mut items = Vec::new();
                for item in t.sequence_values::<Table>() {
                    items.push(self.read_item(&item?)?);
                }
                if items.len() > controller::MAX_ITEMS {
                    return fail(&format!(
                        "a list of more than {} items",
                        controller::MAX_ITEMS
                    ));
                }
                Ok(controller::Value::List(items))
            }
            Kind::Button | Kind::Slider | Kind::Wheel | Kind::Rocker => {
                fail("the player sets it; the game sets only shown, enabled and cooldown")
            }
        }
    }

    /// `{ image, frame, text, colour }`, each may be left out.
    fn read_item(&self, t: &Table) -> mlua::Result<Item> {
        self.item(Item {
            image: t.get::<Option<String>>("image")?.unwrap_or_default(),
            frame: t.get::<Option<u32>>("frame")?.unwrap_or(0),
            text: t.get::<Option<String>>("text")?.unwrap_or_default(),
            colour: t.get::<Option<String>>("colour")?.unwrap_or_default(),
        })
    }

    /// Checks `item`: an image for the phones and one of its frames, a
    /// short text, a colour.
    fn item(&self, item: Item) -> mlua::Result<Item> {
        let fail = |what: String| Err(mlua::Error::runtime(what));
        if !item.image.is_empty() {
            match self.pictures.get(&item.image) {
                None => {
                    return fail(format!(
                        "no image {:?} for the phones; mark it with `phone = true`",
                        item.image
                    ));
                }
                Some(&frames) if item.frame >= frames => {
                    return fail(format!(
                        "image {:?} has {frames} frames, not {}",
                        item.image,
                        item.frame + 1
                    ));
                }
                Some(_) => {}
            }
        }
        if item.text.chars().count() > controller::MAX_LABEL {
            return fail(format!(
                "an item's text of more than {} characters",
                controller::MAX_LABEL
            ));
        }
        if !controller::colour(&item.colour) {
            return fail(format!("{:?} is not #rgb or #rrggbb", item.colour));
        }
        Ok(item)
    }
}

/// Whether `t` sets options of a control, rather than being its value: it
/// has `value`, `shown`, `enabled` or `cooldown`, and nothing else.
fn options(t: &Table) -> mlua::Result<bool> {
    const KEYS: [&str; 4] = ["value", "shown", "enabled", "cooldown"];
    let mut some = false;
    let mut other = false;
    for pair in t.pairs::<Value, Value>() {
        let (key, _) = pair?;
        match &key {
            Value::String(k) if KEYS.contains(&&*k.to_str()?) => some = true,
            _ => other = true,
        }
    }
    if some && other {
        return Err(mlua::Error::runtime(
            "a control's options are value, shown, enabled and cooldown",
        ));
    }
    Ok(some)
}

/// `pg.player(n)`: a player, as the script holds it.
struct Player {
    n: u32,
    panel: Shared,
}

impl UserData for Player {
    fn add_fields<F: UserDataFields<Self>>(fields: &mut F) {
        fields.add_field_method_get("number", |_, p| Ok(p.n));
        fields.add_field_method_get("name", |_, p| {
            Ok(p.panel.borrow().players.get(&p.n).cloned())
        });
        fields.add_field_method_get("motion", |_, p| {
            Ok(p.panel.borrow().motion.get(&p.n).copied().unwrap_or(false))
        });
    }

    fn add_methods<M: UserDataMethods<Self>>(methods: &mut M) {
        methods.add_method("layout", |_, p, name: String| {
            p.panel.borrow_mut().layout(Some(p.n), name)
        });
        methods.add_method("set", |lua, p, values: Table| {
            p.panel.borrow_mut().set(lua, Some(p.n), values)
        });
        // Lets a seated player go; the captain frees their seat (ADR 25).
        methods.add_method("leave", |_, p, ()| {
            let mut panel = p.panel.borrow_mut();
            if panel.players.contains_key(&p.n) && !panel.leaving.contains(&p.n) {
                panel.leaving.push(p.n);
            }
            Ok(())
        });
    }
}

pub struct Game {
    lua: Lua,
    deck: Rc<RefCell<Deck>>,
    panel: Shared,
    pictures: Vec<Phone>,
    /// When the current call into the script must be done.
    deadline: Rc<Cell<Instant>>,
    module: Table,
    budget: Budget,
    /// Weights of the sprites created in the last call.
    weights: Weights,
}

impl Game {
    /// Loads the game in `dir` as `start` says and runs its `start`.
    /// Returns the game and its first orders, images first. A join code
    /// becomes the image `join`, after the manifest's, and `pg.join`.
    pub fn load(
        dir: &Path,
        start: &Start,
        budget: Budget,
    ) -> Result<(Game, String, Vec<Order>), GameError> {
        let Start {
            size,
            t,
            players,
            settings,
            crew,
            join,
        } = *start;
        let manifest = Manifest::read(dir)?;
        let values = manifest.values(settings)?;
        let mut orders = Vec::new();
        let mut pictures = HashMap::new();
        for (id, name) in (1..).zip(manifest.images.keys()) {
            let frames = manifest.load_image(dir, name)?;
            pictures.insert(
                name.clone(),
                Picture {
                    id,
                    width: frames[0].width(),
                    height: frames[0].height(),
                    frames: frames.len() as u32,
                },
            );
            orders.push(Order::image(id, &frames).expect("frames of one strip match"));
        }
        if let Some(join) = join {
            let image =
                Image::from_rgba(join.width, join.height, &join.rgba).map_err(GameError::Join)?;
            let id = u32::try_from(manifest.images.len()).expect("at most MAX_IMAGES") + 1;
            pictures.insert(
                JOIN_IMAGE.to_string(),
                Picture {
                    id,
                    width: image.width(),
                    height: image.height(),
                    frames: 1,
                },
            );
            orders.push(Order::image(id, &[image]).expect("one frame"));
        }
        let deck = Rc::new(RefCell::new(Deck::new(budget.deck, t, pictures)));
        let phone = manifest.pictures(dir)?;
        let panel = Rc::new(RefCell::new(Panel {
            controller: manifest.controller.clone(),
            pictures: phone.iter().map(|p| (p.name.clone(), p.frames)).collect(),
            changes: Vec::new(),
            motion: HashMap::new(),
            cooldowns: 0,
            players: players.iter().map(|p| (p.number, p.name.clone())).collect(),
            waiting: 0,
            crew,
            leaving: Vec::new(),
            over: None,
        }));

        // Only libraries without access to the system; Luau has no io.
        let libs = StdLib::MATH | StdLib::STRING | StdLib::TABLE | StdLib::UTF8 | StdLib::BIT;
        let lua = Lua::new_with(libs, LuaOptions::default())?;
        lua.set_memory_limit(budget.memory)?;
        let deadline = Rc::new(Cell::new(Instant::now() + budget.start));
        let until = Rc::clone(&deadline);
        lua.set_interrupt(move |_| {
            if Instant::now() > until.get() {
                Err(mlua::Error::runtime("the game took too long"))
            } else {
                Ok(VmState::Continue)
            }
        });
        let globals = lua.globals();
        let pg = interface(&lua, &deck, &panel, size)?;
        let chosen = lua.create_table()?;
        for (name, value) in values {
            match value {
                SettingValue::Integer(n) => chosen.set(name, n)?,
                SettingValue::Text(t) => chosen.set(name, t)?,
            }
        }
        chosen.set_readonly(true);
        pg.set("settings", chosen)?;
        if let Some(join) = join {
            let shown = lua.create_table()?;
            shown.set("display", join.display.as_str())?;
            shown.set("url", join.url.as_str())?;
            shown.set("plain", join.plain)?;
            shown.set_readonly(true);
            pg.set("join", shown)?;
        }
        globals.set("pg", pg)?;
        globals.set("require", require(&lua, dir.to_path_buf())?)?;
        globals.set(
            "print",
            lua.create_function(|_, args: mlua::Variadic<Value>| {
                let text: Vec<String> = args
                    .iter()
                    .map(|v| v.to_string().unwrap_or_default())
                    .collect();
                eprintln!("game: {}", text.join("\t"));
                Ok(())
            })?,
        )?;
        lua.sandbox(true)?;

        let source = manifest::read_text(dir, &manifest.entry)?;
        let module: Value = lua
            .load(source)
            .set_name(format!("@{}", manifest.entry))
            .eval()?;
        let Value::Table(module) = module else {
            return Err(GameError::NoTick);
        };
        if !matches!(module.get::<Value>("tick")?, Value::Function(_)) {
            return Err(GameError::NoTick);
        }
        if let Value::Function(start) = module.get::<Value>("start")? {
            start.call::<()>(())?;
        }
        orders.extend(deck.borrow_mut().take_orders());
        let weights = deck.borrow_mut().take_weights();
        let game = Game {
            weights,
            panel,
            pictures: phone,
            lua,
            deck,
            deadline,
            module,
            budget,
        };
        Ok((game, manifest.name, orders))
    }

    /// The controller the manifest describes.
    pub fn controller(&self) -> Controller {
        self.panel.borrow().controller.clone()
    }

    /// The images the phones may show.
    pub fn pictures(&self) -> &[Phone] {
        &self.pictures
    }

    /// What the start or the last tick changed on the controllers.
    pub fn changes(&mut self) -> Vec<Change> {
        std::mem::take(&mut self.panel.borrow_mut().changes)
    }

    /// How the game ended, once it said so: taken once.
    pub fn over(&mut self) -> Option<Outcome> {
        self.panel.borrow_mut().over.take()
    }

    /// How many players wait for a seat, for `pg.waiting()` from the next
    /// tick on.
    pub fn set_waiting(&mut self, waiting: u32) -> &mut Game {
        self.panel.borrow_mut().waiting = waiting;
        self
    }

    /// The crew's numbers, for `pg.crew()` from the next tick on.
    pub fn set_crew(&mut self, crew: Numbers) -> &mut Game {
        self.panel.borrow_mut().crew = crew;
        self
    }

    /// The players the last tick let go.
    pub fn leaving(&mut self) -> Vec<u32> {
        std::mem::take(&mut self.panel.borrow_mut().leaving)
    }

    /// The weights of the sprites created by the start or the last tick,
    /// where not 1 (ADR 17).
    pub fn weights(&mut self) -> Weights {
        std::mem::take(&mut self.weights)
    }

    /// Runs a tick at `t` on the captain's clock: first the script's
    /// `join` and `leave` for `events`, then its `tick` with `input`;
    /// returns the orders the game gave.
    pub fn tick(
        &mut self,
        t: u64,
        events: &[Event],
        input: &[Input],
    ) -> Result<Vec<Order>, GameError> {
        self.deck.borrow_mut().advance(t);
        self.deadline.set(Instant::now() + self.budget.tick);
        let called = self.events(events).and_then(|()| self.call_tick(input));
        // Orders of a failed tick are not sent.
        let (orders, weights) = {
            let mut deck = self.deck.borrow_mut();
            (deck.take_orders(), deck.take_weights())
        };
        if called.is_err() {
            let mut panel = self.panel.borrow_mut();
            panel.changes.clear();
            panel.leaving.clear();
            panel.over = None;
        }
        called?;
        self.weights = weights;
        Ok(orders)
    }

    /// Seats and unseats the players of `events`, telling the script.
    fn events(&mut self, events: &[Event]) -> Result<(), GameError> {
        for event in events {
            match event {
                Event::Join(player) => {
                    self.panel
                        .borrow_mut()
                        .players
                        .insert(player.number, player.name.clone());
                    if let Value::Function(join) = self.module.get::<Value>("join")? {
                        join.call::<()>(self.seat(player.number, &player.name)?)?;
                    }
                }
                Event::Leave(number) => {
                    self.panel.borrow_mut().players.remove(number);
                    if let Value::Function(leave) = self.module.get::<Value>("leave")? {
                        leave.call::<()>(*number)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// `{ number, name }` for the script.
    fn seat(&self, number: u32, name: &str) -> mlua::Result<Table> {
        seat(&self.lua, number, name)
    }

    fn call_tick(&mut self, input: &[Input]) -> Result<(), GameError> {
        {
            let mut panel = self.panel.borrow_mut();
            for event in input.iter().filter(|e| e.control == MOTION) {
                panel.motion.insert(event.player, event.value != 0.0);
            }
        }
        let events = self.lua.create_table()?;
        for (i, event) in input.iter().enumerate() {
            let e = self.lua.create_table()?;
            e.set("player", event.player)?;
            e.set("control", event.control.as_str())?;
            e.set("value", event.value)?;
            events.set(i + 1, e)?;
        }
        let tick: Function = self.module.get("tick")?;
        tick.call::<()>(events)?;
        Ok(())
    }
}

/// A seated player as the script sees it: `{ number, name }`.
fn seat(lua: &Lua, number: u32, name: &str) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("number", number)?;
    t.set("name", name)?;
    Ok(t)
}

/// What `pg.sprite` and `pg.stamp` take.
fn sprite_spec(spec: &Table) -> mlua::Result<Spec> {
    let number = |key: &str| spec.get::<Option<f64>>(key).map(Option::unwrap_or_default);
    Ok(Spec {
        image: spec.get("image")?,
        frame: spec.get::<Option<i64>>("frame")?.unwrap_or(0),
        layer: spec.get::<Option<i64>>("layer")?.unwrap_or(0),
        x: number("x")?,
        y: number("y")?,
        vx: number("vx")?,
        vy: number("vy")?,
        weight: spec.get("weight")?,
        dark: spec.get::<Option<bool>>("dark")?.unwrap_or(false),
    })
}

/// The table `pg.crew()` gives: the crew's numbers, the reach `nil`
/// before the first sounding and when none was taken (ADR 41).
fn crew(lua: &Lua, numbers: &Numbers) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    t.set("scene", numbers.scene)?;
    t.set("rate", numbers.rate)?;
    t.set("sailors", numbers.sailors)?;
    let reach = match numbers.reach {
        Some(Reach::Less(pixels)) => Some(("less", pixels)),
        Some(Reach::About(pixels)) => Some(("about", pixels)),
        Some(Reach::All(pixels)) => Some(("all", pixels)),
        Some(Reach::Empty) | None => None,
    };
    if let Some((kind, pixels)) = reach {
        let r = lua.create_table()?;
        r.set("pixels", pixels)?;
        r.set("kind", kind)?;
        t.set("reach", r)?;
        t.set("sounded", numbers.sounded)?;
    }
    Ok(t)
}

/// The table `pg`.
fn interface(
    lua: &Lua,
    deck: &Rc<RefCell<Deck>>,
    panel: &Shared,
    size: (u32, u32),
) -> mlua::Result<Table> {
    let pg = lua.create_table()?;
    pg.set("width", size.0)?;
    pg.set("height", size.1)?;
    let images = lua.create_table()?;
    for (name, picture) in deck.borrow().pictures() {
        let info = lua.create_table()?;
        info.set("width", picture.width)?;
        info.set("height", picture.height)?;
        info.set("frames", picture.frames)?;
        images.set(name.as_str(), info)?;
    }
    pg.set("images", images)?;
    let d = Rc::clone(deck);
    pg.set(
        "time",
        lua.create_function(move |_, ()| Ok(d.borrow().time()))?,
    )?;
    let d = Rc::clone(deck);
    pg.set(
        "sprite",
        lua.create_function(move |_, spec: Table| {
            let id = d
                .borrow_mut()
                .sprite(&sprite_spec(&spec)?)
                .map_err(mlua::Error::external)?;
            Ok(Sprite {
                id,
                deck: Rc::clone(&d),
            })
        })?,
    )?;
    let d = Rc::clone(deck);
    pg.set(
        "stamp",
        lua.create_function(move |_, spec: Table| {
            d.borrow_mut()
                .stamp(&sprite_spec(&spec)?)
                .map_err(mlua::Error::external)
        })?,
    )?;
    let d = Rc::clone(deck);
    pg.set(
        "map",
        lua.create_function(move |_, spec: Table| {
            let image: String = spec.get("image")?;
            let picture = d
                .borrow()
                .pictures()
                .get(&image)
                .cloned()
                .ok_or_else(|| mlua::Error::runtime(format!("there is no image {image:?}")))?;
            // By default the map covers the display.
            let cover = |display: u32, tile: u32| i64::from(display.div_ceil(tile));
            let columns = spec
                .get::<Option<i64>>("columns")?
                .unwrap_or(cover(size.0, picture.width));
            let rows = spec
                .get::<Option<i64>>("rows")?
                .unwrap_or(cover(size.1, picture.height));
            let cells = match spec.get::<Option<Vec<i64>>>("cells")? {
                Some(cells) => cells,
                None => {
                    let count = columns.max(0).saturating_mul(rows.max(0));
                    vec![-1; usize::try_from(count).unwrap_or(0).min(MAX_CELLS + 1)]
                }
            };
            d.borrow_mut()
                .lay_map(&image, columns, rows, &cells)
                .map_err(mlua::Error::external)?;
            Ok(Chart {
                deck: Rc::clone(&d),
            })
        })?,
    )?;
    let d = Rc::clone(deck);
    pg.set(
        "lantern",
        lua.create_function(move |_, spec: Table| {
            let number = |key: &str| spec.get::<Option<f64>>(key).map(Option::unwrap_or_default);
            let follow = match spec.get::<Option<AnyUserData>>("follow")? {
                Some(sprite) => Some(sprite.borrow::<Sprite>()?.id),
                None => None,
            };
            let light = Light {
                x: number("x")?,
                y: number("y")?,
                vx: number("vx")?,
                vy: number("vy")?,
                spread: spec
                    .get::<Option<f64>>("spread")?
                    .ok_or_else(|| mlua::Error::runtime("a lantern needs a spread"))?,
                strength: spec.get::<Option<f64>>("strength")?.unwrap_or(1.0),
                follow,
            };
            let id = d
                .borrow_mut()
                .lantern(&light)
                .map_err(mlua::Error::external)?;
            Ok(Lantern {
                id,
                deck: Rc::clone(&d),
            })
        })?,
    )?;
    let p = Rc::clone(panel);
    pg.set(
        "layout",
        lua.create_function(move |_, name: String| p.borrow_mut().layout(None, name))?,
    )?;
    let p = Rc::clone(panel);
    pg.set(
        "set",
        lua.create_function(move |lua, values: Table| p.borrow_mut().set(lua, None, values))?,
    )?;
    let p = Rc::clone(panel);
    pg.set(
        "players",
        lua.create_function(move |lua, ()| {
            let players = lua.create_table()?;
            for (i, (number, name)) in p.borrow().players.iter().enumerate() {
                players.set(i + 1, seat(lua, *number, name)?)?;
            }
            Ok(players)
        })?,
    )?;
    let p = Rc::clone(panel);
    pg.set(
        "waiting",
        lua.create_function(move |_, ()| Ok(p.borrow().waiting))?,
    )?;
    let p = Rc::clone(panel);
    pg.set(
        "crew",
        lua.create_function(move |lua, ()| crew(lua, &p.borrow().crew))?,
    )?;
    let p = Rc::clone(panel);
    pg.set(
        "over",
        lua.create_function(move |_, value: Value| p.borrow_mut().over(value))?,
    )?;
    let p = Rc::clone(panel);
    pg.set(
        "player",
        lua.create_function(move |_, n: i64| {
            let n = u32::try_from(n)
                .ok()
                .filter(|&n| n >= 1)
                .ok_or_else(|| mlua::Error::runtime(format!("no player {n}")))?;
            Ok(Player {
                n,
                panel: Rc::clone(&p),
            })
        })?,
    )?;
    Ok(pg)
}

/// `require` for the game's own scripts: `require("./ship")` loads
/// `ship.luau` (or `ship.lua`) of the game, once.
fn require(lua: &Lua, dir: PathBuf) -> mlua::Result<Function> {
    let loaded: Table = lua.create_table()?;
    lua.create_function(move |lua, name: String| {
        if let Value::Table(module) = loaded.get::<Value>(name.as_str())? {
            return Ok(Value::Table(module));
        }
        let path = name.strip_prefix("./").unwrap_or(&name);
        let file = [".luau", ".lua"]
            .iter()
            .map(|ext| format!("{path}{ext}"))
            .find(|file| manifest::within(&dir, file).is_ok_and(|p| p.is_file()))
            .ok_or_else(|| mlua::Error::runtime(format!("no script {name:?} in the game")))?;
        let source = manifest::read_text(&dir, &file).map_err(mlua::Error::external)?;
        let module: Value = lua.load(source).set_name(format!("@{file}")).eval()?;
        loaded.set(name.as_str(), &module)?;
        Ok(module)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{game_dir, png};
    use pixelgischt::manifest::FILE;
    use pixelgischt::protocol::NO_TILE;

    const START: u64 = 5_000_000;

    /// A game with `main.luau` holding `script`, and a 4x2 image of two
    /// frames, `ship`.
    fn game(script: &str, extra: &[(&str, &[u8])]) -> PathBuf {
        let mut files: Vec<(&str, &[u8])> = vec![
            (
                FILE,
                b"name = \"Test\"\nentry = \"main.luau\"\n[images.ship]\nfile = \"ship.png\"\nframes = 2\n",
            ),
            ("main.luau", script.as_bytes()),
        ];
        let image = png(8, 2);
        files.push(("ship.png", &image));
        files.extend_from_slice(extra);
        game_dir(&files)
    }

    /// A budget for tests: times so long that a busy machine never runs
    /// out of them, and little memory. Only the test of the time itself
    /// uses [`strict`].
    fn quick() -> Budget {
        Budget {
            start: Duration::from_secs(10),
            tick: Duration::from_secs(5),
            memory: 16 << 20,
            ..Budget::default()
        }
    }

    /// Short times, for the test that a game is stopped when it takes too
    /// long.
    fn strict() -> Budget {
        Budget {
            start: Duration::from_millis(500),
            tick: Duration::from_millis(50),
            ..quick()
        }
    }

    #[test]
    fn the_settings_chosen_are_in_pg_settings_and_stay_as_they_are() {
        let manifest = b"name = \"Test\"\nentry = \"main.luau\"\n\
            [settings.scale]\nlabel = \"Size\"\n\
            choices = [{ value = 1, label = \"Small\" }, { value = 2, label = \"Large\" }]\n\
            [settings.mode]\nlabel = \"Mode\"\ndefault = \"storm\"\n\
            choices = [{ value = \"calm\", label = \"Calm\" }, { value = \"storm\", label = \"Storm\" }]\n";
        let script = b"assert(pg.settings.scale == 2, tostring(pg.settings.scale))\n\
            assert(type(pg.settings.scale) == \"number\")\n\
            assert(pg.settings.mode == \"storm\", pg.settings.mode)\n\
            assert(not pcall(function() pg.settings.scale = 1 end))\n\
            assert(not pcall(function() pg.settings.other = 1 end))\n\
            return { tick = function() end }";
        let dir = game_dir(&[(FILE, manifest), ("main.luau", script)]);
        let chosen = Chosen::from([("scale".into(), 1)]);
        Game::load(
            &dir,
            &Start {
                size: (64, 48),
                t: START,
                players: &[],
                settings: &chosen,
                crew: Numbers::default(),
                join: None,
            },
            quick(),
        )
        .unwrap();
        // What the game does not have is refused.
        for wrong in [("speed", 0), ("scale", 2)] {
            let chosen = Chosen::from([(wrong.0.into(), wrong.1)]);
            let error = Game::load(
                &dir,
                &Start {
                    size: (64, 48),
                    t: START,
                    players: &[],
                    settings: &chosen,
                    crew: Numbers::default(),
                    join: None,
                },
                quick(),
            )
            .err()
            .unwrap();
            assert!(
                matches!(error, GameError::Manifest(ManifestError::Settings(_))),
                "{error}"
            );
        }
        // A game without settings has an empty table.
        load("assert(next(pg.settings) == nil)\nreturn { tick = function() end }").unwrap();
    }

    fn load(script: &str) -> Result<(Game, String, Vec<Order>), GameError> {
        load_within(script, quick())
    }

    /// The same, with `budget`.
    fn load_within(script: &str, budget: Budget) -> Result<(Game, String, Vec<Order>), GameError> {
        Game::load(
            &game(script, &[]),
            &Start {
                size: (64, 48),
                t: START,
                players: &[],
                settings: &Chosen::new(),
                crew: Numbers::default(),
                join: None,
            },
            budget,
        )
    }

    /// A join code of 3 × 2: dark, light, dark, then light, dark, light.
    fn join_code() -> JoinCode {
        let (dark, light) = ([0, 0, 0, 255], [255, 255, 255, 255]);
        JoinCode {
            display: "hall".into(),
            url: "https://harbour.example/d/hall".into(),
            plain: false,
            width: 3,
            height: 2,
            rgba: [dark, light, dark, light, dark, light].concat(),
        }
    }

    fn load_joined(script: &str, join: &JoinCode) -> Result<(Game, String, Vec<Order>), GameError> {
        Game::load(
            &game(script, &[]),
            &Start {
                size: (64, 48),
                t: START,
                players: &[],
                settings: &Chosen::new(),
                crew: Numbers::default(),
                join: Some(join),
            },
            quick(),
        )
    }

    #[test]
    fn a_join_code_is_the_image_join_and_pg_join() {
        let join = join_code();
        let (mut game, _, orders) = load_joined(
            r#"
            assert(pg.join.display == "hall", pg.join.display)
            assert(pg.join.url == "https://harbour.example/d/hall", pg.join.url)
            assert(pg.join.plain == false)
            assert(not pcall(function() pg.join.url = "elsewhere" end), "pg.join is read-only")
            local j = pg.images.join
            assert(j.width == 3 and j.height == 2 and j.frames == 1)
            return { tick = function() pg.sprite{image = "join", x = 5, y = 6} end }
            "#,
            &join,
        )
        .unwrap();
        // Image 2, after the manifest's ship, with its pixels.
        let image = Image::from_rgba(3, 2, &join.rgba).unwrap();
        assert_eq!(orders[1], Order::image(2, &[image]).unwrap());
        assert!(matches!(orders[0], Order::Image { id: 1, .. }));
        let placed = game.tick(START, &[], &[]).unwrap();
        assert!(
            placed.iter().any(|o| matches!(
                o,
                Order::Place {
                    image: 2,
                    x: 5,
                    y: 6,
                    ..
                }
            )),
            "{placed:?}"
        );
    }

    #[test]
    fn without_a_join_code_there_is_none() {
        load(
            r#"
            assert(pg.join == nil)
            assert(pg.images.join == nil)
            assert(not pcall(pg.sprite, {image = "join"}))
            return { tick = function() end }
            "#,
        )
        .unwrap();
    }

    #[test]
    fn a_join_code_whose_pixels_do_not_add_up_is_refused() {
        let join = JoinCode {
            rgba: vec![0; 7],
            ..join_code()
        };
        let error = load_joined("return { tick = function() end }", &join)
            .err()
            .unwrap();
        assert!(matches!(error, GameError::Join(_)), "{error}");
    }

    #[test]
    fn a_game_starts_and_ticks() {
        let (mut game, name, orders) = load(
            r#"
            local game = {}
            local ship
            function game.start()
                assert(pg.width == 64 and pg.height == 48)
                assert(pg.images.ship.frames == 2 and pg.images.ship.width == 4)
                ship = pg.sprite{image = "ship", x = 10, y = 5, vx = 20, layer = 2}
            end
            function game.tick(input)
                for _, e in input do
                    if e.control == "turn" and e.value == 1 then
                        local x, y = ship:position()
                        ship:move(x, y, 0, -20)
                        ship:frame(1)
                    end
                end
            end
            return game
            "#,
        )
        .unwrap();
        assert_eq!(name, "Test");
        assert!(matches!(
            orders[0],
            Order::Image {
                id: 1,
                frames: 2,
                width: 4,
                ..
            }
        ));
        assert!(matches!(
            orders[1],
            Order::Place {
                sprite: 1,
                image: 1,
                layer: 2,
                x: 10,
                y: 5,
                vx: 20.0,
                t: START,
                ..
            }
        ));
        assert_eq!(game.tick(START + 100_000, &[], &[]).unwrap(), []);
        let turn = Input {
            player: 1,
            control: "turn".into(),
            value: 1.0,
        };
        assert_eq!(
            game.tick(START + 500_000, &[], &[turn]).unwrap(),
            [
                Order::Move {
                    sprite: 1,
                    x: 20,
                    y: 5,
                    vx: 0.0,
                    vy: -20.0,
                    t: START + 500_000
                },
                Order::Frame {
                    sprite: 1,
                    frame: 1
                }
            ]
        );
    }

    #[test]
    fn time_and_sprite_methods() {
        let (mut game, _, _) = load(
            r#"
            local game = {}
            local seen = {}
            function game.tick()
                local s = pg.sprite{image = "ship"}
                s:animate(4, "hold")
                s:expire(1.5)
                assert(s:alive() and s:id() >= 1)
                s:remove()
                assert(not s:alive() and s:position() == nil)
                assert(pg.time() == 0.25)
            end
            return game
            "#,
        )
        .unwrap();
        let orders = game.tick(START + 250_000, &[], &[]).unwrap();
        assert_eq!(orders.len(), 4, "{orders:?}");
    }

    #[test]
    fn sprites_are_dropped_and_stamped() {
        let (mut game, _, _) = load(
            r#"
            local s, a
            local n = 0
            return { tick = function()
                n += 1
                if n == 1 then
                    s = pg.sprite{image = "ship", x = 5}
                    s:expire(1, "drop")
                    a = pg.sprite{image = "ship"}
                    a:animate(10, "drop")
                    assert(pg.stamp{image = "ship", x = 9, weight = 0.5} == nil)
                    assert(s:alive() and a:alive())
                else
                    -- Gone to the game once dropped.
                    assert(not s:alive() and s:position() == nil)
                    assert(not a:alive())
                    assert(not pcall(function() s:expire(1, "sink") end))
                    assert(not pcall(function() a:animate(1, "sink") end))
                    assert(not pcall(function() pg.stamp{image = "kraken"} end))
                    assert(not pcall(function() pg.stamp{} end))
                end
            end }
            "#,
        )
        .unwrap();
        let orders = game.tick(START, &[], &[]).unwrap();
        assert!(orders.contains(&Order::Drop {
            sprite: 1,
            t: START + 1_000_000
        }));
        assert!(orders.contains(&Order::Animate {
            sprite: 2,
            t: START,
            fps: 10.0,
            end: End::Drop
        }));
        assert!(orders.contains(&Order::Drop {
            sprite: 3,
            t: START
        }));
        assert_eq!(game.weights(), [(3, 0.5)]);
        // The stamp is no sprite of the game's.
        assert_eq!(game.deck.borrow().len(), 2);
        game.tick(START + 1_000_000, &[], &[]).unwrap();
    }

    #[test]
    fn weights_reach_the_captain_and_not_from_a_failed_tick() {
        let (mut game, _, _) = load(
            r#"
            local n = 0
            return {
                start = function() pg.sprite{image = "ship", weight = 0.5} end,
                tick = function()
                    n += 1
                    pg.sprite{image = "ship", weight = 0.1}
                    if n == 2 then error("sunk") end
                end,
            }
            "#,
        )
        .unwrap();
        assert_eq!(game.weights(), [(1, 0.5)]);
        game.tick(START, &[], &[]).unwrap();
        assert_eq!(game.weights(), [(2, 0.1)]);
        assert!(game.tick(START, &[], &[]).is_err());
        assert_eq!(game.weights(), []);
    }

    #[test]
    fn errors_in_the_script_end_it() {
        assert!(matches!(load("return 5"), Err(GameError::NoTick)));
        assert!(matches!(load("return {}"), Err(GameError::NoTick)));
        assert!(matches!(
            load("syntax error here"),
            Err(GameError::Script(_))
        ));
        let (mut game, _, _) = load(
            r#"
            return { tick = function()
                pg.sprite{image = "ship"}
                error("broken")
            end }
            "#,
        )
        .unwrap();
        let failed = game.tick(START, &[], &[]).unwrap_err().to_string();
        assert!(failed.contains("broken"), "{failed}");
        // A wrong value from the script is the script's error.
        let (mut game, _, _) =
            load(r#"return { tick = function() pg.sprite{image = "kraken"} end }"#).unwrap();
        let failed = game.tick(START, &[], &[]).unwrap_err().to_string();
        assert!(failed.contains("kraken"), "{failed}");
        let (mut game, _, _) = load(
            r#"return { tick = function() pg.sprite{image = "ship"}:animate(1, "spin") end }"#,
        )
        .unwrap();
        assert!(game.tick(START, &[], &[]).is_err());
    }

    #[test]
    fn the_game_lays_a_map_and_lights_it() {
        let (mut game, _, orders) = load(
            r#"
            local game = {}
            local map, torch
            function game.start()
                -- The 4×2 tiles of the ship image cover the 64×48 display.
                map = pg.map{image = "ship"}
                map:set(1, 0, 1)
                assert(map:get(1, 0) == 1 and map:get(0, 0) == nil)
                assert(map:get(16, 0) == nil)
                local player = pg.sprite{image = "ship", dark = true, weight = 0.5}
                local glow = pg.lantern{follow = player, x = 2, y = 1, spread = 8}
                assert(glow:alive())
                torch = pg.lantern{x = 10, y = 10, spread = 4, strength = 3}
                torch:expire(1)
            end
            function game.tick()
                if torch:alive() then
                    torch:strength(2)
                end
                map:set(0, 0)
            end
            return game
            "#,
        )
        .unwrap();
        let Order::Map {
            columns,
            rows,
            cells,
            ..
        } = &orders[1]
        else {
            panic!("a map, not {:?}", orders[1]);
        };
        assert_eq!((*columns, *rows), (16, 24));
        assert!(cells.iter().all(|&c| c == NO_TILE));
        assert!(matches!(
            orders[2],
            Order::Tile {
                column: 1,
                row: 0,
                tile: 1
            }
        ));
        assert!(matches!(orders[3], Order::Place { dark: true, .. }));
        assert!(matches!(
            orders[4],
            Order::Lantern {
                x: 2,
                y: 1,
                spread: 8.0,
                strength: 1.0,
                follow: Some(1),
                ..
            }
        ));
        assert!(matches!(
            orders[5],
            Order::Lantern {
                strength: 3.0,
                follow: None,
                ..
            }
        ));
        // The game's weight does not matter for a dark sprite, but is kept.
        assert_eq!(game.weights(), [(1, 0.5)]);
        let orders = game.tick(START + 500_000, &[], &[]).unwrap();
        assert!(matches!(orders[..], [Order::Lantern { strength: 2.0, .. }]));
        // After a second the torch goes out by itself.
        let orders = game.tick(START + 1_000_000, &[], &[]).unwrap();
        assert!(matches!(orders[..], [Order::Douse { lantern: 2 }]));
    }

    #[test]
    fn maps_and_lanterns_that_do_not_fit_fail_the_game() {
        for (script, says) in [
            (
                r#"pg.map{image = "ship", columns = 2, rows = 2, cells = {0, 1, 0}}"#,
                "cells",
            ),
            (r#"pg.map{image = "kraken"}"#, "kraken"),
            (r#"pg.map{image = "ship"}:set(0, 0, 7)"#, "frame"),
            (r#"pg.lantern{x = 1}"#, "spread"),
            (r#"pg.lantern{spread = 4, strength = 100}"#, "strength"),
            (
                r#"pg.lantern{spread = 4, follow = pg.sprite{image = "ship", weight = 0.5}}"#,
                "follows",
            ),
        ] {
            let (mut game, _, _) =
                load(&format!("return {{ tick = function() {script} end }}")).unwrap();
            let failed = game.tick(START, &[], &[]).unwrap_err().to_string();
            assert!(failed.contains(says), "{script}: {failed}");
        }
    }

    #[test]
    fn a_script_that_loops_is_stopped() {
        let (mut game, _, _) = load_within(
            "return { tick = function() while true do end end }",
            strict(),
        )
        .unwrap();
        let started = Instant::now();
        let failed = game.tick(START, &[], &[]).unwrap_err().to_string();
        assert!(failed.contains("took too long"), "{failed}");
        assert!(started.elapsed() < Duration::from_secs(2));
        // Also while loading.
        assert!(load_within("while true do end", strict()).is_err());
    }

    #[test]
    fn a_script_that_grows_is_stopped() {
        let (mut game, _, _) = load(
            r#"
            return { tick = function()
                local t = {}
                for i = 1, 100000000 do t[i] = string.rep("x", 1000) .. i end
            end }
            "#,
        )
        .unwrap();
        assert!(game.tick(START, &[], &[]).is_err());
    }

    #[test]
    fn the_script_sees_no_system() {
        let (mut game, _, _) = load(
            r#"
            return { tick = function()
                assert(io == nil, "io")
                assert(os == nil, "os")
                assert(debug == nil, "debug")
                assert(not pcall(function() pg.width = 1 end), "pg is read-only")
                assert(not pcall(function() string.rep = nil end), "libraries are read-only")
                assert(not pcall(require, "../escape"), "require outside")
                assert(not pcall(require, "/etc/passwd"), "require absolute")
            end }
            "#,
        )
        .unwrap();
        game.tick(START, &[], &[]).unwrap();
    }

    #[test]
    fn require_loads_the_games_own_scripts_once() {
        let dir = game(
            r#"
            local a = require("./lib/helper")
            local b = require("./lib/helper")
            assert(a == b and a.answer == 42)
            return { tick = function() end }
            "#,
            &[("lib/helper.luau", b"print('loaded') return { answer = 42 }")],
        );
        Game::load(
            &dir,
            &Start {
                size: (64, 48),
                t: START,
                players: &[],
                settings: &Chosen::new(),
                crew: Numbers::default(),
                join: None,
            },
            quick(),
        )
        .unwrap();
    }

    /// A game with a controller of two layouts and the phone image `ship`.
    fn panel(script: &str) -> Result<(Game, String, Vec<Order>), GameError> {
        seated(script, &[])
    }

    /// [`panel`] with `players` seated.
    fn seated(script: &str, players: &[Seat]) -> Result<(Game, String, Vec<Order>), GameError> {
        let manifest = br#"
name = "Panel"
entry = "main.luau"
[images.ship]
file = "ship.png"
frames = 2
phone = true
[images.rock]
file = "ship.png"
[controller.layouts.lobby]
[[controller.layouts.lobby.controls]]
name = "players"
kind = "list"
area = [0, 0, 100, 50]
[[controller.layouts.lobby.controls]]
name = "note"
kind = "text"
area = [0, 50, 100, 50]
[controller.layouts.battle]
[[controller.layouts.battle.controls]]
name = "port"
kind = "button"
area = [0, 0, 50, 50]
[[controller.layouts.battle.controls]]
name = "hull"
kind = "bar"
area = [50, 0, 50, 50]
[[controller.layouts.battle.controls]]
name = "wind"
kind = "direction"
area = [0, 50, 50, 50]
[[controller.layouts.battle.controls]]
name = "flag"
kind = "image"
area = [50, 50, 50, 50]
"#;
        let image = png(8, 2);
        let dir = game_dir(&[
            (FILE, manifest),
            ("main.luau", script.as_bytes()),
            ("ship.png", &image),
        ]);
        Game::load(
            &dir,
            &Start {
                size: (64, 48),
                t: START,
                players,
                settings: &Chosen::new(),
                crew: Numbers::default(),
                join: None,
            },
            quick(),
        )
    }

    fn number(v: f32) -> Setting {
        Setting {
            value: Some(controller::Value::Number(v)),
            ..Setting::default()
        }
    }

    #[test]
    fn the_game_changes_its_players_controllers() {
        let (mut game, _, _) = panel(
            r##"
            return {
                start = function()
                    pg.layout("lobby")
                    pg.set{ note = "Waiting", players = {
                        { image = "ship", frame = 1, text = "Anna", colour = "#c33" },
                        { text = "Bo" },
                    } }
                end,
                tick = function(input)
                    local p = pg.player(2)
                    assert(p.number == 2)
                    p:layout("battle")
                    p:set{ hull = 1.5, wind = -90, flag = "ship" }
                    p:set{ port = { enabled = false, cooldown = 2.5 } }
                    pg.set{ hull = { value = 0.25, shown = true }, note = 3 }
                end,
            }
            "##,
        )
        .unwrap();
        assert_eq!(game.pictures().len(), 1);
        assert_eq!(game.pictures()[0].name, "ship");
        assert_eq!(game.controller().layouts.len(), 2);
        let changes = game.changes();
        assert_eq!(
            changes[0],
            Change::Layout {
                player: None,
                name: "lobby".into()
            }
        );
        let Change::Set { setting, .. } = changes
            .iter()
            .find(|c| matches!(c, Change::Set { control, .. } if control == "players"))
            .unwrap()
        else {
            unreachable!()
        };
        assert_eq!(
            setting.value,
            Some(controller::Value::List(vec![
                Item {
                    image: "ship".into(),
                    frame: 1,
                    text: "Anna".into(),
                    colour: "#c33".into()
                },
                Item {
                    text: "Bo".into(),
                    ..Item::default()
                },
            ]))
        );
        game.tick(START, &[], &[]).unwrap();
        let changes = game.changes();
        let set = |player, control: &str, setting| Change::Set {
            player,
            control: control.into(),
            setting,
        };
        assert_eq!(
            changes,
            [
                Change::Layout {
                    player: Some(2),
                    name: "battle".into()
                },
                set(
                    Some(2),
                    "flag",
                    Setting {
                        value: Some(controller::Value::Image(Item {
                            image: "ship".into(),
                            ..Item::default()
                        })),
                        ..Setting::default()
                    }
                ),
                set(Some(2), "hull", number(1.0)),
                set(Some(2), "wind", number(270.0)),
                set(
                    Some(2),
                    "port",
                    Setting {
                        enabled: Some(false),
                        cooldown: Some(Cooldown { seconds: 2.5, n: 1 }),
                        ..Setting::default()
                    }
                ),
                set(
                    None,
                    "hull",
                    Setting {
                        shown: Some(true),
                        ..number(0.25)
                    }
                ),
                set(
                    None,
                    "note",
                    Setting {
                        value: Some(controller::Value::Text("3".into())),
                        ..Setting::default()
                    }
                ),
            ]
        );
        // Taken: the next tick starts empty.
        assert!(game.changes().is_empty());
    }

    #[test]
    fn the_game_learns_of_motion_sensors() {
        let (mut game, _, _) = panel(
            r#"
            local seen = {}
            return { tick = function(input)
                for _, e in input do
                    if e.control == "motion" then
                        assert(pg.player(e.player).motion == (e.value == 1))
                        table.insert(seen, e.player)
                    end
                end
                assert(pg.player(9).motion == false)
                if #seen == 2 then error("seen both") end
            end }
            "#,
        )
        .unwrap();
        let motion = |player, value| Input {
            player,
            control: MOTION.into(),
            value,
        };
        game.tick(START, &[], &[motion(1, 1.0)]).unwrap();
        let failed = game.tick(START, &[], &[motion(2, 0.0)]).unwrap_err();
        assert!(failed.to_string().contains("seen both"), "{failed}");
    }

    #[test]
    fn wrong_changes_fail_the_game() {
        let fails = |line: &str, why: &str| {
            let script = format!("return {{ tick = function() {line} end }}");
            let (mut game, _, _) = panel(&script).unwrap();
            let failed = game.tick(START, &[], &[]).unwrap_err().to_string();
            assert!(failed.contains(why), "{line}: {failed}");
            assert!(game.changes().is_empty(), "{line}");
        };
        fails(r#"pg.layout("hold")"#, "no layout");
        fails(r#"pg.set{ mast = 1 }"#, "no control");
        fails(r#"pg.set{ hull = "full" }"#, "hull");
        fails(r#"pg.set{ hull = 0/0 }"#, "a number");
        fails(r#"pg.set{ port = 1 }"#, "the player sets it");
        fails(r#"pg.set{ hull = { cooldown = 1 } }"#, "cooldown");
        fails(r#"pg.set{ port = { cooldown = 0 } }"#, "cooldown lasts");
        fails(r#"pg.set{ port = { shown = false, size = 2 } }"#, "options");
        fails(r#"pg.set{ flag = "rock" }"#, "phone = true");
        fails(
            r#"pg.set{ flag = { image = "ship", frame = 2 } }"#,
            "2 frames",
        );
        fails(r#"pg.set{ players = { { colour = "red" } } }"#, "#rgb");
        fails(r#"pg.set{ note = string.rep("x", 257) }"#, "characters");
        fails(
            r#"pg.set{ players = { { text = string.rep("x", 33) } } }"#,
            "characters",
        );
        fails(
            r#"local l = {} for i = 1, 65 do l[i] = {} end pg.set{ players = l }"#,
            "items",
        );
        fails(r#"pg.player(0)"#, "no player");
        fails(r#"pg.over(1)"#, "pg.over");
        fails(r#"pg.over(string.rep("x", 257))"#, "characters");
        fails(
            r#"pg.over{ list = { { image = "rock" } } }"#,
            "phone = true",
        );
        fails(r#"for i = 1, 1001 do pg.layout("lobby") end"#, "changes");
        // Changes of a failed tick are not sent.
        fails(r#"pg.layout("lobby") error("sunk")"#, "sunk");
    }

    fn anna() -> Seat {
        Seat {
            number: 1,
            name: "Anna".into(),
        }
    }

    #[test]
    fn players_come_and_go() {
        let (mut game, _, _) = seated(
            r#"
            local log = {}
            local function names()
                local out = {}
                for _, p in pg.players() do table.insert(out, p.number .. "=" .. p.name) end
                return table.concat(out, ",")
            end
            return {
                start = function() table.insert(log, "start " .. names()) end,
                join = function(p)
                    table.insert(log, "join " .. p.number .. " " .. p.name .. " " .. names())
                end,
                leave = function(n)
                    table.insert(log, "leave " .. n .. " " .. tostring(pg.player(n).name))
                end,
                tick = function()
                    assert(pg.player(1).name == "Anna")
                    error(table.concat(log, "; "))
                end,
            }
            "#,
            &[anna()],
        )
        .unwrap();
        let bo = Seat {
            number: 2,
            name: "Bo".into(),
        };
        let failed = game
            .tick(START, &[Event::Join(bo), Event::Leave(2)], &[])
            .unwrap_err()
            .to_string();
        assert!(
            failed.contains("start 1=Anna; join 2 Bo 1=Anna,2=Bo; leave 2 nil"),
            "{failed}"
        );
    }

    #[test]
    fn the_game_sees_the_crews_numbers_from_its_start_on() {
        let script = r#"
            local seen = {}
            local function look()
                local c = pg.crew()
                local reach = c.reach and (c.reach.kind .. " " .. c.reach.pixels) or "none"
                table.insert(seen, c.scene .. " " .. c.rate .. " " .. c.sailors .. " "
                    .. reach .. " " .. tostring(c.sounded))
            end
            look()
            return { tick = function()
                look()
                -- The same within a call.
                assert(pg.crew().rate == pg.crew().rate)
                if #seen == 6 then error(table.concat(seen, "; ")) end
            end }
            "#;
        let numbers = |rate, reach, sounded| Numbers {
            scene: 4000,
            rate,
            reach,
            sounded,
            sailors: 3,
            pixels: 64 * 48,
        };
        let (mut game, _, _) = Game::load(
            &game(script, &[]),
            &Start {
                size: (64, 48),
                t: START,
                players: &[],
                settings: &Chosen::new(),
                crew: numbers(10, None, None),
                join: None,
            },
            quick(),
        )
        .unwrap();
        // Until told otherwise, the numbers stay.
        game.tick(START, &[], &[]).unwrap();
        for (i, (reach, sounded)) in [
            (Some(Reach::About(1200)), Some(7)),
            (Some(Reach::Less(100)), Some(8)),
            (Some(Reach::All(3072)), Some(9)),
        ]
        .into_iter()
        .enumerate()
        {
            game.set_crew(numbers(20 + i as u64, reach, sounded))
                .tick(START + 1 + i as u64, &[], &[])
                .unwrap();
        }
        // A sounding without sailors measured nothing: no reach.
        let failed = game
            .set_crew(numbers(30, Some(Reach::Empty), Some(1)))
            .tick(START + 9, &[], &[])
            .unwrap_err()
            .to_string();
        assert!(
            failed.contains(
                "4000 10 3 none nil; 4000 10 3 none nil; 4000 20 3 about 1200 7; \
                 4000 21 3 less 100 8; 4000 22 3 all 3072 9; 4000 30 3 none nil"
            ),
            "{failed}"
        );
    }

    #[test]
    fn the_game_sees_who_waits_and_lets_players_go() {
        let (mut game, _, _) = seated(
            r#"
            local n = 0
            return { tick = function()
                n += 1
                if n == 1 then
                    assert(pg.waiting() == 0)
                elseif n == 2 then
                    assert(pg.waiting() == 3)
                    pg.player(1):leave()
                    pg.player(1):leave()
                    -- Not seated: nothing to let go.
                    pg.player(7):leave()
                    -- Still seated until the captain says otherwise.
                    assert(#pg.players() == 1)
                elseif n == 3 then
                    pg.player(1):leave()
                    error("broken")
                end
            end }
            "#,
            &[anna()],
        )
        .unwrap();
        game.tick(START, &[], &[]).unwrap();
        assert!(game.leaving().is_empty());
        game.set_waiting(3).tick(START + 1, &[], &[]).unwrap();
        assert_eq!(game.leaving(), [1]);
        assert!(game.leaving().is_empty());
        // A failed tick lets nobody go.
        game.tick(START + 2, &[], &[]).unwrap_err();
        assert!(game.leaving().is_empty());
    }

    #[test]
    fn join_and_leave_are_optional() {
        let (mut game, _, _) = seated(
            "return { tick = function() assert(#pg.players() == 1 and pg.players()[1].number == 2) end }",
            &[anna()],
        )
        .unwrap();
        let bo = Seat {
            number: 2,
            name: "Bo".into(),
        };
        game.tick(START, &[Event::Join(bo), Event::Leave(1)], &[])
            .unwrap();
    }

    #[test]
    fn the_game_says_when_it_is_over() {
        let (mut game, _, _) = panel(
            r#"
            local n = 0
            return { tick = function()
                n += 1
                if n == 1 then pg.over("Draw") end
                if n == 2 then
                    pg.over{ text = "Anna wins", list = { { image = "ship", text = "Anna" } } }
                end
                if n == 3 then pg.over() error("sunk") end
            end }
            "#,
        )
        .unwrap();
        assert_eq!(game.over(), None);
        game.tick(START, &[], &[]).unwrap();
        assert_eq!(
            game.over(),
            Some(Outcome {
                text: "Draw".into(),
                items: vec![]
            })
        );
        // Taken once.
        assert_eq!(game.over(), None);
        game.tick(START, &[], &[]).unwrap();
        let over = game.over().unwrap();
        assert_eq!(over.text, "Anna wins");
        assert_eq!(over.items[0].image, "ship");
        assert_eq!(over.items[0].text, "Anna");
        // Not from a failed tick.
        assert!(game.tick(START, &[], &[]).is_err());
        assert_eq!(game.over(), None);
    }
}
