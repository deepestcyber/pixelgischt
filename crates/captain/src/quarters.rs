//! The quartermaster: who plays what. Keeps the installation's state of
//! play (plan 0005 part 4): nothing played and the figurehead on the
//! display, a lobby where players gather for a game, the game running with
//! its seated players, and the game over with its outcome.
//!
//! The bridge asks it which game to run and tells it what the players ask
//! for, what they do and how the game ends; times come from outside, so
//! that tests choose them.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use pixelgischt::controller::MOTION;
use pixelgischt::game::{Event, Input, Outcome, Player};
use pixelgischt::quarters::{self, Offering, Phase, Request, Status};

/// How long each phase may last.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// A lobby without anyone joining or leaving lapses after this.
    pub lobby: Duration,
    /// A game without input from its players ends after this.
    pub idle: Duration,
    /// How long a game's outcome is shown.
    pub over: Duration,
}

impl Default for Rules {
    fn default() -> Rules {
        Rules {
            lobby: Duration::from_secs(120),
            idle: Duration::from_secs(60),
            over: Duration::from_secs(10),
        }
    }
}

/// A game on offer and its directory.
#[derive(Clone, Debug, PartialEq)]
pub struct Berth {
    pub offering: Offering,
    pub dir: PathBuf,
}

/// The game the bridge should run. `run` counts the runs: a new one ends the
/// one before.
#[derive(Clone, Debug, PartialEq)]
pub enum Wanted {
    /// The figurehead, while nothing is played.
    Figurehead { run: u64, dir: PathBuf },
    /// A game, with the players seated when it starts.
    Game {
        run: u64,
        dir: PathBuf,
        players: Vec<Player>,
    },
    /// Nothing: the game is over and its helm gone; the display keeps what
    /// it shows.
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

#[derive(Clone, Debug, PartialEq)]
enum State {
    Free,
    Lobby {
        game: usize,
        opener: u32,
        seats: Vec<u32>,
        since: Instant,
    },
    Running {
        game: usize,
        seats: Vec<u32>,
        last: Instant,
    },
    Over {
        game: usize,
        seats: Vec<u32>,
        outcome: Option<Outcome>,
        since: Instant,
        /// Whether the game's helm still runs.
        held: bool,
    },
}

/// The state of play.
#[derive(Debug)]
pub struct Quarters {
    rules: Rules,
    figurehead: PathBuf,
    games: Vec<Berth>,
    /// The names players gave, by number.
    names: std::collections::BTreeMap<u32, String>,
    state: State,
    run: u64,
    /// Comings and goings for the running game, not yet told.
    events: Vec<Event>,
}

impl Quarters {
    pub fn new(figurehead: PathBuf, games: Vec<Berth>, rules: Rules) -> Quarters {
        Quarters {
            rules,
            figurehead,
            games,
            names: Default::default(),
            state: State::Free,
            run: 0,
            events: Vec::new(),
        }
    }

    /// A player's phone is aboard, with the name the player gave.
    pub fn aboard(&mut self, player: u32, name: &str) {
        self.names.insert(player, quarters::name(name, player));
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

    /// What `player` asks for, at `now`; why not, if it cannot be.
    pub fn request(&mut self, player: u32, request: Request, now: Instant) -> Result<(), String> {
        match (request, &mut self.state) {
            (Request::Open(id), State::Free) => {
                let game = self
                    .games
                    .iter()
                    .position(|b| b.offering.id == id)
                    .ok_or_else(|| format!("there is no game {id:?}"))?;
                self.state = State::Lobby {
                    game,
                    opener: player,
                    seats: vec![player],
                    since: now,
                };
                self.full(now);
                Ok(())
            }
            (Request::Open(_), _) => Err("a game is open already".into()),
            (Request::Join, State::Lobby { seats, since, .. }) => {
                if seats.contains(&player) {
                    return Err("seated already".into());
                }
                seats.push(player);
                *since = now;
                self.full(now);
                Ok(())
            }
            (Request::Join, State::Running { game, seats, .. }) => {
                let berth = &self.games[*game].offering;
                if !berth.late {
                    return Err("the game takes no one late".into());
                }
                if seats.contains(&player) {
                    return Err("seated already".into());
                }
                if seats.len() >= berth.players[1] as usize {
                    return Err("the game is full".into());
                }
                seats.push(player);
                let player = self.player(player);
                self.events.push(Event::Join(player));
                Ok(())
            }
            (Request::Join, _) => Err("no game to join".into()),
            (
                Request::Start,
                State::Lobby {
                    game,
                    opener,
                    seats,
                    ..
                },
            ) => {
                if *opener != player {
                    return Err("only the opener starts".into());
                }
                let fewest = self.games[*game].offering.players[0] as usize;
                if seats.len() < fewest {
                    return Err(format!("the game needs {fewest} players"));
                }
                self.start(now);
                Ok(())
            }
            (Request::Start, _) => Err("no lobby to start".into()),
            (
                Request::Leave,
                State::Lobby {
                    opener,
                    seats,
                    since,
                    ..
                },
            ) => {
                if !seats.contains(&player) {
                    return Err("not seated".into());
                }
                seats.retain(|&s| s != player);
                *since = now;
                match seats.first() {
                    None => self.state = State::Free,
                    Some(&first) if *opener == player => *opener = first,
                    Some(_) => {}
                }
                Ok(())
            }
            (Request::Leave, State::Running { seats, .. }) => {
                if !seats.contains(&player) {
                    return Err("not seated".into());
                }
                seats.retain(|&s| s != player);
                let empty = seats.is_empty();
                self.events.push(Event::Leave(player));
                if empty {
                    self.end(None, now, true);
                }
                Ok(())
            }
            (Request::Leave, _) => Err("not seated".into()),
        }
    }

    /// Starts the lobby's game once it is full.
    fn full(&mut self, now: Instant) {
        if let State::Lobby { game, seats, .. } = &self.state
            && seats.len() >= self.games[*game].offering.players[1] as usize
        {
            self.start(now);
        }
    }

    fn start(&mut self, now: Instant) {
        if let State::Lobby { game, seats, .. } = &self.state {
            self.state = State::Running {
                game: *game,
                seats: seats.clone(),
                last: now,
            };
            self.run += 1;
            self.events.clear();
        }
    }

    fn end(&mut self, outcome: Option<Outcome>, now: Instant, held: bool) {
        if let State::Running { game, seats, .. } = &self.state {
            self.state = State::Over {
                game: *game,
                seats: seats.clone(),
                outcome,
                since: now,
                held,
            };
        }
    }

    /// Whether `input` is for the game running: a seated player's, or
    /// anyone's for the figurehead. A seated player's input other than
    /// the motion sensor's keeps the game going.
    pub fn input(&mut self, input: &Input, now: Instant) -> bool {
        match &mut self.state {
            State::Free | State::Lobby { .. } => true,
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
        match &self.state {
            State::Lobby { since, .. } if now.duration_since(*since) >= rules.lobby => {
                self.state = State::Free;
            }
            State::Running { last, .. } if now.duration_since(*last) >= rules.idle => {
                self.end(None, now, true);
            }
            State::Over { since, .. } if now.duration_since(*since) >= rules.over => {
                self.state = State::Free;
                self.run += 1;
            }
            _ => {}
        }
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
            State::Running { .. } => self.end(None, now, false),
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
        match &self.state {
            State::Free | State::Lobby { .. } => Wanted::Figurehead {
                run,
                dir: self.figurehead.clone(),
            },
            State::Running { game, seats, .. } => Wanted::Game {
                run,
                dir: self.games[*game].dir.clone(),
                players: seats.iter().map(|&s| self.player(s)).collect(),
            },
            State::Over { held: false, .. } => Wanted::Hold { run },
            State::Over {
                game,
                seats,
                held: true,
                ..
            } => Wanted::Game {
                run,
                dir: self.games[*game].dir.clone(),
                players: seats.iter().map(|&s| self.player(s)).collect(),
            },
        }
    }

    /// The state of play as the phones are told it, on display `display`.
    pub fn status(&self, display: &str) -> Status {
        let seated = |seats: &[u32]| seats.iter().map(|&s| self.player(s)).collect();
        let id = |game: usize| self.games[game].offering.id.clone();
        let phase = match &self.state {
            State::Free => Phase::Free,
            State::Lobby {
                game,
                opener,
                seats,
                ..
            } => Phase::Lobby {
                game: id(*game),
                opener: *opener,
                seats: seated(seats),
            },
            State::Running { game, seats, .. } => Phase::Running {
                game: id(*game),
                seats: seated(seats),
            },
            State::Over {
                game,
                seats,
                outcome,
                ..
            } => Phase::Over {
                game: id(*game),
                seats: seated(seats),
                outcome: outcome.clone(),
            },
        };
        Status {
            display: display.to_string(),
            games: self.games.iter().map(|b| b.offering.clone()).collect(),
            phase,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn berth(id: &str, players: [u32; 2], late: bool) -> Berth {
        Berth {
            offering: Offering {
                id: id.into(),
                name: id.to_uppercase(),
                players,
                late,
            },
            dir: PathBuf::from(format!("games/{id}")),
        }
    }

    /// Duel for exactly two, race for one to three and late joiners.
    fn quarters() -> (Quarters, Instant) {
        let q = Quarters::new(
            "games/figurehead".into(),
            vec![berth("duel", [2, 2], false), berth("race", [1, 3], true)],
            Rules::default(),
        );
        (q, Instant::now())
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    fn open(id: &str) -> Request {
        Request::Open(id.into())
    }

    fn phase(q: &Quarters) -> Phase {
        q.status("hall").phase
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
        let status = q.status("hall");
        assert_eq!(status.display, "hall");
        assert_eq!(status.phase, Phase::Free);
        assert_eq!(status.games.len(), 2);
        assert_eq!(status.games[0].id, "duel");
    }

    #[test]
    fn a_full_lobby_starts_by_itself() {
        let (mut q, t) = quarters();
        q.aboard(7, " Anna ");
        q.request(7, open("duel"), t).unwrap();
        assert_eq!(
            phase(&q),
            Phase::Lobby {
                game: "duel".into(),
                opener: 7,
                seats: vec![Player {
                    number: 7,
                    name: "Anna".into()
                }],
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
            }
        );
        assert!(q.take_events().is_empty());
    }

    #[test]
    fn the_opener_starts_once_enough_are_seated() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        assert!(q.request(2, open("duel"), t).is_err());
        q.request(2, Request::Join, t).unwrap();
        assert!(q.request(2, Request::Join, t).is_err());
        assert_eq!(
            q.request(2, Request::Start, t),
            Err("only the opener starts".into())
        );
        q.request(1, Request::Start, t).unwrap();
        assert_eq!(
            phase(&q),
            Phase::Running {
                game: "race".into(),
                seats: seats(&[1, 2])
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
        q.request(2, Request::Leave, t).unwrap();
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

    #[test]
    fn only_seated_players_play_and_late_ones_join() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        assert!(q.input(&turn(1), t));
        assert!(!q.input(&turn(2), t));
        q.aboard(2, "Bo");
        q.request(2, Request::Join, t).unwrap();
        q.request(3, Request::Join, t).unwrap();
        assert_eq!(
            q.request(4, Request::Join, t),
            Err("the game is full".into())
        );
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
    fn a_game_ends_when_all_leave_then_shows_its_end() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        q.request(1, Request::Leave, t).unwrap();
        assert_eq!(
            phase(&q),
            Phase::Over {
                game: "race".into(),
                seats: vec![],
                outcome: None
            }
        );
        // The game still runs, without anyone's input, until the end is
        // shown long enough.
        assert!(matches!(q.wanted(), Wanted::Game { run: 1, .. }));
        assert!(!q.input(&turn(1), t));
        q.tick(t + secs(9));
        assert!(matches!(phase(&q), Phase::Over { .. }));
        q.tick(t + secs(10));
        assert_eq!(phase(&q), Phase::Free);
        assert!(matches!(q.wanted(), Wanted::Figurehead { run: 2, .. }));
    }

    #[test]
    fn a_game_without_input_ends() {
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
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
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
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
        let (mut q, t) = quarters();
        q.request(1, open("race"), t).unwrap();
        q.request(1, Request::Start, t).unwrap();
        q.over(1, Outcome::default(), t);
        assert!(matches!(q.wanted(), Wanted::Game { .. }));
        q.failed(1, t);
        assert_eq!(q.wanted(), Wanted::Hold { run: 1 });
    }

    #[test]
    fn wanted_runs_compare_by_run_and_kind() {
        let game = |run| Wanted::Game {
            run,
            dir: "a".into(),
            players: vec![],
        };
        assert!(game(1).same(&Wanted::Game {
            run: 1,
            dir: "a".into(),
            players: seats(&[1]),
        }));
        assert!(!game(1).same(&game(2)));
        assert!(!game(1).same(&Wanted::Hold { run: 1 }));
    }
}
