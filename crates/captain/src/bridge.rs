//! The bridge: runs the game through a helm (ADR 13) at a fixed tick rate,
//! gives it the players' input, and hands its orders to the crew.
//!
//! A game that fails, does not answer in time, or whose helm ends is over:
//! its sprites are cleared, and after a pause the game starts anew in a new
//! helm.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::game::{Answer, Command, Input};
use pixelgischt::protocol::{Order, ProtocolError, read_frame, write_frame};

use crate::crew::Crew;

/// The pace of the game.
#[derive(Clone, Copy, Debug)]
pub struct Pace {
    /// From one tick to the next.
    pub tick: Duration,
    /// How long the helm may take to load the game.
    pub start: Duration,
    /// How long it may take to answer a tick.
    pub answer: Duration,
    /// The pause before a game that ended starts anew.
    pub restart: Duration,
}

impl Pace {
    /// Ticks at `rate` a second.
    pub fn at(rate: u32) -> Pace {
        Pace {
            tick: Duration::from_secs(1) / rate.max(1),
            start: Duration::from_secs(5),
            answer: Duration::from_secs(1),
            restart: Duration::from_secs(2),
        }
    }
}

/// A helm running, as the bridge talks to it.
pub struct Helm {
    pub to: Box<dyn Write + Send>,
    pub from: Box<dyn Read + Send>,
    /// Ends the helm.
    pub end: Box<dyn FnOnce() + Send>,
}

/// Starts helms as processes: `helm GAME-DIRECTORY`.
pub fn spawn(helm: PathBuf, game: PathBuf) -> impl Fn() -> io::Result<Helm> {
    move || {
        let mut child: Child = Process::new(&helm)
            .arg(&game)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let to = child.stdin.take().expect("stdin is piped");
        let from = child.stdout.take().expect("stdout is piped");
        Ok(Helm {
            to: Box::new(BufWriter::new(to)),
            from: Box::new(BufReader::new(from)),
            end: Box::new(move || {
                let _ = child.kill();
                let _ = child.wait();
            }),
        })
    }
}

#[derive(Debug, thiserror::Error)]
enum Over {
    #[error("starting the helm: {0}")]
    Launch(io::Error),
    #[error("talking to the helm: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the game failed: {0}")]
    Failed(String),
    #[error("the helm ended")]
    Ended,
    #[error("the game did not answer within {0:?}")]
    Late(Duration),
    #[error("the helm answered out of turn")]
    OutOfTurn,
}

/// Runs the game, again and again, until `stop` is set: helms from
/// `launch`, the display's `size`, players' `input`.
pub fn command(
    launch: &dyn Fn() -> io::Result<Helm>,
    crew: &Crew,
    size: (u32, u32),
    input: &Receiver<Input>,
    pace: Pace,
    stop: &AtomicBool,
) {
    let mut n = 0;
    while !stop.load(Ordering::Relaxed) {
        if let Err(over) = voyage(launch, crew, size, input, pace, stop, &mut n) {
            eprintln!("captain: {over}");
        }
        // Whatever the game left goes.
        n += 1;
        crew.order(n, vec![Order::Clear], &[]);
        let until = Instant::now() + pace.restart;
        while Instant::now() < until && !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
        }
    }
}

/// One run of the game, until it is over or `stop` is set. `n` is the tick
/// counter, which goes on across runs.
fn voyage(
    launch: &dyn Fn() -> io::Result<Helm>,
    crew: &Crew,
    size: (u32, u32),
    input: &Receiver<Input>,
    pace: Pace,
    stop: &AtomicBool,
    n: &mut u64,
) -> Result<(), Over> {
    let Helm { mut to, from, end } = launch().map_err(Over::Launch)?;
    let (send, answers) = mpsc::channel();
    let mut from = from;
    let reader = thread::spawn(move || {
        loop {
            let read = read_frame::<Answer>(&mut from);
            let ended = !matches!(read, Ok(Some(_)));
            if send.send(read).is_err() || ended {
                return;
            }
        }
    });
    let sailed = sail(&mut to, &answers, crew, size, input, pace, stop, n);
    drop(to);
    end();
    let _ = reader.join();
    sailed
}

#[allow(clippy::too_many_arguments)] // The parts of one voyage, passed on once.
fn sail(
    to: &mut impl Write,
    answers: &Receiver<Result<Option<Answer>, ProtocolError>>,
    crew: &Crew,
    size: (u32, u32),
    input: &Receiver<Input>,
    pace: Pace,
    stop: &AtomicBool,
    n: &mut u64,
) -> Result<(), Over> {
    let ask = |to: &mut dyn Write, command: &Command, within: Duration| -> Result<Answer, Over> {
        write_frame(&mut &mut *to, command)?;
        to.flush().map_err(ProtocolError::from)?;
        match answers.recv_timeout(within) {
            Ok(Ok(Some(Answer::Failed { reason }))) => Err(Over::Failed(reason)),
            Ok(Ok(Some(answer))) => Ok(answer),
            Ok(Ok(None)) | Err(RecvTimeoutError::Disconnected) => Err(Over::Ended),
            Ok(Err(e)) => Err(e.into()),
            Err(RecvTimeoutError::Timeout) => Err(Over::Late(within)),
        }
    };
    let start = Command::Start {
        width: size.0,
        height: size.1,
        t: crew.now(),
    };
    let Answer::Ready {
        name,
        orders,
        weights,
    } = ask(to, &start, pace.start)?
    else {
        return Err(Over::OutOfTurn);
    };
    println!("captain: the game {name:?} starts");
    *n += 1;
    crew.order(*n, orders, &weights);
    // Input from before the game is not for it.
    while input.try_recv().is_ok() {}
    let mut next = Instant::now() + pace.tick;
    while !stop.load(Ordering::Relaxed) {
        if let Some(wait) = next.checked_duration_since(Instant::now()) {
            thread::sleep(wait);
        }
        next += pace.tick;
        // Behind: no catching up.
        if next < Instant::now() {
            next = Instant::now() + pace.tick;
        }
        *n += 1;
        let tick = Command::Tick {
            n: *n,
            t: crew.now(),
            input: input.try_iter().collect(),
        };
        match ask(to, &tick, pace.answer)? {
            Answer::Orders {
                n: answered,
                orders,
                weights,
            } if answered == *n => {
                // A tick without orders sends nothing.
                if !orders.is_empty() {
                    crew.order(*n, orders, &weights);
                }
            }
            _ => return Err(Over::OutOfTurn),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use std::sync::Arc;

    /// Helms as threads of `helm::run` on the game in `dir`, over pipes.
    fn helms(dir: PathBuf) -> impl Fn() -> io::Result<Helm> {
        move || {
            let (from_captain, to) = io::pipe()?;
            let (from, to_captain) = io::pipe()?;
            let dir = dir.clone();
            thread::spawn(move || {
                let (mut input, mut out) = (BufReader::new(from_captain), to_captain);
                let _ = helm::run::run(&dir, &mut input, &mut out, Default::default());
            });
            Ok(Helm {
                to: Box::new(to),
                from: Box::new(from),
                end: Box::new(|| {}),
            })
        }
    }

    fn game(name: &str, script: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("captain-bridge-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("pixelgischt.toml"),
            "name = \"Bridge\"\nentry = \"main.luau\"\n[images.dot]\nfile = \"dot.png\"\n",
        )
        .unwrap();
        std::fs::copy(tracer().join("pattern.png"), dir.join("dot.png")).unwrap();
        std::fs::write(dir.join("main.luau"), script).unwrap();
        dir
    }

    fn tracer() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../games/tracer")
    }

    fn quick() -> Pace {
        Pace {
            tick: Duration::from_millis(10),
            start: Duration::from_secs(5),
            answer: Duration::from_millis(500),
            restart: Duration::from_millis(50),
        }
    }

    /// A bridge running, with one sailor joined.
    type Running = (
        Arc<Crew>,
        Receiver<crate::crew::Batch>,
        mpsc::Sender<Input>,
        Arc<AtomicBool>,
        thread::JoinHandle<()>,
    );

    /// Runs the bridge on `dir` with one sailor joined; returns the crew,
    /// the sailor's batches, the input sender, the stop flag and the thread.
    fn run(dir: PathBuf) -> Running {
        let crew = Arc::new(Crew::new(Instant::now()));
        let batches = crew.join(1).batches;
        let (send, input) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let handle = {
            let (crew, stop) = (Arc::clone(&crew), Arc::clone(&stop));
            thread::spawn(move || command(&helms(dir), &crew, (100, 50), &input, quick(), &stop))
        };
        (crew, batches, send, stop, handle)
    }

    /// The next batch, within five seconds.
    fn next(batches: &Receiver<crate::crew::Batch>) -> Vec<Order> {
        batches
            .recv_timeout(Duration::from_secs(5))
            .expect("a batch")
            .to_vec()
    }

    #[test]
    fn the_games_orders_reach_the_crew_with_input() {
        let (_crew, batches, send, stop, handle) = run(game(
            "input",
            r#"
            local dot
            return {
                start = function() dot = pg.sprite{image = "dot", x = 1, y = 2} end,
                tick = function(input)
                    for _, e in input do dot:move(e.value, 0) end
                end,
            }
            "#,
        ));
        let first = next(&batches);
        assert!(matches!(first[0], Order::Image { id: 1, .. }));
        assert!(matches!(
            first[1],
            Order::Place {
                sprite: 1,
                x: 1,
                y: 2,
                ..
            }
        ));
        assert!(matches!(first[2], Order::Tick { .. }));
        send.send(Input {
            player: 1,
            control: "go".into(),
            value: 30.0,
        })
        .unwrap();
        // Ticks without orders send nothing; the next batch is the move.
        let moved = next(&batches);
        assert!(
            matches!(
                moved[0],
                Order::Move {
                    sprite: 1,
                    x: 30,
                    ..
                }
            ),
            "{moved:?}"
        );
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn a_failing_game_is_cleared_and_starts_anew() {
        let (_crew, batches, _send, stop, handle) = run(game(
            "failing",
            r#"
            local ticks = 0
            return {
                start = function() pg.sprite{image = "dot"} end,
                tick = function()
                    ticks += 1
                    if ticks == 3 then error("sunk") end
                end,
            }
            "#,
        ));
        assert!(matches!(next(&batches)[1], Order::Place { .. }));
        assert_eq!(next(&batches)[0], Order::Clear);
        // Anew.
        assert!(matches!(next(&batches)[1], Order::Place { .. }));
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    /// A helm that loads the game and then never answers.
    fn mute() -> io::Result<Helm> {
        let (from_captain, to) = io::pipe()?;
        let (from, mut to_captain) = io::pipe()?;
        thread::spawn(move || {
            let mut input = BufReader::new(from_captain);
            while let Ok(Some(command)) = read_frame::<Command>(&mut input) {
                if let Command::Start { .. } = command {
                    let ready = Answer::Ready {
                        name: "Mute".into(),
                        orders: vec![],
                        weights: vec![],
                    };
                    write_frame(&mut to_captain, &ready).unwrap();
                }
            }
        });
        Ok(Helm {
            to: Box::new(to),
            from: Box::new(from),
            end: Box::new(|| {}),
        })
    }

    #[test]
    fn a_game_that_does_not_answer_in_time_is_over() {
        let crew = Crew::new(Instant::now());
        let batches = crew.join(1).batches;
        let (_send, input) = mpsc::channel();
        let stop = AtomicBool::new(false);
        let pace = Pace {
            answer: Duration::from_millis(50),
            ..quick()
        };
        let started = Instant::now();
        thread::scope(|scope| {
            let (crew, halt) = (&crew, &stop);
            scope.spawn(move || command(&mute, crew, (10, 10), &input, pace, halt));
            // Ready, with nothing in it, sends nothing; then the game is
            // over.
            let cleared = batches.recv_timeout(Duration::from_secs(5));
            stop.store(true, Ordering::Relaxed);
            assert_eq!(cleared.expect("a batch")[0], Order::Clear);
            assert!(started.elapsed() >= pace.answer);
        });
    }

    #[test]
    fn a_game_that_does_not_load_is_tried_again() {
        let (_crew, batches, _send, stop, handle) = run(game("unloadable", "return 1"));
        assert_eq!(next(&batches)[0], Order::Clear);
        assert_eq!(next(&batches)[0], Order::Clear);
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }

    #[test]
    fn the_tracer_runs_and_turns() {
        let (_crew, batches, send, stop, handle) = run(tracer());
        let first = next(&batches);
        assert!(
            matches!(first[1], Order::Place { vx, .. } if vx > 0.0),
            "{first:?}"
        );
        send.send(Input {
            player: 1,
            control: "turn".into(),
            value: 1.0,
        })
        .unwrap();
        let turned = next(&batches);
        assert!(
            matches!(turned[0], Order::Move { vx, vy, .. } if vx < 0.0 && vy < 0.0),
            "{turned:?}"
        );
        stop.store(true, Ordering::Relaxed);
        handle.join().unwrap();
    }
}
