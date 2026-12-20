//! What gangway's threads share: what the captain said, and the players'
//! tickets.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

use pixelgischt::controller::{Controller, Layout, Picture, Rig, Setting};
use pixelgischt::quarters::{About, Status};
use pixelgischt::stats::{Numbers, Stats};
use pixelgischt::telemetry::Telemetry;

use crate::dock::Phones;

/// The game's ticks a second until the captain says.
pub const RATE: u32 = 30;

/// Tickets remembered, at most; past that, the oldest are forgotten.
pub const MAX_TICKETS: usize = 10_000;

/// The shortest and longest ticket token taken.
pub const TICKET: std::ops::RangeInclusive<usize> = 16..=64;

/// What the captain said: its tick rate, the state of play,
/// the controller of the game running and what the game set on it, and the
/// sailors' statistics.
#[derive(Debug)]
pub struct Board {
    rate: AtomicU32,
    game: Mutex<Game>,
    /// The statistics, counted each time they come.
    stats: Mutex<(u64, Option<Arc<Stats>>)>,
    /// The latest of what the captain measured, counted the same way.
    telemetry: Mutex<(u64, Option<Arc<Telemetry>>)>,
    /// The phones held, for the captain to see whether any is there.
    phones: Arc<Phones>,
}

/// The game running, as far as the phones are concerned.
#[derive(Clone, Debug, Default)]
pub struct Game {
    /// Counts the games.
    pub n: u64,
    /// Counts the changes, games included.
    pub version: u64,
    pub controller: Arc<Controller>,
    pub pictures: Arc<Vec<Picture>>,
    rig: Rig,
    /// When each cooldown of the rig came, by its `n`.
    cooldowns: HashMap<u64, Instant>,
    /// The state of play; it outlasts games.
    pub status: Arc<Status>,
    /// What each game says of itself, by its id (ADR 35); it outlasts
    /// games too.
    pub about: Arc<Vec<(String, About)>>,
    /// The crew's numbers (ADR 37), once the captain sent statistics; they
    /// outlast games too.
    pub numbers: Option<Numbers>,
}

/// What one player is to see: their layout, fallback taken, and the
/// settings on their controls.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    pub layout: Option<Layout>,
    pub settings: BTreeMap<String, Setting>,
}

impl Default for Board {
    fn default() -> Board {
        Board {
            rate: AtomicU32::new(RATE),
            game: Mutex::default(),
            stats: Mutex::default(),
            telemetry: Mutex::default(),
            phones: Phones::new(),
        }
    }
}

impl Board {
    pub fn new() -> Board {
        Board::default()
    }

    /// The phones gangway holds.
    pub fn phones(&self) -> &Arc<Phones> {
        &self.phones
    }

    /// The game's ticks a second, at least 1.
    pub fn rate(&self) -> u32 {
        self.rate.load(Ordering::Relaxed).max(1)
    }

    /// The ticks a second of the game that plays now, as its manifest says,
    /// at which the phones' state becomes input.
    pub fn welcome(&self, rate: u32) {
        self.rate.store(rate, Ordering::Relaxed);
    }

    /// Posts the controller of a game that starts, with the images the
    /// phones may show.
    pub fn post(&self, controller: Controller, pictures: Vec<Picture>) {
        let mut game = lock(&self.game);
        let n = game.n + 1;
        let version = game.version + 1;
        *game = Game {
            n,
            version,
            controller: Arc::new(controller),
            pictures: Arc::new(pictures),
            status: Arc::clone(&game.status),
            about: Arc::clone(&game.about),
            numbers: game.numbers,
            ..Game::default()
        };
    }

    /// Posts the sailors' statistics, with the crew's numbers for the
    /// phones.
    pub fn stats(&self, stats: Stats) {
        {
            let mut game = lock(&self.game);
            if game.numbers != Some(stats.numbers) {
                game.numbers = Some(stats.numbers);
                game.version += 1;
            }
        }
        let mut posted = lock(&self.stats);
        posted.0 += 1;
        posted.1 = Some(Arc::new(stats));
    }

    /// The sailors' statistics, if the captain sent any, and a number that
    /// changes each time it does.
    pub fn latest_stats(&self) -> (u64, Option<Arc<Stats>>) {
        lock(&self.stats).clone()
    }

    /// Posts the latest of what the captain measured (ADR 34).
    pub fn telemetry(&self, telemetry: Telemetry) {
        let mut posted = lock(&self.telemetry);
        posted.0 += 1;
        posted.1 = Some(Arc::new(telemetry));
    }

    /// What the captain measured last, if it sent any, and a number that
    /// changes each time it does.
    pub fn latest_telemetry(&self) -> (u64, Option<Arc<Telemetry>>) {
        lock(&self.telemetry).clone()
    }

    /// Posts the state of play.
    pub fn status(&self, status: Status) {
        let mut game = lock(&self.game);
        if *game.status != status {
            game.status = Arc::new(status);
            game.version += 1;
        }
    }

    /// Posts what the games say of themselves, by their ids.
    pub fn about(&self, about: Vec<(String, About)>) {
        let mut game = lock(&self.game);
        if *game.about != about {
            game.about = Arc::new(about);
            game.version += 1;
        }
    }

    /// Posts what the game set on its controller, all of it.
    pub fn rig(&self, rig: Rig) {
        self.rig_at(rig, Instant::now());
    }

    /// The same, at `now`: a cooldown that is new counts from then.
    fn rig_at(&self, rig: Rig, now: Instant) {
        let mut game = lock(&self.game);
        if game.rig == rig {
            return;
        }
        let cooldowns: HashMap<u64, Instant> = rig
            .settings
            .values()
            .chain(rig.players.values().flat_map(|s| s.values()))
            .filter_map(|s| s.cooldown)
            .map(|c| (c.n, game.cooldowns.get(&c.n).copied().unwrap_or(now)))
            .collect();
        game.cooldowns = cooldowns;
        game.rig = rig;
        game.version += 1;
    }

    /// The counter of changes to the game: a new game, what is set, or the
    /// state of play.
    pub fn version(&self) -> u64 {
        lock(&self.game).version
    }

    /// The game running.
    pub fn game(&self) -> Game {
        lock(&self.game).clone()
    }

    /// What `player` is to see: their layout, or its fallback when the
    /// phone has no motion sensor, and their settings, each cooldown with
    /// the seconds left of it, none once it is over.
    pub fn view(&self, player: u32, motion: bool) -> View {
        self.view_at(player, motion, Instant::now())
    }

    /// The same, at `now`: what is left of each cooldown then.
    fn view_at(&self, player: u32, motion: bool, now: Instant) -> View {
        let game = lock(&self.game);
        let mut layout = game
            .rig
            .layout_of(player, &game.controller)
            .and_then(|name| game.controller.layout(name));
        if let Some(fallback) = layout
            .filter(|l| !motion && l.needs_motion())
            .and_then(|l| l.fallback.as_deref())
        {
            layout = game.controller.layout(fallback);
        }
        let mut settings = game.rig.settings_of(player);
        for setting in settings.values_mut() {
            setting.cooldown = setting.cooldown.and_then(|mut c| {
                let since = game.cooldowns.get(&c.n).copied().unwrap_or(now);
                c.seconds -= now.saturating_duration_since(since).as_secs_f32();
                (c.seconds > 0.0).then_some(c)
            });
        }
        View {
            layout: layout.cloned(),
            settings,
        }
    }
}

/// Players by the ticket token their page keeps, so a phone that comes back
/// is the same player. Numbered as they come, from 1.
#[derive(Debug, Default)]
pub struct Tickets {
    inner: Mutex<TicketsInner>,
}

#[derive(Debug, Default)]
struct TicketsInner {
    /// Each token's player, and when it was last taken.
    players: HashMap<String, (u32, u64)>,
    /// The tokens by when they were last taken, longest ago first.
    used: BTreeMap<u64, String>,
    /// Counts the takes.
    clock: u64,
    last: u32,
}

impl Tickets {
    pub fn new() -> Tickets {
        Tickets::default()
    }

    /// The player of ticket `token`: the one it had, or a new one. `None`
    /// for a token that is too short, too long or not letters and digits.
    /// Past [`MAX_TICKETS`], the token taken longest ago is forgotten.
    pub fn take(&self, token: &str) -> Option<u32> {
        let fits =
            TICKET.contains(&token.len()) && token.bytes().all(|b| b.is_ascii_alphanumeric());
        if !fits {
            return None;
        }
        let mut tickets = lock(&self.inner);
        let inner = &mut *tickets;
        inner.clock += 1;
        let now = inner.clock;
        if let Some((player, used)) = inner.players.get_mut(token) {
            inner.used.remove(used);
            *used = now;
            inner.used.insert(now, token.to_string());
            return Some(*player);
        }
        if inner.players.len() >= MAX_TICKETS
            && let Some((_, oldest)) = inner.used.pop_first()
        {
            inner.players.remove(&oldest);
        }
        inner.last += 1;
        let player = inner.last;
        inner.players.insert(token.to_string(), (player, now));
        inner.used.insert(now, token.to_string());
        Some(player)
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // Plain values: still usable after a panic elsewhere.
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_keeps_its_player() {
        let tickets = Tickets::new();
        let a = "a".repeat(16);
        let b = "B9".repeat(10);
        assert_eq!(tickets.take(&a), Some(1));
        assert_eq!(tickets.take(&b), Some(2));
        assert_eq!(tickets.take(&a), Some(1));
        assert_eq!(tickets.take("short"), None);
        assert_eq!(tickets.take(&"a".repeat(65)), None);
        assert_eq!(tickets.take(&format!("{a}-")), None);
    }

    #[test]
    fn the_oldest_tickets_are_forgotten() {
        let tickets = Tickets::new();
        let token = |i: usize| format!("{i:016}");
        for i in 0..MAX_TICKETS {
            tickets.take(&token(i));
        }
        // One more pushes the oldest out; it comes back as a new player.
        assert_eq!(
            tickets.take(&token(MAX_TICKETS)),
            Some(MAX_TICKETS as u32 + 1)
        );
        assert_eq!(tickets.take(&token(0)), Some(MAX_TICKETS as u32 + 2));
    }

    #[test]
    fn the_ticket_used_longest_ago_is_forgotten_first() {
        let tickets = Tickets::new();
        let token = |i: usize| format!("{i:016}");
        for i in 0..MAX_TICKETS {
            tickets.take(&token(i));
        }
        // The first came back lately: the second goes, not the first.
        assert_eq!(tickets.take(&token(0)), Some(1));
        assert_eq!(
            tickets.take(&token(MAX_TICKETS)),
            Some(MAX_TICKETS as u32 + 1)
        );
        assert_eq!(tickets.take(&token(0)), Some(1));
        assert_eq!(tickets.take(&token(1)), Some(MAX_TICKETS as u32 + 2));
    }

    #[test]
    fn the_board_counts_changes() {
        let board = Board::new();
        assert_eq!(board.rate(), RATE);
        board.welcome(0);
        assert_eq!(board.rate(), 1);
        assert_eq!(board.version(), 0);
        board.rig(Rig::default());
        assert_eq!(board.version(), 0);
        board.post(controller(), vec![]);
        let game = board.game();
        assert_eq!((game.n, game.version), (1, 1));
        assert_eq!(*game.controller, controller());
        board.rig(rig(&[set(None, "hull", number(0.5))]));
        assert_eq!(board.version(), 2);
        // The same again is no change.
        board.rig(rig(&[set(None, "hull", number(0.5))]));
        assert_eq!(board.version(), 2);
        board.post(controller(), vec![]);
        assert_eq!(board.game().n, 2);
        assert!(board.view(1, true).settings.is_empty());
        // The state of play counts too, and outlasts the game.
        let status = Status {
            display: "hall".into(),
            ..Status::default()
        };
        board.status(status.clone());
        assert_eq!(board.version(), 4);
        board.status(status.clone());
        assert_eq!(board.version(), 4);
        board.post(controller(), vec![]);
        assert_eq!(*board.game().status, status);
    }

    use pixelgischt::controller::{Change, Control, Cooldown, Kind, Value};
    use std::time::Duration;

    fn layout(name: &str, kind: Kind, fallback: Option<&str>) -> Layout {
        Layout {
            name: name.into(),
            fallback: fallback.map(Into::into),
            controls: vec![Control {
                name: "rudder".into(),
                kind,
                label: String::new(),
                colour: String::new(),
                area: [0.0, 0.0, 100.0, 100.0],
                range: [-1.0, 1.0],
                spring: false,
            }],
            ..Layout::default()
        }
    }

    /// Layouts `wheel`, falling back to `touch`, and `lobby`.
    fn controller() -> Controller {
        Controller {
            layouts: vec![
                layout("wheel", Kind::Wheel, Some("touch")),
                layout("touch", Kind::Rocker, None),
                layout("lobby", Kind::Button, None),
            ],
        }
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

    fn rig(changes: &[Change]) -> Rig {
        let mut rig = Rig::default();
        for change in changes {
            rig.apply(change);
        }
        rig
    }

    #[test]
    fn a_player_sees_their_layout_or_its_fallback() {
        let board = Board::new();
        assert_eq!(board.view(1, true), View::default());
        board.post(controller(), vec![]);
        let name = |view: View| view.layout.map(|l| l.name);
        assert_eq!(name(board.view(1, true)).as_deref(), Some("wheel"));
        assert_eq!(name(board.view(1, false)).as_deref(), Some("touch"));
        board.rig(rig(&[
            Change::Layout {
                player: Some(2),
                name: "lobby".into(),
            },
            set(Some(2), "hull", number(0.5)),
        ]));
        assert_eq!(name(board.view(2, false)).as_deref(), Some("lobby"));
        assert_eq!(board.view(2, false).settings["hull"], number(0.5));
        assert!(board.view(1, false).settings.is_empty());
    }

    #[test]
    fn cooldowns_count_down_from_when_they_came() {
        let board = Board::new();
        board.post(controller(), vec![]);
        let cooldown = |seconds, n| Setting {
            cooldown: Some(Cooldown { seconds, n }),
            ..Setting::default()
        };
        // The time is given, so a slow machine changes nothing.
        let came = Instant::now();
        let at = |ms| came + Duration::from_millis(ms);
        let left = |ms| board.view_at(1, true, at(ms)).settings["rudder"].cooldown;
        board.rig_at(rig(&[set(None, "rudder", cooldown(0.2, 1))]), came);
        assert_eq!(left(0).unwrap().seconds, 0.2);
        let later = left(50).unwrap().seconds;
        assert!((later - 0.15).abs() < 1e-4, "{later}");
        // Another change keeps the time it came.
        board.rig_at(
            rig(&[
                set(None, "rudder", cooldown(0.2, 1)),
                set(None, "hull", number(1.0)),
            ]),
            at(120),
        );
        let later = left(120).unwrap().seconds;
        assert!((later - 0.08).abs() < 1e-4, "{later}");
        // Over once its time is up.
        assert_eq!(left(200), None);
        assert_eq!(left(220), None);
        // A new cooldown, with another number, counts from when it came.
        board.rig_at(rig(&[set(None, "rudder", cooldown(0.2, 2))]), at(300));
        let anew = left(350).unwrap().seconds;
        assert!((anew - 0.15).abs() < 1e-4, "{anew}");
    }
}
