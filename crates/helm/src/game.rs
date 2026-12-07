//! A game: its Luau script in a sandbox, with the interface of
//! `docs/games/interface.md` as the global `pg`.
//!
//! The script sees no files, no network and no operating system. `require`
//! loads only the game's own scripts. Every call into the script has a time
//! limit, and the whole script a memory limit (ADR 13).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use mlua::{Function, Lua, LuaOptions, StdLib, Table, UserData, UserDataMethods, Value, VmState};
use pixelgischt::controller::Controller;
use pixelgischt::game::{Input, Weights};
use pixelgischt::protocol::{End, Order};

use crate::deck::{Deck, Limits, Picture, Spec};
use crate::manifest::{self, Manifest, ManifestError};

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
                Some(other) => {
                    return Err(mlua::Error::runtime(format!(
                        "an animation ends with \"remove\", \"loop\" or \"hold\", not {other:?}"
                    )));
                }
            };
            s.deck
                .borrow_mut()
                .animate(s.id, fps, end)
                .map_err(mlua::Error::external)
        });
        methods.add_method("expire", |_, s, seconds: f64| {
            s.deck
                .borrow_mut()
                .expire(s.id, seconds)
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

pub struct Game {
    lua: Lua,
    deck: Rc<RefCell<Deck>>,
    /// When the current call into the script must be done.
    deadline: Rc<Cell<Instant>>,
    module: Table,
    budget: Budget,
    /// Weights of the sprites created in the last call.
    weights: Weights,
    controller: Controller,
}

impl Game {
    /// Loads the game in `dir` for a display of `size`, starting at `t` on
    /// the captain's clock, and runs its `start`. Returns the game and its
    /// first orders, images first.
    pub fn load(
        dir: &Path,
        size: (u32, u32),
        t: u64,
        budget: Budget,
    ) -> Result<(Game, String, Vec<Order>), GameError> {
        let manifest = Manifest::read(dir)?;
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
        let deck = Rc::new(RefCell::new(Deck::new(budget.deck, t, pictures)));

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
        globals.set("pg", interface(&lua, &deck, size)?)?;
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
            controller: manifest.controller,
            lua,
            deck,
            deadline,
            module,
            budget,
        };
        Ok((game, manifest.name, orders))
    }

    /// The controller the manifest describes.
    pub fn controller(&self) -> &Controller {
        &self.controller
    }

    /// The weights of the sprites created by the start or the last tick,
    /// where not 1 (ADR 17).
    pub fn weights(&mut self) -> Weights {
        std::mem::take(&mut self.weights)
    }

    /// Runs a tick at `t` on the captain's clock with `input`; returns the
    /// orders the game gave.
    pub fn tick(&mut self, t: u64, input: &[Input]) -> Result<Vec<Order>, GameError> {
        self.deck.borrow_mut().advance(t);
        let events = self.lua.create_table()?;
        for (i, event) in input.iter().enumerate() {
            let e = self.lua.create_table()?;
            e.set("player", event.player)?;
            e.set("control", event.control.as_str())?;
            e.set("value", event.value)?;
            events.set(i + 1, e)?;
        }
        self.deadline.set(Instant::now() + self.budget.tick);
        let tick: Function = self.module.get("tick")?;
        let called = tick.call::<()>(events);
        // Orders of a failed tick are not sent.
        let (orders, weights) = {
            let mut deck = self.deck.borrow_mut();
            (deck.take_orders(), deck.take_weights())
        };
        called?;
        self.weights = weights;
        Ok(orders)
    }
}

/// The table `pg`.
fn interface(lua: &Lua, deck: &Rc<RefCell<Deck>>, size: (u32, u32)) -> mlua::Result<Table> {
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
            let number = |key: &str| spec.get::<Option<f64>>(key).map(Option::unwrap_or_default);
            let spec = Spec {
                image: spec.get("image")?,
                frame: spec.get::<Option<i64>>("frame")?.unwrap_or(0),
                layer: spec.get::<Option<i64>>("layer")?.unwrap_or(0),
                x: number("x")?,
                y: number("y")?,
                vx: number("vx")?,
                vy: number("vy")?,
                weight: spec.get("weight")?,
            };
            let id = d
                .borrow_mut()
                .sprite(&spec)
                .map_err(mlua::Error::external)?;
            Ok(Sprite {
                id,
                deck: Rc::clone(&d),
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
    use crate::manifest::FILE;
    use crate::manifest::tests::{game_dir, png};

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

    fn quick() -> Budget {
        Budget {
            start: Duration::from_millis(500),
            tick: Duration::from_millis(50),
            memory: 16 << 20,
            ..Budget::default()
        }
    }

    fn load(script: &str) -> Result<(Game, String, Vec<Order>), GameError> {
        Game::load(&game(script, &[]), (64, 48), START, quick())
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
        assert_eq!(game.tick(START + 100_000, &[]).unwrap(), []);
        let turn = Input {
            player: 1,
            control: "turn".into(),
            value: 1.0,
        };
        assert_eq!(
            game.tick(START + 500_000, &[turn]).unwrap(),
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
        let orders = game.tick(START + 250_000, &[]).unwrap();
        assert_eq!(orders.len(), 4, "{orders:?}");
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
        game.tick(START, &[]).unwrap();
        assert_eq!(game.weights(), [(2, 0.1)]);
        assert!(game.tick(START, &[]).is_err());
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
        let failed = game.tick(START, &[]).unwrap_err().to_string();
        assert!(failed.contains("broken"), "{failed}");
        // A wrong value from the script is the script's error.
        let (mut game, _, _) =
            load(r#"return { tick = function() pg.sprite{image = "kraken"} end }"#).unwrap();
        let failed = game.tick(START, &[]).unwrap_err().to_string();
        assert!(failed.contains("kraken"), "{failed}");
        let (mut game, _, _) = load(
            r#"return { tick = function() pg.sprite{image = "ship"}:animate(1, "spin") end }"#,
        )
        .unwrap();
        assert!(game.tick(START, &[]).is_err());
    }

    #[test]
    fn a_script_that_loops_is_stopped() {
        let (mut game, _, _) = load("return { tick = function() while true do end end }").unwrap();
        let started = Instant::now();
        let failed = game.tick(START, &[]).unwrap_err().to_string();
        assert!(failed.contains("took too long"), "{failed}");
        assert!(started.elapsed() < Duration::from_secs(2));
        // Also while loading.
        assert!(load("while true do end").is_err());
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
        assert!(game.tick(START, &[]).is_err());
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
        game.tick(START, &[]).unwrap();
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
        Game::load(&dir, (64, 48), START, quick()).unwrap();
    }
}
