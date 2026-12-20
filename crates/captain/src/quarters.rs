//! The quartermaster: who plays what, and where. Keeps the installation's
//! state of play (plan 0005 part 4, ADR 20): nothing played and the
//! figurehead on the display, a lobby where players gather for a game, the
//! game running with its seated players and those waiting for a seat
//! (ADR 25), the game over with its outcome, and the lobbies waiting in the
//! queue for the next game.
//!
//! The games on offer and the figurehead may change while the captain runs,
//! as harbour lists them (ADR 30): a lobby whose game is gone closes, the
//! game running plays to its end.
//!
//! Each game is at a display: the one its opener's phone was opened at.
//! The quartermaster says which display is active; the bridge moves the
//! crew there. It asks which game to run and tells it what the players ask
//! for, what they do and how the game ends; times come from outside, so
//! that tests choose them.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use pixelgischt::controller::MOTION;
use pixelgischt::game::{Event, Input, Outcome, Player};
use pixelgischt::loader::Reference;
use pixelgischt::quarters::{self, About, Bringing, Offering, Phase, Request, Status, Waiting};
use pixelgischt::settings::{self, Chosen};
use pixelgischt::stats::{Ending, MAX_VOYAGES, Voyage};

/// Lobbies waiting in the queue, at most.
pub const MAX_QUEUE: usize = 8;

/// Players waiting for a seat in the running game, at most.
pub const MAX_WAITING: usize = 16;

/// How long each phase may last.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// A lobby without anyone joining or leaving lapses after this.
    pub lobby: Duration,
    /// A game without input from its players ends after this.
    pub idle: Duration,
    /// How long a game's outcome is shown.
    pub over: Duration,
    /// How long seats are kept for the last game's players.
    pub rematch: Duration,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            lobby: Duration::from_secs(120),
            idle: Duration::from_secs(60),
            over: Duration::from_secs(10),
            rematch: Duration::from_secs(30),
        }
    }
}

/// A game on offer, its directory and what it says of itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Berth {
    pub offering: Offering,
    pub dir: PathBuf,
    pub about: About,
}

impl Berth {
    /// Whether a player brought it (ADR 40): its id is its reference at
    /// its commit, the only ids with a `/`.
    pub fn brought(&self) -> bool {
        self.offering.id.contains('/')
    }
}

/// The game the bridge should run. `run` counts the runs: a new one ends the
/// one before.
#[derive(Clone, Debug, PartialEq)]
pub enum Wanted {
    /// The figurehead, while nothing is played and there is one.
    Figurehead { run: u64, dir: PathBuf },
    /// A game, with the players seated when it starts and the settings
    /// chosen in its lobby.
    Game {
        run: u64,
        dir: PathBuf,
        players: Vec<Player>,
        settings: Chosen,
    },
    /// Nothing: the game is over and its helm gone, or nothing is played
    /// and there is no figurehead; the display keeps what it shows.
    Hold { run: u64 },
}

impl Wanted {
    pub fn run(&self) -> u64 {
        match self {
            Wanted::Figurehead { run, .. } | Wanted::Game { run, .. } | Wanted::Hold { run } => {
                *run
            }
        }
    }

    /// Whether `other` is still this run, with a helm.
    pub fn same(&self, other: &Wanted) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(other) && self.run() == other.run()
    }
}

/// Players gathering for a game.
#[derive(Clone, Debug, PartialEq)]
struct Lobby {
    game: usize,
    display: String,
    /// Who opened it; while not seated, the first seated starts it.
    opener: u32,
    seats: Vec<u32>,
    /// Since the last one joined or left.
    since: Instant,
    /// The last game's players, for whom seats are kept until `until`.
    invited: Vec<u32>,
    until: Option<Instant>,
    /// The settings chosen (ADR 27).
    settings: Chosen,
}

impl Lobby {
    /// Who may start it.
    fn opener(&self) -> u32 {
        if self.seats.contains(&self.opener) {
            self.opener
        } else {
            self.seats.first().copied().unwrap_or(self.opener)
        }
    }

    /// Whether seats are kept for the last game's players at `now`.
    fn kept(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }
}

/// A lobby waiting in the queue.
#[derive(Clone, Debug, PartialEq)]
struct Queued {
    game: usize,
    display: String,
    opener: u32,
    seats: Vec<u32>,
    settings: Chosen,
}

#[derive(Clone, Debug, PartialEq)]
enum State {
    Free,
    Lobby(Lobby),
    Running {
        game: usize,
        display: String,
        opener: u32,
        seats: Vec<u32>,
        /// Waiting for a seat, first first.
        waiting: Vec<u32>,
        last: Instant,
        settings: Chosen,
    },
    Over {
        game: usize,
        display: String,
        opener: u32,
        seats: Vec<u32>,
        /// Those who waited for a seat: invited to the rematch too.
        waiting: Vec<u32>,
        outcome: Option<Outcome>,
        since: Instant,
        /// Whether the game's helm still runs.
        held: bool,
        settings: Chosen,
    },
}

/// The state of play.
#[derive(Debug)]
pub struct Quarters {
    rules: Rules,
    figurehead: Option<PathBuf>,
    /// The games on offer, then those no longer on offer that the game
    /// running or over still needs.
    games: Vec<Berth>,
    /// How many of `games` are on offer.
    offered: usize,
    /// The names players gave, by number.
    names: BTreeMap<u32, String>,
    /// The display each player's phone was opened at.
    displays: BTreeMap<u32, String>,
    /// The display the crew is to play on.
    active: String,
    state: State,
    queue: Vec<Queued>,
    run: u64,
    /// Comings and goings for the running game, not yet told.
    events: Vec<Event>,
    /// Whether players may bring their own games, and the sources they may
    /// not bring them from (ADR 40).
    own: bool,
    blocked: Vec<String>,
    /// The games players are bringing, by player.
    bringing: BTreeMap<u32, Bringing>,
    /// Games to load for players, not yet handed on.
    to_load: Vec<(u32, Reference)>,
    /// Whether players may restart the game running (ADR 42): on a
    /// captain in dev mode only.
    restarts: bool,
    /// The latest games played, the latest last, at most [`MAX_VOYAGES`]
    /// (ADR 43), and the players seated in the latest so far.
    voyages: VecDeque<Voyage>,
    seated: BTreeSet<u32>,
    /// Now, in seconds since the Unix epoch: the clock of the voyages.
    clock: fn() -> u64,
    /// While nothing is played, the active display turns to the next of
    /// these, in their order, every so often (ADR 45).
    turns: Turns,
}

/// The displays in turn while nothing is played: which, how often (zero
/// for never), since when the active one is, whether a turn waits for a
/// sounding to end, and the display turned to last, which the next turn
/// goes on from, also when the crew could not get there.
#[derive(Debug, Default)]
struct Turns {
    displays: Vec<String>,
    every: Duration,
    since: Option<Instant>,
    held: bool,
    tried: Option<String>,
}

impl Quarters {
    pub fn new(figurehead: Option<PathBuf>, games: Vec<Berth>, rules: Rules) -> Quarters {
        Quarters {
            rules,
            figurehead,
            offered: games.len(),
            games,
            names: BTreeMap::new(),
            displays: BTreeMap::new(),
            active: String::new(),
            state: State::Free,
            queue: Vec::new(),
            run: 0,
            events: Vec::new(),
            own: false,
            blocked: Vec::new(),
            bringing: BTreeMap::new(),
            to_load: Vec::new(),
            restarts: false,
            voyages: VecDeque::new(),
            seated: BTreeSet::new(),
            clock: crate::crew::unix_now,
            turns: Turns::default(),
        }
    }

    /// While nothing is played, the active display is to turn to the next
    /// of `displays` every `every`; never for zero, or fewer than two.
    pub fn turn_among(&mut self, displays: Vec<String>, every: Duration) {
        self.turns.displays = displays;
        self.turns.every = every;
    }

    /// Whether a turn is to wait, as for a sounding running.
    pub fn hold_turns(&mut self, held: bool) {
        self.turns.held = held;
    }

    /// Turns to the next display when it is time at `now`: nothing played
    /// for `every` since the active display became so, or since the play
    /// ended. A display gone from the list turns to the first.
    fn turn(&mut self, now: Instant) {
        let quiet = self.state == State::Free && self.queue.is_empty();
        let turns = &mut self.turns;
        let since = *turns.since.get_or_insert(now);
        if !quiet || turns.every.is_zero() || turns.displays.len() < 2 {
            turns.since = Some(now);
            return;
        }
        if turns.held || now.saturating_duration_since(since) < turns.every {
            return;
        }
        let from = turns.tried.as_deref().unwrap_or(&self.active);
        let next = match turns.displays.iter().position(|d| d == from) {
            Some(at) => (at + 1) % turns.displays.len(),
            None => 0,
        };
        self.active = turns.displays[next].clone();
        turns.tried = Some(self.active.clone());
        turns.since = Some(now);
    }

    /// The latest games played, the latest last (ADR 43).
    pub fn voyages(&self) -> Vec<Voyage> {
        self.voyages.iter().cloned().collect()
    }

    /// The game running begins a voyage, numbered by its run.
    fn embark(&mut self) {
        let State::Running {
            game,
            display,
            seats,
            ..
        } = &self.state
        else {
            return;
        };
        let offering = &self.games[*game].offering;
        let voyage = Voyage {
            n: self.run,
            game: offering.id.clone(),
            name: offering.name.clone(),
            source: offering.source.clone(),
            display: display.clone(),
            started: (self.clock)(),
            ended: None,
            ending: None,
            most: u32::try_from(seats.len()).unwrap_or(u32::MAX),
            players: u32::try_from(seats.len()).unwrap_or(u32::MAX),
        };
        self.seated = seats.iter().copied().collect();
        self.voyages.push_back(voyage);
        while self.voyages.len() > MAX_VOYAGES {
            self.voyages.pop_front();
        }
    }

    /// The voyage of the game running takes note of who is seated.
    fn take_seats(&mut self) {
        let State::Running { seats, .. } = &self.state else {
            return;
        };
        let Some(voyage) = self.voyages.back_mut() else {
            return;
        };
        if voyage.n != self.run || voyage.ending.is_some() {
            return;
        }
        self.seated.extend(seats.iter().copied());
        voyage.most = voyage
            .most
            .max(u32::try_from(seats.len()).unwrap_or(u32::MAX));
        voyage.players = u32::try_from(self.seated.len()).unwrap_or(u32::MAX);
    }

    /// The voyage of the game running ends, as `ending` says; once.
    fn land(&mut self, ending: Ending) {
        let now = (self.clock)();
        if let Some(voyage) = self.voyages.back_mut()
            && voyage.n == self.run
            && voyage.ending.is_none()
        {
            voyage.ended = Some(now);
            voyage.ending = Some(ending);
        }
    }

    /// Lets players restart the game running, as on a captain in dev mode
    /// (ADR 42).
    pub fn allow_restarts(&mut self) {
        self.restarts = true;
    }

    /// Players may bring their own games, `own`, but not from `blocked`
    /// (ADR 40). Games being brought from what is blocked now fail.
    pub fn allow(&mut self, own: bool, blocked: Vec<String>) {
        self.own = own;
        self.blocked = blocked;
        for b in self.bringing.values_mut().filter(|b| b.failed.is_none()) {
            if let Some(why) = refusal(own, &self.blocked, &b.reference) {
                b.failed = Some(why);
            }
        }
    }

    /// The games to load for players, each with whose it is.
    pub fn take_loads(&mut self) -> Vec<(u32, Reference)> {
        std::mem::take(&mut self.to_load)
    }

    /// The game `player` brought from `reference` loaded as `berth`, or
    /// did not, and why, at `now`: its lobby opens, or it waits in the
    /// queue, unless the player no longer waits for it.
    pub fn brought(
        &mut self,
        player: u32,
        reference: &str,
        loaded: Result<Berth, String>,
        now: Instant,
    ) {
        let waits = self
            .bringing
            .get(&player)
            .is_some_and(|b| b.reference == reference && b.failed.is_none());
        if !waits {
            return;
        }
        let berth = match loaded {
            Ok(berth) => berth,
            Err(why) => return self.fail(player, why),
        };
        if let Some(why) = refusal(self.own, &self.blocked, reference) {
            return self.fail(player, why);
        }
        let game = match self
            .games
            .iter()
            .position(|b| b.offering.id == berth.offering.id)
        {
            Some(game) => game,
            None => {
                self.games.push(berth);
                self.games.len() - 1
            }
        };
        match self.open_at(player, game, now) {
            Ok(()) => {
                self.bringing.remove(&player);
            }
            Err(why) => self.fail(player, why),
        }
        self.compact(now);
    }

    fn fail(&mut self, player: u32, why: String) {
        if let Some(b) = self.bringing.get_mut(&player) {
            b.failed = Some(why);
        }
    }

    /// Forgets the games not on offer that nothing plays any more.
    fn compact(&mut self, now: Instant) {
        if self.games.len() == self.offered {
            return;
        }
        let mut used = BTreeSet::new();
        match &self.state {
            State::Free => {}
            State::Lobby(l) => {
                used.insert(l.game);
            }
            State::Running { game, .. } | State::Over { game, .. } => {
                used.insert(*game);
            }
        }
        used.extend(self.queue.iter().map(|q| q.game));
        if (self.offered..self.games.len()).all(|g| used.contains(&g)) {
            return;
        }
        let figurehead = self.figurehead.clone();
        let offered = self.games[..self.offered].to_vec();
        self.offer(figurehead, offered, now);
    }

    /// The games on offer and the figurehead are these now, at `now`. A
    /// game keeps its place by its id: a lobby, waiting or not, whose game
    /// is gone closes, and one whose game offers other settings now starts
    /// over from their defaults. The game running or over plays to its end
    /// as it started, but there is no rematch of a game gone. A new
    /// figurehead starts at once while nothing is played.
    pub fn offer(&mut self, figurehead: Option<PathBuf>, games: Vec<Berth>, now: Instant) {
        let old = std::mem::replace(&mut self.games, games);
        self.offered = self.games.len();
        let find = |games: &[Berth], game: usize| {
            games[..self.offered]
                .iter()
                .position(|b| b.offering.id == old[game].offering.id)
        };
        // The settings chosen, kept where the game still offers the same.
        let keep = |games: &[Berth], game: usize, new: usize, settings: &mut Chosen| {
            if games[new].offering.settings != old[game].offering.settings {
                *settings = settings::defaults(&games[new].offering.settings);
            }
        };
        // A game not on offer now, kept for what plays it: once, however
        // many play it.
        let carry = |games: &mut Vec<Berth>, game: usize| -> usize {
            let id = &old[game].offering.id;
            match games
                .iter()
                .skip(self.offered)
                .position(|b| b.offering.id == *id)
            {
                Some(at) => self.offered + at,
                None => {
                    games.push(old[game].clone());
                    games.len() - 1
                }
            }
        };
        let mut closed = false;
        match &mut self.state {
            State::Running { game, settings, .. } | State::Over { game, settings, .. } => {
                *game = match find(&self.games, *game) {
                    Some(new) => {
                        // For a restart or a rematch; the run goes on as
                        // it started.
                        keep(&self.games, *game, new, settings);
                        new
                    }
                    None => carry(&mut self.games, *game),
                };
            }
            State::Lobby(l) => match find(&self.games, l.game) {
                Some(new) => {
                    keep(&self.games, l.game, new, &mut l.settings);
                    l.game = new;
                }
                // A game brought is never on offer: it stays.
                None if old[l.game].brought() => l.game = carry(&mut self.games, l.game),
                None => closed = true,
            },
            State::Free => {}
        }
        let games = &mut self.games;
        self.queue.retain_mut(|q| match find(games, q.game) {
            Some(new) => {
                keep(games, q.game, new, &mut q.settings);
                q.game = new;
                true
            }
            None if old[q.game].brought() => {
                q.game = carry(games, q.game);
                true
            }
            None => false,
        });
        if closed {
            self.free(now);
        }
        if self.figurehead != figurehead {
            self.figurehead = figurehead;
            if matches!(self.state, State::Free | State::Lobby(_)) {
                self.run += 1;
            }
        }
    }

    /// The directories of every game it may run: the figurehead, the
    /// games on offer, brought or waiting in a lobby, and those the game
    /// running or over still needs. The cache keeps them (ADR 44).
    pub fn dirs(&self) -> BTreeSet<PathBuf> {
        self.figurehead
            .iter()
            .chain(self.games.iter().map(|g| &g.dir))
            .cloned()
            .collect()
    }

    /// What each game says of itself, by its id: those on offer and the
    /// one that runs but is no longer offered, whose players still read it.
    pub fn about(&self) -> Vec<(String, About)> {
        self.games
            .iter()
            .map(|b| (b.offering.id.clone(), b.about.clone()))
            .collect()
    }

    /// The games on offer.
    fn on_offer(&self) -> &[Berth] {
        &self.games[..self.offered]
    }

    /// The display the crew is to play on.
    pub fn display(&self) -> &str {
        &self.active
    }

    /// The crew is at `display` now; a display it moved to is shown for a
    /// whole turn.
    pub fn moved(&mut self, display: &str) {
        if self.active != display {
            self.turns.since = None;
            self.turns.tried = None;
        }
        self.active = display.to_string();
    }

    /// The crew could not get to the active display and stays at
    /// `display`, for a whole turn; the next turn goes on past the one it
    /// could not get to.
    pub fn unreached(&mut self, display: &str) {
        self.turns.since = None;
        self.active = display.to_string();
    }

    /// A player's phone is aboard at `display`, with the name the player
    /// gave.
    pub fn aboard(&mut self, player: u32, display: &str, name: &str) {
        self.names.insert(player, quarters::name(name, player));
        self.displays.insert(player, display.to_string());
    }

    /// The display of `player`'s phone; the active one for a player not
    /// aboard, as on the development port.
    fn display_of(&self, player: u32) -> String {
        self.displays
            .get(&player)
            .cloned()
            .unwrap_or_else(|| self.active.clone())
    }

    /// The name of `player`: as given, or `Player N`.
    fn name(&self, player: u32) -> String {
        self.names
            .get(&player)
            .cloned()
            .unwrap_or_else(|| quarters::name("", player))
    }

    fn player(&self, number: u32) -> Player {
        Player {
            number,
            name: self.name(number),
        }
    }

    fn players(&self, numbers: &[u32]) -> Vec<Player> {
        numbers.iter().map(|&n| self.player(n)).collect()
    }

    /// Every setting of `game` at its default.
    fn defaults(&self, game: usize) -> Chosen {
        settings::defaults(&self.games[game].offering.settings)
    }

    fn most(&self, game: usize) -> usize {
        self.games[game].offering.players[1] as usize
    }

    /// Whether `player` has a seat: in the lobby, the game running or the
    /// queue, or waits for one in the game running.
    fn placed(&self, player: u32) -> bool {
        let seated = match &self.state {
            State::Lobby(l) => l.seats.contains(&player),
            State::Running { seats, waiting, .. } => {
                seats.contains(&player) || waiting.contains(&player)
            }
            State::Free | State::Over { .. } => false,
        };
        seated || self.queue.iter().any(|q| q.seats.contains(&player))
    }

    /// What `player` asks for, at `now`; why not, if it cannot be.
    pub fn request(&mut self, player: u32, request: Request, now: Instant) -> Result<(), String> {
        let done = match request {
            Request::Open(id) => self.open(player, &id, now),
            Request::Join => self.join(player, now),
            Request::Queue(opener) => self.queue(player, opener),
            Request::Start => self.start_by(player, now),
            Request::Leave if self.bringing.contains_key(&player) && !self.placed(player) => {
                self.bringing.remove(&player);
                Ok(())
            }
            Request::Leave => self.leave(player, now),
            Request::End => self.end_by_operator(now),
            Request::Restart => self.restart(now),
            Request::Set { setting, value } => self.set(player, &setting, &value),
            Request::Bring(reference) => return self.bring(player, &reference),
        };
        // What the player did since puts a game that did not load out of
        // mind.
        if done.is_ok()
            && self
                .bringing
                .get(&player)
                .is_some_and(|b| b.failed.is_some())
        {
            self.bringing.remove(&player);
        }
        self.take_seats();
        done
    }

    /// `player` brings the game at `text`: it is to be loaded.
    fn bring(&mut self, player: u32, text: &str) -> Result<(), String> {
        if self
            .bringing
            .get(&player)
            .is_some_and(|b| b.failed.is_none())
        {
            return Err("bringing a game already".into());
        }
        if self.placed(player) {
            return Err("seated already".into());
        }
        // Why not, for the player to read too.
        let refused = |q: &mut Quarters, why: String| {
            q.bringing.insert(
                player,
                Bringing {
                    player,
                    reference: text.trim().to_string(),
                    failed: Some(why.clone()),
                },
            );
            Err(why)
        };
        if let Some(why) = refusal(self.own, &self.blocked, text) {
            return refused(self, why);
        }
        let reference = match Reference::parse(text.trim()) {
            Ok(reference) => reference,
            Err(why) => return refused(self, why),
        };
        self.bringing.insert(
            player,
            Bringing {
                player,
                reference: reference.to_string(),
                failed: None,
            },
        );
        self.to_load.push((player, reference));
        Ok(())
    }

    /// The opener of a lobby, or of a lobby waiting in the queue, chooses
    /// `value` for `setting`.
    fn set(&mut self, player: u32, setting: &str, value: &str) -> Result<(), String> {
        let (game, settings) = match &mut self.state {
            State::Lobby(l) if l.seats.contains(&player) && l.opener() == player => {
                (l.game, &mut l.settings)
            }
            _ => match self.queue.iter_mut().find(|q| q.opener == player) {
                Some(q) => (q.game, &mut q.settings),
                None => return Err("only the opener chooses the settings".into()),
            },
        };
        let offered = &self.games[game].offering.settings;
        let choice = settings::find(offered, setting, value)
            .ok_or_else(|| format!("the game has no setting {setting:?} of {value:?}"))?;
        settings.insert(setting.to_string(), choice);
        Ok(())
    }

    fn open(&mut self, player: u32, id: &str, now: Instant) -> Result<(), String> {
        let game = self
            .on_offer()
            .iter()
            .position(|b| b.offering.id == id)
            .ok_or_else(|| format!("there is no game {id:?}"))?;
        self.open_at(player, game, now)
    }

    /// `player` opens a lobby for game `game`, or a waiting one.
    fn open_at(&mut self, player: u32, game: usize, now: Instant) -> Result<(), String> {
        if self.placed(player) {
            return Err("seated already".into());
        }
        let display = self.display_of(player);
        if self.state == State::Free {
            // Opening a game makes its display the active one.
            self.active = display.clone();
            self.state = State::Lobby(Lobby {
                game,
                display,
                opener: player,
                seats: vec![player],
                since: now,
                invited: Vec::new(),
                until: None,
                settings: self.defaults(game),
            });
            self.full(now);
            return Ok(());
        }
        if self.queue.len() >= MAX_QUEUE {
            return Err("the queue is full".into());
        }
        self.queue.push(Queued {
            game,
            display,
            opener: player,
            seats: vec![player],
            settings: self.defaults(game),
        });
        Ok(())
    }

    fn join(&mut self, player: u32, now: Instant) -> Result<(), String> {
        if self.placed(player) {
            return Err("seated already".into());
        }
        let display = self.display_of(player);
        let (most, late) = match &self.state {
            State::Lobby(Lobby { game, .. }) | State::Running { game, .. } => {
                let offering = &self.games[*game].offering;
                (offering.players[1] as usize, offering.late)
            }
            State::Free | State::Over { .. } => return Err("no game to join".into()),
        };
        match &mut self.state {
            State::Lobby(l) => {
                if l.display != display {
                    return Err(format!("the game gathers at display {}", l.display));
                }
                if l.kept(now) && !l.invited.contains(&player) {
                    return Err("the seats are kept for the last players".into());
                }
                if l.seats.len() >= most {
                    return Err("the game is full".into());
                }
                l.seats.push(player);
                l.since = now;
                self.full(now);
                Ok(())
            }
            State::Running {
                display: at,
                seats,
                waiting,
                ..
            } => {
                if !late {
                    return Err("the game takes no one late".into());
                }
                if *at != display {
                    return Err(format!("the game is played at display {at}"));
                }
                if seats.len() >= most {
                    // Full: wait for a seat (ADR 25).
                    if waiting.len() >= MAX_WAITING {
                        return Err("too many wait for a seat".into());
                    }
                    waiting.push(player);
                    return Ok(());
                }
                seats.push(player);
                let player = self.player(player);
                self.events.push(Event::Join(player));
                Ok(())
            }
            State::Free | State::Over { .. } => Err("no game to join".into()),
        }
    }

    fn queue(&mut self, player: u32, opener: u32) -> Result<(), String> {
        if self.placed(player) {
            return Err("seated already".into());
        }
        let display = self.display_of(player);
        let index = self
            .queue
            .iter()
            .position(|q| q.opener == opener)
            .ok_or_else(|| format!("player {opener} has no game waiting"))?;
        let most = self.most(self.queue[index].game);
        let waiting = &mut self.queue[index];
        if waiting.display != display {
            return Err(format!("the game gathers at display {}", waiting.display));
        }
        if waiting.seats.len() >= most {
            return Err("the game is full".into());
        }
        waiting.seats.push(player);
        Ok(())
    }

    fn start_by(&mut self, player: u32, now: Instant) -> Result<(), String> {
        let State::Lobby(l) = &self.state else {
            return Err("no lobby to start".into());
        };
        if !l.seats.contains(&player) || l.opener() != player {
            return Err("only the opener starts".into());
        }
        let fewest = self.games[l.game].offering.players[0] as usize;
        if l.seats.len() < fewest {
            return Err(format!("the game needs {fewest} players"));
        }
        self.start(now);
        Ok(())
    }

    fn leave(&mut self, player: u32, now: Instant) -> Result<(), String> {
        if let Some(index) = self.queue.iter().position(|q| q.seats.contains(&player)) {
            let waiting = &mut self.queue[index];
            waiting.seats.retain(|&s| s != player);
            match waiting.seats.first() {
                None => {
                    self.queue.remove(index);
                }
                Some(&first) if waiting.opener == player => waiting.opener = first,
                Some(_) => {}
            }
            return Ok(());
        }
        match &mut self.state {
            State::Lobby(l) if l.seats.contains(&player) => {
                l.seats.retain(|&s| s != player);
                l.since = now;
                if l.seats.is_empty() && !l.kept(now) {
                    self.free(now);
                }
                Ok(())
            }
            State::Running { waiting, .. } if waiting.contains(&player) => {
                waiting.retain(|&w| w != player);
                Ok(())
            }
            State::Running { seats, .. } if seats.contains(&player) => {
                self.unseat(player, now, true);
                Ok(())
            }
            _ => Err("not seated".into()),
        }
    }

    /// `player` gives up their seat in the running game: the first one
    /// waiting takes it; with nobody left, the game ends. A game its last
    /// player `left` by choice ends at once, with no end to show and no
    /// seats to keep: the installation is free, or the next lobby comes.
    fn unseat(&mut self, player: u32, now: Instant, left: bool) {
        let State::Running { seats, waiting, .. } = &mut self.state else {
            return;
        };
        let Some(index) = seats.iter().position(|&s| s == player) else {
            return;
        };
        seats.remove(index);
        let next = (!waiting.is_empty()).then(|| waiting.remove(0));
        let empty = seats.is_empty() && next.is_none();
        if let Some(next) = next {
            seats.push(next);
        }
        self.events.push(Event::Leave(player));
        if let Some(next) = next {
            let next = self.player(next);
            self.events.push(Event::Join(next));
        }
        if empty && left {
            self.land(Ending::Closed);
            self.events.clear();
            self.run += 1;
            self.free(now);
        } else if empty {
            self.end(None, now, true);
        }
    }

    /// Game run `run` lets `players` go, as if they had left (ADR 25).
    pub fn release(&mut self, run: u64, players: &[u32], now: Instant) {
        if run == self.run {
            for &player in players {
                self.unseat(player, now, false);
            }
            self.take_seats();
        }
    }

    /// How many wait for a seat in the running game.
    pub fn waiting(&self) -> u32 {
        match &self.state {
            State::Running { waiting, .. } => waiting.len() as u32,
            _ => 0,
        }
    }

    /// An operator ends the lobby or the game running. gangway checked
    /// the operator (ADR 28).
    fn end_by_operator(&mut self, now: Instant) -> Result<(), String> {
        match &self.state {
            State::Lobby(_) => {
                self.free(now);
                Ok(())
            }
            State::Running { .. } => {
                self.end(None, now, true);
                Ok(())
            }
            State::Free | State::Over { .. } => Err("no game to end".into()),
        }
    }

    /// Starts the game running or over anew, with the same players and
    /// settings, or the figurehead while nothing is played; on a captain
    /// in dev mode only (ADR 42).
    fn restart(&mut self, now: Instant) -> Result<(), String> {
        if !self.restarts {
            return Err("only a captain in dev mode restarts games".into());
        }
        self.land(Ending::Restarted);
        if let State::Over {
            game,
            display,
            opener,
            seats,
            waiting,
            settings,
            ..
        } = &self.state
        {
            self.state = State::Running {
                game: *game,
                display: display.clone(),
                opener: *opener,
                seats: seats.clone(),
                waiting: waiting.clone(),
                last: now,
                settings: settings.clone(),
            };
        }
        if let State::Running { last, .. } = &mut self.state {
            *last = now;
        }
        self.run += 1;
        self.events.clear();
        self.embark();
        Ok(())
    }

    /// Starts the lobby's game once it is full.
    fn full(&mut self, now: Instant) {
        if let State::Lobby(l) = &self.state
            && l.seats.len() >= self.most(l.game)
        {
            self.start(now);
        }
    }

    fn start(&mut self, now: Instant) {
        if let State::Lobby(l) = &self.state {
            self.state = State::Running {
                game: l.game,
                display: l.display.clone(),
                opener: l.opener(),
                seats: l.seats.clone(),
                waiting: Vec::new(),
                last: now,
                settings: l.settings.clone(),
            };
            self.run += 1;
            self.events.clear();
            self.embark();
        }
    }

    fn end(&mut self, outcome: Option<Outcome>, now: Instant, held: bool) {
        if matches!(self.state, State::Running { .. }) {
            self.land(if outcome.is_some() {
                Ending::Over
            } else {
                Ending::Closed
            });
        }
        if let State::Running {
            game,
            display,
            opener,
            seats,
            waiting,
            settings,
            ..
        } = &self.state
        {
            self.state = State::Over {
                game: *game,
                display: display.clone(),
                opener: *opener,
                seats: seats.clone(),
                waiting: waiting.clone(),
                outcome,
                since: now,
                held,
                settings: settings.clone(),
            };
        }
    }

    /// Nothing is played: the first lobby of the queue comes, or the
    /// installation is free.
    fn free(&mut self, now: Instant) {
        if self.queue.is_empty() {
            self.state = State::Free;
            // The display played on has a whole turn.
            self.turns.since = Some(now);
        } else {
            self.next(now, None);
        }
    }

    /// The first lobby of the queue becomes the lobby, at its display.
    /// When that is the display of the last game, the seats left are kept
    /// for its players, `last`.
    fn next(&mut self, now: Instant, last: Option<(String, Vec<u32>)>) {
        let queued = self.queue.remove(0);
        self.active = queued.display.clone();
        let mut lobby = Lobby {
            game: queued.game,
            display: queued.display,
            opener: queued.opener,
            seats: queued.seats,
            since: now,
            invited: Vec::new(),
            until: None,
            settings: queued.settings,
        };
        if let Some((display, players)) = last
            && display == lobby.display
        {
            lobby.invited = players
                .into_iter()
                .filter(|p| {
                    !lobby.seats.contains(p) && !self.queue.iter().any(|q| q.seats.contains(p))
                })
                .collect();
            lobby.until = Some(now + self.rules.rematch);
        }
        self.state = State::Lobby(lobby);
        self.full(now);
    }

    /// After a game's outcome: the queue first, else a rematch of the same
    /// game for its players, else free.
    fn after(&mut self, now: Instant) {
        let State::Over {
            game,
            display,
            opener,
            mut seats,
            waiting,
            settings,
            ..
        } = std::mem::replace(&mut self.state, State::Free)
        else {
            return;
        };
        self.run += 1;
        // Those who waited for a seat are invited along with those seated.
        seats.extend(waiting);
        if !self.queue.is_empty() {
            self.next(now, Some((display, seats)));
        } else if !seats.is_empty() && game < self.offered {
            self.state = State::Lobby(Lobby {
                game,
                display,
                opener,
                seats: Vec::new(),
                since: now,
                invited: seats,
                until: Some(now + self.rules.rematch),
                // The same game again, as it was set.
                settings,
            });
        }
    }

    /// Whether `input` is for the game running: a seated player's, or
    /// anyone's for the figurehead. A seated player's input other than
    /// the motion sensor's keeps the game going.
    pub fn input(&mut self, input: &Input, now: Instant) -> bool {
        match &mut self.state {
            State::Free | State::Lobby(_) => true,
            State::Running { seats, last, .. } => {
                let seated = seats.contains(&input.player);
                if seated && input.control != MOTION {
                    *last = now;
                }
                seated
            }
            State::Over { .. } => false,
        }
    }

    /// Ends what has lasted long enough at `now`.
    pub fn tick(&mut self, now: Instant) {
        let rules = self.rules;
        match &mut self.state {
            State::Lobby(l) => {
                if l.until.is_some_and(|until| now >= until) {
                    // The seats kept for the last players are free for all.
                    l.until = None;
                    l.invited.clear();
                    l.since = now;
                    if l.seats.is_empty() {
                        self.free(now);
                    }
                } else if !l.kept(now) && now.duration_since(l.since) >= rules.lobby {
                    self.free(now);
                }
            }
            State::Running { last, .. } if now.duration_since(*last) >= rules.idle => {
                self.end(None, now, true);
            }
            State::Over { since, .. } if now.duration_since(*since) >= rules.over => {
                self.after(now);
            }
            _ => {}
        }
        self.compact(now);
        self.turn(now);
    }

    /// Game run `run` says it is over, with `outcome`.
    pub fn over(&mut self, run: u64, outcome: Outcome, now: Instant) {
        if run == self.run {
            self.end(Some(outcome), now, true);
        }
    }

    /// Run `run` ended on its own: failed, late or gone.
    pub fn failed(&mut self, run: u64, now: Instant) {
        if run != self.run {
            return;
        }
        match &mut self.state {
            State::Running { .. } => {
                self.land(Ending::Failed);
                self.end(None, now, false);
            }
            State::Over { held, .. } => *held = false,
            // The figurehead: anew.
            _ => {}
        }
    }

    /// The comings and goings the running game has not been told of.
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// What the bridge should run.
    pub fn wanted(&self) -> Wanted {
        let run = self.run;
        let game = |game: usize, seats: &[u32], settings: &Chosen| Wanted::Game {
            run,
            dir: self.games[game].dir.clone(),
            players: self.players(seats),
            settings: settings.clone(),
        };
        match &self.state {
            State::Free | State::Lobby(_) => match &self.figurehead {
                Some(dir) => Wanted::Figurehead {
                    run,
                    dir: dir.clone(),
                },
                None => Wanted::Hold { run },
            },
            State::Running {
                game: g,
                seats,
                settings,
                ..
            } => game(*g, seats, settings),
            State::Over { held: false, .. } => Wanted::Hold { run },
            State::Over {
                game: g,
                seats,
                settings,
                ..
            } => game(*g, seats, settings),
        }
    }

    /// The state of play as the phones are told it.
    pub fn status(&self) -> Status {
        let id = |game: usize| self.games[game].offering.id.clone();
        let phase = match &self.state {
            State::Free => Phase::Free,
            State::Lobby(l) => Phase::Lobby {
                game: id(l.game),
                display: l.display.clone(),
                opener: l.opener(),
                seats: self.players(&l.seats),
                invited: l.invited.clone(),
                settings: l.settings.clone(),
            },
            State::Running {
                game,
                display,
                seats,
                waiting,
                ..
            } => Phase::Running {
                game: id(*game),
                display: display.clone(),
                seats: self.players(seats),
                waiting: self.players(waiting),
            },
            State::Over {
                game,
                display,
                seats,
                outcome,
                ..
            } => Phase::Over {
                game: id(*game),
                display: display.clone(),
                seats: self.players(seats),
                outcome: outcome.clone(),
            },
        };
        Status {
            display: self.active.clone(),
            games: self.on_offer().iter().map(|b| b.offering.clone()).collect(),
            phase,
            queue: self
                .queue
                .iter()
                .map(|q| Waiting {
                    game: id(q.game),
                    display: q.display.clone(),
                    opener: q.opener,
                    seats: self.players(&q.seats),
                    settings: q.settings.clone(),
                })
                .collect(),
            others: self.games[self.offered..]
                .iter()
                .map(|b| b.offering.clone())
                .collect(),
            bringing: self.bringing.values().cloned().collect(),
            own: self.own,
        }
    }
}

/// Why a game may not be brought from `text` where players may bring
/// their own, `own`, but not from `blocked`; none if it may.
fn refusal(own: bool, blocked: &[String], text: &str) -> Option<String> {
    if !own {
        return Some("players bring no games of their own here".into());
    }
    let reference = Reference::parse(text.trim()).ok()?;
    pixelgischt::games::blocks(blocked, &reference.owner, &reference.repo).then(|| {
        format!(
            "games from {}/{} are blocked here",
            reference.owner, reference.repo
        )
    })
}

/// Whether `a` and `b` are the same, in a time that depends only on their
/// lengths.
#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::settings::{Choice, Setting};

    fn berth(id: &str, players: [u32; 2], late: bool) -> Berth {
        Berth {
            offering: Offering {
                id: id.into(),
                name: id.to_uppercase(),
                players,
                late,
                settings: Vec::new(),
                source: None,
            },
            dir: PathBuf::from(format!("games/{id}")),
            about: About::default(),
        }
    }

    /// The race's one setting: its length, short by default.
    fn laps() -> Vec<Setting> {
        let choice = |value: &str| Choice {
            value: value.into(),
            label: value.into(),
        };
        vec![Setting {
            name: "laps".into(),
            label: "Laps".into(),
            choices: vec![choice("3"), choice("10")],
            default: 0,
        }]
    }

    /// Duel for exactly two, race for one to three and late joiners; the
    /// crew at the hall.
    fn quarters() -> (Quarters, Instant) {
        let mut q = Quarters::new(
            Some("games/figurehead".into()),
            vec![berth("duel", [2, 2], false), {
                let mut race = berth("race", [1, 3], true);
                race.offering.settings = laps();
                race
            }],
            Rules::default(),
        );
        q.moved("hall");
        (q, Instant::now())
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn open(id: &str) -> Request {
        Request::Open(id.into())
    }

    fn phase(q: &Quarters) -> Phase {
        q.status().phase
    }

    fn seats(numbers: &[u32]) -> Vec<Player> {
        numbers
            .iter()
            .map(|&n| Player {
                number: n,
                name: format!("Player {n}"),
            })
            .collect()
    }

    fn turn(player: u32) -> Input {
        Input {
            player,
            control: "turn".into(),
            value: 1.0,
        }
    }

    thread_local! {
        /// The voyages' clock in these tests, in seconds since the epoch.
        static CLOCK: std::cell::Cell<u64> = const { std::cell::Cell::new(100) };
    }

    fn clock() -> u64 {
        CLOCK.with(|c| c.get())
    }

    fn set_clock(at: u64) {
        CLOCK.with(|c| c.set(at));
    }

    /// Quarters whose voyages take the time from [`CLOCK`], set to 100.
    fn clocked(mut q: Quarters) -> Quarters {
        set_clock(100);
        q.clock = clock;
        q
    }

    /// Race opened by 1 and started: running at the hall.
    fn racing() -> (Quarters, Instant) {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        (q, t)
    }

    #[test]
    fn free_runs_the_figurehead_and_offers_the_games() {
        let (q, _) = quarters();
        assert_eq!(
            q.wanted(),
            Wanted::Figurehead {
                run: 0,
                dir: "games/figurehead".into()
            }
        );
        let status = q.status();
        assert_eq!(status.display, "hall");
        assert_eq!(status.phase, Phase::Free);
        assert_eq!(status.games.len(), 2);
        assert_eq!(status.games[0].id, "duel");
        assert!(status.queue.is_empty());
    }

    #[test]
    fn a_full_lobby_starts_by_itself() {
        let (mut q, t) = quarters();
        q.aboard(7, "hall", " Anna ");
        q.request(7, open("duel"), t).unwrap();
        assert_eq!(
            phase(&q),
            Phase::Lobby {
                game: "duel".into(),
                display: "hall".into(),
                opener: 7,
                seats: vec![Player {
                    number: 7,
                    name: "Anna".into()
                }],
                invited: vec![],
                settings: Chosen::new(),
            }
        );
        // The figurehead still runs.
        assert_eq!(q.wanted().run(), 0);
        assert!(matches!(q.wanted(), Wanted::Figurehead { .. }));
        assert_eq!(
            q.request(7, Request::Start, t),
            Err("the game needs 2 players".into())
        );
        q.request(3, Request::Join, t).unwrap();
        assert_eq!(
            q.wanted(),
            Wanted::Game {
                run: 1,
                dir: "games/duel".into(),
                players: vec![
                    Player {
                        number: 7,
                        name: "Anna".into()
                    },
                    Player {
                        number: 3,
                        name: "Player 3".into()
                    },
                ],
                settings: Chosen::new(),
            }
        );
        assert!(q.take_events().is_empty());
    }

    #[test]
    fn the_opener_starts_once_enough_are_seated() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(2, Request::Join, t).unwrap();
        assert!(q.request(2, Request::Join, t).is_err());
        assert_eq!(
            q.request(2, Request::Start, t),
            Err("only the opener starts".into())
        );
        assert!(q.request(5, Request::Start, t).is_err());
        q.request(1, Request::Start, t).unwrap();
        assert_eq!(
            phase(&q),
            Phase::Running {
                game: "race".into(),
                display: "hall".into(),
                seats: seats(&[1, 2]),
                waiting: vec![],
            }
        );
        assert!(q.request(1, Request::Start, t).is_err());
    }

    #[test]
    fn the_lobby_passes_to_the_next_and_closes_empty() {
        let (mut q, t) = quarters();
        assert!(q.request(1, Request::Leave, t).is_err());
        assert!(q.request(1, Request::Join, t).is_err());
        assert!(q.request(1, open("chess"), t).is_err());
        q.request(1, open("race"), t).unwrap();
        q.request(2, Request::Join, t).unwrap();
        assert!(q.request(3, Request::Leave, t).is_err());
        q.request(1, Request::Leave, t).unwrap();
        assert!(matches!(phase(&q), Phase::Lobby { opener: 2, .. }));
        q.request(2, Request::Start, t).unwrap();
        assert!(matches!(phase(&q), Phase::Running { .. }));
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Leave, t).unwrap();
        assert_eq!(phase(&q), Phase::Free);
        assert_eq!(q.wanted().run(), 0);
    }

    #[test]
    fn a_lobby_lapses() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.tick(t + secs(100));
        q.request(2, Request::Join, t + secs(100)).unwrap();
        // Joining keeps it open.
        q.tick(t + secs(200));
        assert!(matches!(phase(&q), Phase::Lobby { .. }));
        q.tick(t + secs(220));
        assert_eq!(phase(&q), Phase::Free);
    }

    fn three() -> Vec<String> {
        vec!["hall".into(), "foyer".into(), "cellar".into()]
    }

    #[test]
    fn while_nothing_is_played_the_displays_take_turns_in_order() {
        let (mut q, t) = quarters();
        q.turn_among(three(), secs(60));
        q.tick(t);
        q.tick(t + secs(59));
        assert_eq!(q.display(), "hall");
        q.tick(t + secs(60));
        assert_eq!(q.display(), "foyer");
        assert_eq!(q.status().display, "foyer");
        // A whole turn from when it came.
        q.tick(t + secs(119));
        assert_eq!(q.display(), "foyer");
        q.tick(t + secs(120));
        assert_eq!(q.display(), "cellar");
        q.tick(t + secs(180));
        assert_eq!(q.display(), "hall");
    }

    #[test]
    fn no_turns_for_zero_seconds_or_a_single_display() {
        let (mut q, t) = quarters();
        q.turn_among(three(), Duration::ZERO);
        q.tick(t);
        q.tick(t + secs(3600));
        assert_eq!(q.display(), "hall");
        q.turn_among(vec!["hall".into()], secs(60));
        q.tick(t + secs(7200));
        assert_eq!(q.display(), "hall");
        q.turn_among(Vec::new(), secs(60));
        q.tick(t + secs(9000));
        assert_eq!(q.display(), "hall");
    }

    #[test]
    fn a_lobby_stops_the_turns_and_free_they_go_on_from_its_display() {
        let (mut q, t) = quarters();
        q.turn_among(three(), secs(60));
        q.tick(t);
        q.aboard(1, "cellar", "Anna");
        q.request(1, open("race"), t + secs(30)).unwrap();
        assert_eq!(q.display(), "cellar");
        q.tick(t + secs(60));
        q.tick(t + secs(90));
        assert_eq!(q.display(), "cellar");
        q.request(1, Request::Leave, t + secs(100)).unwrap();
        assert_eq!(phase(&q), Phase::Free);
        // A whole turn from when the lobby closed.
        q.tick(t + secs(159));
        assert_eq!(q.display(), "cellar");
        q.tick(t + secs(160));
        assert_eq!(q.display(), "hall");
    }

    #[test]
    fn a_display_gone_turns_to_the_first_and_a_move_shows_a_whole_turn() {
        let (mut q, t) = quarters();
        q.turn_among(three(), secs(60));
        q.tick(t);
        q.tick(t + secs(60));
        assert_eq!(q.display(), "foyer");
        // Foyer is no longer listed: on to the first.
        q.turn_among(vec!["hall".into(), "cellar".into()], secs(60));
        q.tick(t + secs(120));
        assert_eq!(q.display(), "hall");
        // The operator moved the crew: that display has its whole turn.
        q.tick(t + secs(150));
        q.moved("cellar");
        q.tick(t + secs(181));
        assert_eq!(q.display(), "cellar");
        q.tick(t + secs(209));
        assert_eq!(q.display(), "cellar");
        q.tick(t + secs(241));
        assert_eq!(q.display(), "hall");
    }

    #[test]
    fn a_display_the_crew_cannot_get_to_is_passed_by() {
        let (mut q, t) = quarters();
        q.turn_among(three(), secs(60));
        q.tick(t);
        q.tick(t + secs(60));
        assert_eq!(q.display(), "foyer");
        q.tick(t + secs(120));
        assert_eq!(q.display(), "cellar");
        // Cellar does not answer: the crew stays at foyer for a turn, and
        // then goes on to hall, not to cellar again.
        q.unreached("foyer");
        q.tick(t + secs(121));
        assert_eq!(q.display(), "foyer");
        q.tick(t + secs(180));
        assert_eq!(q.display(), "foyer");
        q.tick(t + secs(181));
        assert_eq!(q.display(), "hall");
    }

    #[test]
    fn a_turn_waits_for_a_sounding_to_end() {
        let (mut q, t) = quarters();
        q.turn_among(three(), secs(60));
        q.tick(t);
        q.hold_turns(true);
        q.tick(t + secs(60));
        q.tick(t + secs(90));
        assert_eq!(q.display(), "hall");
        q.hold_turns(false);
        q.tick(t + secs(91));
        assert_eq!(q.display(), "foyer");
    }

    #[test]
    fn opening_at_another_display_makes_it_active() {
        let (mut q, t) = quarters();
        q.aboard(1, "foyer", "Anna");
        q.aboard(2, "hall", "Bo");
        q.request(1, open("race"), t).unwrap();
        assert_eq!(q.display(), "foyer");
        assert_eq!(q.status().display, "foyer");
        // Only from the lobby's display.
        assert_eq!(
            q.request(2, Request::Join, t),
            Err("the game gathers at display foyer".into())
        );
        q.aboard(2, "foyer", "Bo");
        q.request(2, Request::Join, t).unwrap();
        // The bridge moved the crew back by hand: so be it.
        q.moved("hall");
        assert_eq!(q.display(), "hall");
    }

    #[test]
    fn only_seated_players_play_and_late_ones_join_at_the_display() {
        let (mut q, t) = racing();
        assert!(q.input(&turn(1), t));
        assert!(!q.input(&turn(2), t));
        q.aboard(2, "hall", "Bo");
        q.request(2, Request::Join, t).unwrap();
        q.aboard(4, "foyer", "Cy");
        assert_eq!(
            q.request(4, Request::Join, t),
            Err("the game is played at display hall".into())
        );
        q.request(3, Request::Join, t).unwrap();
        assert!(q.input(&turn(2), t));
        q.request(3, Request::Leave, t).unwrap();
        assert_eq!(
            q.take_events(),
            [
                Event::Join(Player {
                    number: 2,
                    name: "Bo".into()
                }),
                Event::Join(Player {
                    number: 3,
                    name: "Player 3".into()
                }),
                Event::Leave(3),
            ]
        );
        assert!(q.take_events().is_empty());
        // The run goes on.
        assert_eq!(q.wanted().run(), 1);
    }

    #[test]
    fn a_voyage_runs_from_the_games_start_to_its_outcome() {
        let (q, t) = quarters();
        let mut q = clocked(q);
        // The figurehead and a lobby are no voyage.
        assert!(q.voyages().is_empty());
        q.request(1, open("race"), t).unwrap();
        assert!(q.voyages().is_empty());
        set_clock(110);
        q.request(1, Request::Start, t).unwrap();
        let started = Voyage {
            n: 1,
            game: "race".into(),
            name: "RACE".into(),
            source: None,
            display: "hall".into(),
            started: 110,
            ended: None,
            ending: None,
            most: 1,
            players: 1,
        };
        assert_eq!(q.voyages(), [started]);
        // Players come and go: the most at once, and all who sat.
        q.request(2, Request::Join, t).unwrap();
        q.request(3, Request::Join, t).unwrap();
        q.request(3, Request::Leave, t).unwrap();
        q.request(4, Request::Join, t).unwrap();
        q.release(1, &[2], t);
        let voyage = &q.voyages()[0];
        assert_eq!((voyage.most, voyage.players), (3, 4));
        set_clock(170);
        q.over(1, outcome(), t);
        let voyage = &q.voyages()[0];
        assert_eq!(
            (voyage.ended, voyage.ending),
            (Some(170), Some(Ending::Over))
        );
        // Once over, nothing changes it.
        q.request(4, Request::Leave, t).ok();
        set_clock(200);
        q.failed(1, t);
        assert_eq!(q.voyages()[0].ended, Some(170));
        assert_eq!(q.voyages()[0].ending, Some(Ending::Over));
    }

    #[test]
    fn a_voyage_ends_closed_when_left_idle_or_ended_and_failed_when_the_game_fails() {
        let ending = |end: &dyn Fn(&mut Quarters, Instant)| {
            let (q, t) = quarters();
            let mut q = clocked(q);
            q.request(1, open("race"), t).unwrap();
            q.request(1, Request::Start, t).unwrap();
            set_clock(130);
            end(&mut q, t);
            let voyage = q.voyages().pop().unwrap();
            assert_eq!(voyage.ended, Some(130));
            voyage.ending
        };
        let left = ending(&|q, t| q.request(1, Request::Leave, t).unwrap());
        assert_eq!(left, Some(Ending::Closed));
        let idle = ending(&|q, t| q.tick(t + Rules::default().idle));
        assert_eq!(idle, Some(Ending::Closed));
        let ended = ending(&|q, t| q.request(1, Request::End, t).unwrap());
        assert_eq!(ended, Some(Ending::Closed));
        let failed = ending(&|q, t| q.failed(1, t));
        assert_eq!(failed, Some(Ending::Failed));
    }

    #[test]
    fn a_restart_ends_the_voyage_and_begins_the_next() {
        let (q, t) = quarters();
        let mut q = clocked(q);
        q.allow_restarts();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        q.request(1, Request::Restart, t).unwrap();
        // The game running restarted, then the one over.
        q.over(2, outcome(), t);
        q.request(1, Request::Restart, t).unwrap();
        let endings: Vec<_> = q.voyages().iter().map(|v| (v.n, v.ending)).collect();
        assert_eq!(
            endings,
            [
                (1, Some(Ending::Restarted)),
                (2, Some(Ending::Over)),
                (3, None)
            ],
            "{:?}",
            q.voyages()
        );
        // While nothing is played, a restart is the figurehead's: no voyage.
        let (q, t) = quarters();
        let mut q = clocked(q);
        q.allow_restarts();
        q.request(1, Request::Restart, t).unwrap();
        assert!(q.voyages().is_empty());
    }

    #[test]
    fn the_latest_voyages_are_kept() {
        let (q, t) = quarters();
        let mut q = clocked(q);
        q.allow_restarts();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        for _ in 0..MAX_VOYAGES + 5 {
            q.request(1, Request::Restart, t).unwrap();
        }
        let voyages = q.voyages();
        assert_eq!(voyages.len(), MAX_VOYAGES);
        assert_eq!(voyages.last().unwrap().n, q.wanted().run());
        assert!(
            voyages[..MAX_VOYAGES - 1]
                .iter()
                .all(|v| v.ending == Some(Ending::Restarted))
        );
    }

    #[test]
    fn players_wait_for_a_seat_in_a_full_game() {
        let (mut q, t) = racing();
        q.request(2, Request::Join, t).unwrap();
        q.request(3, Request::Join, t).unwrap();
        q.take_events();
        // Full: 4 and 5 wait, in order; not at another display.
        q.request(4, Request::Join, t).unwrap();
        q.aboard(5, "hall", "Ed");
        q.request(5, Request::Join, t).unwrap();
        q.aboard(6, "foyer", "");
        assert_eq!(
            q.request(6, Request::Join, t),
            Err("the game is played at display hall".into())
        );
        assert_eq!(q.request(4, Request::Join, t), Err("seated already".into()));
        assert_eq!(q.request(4, open("duel"), t), Err("seated already".into()));
        assert_eq!(q.waiting(), 2);
        assert_eq!(
            phase(&q),
            Phase::Running {
                game: "race".into(),
                display: "hall".into(),
                seats: seats(&[1, 2, 3]),
                waiting: vec![
                    Player {
                        number: 4,
                        name: "Player 4".into()
                    },
                    Player {
                        number: 5,
                        name: "Ed".into()
                    },
                ],
            }
        );
        // Waiting is no seat: no input for the game.
        assert!(!q.input(&turn(4), t));
        assert!(q.take_events().is_empty());
        // A seat frees: the first waiting takes it.
        q.request(2, Request::Leave, t).unwrap();
        assert_eq!(
            q.take_events(),
            [
                Event::Leave(2),
                Event::Join(Player {
                    number: 4,
                    name: "Player 4".into()
                }),
            ]
        );
        assert!(
            matches!(&phase(&q), Phase::Running { seats: s, waiting, .. }
            if *s == seats(&[1, 3, 4]) && waiting.len() == 1)
        );
        // Leaving the waiting list.
        q.request(5, Request::Leave, t).unwrap();
        assert_eq!(q.waiting(), 0);
        assert!(q.take_events().is_empty());
        assert!(q.request(5, Request::Leave, t).is_err());
        // Not more than so many wait.
        for n in 10..10 + MAX_WAITING as u32 {
            q.request(n, Request::Join, t).unwrap();
        }
        assert_eq!(
            q.request(99, Request::Join, t),
            Err("too many wait for a seat".into())
        );
    }

    #[test]
    fn the_game_lets_players_go() {
        let (mut q, t) = racing();
        q.request(2, Request::Join, t).unwrap();
        q.request(3, Request::Join, t).unwrap();
        q.request(4, Request::Join, t).unwrap();
        q.take_events();
        // From an earlier run: not this game's.
        q.release(0, &[1], t);
        assert!(q.take_events().is_empty());
        // Players not seated are ignored.
        q.release(1, &[2, 9], t);
        assert_eq!(
            q.take_events(),
            [
                Event::Leave(2),
                Event::Join(Player {
                    number: 4,
                    name: "Player 4".into()
                }),
            ]
        );
        // The one let go may wait again.
        q.request(2, Request::Join, t).unwrap();
        assert_eq!(q.waiting(), 1);
        // Everyone let go, with someone waiting: the game goes on.
        q.release(1, &[1, 3], t);
        assert!(matches!(&phase(&q), Phase::Running { seats: s, .. } if *s == seats(&[4, 2])));
        q.release(1, &[4, 2], t);
        assert!(matches!(phase(&q), Phase::Over { .. }));
    }

    #[test]
    fn those_waiting_are_invited_to_the_rematch() {
        let (mut q, t) = racing();
        q.request(2, Request::Join, t).unwrap();
        q.request(3, Request::Join, t).unwrap();
        q.request(4, Request::Join, t).unwrap();
        q.over(1, Outcome::default(), t);
        assert_eq!(q.waiting(), 0);
        q.tick(t + secs(10));
        assert!(matches!(&phase(&q), Phase::Lobby { invited, .. } if *invited == [1, 2, 3, 4]));
    }

    #[test]
    fn a_game_without_late_joining_refuses_them() {
        let (mut q, t) = quarters();
        q.request(1, open("duel"), t).unwrap();
        q.request(2, Request::Join, t).unwrap();
        assert_eq!(
            q.request(3, Request::Join, t),
            Err("the game takes no one late".into())
        );
    }

    #[test]
    fn a_game_left_by_its_last_player_ends_at_once() {
        let (mut q, t) = racing();
        q.request(1, Request::Leave, t).unwrap();
        // No end to show, no seats to keep: free, the figurehead next.
        assert_eq!(phase(&q), Phase::Free);
        assert!(matches!(q.wanted(), Wanted::Figurehead { run: 2, .. }));
        // Input is the figurehead's now; the game hears of no leaving.
        assert!(q.input(&turn(1), t));
        assert!(q.take_events().is_empty());
        // The voyage ended so, closed by its players.
        let voyage = q.voyages().pop().unwrap();
        assert_eq!(voyage.ending, Some(Ending::Closed));
        // The one who left opens a game right away.
        q.request(1, open("race"), t).unwrap();
        assert!(matches!(phase(&q), Phase::Lobby { .. }));
    }

    #[test]
    fn a_game_left_by_its_last_player_gives_way_to_the_queue() {
        let (mut q, t) = racing();
        q.aboard(4, "foyer", "Cy");
        q.request(4, open("duel"), t).unwrap();
        q.request(1, Request::Leave, t).unwrap();
        assert!(
            matches!(phase(&q), Phase::Lobby { ref game, ref display, .. } if game == "duel" && display == "foyer"),
            "{:?}",
            phase(&q)
        );
        assert_eq!(q.display(), "foyer");
    }

    #[test]
    fn a_game_whose_players_the_game_lets_go_shows_its_end() {
        let (mut q, t) = racing();
        // The game lets its last player go (ADR 25): its own end.
        q.release(1, &[1], t);
        assert!(matches!(phase(&q), Phase::Over { outcome: None, .. }));
        // The game still runs, without anyone's input, until the end is
        // shown long enough.
        assert!(matches!(q.wanted(), Wanted::Game { run: 1, .. }));
        q.tick(t + secs(9));
        assert!(matches!(phase(&q), Phase::Over { .. }));
        q.tick(t + secs(10));
        assert_eq!(phase(&q), Phase::Free);
        assert!(matches!(q.wanted(), Wanted::Figurehead { run: 2, .. }));
    }

    #[test]
    fn a_game_without_input_ends() {
        let (mut q, t) = racing();
        q.input(&turn(1), t + secs(50));
        // The motion sensor is no sign of life.
        let motion = Input {
            player: 1,
            control: MOTION.into(),
            value: 1.0,
        };
        assert!(q.input(&motion, t + secs(100)));
        q.tick(t + secs(109));
        assert!(matches!(phase(&q), Phase::Running { .. }));
        q.tick(t + secs(110));
        assert!(matches!(phase(&q), Phase::Over { outcome: None, .. }));
    }

    #[test]
    fn the_game_tells_its_outcome() {
        let (mut q, t) = racing();
        let outcome = Outcome {
            text: "Player 1 wins".into(),
            items: vec![],
        };
        // From an earlier run: not this game's.
        q.over(0, outcome.clone(), t);
        assert!(matches!(phase(&q), Phase::Running { .. }));
        q.over(1, outcome.clone(), t);
        assert!(matches!(phase(&q), Phase::Over { outcome: Some(o), .. } if o == outcome));
        // Said again: the first stands.
        q.over(
            1,
            Outcome {
                text: "again".into(),
                items: vec![],
            },
            t,
        );
        assert!(matches!(phase(&q), Phase::Over { outcome: Some(o), .. } if o == outcome));
    }

    #[test]
    fn a_failed_game_is_over_without_a_helm() {
        let (mut q, t) = quarters();
        // The figurehead failing changes nothing.
        q.failed(0, t);
        assert_eq!(phase(&q), Phase::Free);
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        q.failed(1, t);
        assert!(matches!(phase(&q), Phase::Over { outcome: None, .. }));
        assert_eq!(q.wanted(), Wanted::Hold { run: 1 });
        q.tick(t + secs(10));
        assert!(matches!(q.wanted(), Wanted::Figurehead { run: 2, .. }));
    }

    #[test]
    fn a_game_that_fails_while_its_end_shows_holds() {
        let (mut q, t) = racing();
        q.over(1, Outcome::default(), t);
        assert!(matches!(q.wanted(), Wanted::Game { .. }));
        q.failed(1, t);
        assert_eq!(q.wanted(), Wanted::Hold { run: 1 });
    }

    #[test]
    fn the_last_players_get_a_rematch() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(2, Request::Join, t).unwrap();
        q.request(2, Request::Start, t).unwrap_err();
        q.request(1, Request::Start, t).unwrap();
        q.over(1, Outcome::default(), t);
        q.tick(t + secs(10));
        let t = t + secs(10);
        // The same game, the same display, seats kept for the last
        // players, the opener still the opener.
        assert_eq!(
            phase(&q),
            Phase::Lobby {
                game: "race".into(),
                display: "hall".into(),
                opener: 1,
                seats: vec![],
                invited: vec![1, 2],
                settings: Chosen::from([("laps".into(), 0)]),
            }
        );
        assert_eq!(
            q.request(3, Request::Join, t),
            Err("the seats are kept for the last players".into())
        );
        q.request(2, Request::Join, t).unwrap();
        // The opener has not come back: the first seated starts.
        assert!(matches!(phase(&q), Phase::Lobby { opener: 2, .. }));
        q.request(1, Request::Join, t).unwrap();
        assert!(matches!(phase(&q), Phase::Lobby { opener: 1, .. }));
        // After the rematch's time, anyone at the display.
        q.tick(t + secs(30));
        assert!(matches!(&phase(&q), Phase::Lobby { invited, .. } if invited.is_empty()));
        q.request(3, Request::Join, t + secs(30)).unwrap();
        assert!(matches!(phase(&q), Phase::Running { .. }));
    }

    #[test]
    fn a_rematch_nobody_takes_ends_free() {
        let (mut q, t) = racing();
        q.over(1, Outcome::default(), t);
        q.tick(t + secs(10));
        assert!(matches!(phase(&q), Phase::Lobby { .. }));
        q.tick(t + secs(39));
        assert!(matches!(phase(&q), Phase::Lobby { .. }));
        q.tick(t + secs(40));
        assert_eq!(phase(&q), Phase::Free);
        // A rematch left by everyone in its time stays until its time.
        let (mut q, t) = racing();
        q.over(1, Outcome::default(), t);
        q.tick(t + secs(10));
        q.request(1, Request::Join, t + secs(11)).unwrap();
        q.request(1, Request::Leave, t + secs(12)).unwrap();
        assert!(matches!(phase(&q), Phase::Lobby { .. }));
        q.tick(t + secs(40));
        assert_eq!(phase(&q), Phase::Free);
    }

    #[test]
    fn lobbies_wait_in_the_queue_and_come_first() {
        let (mut q, t) = racing();
        q.aboard(4, "foyer", "Di");
        q.aboard(5, "foyer", "Ed");
        q.aboard(6, "hall", "Fi");
        // Seated players do not queue.
        assert_eq!(q.request(1, open("duel"), t), Err("seated already".into()));
        q.request(4, open("duel"), t).unwrap();
        assert_eq!(q.request(4, open("race"), t), Err("seated already".into()));
        assert_eq!(
            q.request(6, Request::Queue(4), t),
            Err("the game gathers at display foyer".into())
        );
        assert_eq!(
            q.request(5, Request::Queue(9), t),
            Err("player 9 has no game waiting".into())
        );
        q.request(5, Request::Queue(4), t).unwrap();
        q.request(6, open("race"), t).unwrap();
        let queue = q.status().queue;
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0].game, "duel");
        assert_eq!(queue[0].display, "foyer");
        assert_eq!(queue[0].seats.len(), 2);
        // The game running is not disturbed.
        assert_eq!(q.display(), "hall");
        q.over(1, Outcome::default(), t);
        q.tick(t + secs(10));
        // The duel is full: it starts at once, at the foyer; the race
        // waits on.
        assert_eq!(q.display(), "foyer");
        assert!(matches!(&phase(&q), Phase::Running { game, .. } if game == "duel"));
        assert_eq!(q.status().queue.len(), 1);
        assert!(matches!(q.wanted(), Wanted::Game { run: 3, .. }));
    }

    #[test]
    fn the_last_players_get_the_seats_left_at_their_display() {
        let (mut q, t) = racing();
        q.request(2, Request::Join, t).unwrap();
        // Player 3 waits for the next race at the same display.
        q.request(3, open("race"), t).unwrap();
        q.over(1, Outcome::default(), t);
        q.tick(t + secs(10));
        assert_eq!(
            phase(&q),
            Phase::Lobby {
                game: "race".into(),
                display: "hall".into(),
                opener: 3,
                seats: seats(&[3]),
                invited: vec![1, 2],
                settings: Chosen::from([("laps".into(), 0)]),
            }
        );
        // At another display, no rematch.
        let (mut q, t) = racing();
        q.aboard(3, "foyer", "");
        q.request(3, open("race"), t).unwrap();
        q.over(1, Outcome::default(), t);
        q.tick(t + secs(10));
        assert!(matches!(&phase(&q), Phase::Lobby { display, invited, .. }
            if display == "foyer" && invited.is_empty()));
    }

    #[test]
    fn leaving_the_queue() {
        let (mut q, t) = racing();
        q.request(3, open("duel"), t).unwrap();
        q.request(4, Request::Queue(3), t).unwrap();
        q.request(3, Request::Leave, t).unwrap();
        assert_eq!(q.status().queue[0].opener, 4);
        q.request(4, Request::Leave, t).unwrap();
        assert!(q.status().queue.is_empty());
        for n in 10..10 + MAX_QUEUE as u32 {
            q.request(n, open("race"), t).unwrap();
        }
        assert_eq!(
            q.request(99, open("race"), t),
            Err("the queue is full".into())
        );
    }

    #[test]
    fn a_lapsed_lobby_lets_the_queue_come() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(2, open("duel"), t).unwrap();
        q.tick(t + secs(120));
        assert!(matches!(&phase(&q), Phase::Lobby { game, opener: 2, .. } if game == "duel"));
    }

    #[test]
    fn the_operator_ends_a_game() {
        let (mut q, t) = racing();
        q.request(9, Request::End, t).unwrap();
        assert!(matches!(phase(&q), Phase::Over { outcome: None, .. }));
        assert_eq!(q.request(9, Request::End, t), Err("no game to end".into()));
        // A lobby too.
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(9, Request::End, t).unwrap();
        assert_eq!(phase(&q), Phase::Free);
    }

    #[test]
    fn restarts_only_in_dev_mode() {
        let (mut q, t) = racing();
        let before = q.wanted();
        assert_eq!(
            q.request(1, Request::Restart, t),
            Err("only a captain in dev mode restarts games".into())
        );
        assert_eq!(q.wanted(), before);
    }

    #[test]
    fn a_restart_runs_the_game_anew_with_its_players_and_settings() {
        let (mut q, t) = quarters();
        q.allow_restarts();
        q.request(1, open("race"), t).unwrap();
        q.request(
            1,
            Request::Set {
                setting: "laps".into(),
                value: "10".into(),
            },
            t,
        )
        .unwrap();
        q.aboard(2, "hall", "Bo");
        q.request(2, Request::Join, t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        let first = q.wanted();
        let Wanted::Game { run, .. } = first else {
            panic!("no game: {first:?}");
        };
        // Anyone on the dev route may: the author's phones.
        q.request(2, Request::Restart, t + secs(5)).unwrap();
        let Wanted::Game {
            run: again,
            dir,
            players,
            settings,
        } = q.wanted()
        else {
            panic!("no game");
        };
        assert_eq!(again, run + 1);
        assert_eq!(dir, PathBuf::from("games/race"));
        assert_eq!(players.iter().map(|p| p.number).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(settings.get("laps"), Some(&1));
        // Over too: running again.
        q.over(again, Outcome::default(), t + secs(6));
        assert!(matches!(phase(&q), Phase::Over { .. }));
        q.request(1, Request::Restart, t + secs(7)).unwrap();
        assert!(matches!(phase(&q), Phase::Running { .. }));
        assert_eq!(q.wanted().run(), again + 1);
        // Nothing played: the figurehead anew.
        let (mut q, t) = quarters();
        q.allow_restarts();
        q.request(1, Request::Restart, t).unwrap();
        assert_eq!(
            q.wanted(),
            Wanted::Figurehead {
                run: 1,
                dir: "games/figurehead".into()
            }
        );
    }

    #[test]
    fn a_game_offered_anew_with_other_settings_restarts_at_their_defaults() {
        let (mut q, t) = quarters();
        q.allow_restarts();
        q.request(1, open("race"), t).unwrap();
        q.request(
            1,
            Request::Set {
                setting: "laps".into(),
                value: "10".into(),
            },
            t,
        )
        .unwrap();
        q.request(1, Request::Start, t).unwrap();
        let reoffer = |q: &mut Quarters, settings: Vec<Setting>| {
            let mut race = berth("race", [1, 3], true);
            race.offering.settings = settings;
            q.offer(
                Some("games/figurehead".into()),
                vec![berth("duel", [2, 2], false), race],
                t,
            );
            q.request(1, Request::Restart, t).unwrap();
            match q.wanted() {
                Wanted::Game { settings, .. } => settings,
                other => panic!("no game: {other:?}"),
            }
        };
        // The same settings: kept.
        assert_eq!(reoffer(&mut q, laps()).get("laps"), Some(&1));
        // Others: their defaults.
        let mut longer = laps();
        longer[0].choices.push(Choice {
            value: "20".into(),
            label: "20".into(),
        });
        assert_eq!(reoffer(&mut q, longer).get("laps"), Some(&0));
    }

    #[test]
    fn the_opener_chooses_the_settings_and_the_game_starts_with_them() {
        let (mut q, t) = quarters();
        let set = |value: &str| Request::Set {
            setting: "laps".into(),
            value: value.into(),
        };
        let settings = |q: &Quarters| match phase(q) {
            Phase::Lobby { settings, .. } => settings,
            other => panic!("no lobby: {other:?}"),
        };
        // Nothing to set without a lobby.
        assert!(q.request(1, set("10"), t).is_err());
        // Opened at the defaults.
        q.request(1, open("race"), t).unwrap();
        assert_eq!(settings(&q), Chosen::from([("laps".into(), 0)]));
        q.request(2, Request::Join, t).unwrap();
        // Only the opener, only what the game has.
        assert_eq!(
            q.request(2, set("10"), t),
            Err("only the opener chooses the settings".into())
        );
        assert!(q.request(1, set("5"), t).is_err());
        let other = Request::Set {
            setting: "speed".into(),
            value: "3".into(),
        };
        assert!(q.request(1, other, t).is_err());
        assert_eq!(settings(&q), Chosen::from([("laps".into(), 0)]));
        q.request(1, set("10"), t).unwrap();
        assert_eq!(settings(&q), Chosen::from([("laps".into(), 1)]));
        // The game starts with them, and keeps them while it runs.
        q.request(1, Request::Start, t).unwrap();
        let wanted = |q: &Quarters| match q.wanted() {
            Wanted::Game { settings, .. } => settings,
            other => panic!("no game: {other:?}"),
        };
        assert_eq!(wanted(&q), Chosen::from([("laps".into(), 1)]));
        assert!(q.request(1, set("3"), t).is_err());
        // A lobby waiting in the queue: its opener chooses, at the
        // defaults first.
        q.request(3, open("race"), t).unwrap();
        q.request(4, Request::Queue(3), t).unwrap();
        assert_eq!(status_queue(&q), Chosen::from([("laps".into(), 0)]));
        assert!(q.request(4, set("10"), t).is_err());
        q.request(3, set("10"), t).unwrap();
        assert_eq!(status_queue(&q), Chosen::from([("laps".into(), 1)]));
        // Over: the queued lobby comes with its settings, and starts with
        // them.
        q.over(1, Outcome::default(), t);
        q.tick(t + secs(10));
        assert_eq!(settings(&q), Chosen::from([("laps".into(), 1)]));
        q.request(3, Request::Start, t + secs(10)).unwrap();
        assert_eq!(wanted(&q), Chosen::from([("laps".into(), 1)]));
        // Over again with nobody queued: the rematch is set as the game was.
        q.over(q.wanted().run(), Outcome::default(), t + secs(10));
        q.tick(t + secs(20));
        assert!(matches!(phase(&q), Phase::Lobby { .. }));
        assert_eq!(settings(&q), Chosen::from([("laps".into(), 1)]));
    }

    /// The settings of the first lobby waiting in the queue.
    fn status_queue(q: &Quarters) -> Chosen {
        q.status().queue[0].settings.clone()
    }

    #[test]
    fn wanted_runs_compare_by_run_and_kind() {
        let game = |run| Wanted::Game {
            run,
            dir: "a".into(),
            players: vec![],
            settings: Chosen::new(),
        };
        assert!(game(1).same(&Wanted::Game {
            run: 1,
            dir: "a".into(),
            players: seats(&[1]),
            settings: Chosen::from([("laps".into(), 1)]),
        }));
        assert!(!game(1).same(&game(2)));
        assert!(!game(1).same(&Wanted::Hold { run: 1 }));
    }

    fn set(setting: &str, value: &str) -> Request {
        Request::Set {
            setting: setting.into(),
            value: value.into(),
        }
    }

    fn outcome() -> Outcome {
        Outcome {
            text: "over".into(),
            items: vec![],
        }
    }

    /// Duel and race as before, the race with other settings when `other`,
    /// and a new game, tag.
    fn reoffered(other: bool) -> Vec<Berth> {
        let mut race = berth("race", [1, 3], true);
        race.offering.settings = laps();
        if other {
            race.offering.settings[0].choices.truncate(1);
        }
        vec![
            berth("tag", [2, 8], true),
            race,
            berth("duel", [2, 2], false),
        ]
    }

    #[test]
    fn games_offered_anew_keep_their_lobbies_by_id() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(1, set("laps", "10"), t).unwrap();
        // Duel waits in the queue, with its own seats.
        q.request(2, open("duel"), t).unwrap();
        q.offer(Some("games/figurehead".into()), reoffered(false), t);
        let ids: Vec<_> = q.status().games.iter().map(|g| g.id.clone()).collect();
        assert_eq!(ids, ["tag", "race", "duel"]);
        let Phase::Lobby { game, settings, .. } = phase(&q) else {
            panic!("the lobby closed");
        };
        assert_eq!((game.as_str(), settings["laps"]), ("race", 1));
        assert_eq!(q.status().queue[0].game, "duel");
        // Other settings: chosen anew from their defaults.
        q.offer(Some("games/figurehead".into()), reoffered(true), t);
        let Phase::Lobby { settings, .. } = phase(&q) else {
            panic!("the lobby closed");
        };
        assert_eq!(settings["laps"], 0);
        // The game opened next is the new one.
        q.request(3, open("tag"), t).unwrap();
        assert_eq!(q.status().queue[1].game, "tag");
    }

    #[test]
    fn a_lobby_whose_game_is_gone_closes() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(2, open("duel"), t).unwrap();
        q.request(3, open("race"), t).unwrap();
        q.offer(
            Some("games/figurehead".into()),
            vec![berth("duel", [2, 2], false)],
            t,
        );
        // The race's lobby and its waiting lobby are gone: duel's comes.
        assert!(matches!(phase(&q), Phase::Lobby { ref game, opener: 2, .. } if game == "duel"));
        assert!(q.status().queue.is_empty());
        assert_eq!(
            q.request(1, open("race"), t),
            Err("there is no game \"race\"".into())
        );
        // Nothing offered at all: free, and nothing to open.
        q.offer(None, Vec::new(), t);
        assert_eq!(phase(&q), Phase::Free);
        assert!(q.status().games.is_empty());
        assert!(q.request(1, open("duel"), t).is_err());
    }

    #[test]
    fn the_game_running_plays_to_its_end_when_its_game_is_gone() {
        let (mut q, t) = racing();
        let run = q.wanted().run();
        q.offer(
            Some("games/figurehead".into()),
            vec![berth("duel", [2, 2], false)],
            t,
        );
        // Still the race, on its directory.
        match q.wanted() {
            Wanted::Game { run: r, dir, .. } => {
                assert_eq!((r, dir), (run, PathBuf::from("games/race")));
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(phase(&q), Phase::Running { ref game, .. } if game == "race"));
        let ids: Vec<_> = q.status().games.iter().map(|g| g.id.clone()).collect();
        assert_eq!(ids, ["duel"]);
        // Its players still read what it says of itself.
        let about: Vec<_> = q.about().into_iter().map(|(id, _)| id).collect();
        assert_eq!(about, ["duel", "race"]);
        assert!(q.request(2, open("race"), t).is_err());
        // Late joiners still join it, as it was offered.
        q.request(2, Request::Join, t).unwrap();
        // After its end, no rematch of a game gone.
        q.over(run, outcome(), t);
        q.tick(t + secs(11));
        assert_eq!(phase(&q), Phase::Free);
        // Offered again: the race is found once, by its id.
        q.offer(Some("games/figurehead".into()), reoffered(false), t);
        let ids: Vec<_> = q.status().games.iter().map(|g| g.id.clone()).collect();
        assert_eq!(ids, ["tag", "race", "duel"]);
    }

    #[test]
    fn a_new_figurehead_starts_at_once_while_nothing_is_played() {
        let (mut q, t) = quarters();
        let games = || vec![berth("duel", [2, 2], false)];
        let run = q.wanted().run();
        // The same: nothing starts anew.
        q.offer(Some("games/figurehead".into()), games(), t);
        assert_eq!(q.wanted().run(), run);
        q.offer(Some("games/bow".into()), games(), t);
        assert_eq!(
            q.wanted(),
            Wanted::Figurehead {
                run: run + 1,
                dir: "games/bow".into()
            }
        );
        // None: the display keeps what it shows.
        q.offer(None, games(), t);
        assert_eq!(q.wanted(), Wanted::Hold { run: run + 2 });
        q.request(1, open("duel"), t).unwrap();
        assert_eq!(q.wanted(), Wanted::Hold { run: run + 2 });
        q.offer(Some("games/bow".into()), games(), t);
        assert!(matches!(q.wanted(), Wanted::Figurehead { .. }));
        // While a game runs, the game goes on.
        q.request(2, Request::Join, t).unwrap();
        let running = q.wanted();
        assert!(matches!(running, Wanted::Game { .. }));
        q.offer(None, games(), t);
        assert!(running.same(&q.wanted()));
    }

    const RACE_AT: &str = "anna/games/race@0123456789abcdef0123456789abcdef01234567";

    /// The quarters, players bringing games allowed but from `bo`.
    fn bringing() -> (Quarters, Instant) {
        let (mut q, t) = quarters();
        q.allow(true, vec!["bo".into()]);
        (q, t)
    }

    fn bring(text: &str) -> Request {
        Request::Bring(text.into())
    }

    #[test]
    fn a_game_brought_opens_its_lobby_once_loaded() {
        let (mut q, t) = bringing();
        q.request(1, bring(" anna/games/race@main "), t).unwrap();
        let loads = q.take_loads();
        assert_eq!(loads.len(), 1);
        assert_eq!(loads[0].0, 1);
        assert_eq!(loads[0].1.to_string(), "anna/games/race@main");
        assert!(q.take_loads().is_empty());
        let loading = q.status().bringing;
        assert_eq!(
            loading,
            [Bringing {
                player: 1,
                reference: "anna/games/race@main".into(),
                failed: None
            }]
        );
        // Nothing opens before it is loaded.
        assert_eq!(phase(&q), Phase::Free);
        q.brought(
            1,
            "anna/games/race@main",
            Ok(berth(RACE_AT, [1, 3], false)),
            t,
        );
        let status = q.status();
        assert!(status.bringing.is_empty());
        assert!(matches!(&status.phase, Phase::Lobby { game, opener: 1, .. } if game == RACE_AT));
        // Not on offer; among the others, for the phones to show.
        assert_eq!(status.games.len(), 2);
        assert_eq!(status.others.len(), 1);
        assert_eq!(status.others[0].id, RACE_AT);
        assert!(q.about().iter().any(|(id, _)| id == RACE_AT));
        // Others join it and play it.
        q.request(2, Request::Join, t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        assert!(
            matches!(q.wanted(), Wanted::Game { dir, .. } if *dir == format!("games/{RACE_AT}"))
        );
        // Over and gone: no more among the others.
        q.over(1, Outcome::default(), t);
        q.tick(t + secs(60));
        q.tick(t + secs(120));
        assert_eq!(phase(&q), Phase::Free);
        assert!(q.status().others.is_empty());
        assert!(!q.about().iter().any(|(id, _)| id == RACE_AT));
    }

    #[test]
    fn games_are_brought_only_where_allowed_and_not_from_what_is_blocked() {
        let (mut q, t) = quarters();
        assert!(!q.status().own);
        assert_eq!(
            q.request(1, bring("anna/games/race"), t),
            Err("players bring no games of their own here".into())
        );
        q.allow(true, vec!["bo".into(), "cy/race".into()]);
        for (text, says) in [
            ("bo/anything", "games from bo/anything are blocked here"),
            ("Cy/Race/x@main", "games from Cy/Race are blocked here"),
            ("anna/..", "not a repository name"),
        ] {
            let refused = q.request(1, bring(text), t).unwrap_err();
            assert!(refused.contains(says), "{refused}");
        }
        assert!(q.take_loads().is_empty());
        // The player reads why, with what they gave.
        let told = &q.status().bringing[0];
        assert_eq!(told.reference, "anna/..");
        assert!(
            told.failed
                .as_deref()
                .unwrap()
                .contains("not a repository name")
        );
        assert!(q.status().own);
        q.request(1, bring("cy/racing"), t).unwrap();
        assert_eq!(q.take_loads().len(), 1);
        assert_eq!(q.status().bringing[0].failed, None);
    }

    #[test]
    fn one_game_at_a_time_and_not_when_seated() {
        let (mut q, t) = bringing();
        q.request(1, bring("anna/games/race"), t).unwrap();
        assert_eq!(
            q.request(1, bring("anna/games/duel"), t),
            Err("bringing a game already".into())
        );
        q.request(2, open("race"), t).unwrap();
        assert_eq!(
            q.request(2, bring("anna/games/duel"), t),
            Err("seated already".into())
        );
    }

    #[test]
    fn a_game_that_does_not_load_says_why_until_the_player_goes_on() {
        let (mut q, t) = bringing();
        q.request(1, bring("anna/games/none"), t).unwrap();
        q.brought(1, "anna/games/none", Err("not found".into()), t);
        assert_eq!(q.status().bringing[0].failed.as_deref(), Some("not found"));
        assert_eq!(phase(&q), Phase::Free);
        // A second try may come; anything done puts it out of mind.
        q.request(1, bring("anna/games/race"), t).unwrap();
        assert_eq!(q.status().bringing[0].failed, None);
        q.brought(1, "anna/games/race", Err("too large".into()), t);
        q.request(1, open("race"), t).unwrap();
        assert!(q.status().bringing.is_empty());
    }

    #[test]
    fn a_player_who_leaves_while_it_loads_gets_no_lobby() {
        let (mut q, t) = bringing();
        q.request(1, bring("anna/games/race@main"), t).unwrap();
        q.request(1, Request::Leave, t).unwrap();
        assert!(q.status().bringing.is_empty());
        q.brought(
            1,
            "anna/games/race@main",
            Ok(berth(RACE_AT, [1, 3], false)),
            t,
        );
        assert_eq!(phase(&q), Phase::Free);
        assert!(q.status().others.is_empty());
        // Nor one for another reference than the one waited for.
        q.request(1, bring("anna/games/race@v2"), t).unwrap();
        q.brought(
            1,
            "anna/games/race@main",
            Ok(berth(RACE_AT, [1, 3], false)),
            t,
        );
        assert_eq!(phase(&q), Phase::Free);
    }

    #[test]
    fn a_source_blocked_while_it_loads_fails() {
        let (mut q, t) = bringing();
        q.request(1, bring("anna/games/race@main"), t).unwrap();
        q.allow(true, vec!["anna".into()]);
        assert_eq!(
            q.status().bringing[0].failed.as_deref(),
            Some("games from anna/games are blocked here")
        );
        q.brought(
            1,
            "anna/games/race@main",
            Ok(berth(RACE_AT, [1, 3], false)),
            t,
        );
        assert_eq!(phase(&q), Phase::Free);
    }

    #[test]
    fn a_game_brought_while_another_is_open_waits_in_the_queue_and_outlasts_the_offer() {
        let (mut q, t) = bringing();
        q.request(1, open("duel"), t).unwrap();
        q.request(2, bring("anna/games/race@main"), t).unwrap();
        q.brought(
            2,
            "anna/games/race@main",
            Ok(berth(RACE_AT, [1, 3], false)),
            t,
        );
        let status = q.status();
        assert_eq!(status.queue.len(), 1);
        assert_eq!(status.queue[0].game, RACE_AT);
        // harbour's list changes: the game brought stays in the queue.
        q.offer(None, vec![berth("duel", [2, 2], false)], t);
        let status = q.status();
        assert_eq!(status.queue[0].game, RACE_AT);
        assert_eq!(status.others.len(), 1);
        // The lobby of the duel goes; the race's lobby comes.
        q.request(1, Request::Leave, t).unwrap();
        assert!(
            matches!(&q.status().phase, Phase::Lobby { game, opener: 2, .. } if game == RACE_AT)
        );
        // In a lobby, it outlasts a change of the offer too.
        q.offer(None, vec![], t);
        assert!(matches!(&q.status().phase, Phase::Lobby { game, .. } if game == RACE_AT));
    }
}
