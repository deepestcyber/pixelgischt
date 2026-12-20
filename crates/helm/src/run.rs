//! The helm's side of the link with the captain: commands in, answers out,
//! in frames of [`pixelgischt::protocol`] ([`pixelgischt::game`]).

use std::io::{Read, Write};
use std::path::Path;

use pixelgischt::game::{Answer, Command};
use pixelgischt::protocol::{ProtocolError, read_frame, write_frame};

use crate::game::{Budget, Game, Start};

#[derive(Debug, thiserror::Error)]
pub enum HelmError {
    #[error("talking to the captain: {0}")]
    Protocol(#[from] ProtocolError),
    #[error("the captain did not start with Start")]
    NoStart,
    #[error("the captain sent Start again")]
    StartAgain,
    #[error("the game failed: {0}")]
    Failed(String),
}

/// Runs the game in `dir` as the captain commands on `input`, answering on
/// `out`, until the captain closes `input`. A game that fails is reported
/// with [`Answer::Failed`] and ends the run.
pub fn run(
    dir: &Path,
    input: &mut impl Read,
    out: &mut impl Write,
    budget: Budget,
) -> Result<(), HelmError> {
    let Some(Command::Start {
        width,
        height,
        t,
        players,
        settings,
        crew,
        join,
    }) = read_frame(input)?
    else {
        return Err(HelmError::NoStart);
    };
    let (mut game, name, orders) = match Game::load(
        dir,
        &Start {
            size: (width, height),
            t,
            players: &players,
            settings: &settings,
            crew,
            join: join.as_ref(),
        },
        budget,
    ) {
        Ok(loaded) => loaded,
        Err(e) => return fail(out, e.to_string()),
    };
    let weights = game.weights();
    answer(
        out,
        &Answer::Ready {
            name,
            orders,
            weights,
            controller: game.controller(),
            pictures: game.pictures().to_vec(),
            changes: game.changes(),
        },
    )?;
    while let Some(command) = read_frame(input)? {
        match command {
            Command::Start { .. } => return Err(HelmError::StartAgain),
            Command::Tick {
                n,
                t,
                events,
                input,
                waiting,
                crew,
            } => match game
                .set_waiting(waiting)
                .set_crew(crew)
                .tick(t, &events, &input)
            {
                Ok(orders) => {
                    let weights = game.weights();
                    let changes = game.changes();
                    let leaving = game.leaving();
                    let over = game.over();
                    answer(
                        out,
                        &Answer::Orders {
                            n,
                            orders,
                            weights,
                            changes,
                            leaving,
                            over,
                        },
                    )?
                }
                Err(e) => return fail(out, e.to_string()),
            },
        }
    }
    Ok(())
}

fn answer(out: &mut impl Write, answer: &Answer) -> Result<(), ProtocolError> {
    write_frame(out, answer)?;
    out.flush()?;
    Ok(())
}

fn fail(out: &mut impl Write, reason: String) -> Result<(), HelmError> {
    answer(
        out,
        &Answer::Failed {
            reason: reason.clone(),
        },
    )?;
    Err(HelmError::Failed(reason))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::game_dir;
    use pixelgischt::game::Input;
    use pixelgischt::manifest::FILE;
    use pixelgischt::settings::Chosen;
    use pixelgischt::stats::Numbers;

    fn commands(commands: &[Command]) -> Vec<u8> {
        let mut wire = Vec::new();
        for command in commands {
            write_frame(&mut wire, command).unwrap();
        }
        wire
    }

    fn answers(mut wire: &[u8]) -> Vec<Answer> {
        let mut answers = Vec::new();
        while let Some(answer) = read_frame(&mut wire).unwrap() {
            answers.push(answer);
        }
        answers
    }

    fn dir(script: &str) -> std::path::PathBuf {
        game_dir(&[
            (FILE, b"name = \"Run\"\nentry = \"main.luau\"\n"),
            ("main.luau", script.as_bytes()),
        ])
    }

    const START: Command = Command::Start {
        width: 10,
        height: 10,
        t: 0,
        players: vec![],
        settings: Chosen::new(),
        crew: NONE,
        join: None,
    };

    /// No numbers yet, as before the stats come.
    const NONE: Numbers = Numbers {
        scene: 0,
        rate: 0,
        reach: None,
        sounded: None,
        sailors: 0,
        pixels: 0,
    };

    fn tick(n: u64, input: Vec<Input>) -> Command {
        Command::Tick {
            n,
            t: n * 1000,
            events: vec![],
            input,
            waiting: 0,
            crew: NONE,
        }
    }

    #[test]
    fn answers_every_tick() {
        let dir = dir("local n = 0\n\
             return { tick = function(input) n += 1 if n == 2 then error(#input) end end }");
        let wire = commands(&[START, tick(1, vec![])]);
        let mut out = Vec::new();
        run(&dir, &mut &wire[..], &mut out, Budget::default()).unwrap();
        assert_eq!(
            answers(&out),
            [
                Answer::Ready {
                    name: "Run".into(),
                    orders: vec![],
                    weights: vec![],
                    controller: Default::default(),
                    pictures: vec![],
                    changes: vec![],
                },
                Answer::Orders {
                    n: 1,
                    orders: vec![],
                    weights: vec![],
                    changes: vec![],
                    leaving: vec![],
                    over: None,
                },
            ]
        );
        // The second tick fails: reported, and the run ends.
        let input = vec![Input {
            player: 1,
            control: "x".into(),
            value: 0.5,
        }];
        let wire = commands(&[START, tick(1, vec![]), tick(2, input), tick(3, vec![])]);
        let mut out = Vec::new();
        let failed = run(&dir, &mut &wire[..], &mut out, Budget::default());
        assert!(matches!(failed, Err(HelmError::Failed(reason)) if reason.contains('1')));
        let answers = answers(&out);
        assert_eq!(answers.len(), 3);
        assert!(matches!(&answers[2], Answer::Failed { reason } if reason.contains("main.luau")));
    }

    #[test]
    fn the_number_waiting_goes_in_and_the_players_let_go_come_out() {
        let dir = dir("return { tick = function() \
             if pg.waiting() == 2 then pg.player(1):leave() end end }");
        let start = Command::Start {
            width: 10,
            height: 10,
            t: 0,
            players: vec![pixelgischt::game::Player {
                number: 1,
                name: "Anna".into(),
            }],
            settings: Chosen::new(),
            crew: NONE,
            join: None,
        };
        let waiting = Command::Tick {
            n: 2,
            t: 2000,
            events: vec![],
            input: vec![],
            waiting: 2,
            crew: NONE,
        };
        let wire = commands(&[start, tick(1, vec![]), waiting]);
        let mut out = Vec::new();
        run(&dir, &mut &wire[..], &mut out, Budget::default()).unwrap();
        let leaving: Vec<Vec<u32>> = answers(&out)
            .into_iter()
            .filter_map(|a| match a {
                Answer::Orders { leaving, .. } => Some(leaving),
                _ => None,
            })
            .collect();
        assert_eq!(leaving, [vec![], vec![1]]);
    }

    #[test]
    fn the_crews_numbers_go_in_with_the_start_and_each_tick() {
        let dir = dir("assert(pg.crew().sailors == 2)\n\
             return { tick = function() \
             if pg.crew().sailors == 5 then pg.player(1):leave() end end }");
        let crew = |sailors| Numbers { sailors, ..NONE };
        let start = Command::Start {
            width: 10,
            height: 10,
            t: 0,
            players: vec![pixelgischt::game::Player {
                number: 1,
                name: "Anna".into(),
            }],
            settings: Chosen::new(),
            crew: crew(2),
            join: None,
        };
        let more = Command::Tick {
            n: 2,
            t: 2000,
            events: vec![],
            input: vec![],
            waiting: 0,
            crew: crew(5),
        };
        let wire = commands(&[start, tick(1, vec![]), more]);
        let mut out = Vec::new();
        run(&dir, &mut &wire[..], &mut out, Budget::default()).unwrap();
        let answers = answers(&out);
        assert!(matches!(answers[0], Answer::Ready { .. }), "{answers:?}");
        let leaving: Vec<Vec<u32>> = answers
            .into_iter()
            .filter_map(|a| match a {
                Answer::Orders { leaving, .. } => Some(leaving),
                _ => None,
            })
            .collect();
        assert_eq!(leaving, [vec![], vec![1]]);
    }

    #[test]
    fn a_game_that_does_not_load_is_reported() {
        let dir = dir("return 1");
        let mut out = Vec::new();
        let failed = run(
            &dir,
            &mut &commands(&[START])[..],
            &mut out,
            Budget::default(),
        );
        assert!(matches!(failed, Err(HelmError::Failed(_))));
        assert!(matches!(answers(&out)[..], [Answer::Failed { .. }]));
    }

    #[test]
    fn the_game_starts_with_the_settings_given() {
        let dir = game_dir(&[
            (
                FILE,
                b"name = \"Run\"\nentry = \"main.luau\"\n[settings.scale]\nlabel = \"Size\"\n\
                  choices = [{ value = 1, label = \"Small\" }, { value = 2, label = \"Large\" }]\n",
            ),
            (
                "main.luau",
                b"assert(pg.settings.scale == 2)\nreturn { tick = function() end }",
            ),
        ]);
        let start = |choice: u32| Command::Start {
            width: 10,
            height: 10,
            t: 0,
            players: vec![],
            settings: Chosen::from([("scale".into(), choice)]),
            crew: NONE,
            join: None,
        };
        let mut out = Vec::new();
        run(
            &dir,
            &mut &commands(&[start(1)])[..],
            &mut out,
            Budget::default(),
        )
        .unwrap();
        assert!(matches!(answers(&out)[..], [Answer::Ready { .. }]));
        // A choice the game does not have: reported, nothing run.
        let mut out = Vec::new();
        let failed = run(
            &dir,
            &mut &commands(&[start(5)])[..],
            &mut out,
            Budget::default(),
        );
        assert!(matches!(failed, Err(HelmError::Failed(reason)) if reason.contains("scale")));
    }

    #[test]
    fn the_captain_must_start_once() {
        let dir = dir("return { tick = function() end }");
        let mut out = Vec::new();
        assert!(matches!(
            run(
                &dir,
                &mut &commands(&[tick(1, vec![])])[..],
                &mut out,
                Budget::default()
            ),
            Err(HelmError::NoStart)
        ));
        assert!(matches!(
            run(&dir, &mut &commands(&[])[..], &mut out, Budget::default()),
            Err(HelmError::NoStart)
        ));
        assert!(matches!(
            run(
                &dir,
                &mut &commands(&[START, START])[..],
                &mut Vec::new(),
                Budget::default()
            ),
            Err(HelmError::StartAgain)
        ));
    }
}
