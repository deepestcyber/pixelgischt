//! The development input: players' controls as lines of text over TCP, for
//! playing and testing without phones; phones come through gangway
//! ([`crate::gangway`]).
//!
//! Each line is `PLAYER CONTROL VALUE`, such as `1 turn 1`; `display NAME`,
//! which moves the crew to another display; or what a player asks for:
//! `open PLAYER GAME`, `join PLAYER`, `start PLAYER`, `leave PLAYER`,
//! `queue PLAYER OPENER` (a seat in the waiting lobby of OPENER), `set
//! PLAYER SETTING VALUE` (the opener's choice for a game setting), `end
//! PLAYER` (as an operator: the port is for development, on this host). A player here is called `Player N` and
//! is at the display the crew is at. The port answers `ok` or `error: ...`
//! for each line it reads; whether a request is granted, the captain's log
//! and the state of play tell. `nc 127.0.0.1 1341` is enough to play.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::mpsc::SyncSender;
use std::thread;

use pixelgischt::game::Input;
use pixelgischt::quarters::Request;

use crate::bridge::Call;

/// The longest line taken.
const MAX_LINE: usize = 256;

/// Reads one line of input.
pub fn parse(line: &str) -> Result<Call, String> {
    let mut words = line.split_whitespace();
    let player = |word: Option<&str>| -> Result<u32, String> {
        let word = word.ok_or("expected a player")?;
        word.parse()
            .map_err(|_| format!("player {word:?} is not a number"))
    };
    let first = line.split_whitespace().next();
    if let Some(
        verb @ ("open" | "join" | "start" | "leave" | "queue" | "set" | "end" | "restart"),
    ) = first
    {
        words.next();
        let number = player(words.next())?;
        let request = match verb {
            "open" => Request::Open(words.next().ok_or("expected open PLAYER GAME")?.to_string()),
            "join" => Request::Join,
            "start" => Request::Start,
            "queue" => Request::Queue(
                player(words.next()).map_err(|_| "expected queue PLAYER OPENER".to_string())?,
            ),
            "end" => Request::End,
            "restart" => Request::Restart,
            "set" => match (words.next(), words.next()) {
                (Some(setting), Some(value)) => Request::Set {
                    setting: setting.into(),
                    value: value.into(),
                },
                _ => return Err("expected set PLAYER SETTING VALUE".into()),
            },
            _ => Request::Leave,
        };
        if words.next().is_some() {
            return Err(format!("too much after {verb}"));
        }
        return Ok(Call::Request {
            player: number,
            request,
        });
    }
    if line.trim_start().starts_with("display") {
        return match (words.next(), words.next(), words.next()) {
            (Some("display"), Some(name), None) => Ok(Call::Shift(name.into())),
            _ => Err("expected display NAME".into()),
        };
    }
    let (Some(player), Some(control), Some(value), None) =
        (words.next(), words.next(), words.next(), words.next())
    else {
        return Err("expected PLAYER CONTROL VALUE".into());
    };
    let player = player
        .parse()
        .map_err(|_| format!("player {player:?} is not a number"))?;
    let value: f32 = value
        .parse()
        .map_err(|_| format!("value {value:?} is not a number"))?;
    if !value.is_finite() {
        return Err(format!("value {value} is not finite"));
    }
    Ok(Call::Input(Input {
        player,
        control: control.into(),
        value,
    }))
}

/// Takes connections on `listener` and sends their calls on `input`, one
/// thread for each connection.
pub fn listen(listener: TcpListener, input: SyncSender<Call>) {
    for stream in listener.incoming() {
        let stream = match stream {
            Ok(stream) => stream,
            Err(e) => {
                eprintln!("captain: accepting input: {e}");
                continue;
            }
        };
        let input = input.clone();
        let spawned = thread::Builder::new().name("input".into()).spawn(move || {
            if let Err(e) = serve(stream, &input) {
                eprintln!("captain: input: {e}");
            }
        });
        if let Err(e) = spawned {
            eprintln!("captain: starting an input thread: {e}");
        }
    }
}

/// Reads lines from one connection until it closes.
fn serve(stream: TcpStream, input: &SyncSender<Call>) -> io::Result<()> {
    let mut out = stream.try_clone()?;
    let mut lines = BufReader::new(stream);
    let mut line = String::new();
    loop {
        line.clear();
        let read = lines
            .by_ref()
            .take(MAX_LINE as u64 + 1)
            .read_line(&mut line)?;
        if read == 0 {
            return Ok(());
        }
        if line.len() > MAX_LINE {
            writeln!(out, "error: line longer than {MAX_LINE} bytes")?;
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        match parse(&line) {
            Ok(event) => {
                // The captain is going: nothing to play for.
                if input.send(event).is_err() {
                    return Ok(());
                }
                writeln!(out, "ok")?;
            }
            Err(e) => writeln!(out, "error: {e}")?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn parses_lines() {
        assert_eq!(
            parse("3 turn -0.5\n"),
            Ok(Call::Input(Input {
                player: 3,
                control: "turn".into(),
                value: -0.5
            }))
        );
        assert_eq!(parse("display hall\n"), Ok(Call::Shift("hall".into())));
        assert!(parse("display").is_err());
        assert!(parse("display a b").is_err());
        assert!(parse("displays 1 1").is_err());
        assert!(parse("").is_err());
        assert!(parse("1 turn").is_err());
        assert!(parse("1 turn 1 2").is_err());
        assert!(parse("x turn 1").is_err());
        assert!(parse("-1 turn 1").is_err());
        assert!(parse("1 turn up").is_err());
        assert!(parse("1 turn NaN").is_err());
        assert!(parse("1 turn inf").is_err());
        let request = |player, request| Ok(Call::Request { player, request });
        assert_eq!(
            parse("open 2 race\n"),
            request(2, Request::Open("race".into()))
        );
        assert_eq!(parse("join 3"), request(3, Request::Join));
        assert_eq!(parse(" start 3 "), request(3, Request::Start));
        assert_eq!(parse("leave 4"), request(4, Request::Leave));
        assert!(parse("open 2").is_err());
        assert!(parse("open race").is_err());
        assert!(parse("join").is_err());
        assert!(parse("join x").is_err());
        assert!(parse("join 1 2").is_err());
        assert!(parse("open 1 race now").is_err());
        assert_eq!(parse("queue 5 2"), request(5, Request::Queue(2)));
        assert!(parse("queue 5").is_err());
        assert!(parse("queue 5 x").is_err());
        assert_eq!(parse("end 1"), request(1, Request::End));
        assert_eq!(parse("restart 2"), request(2, Request::Restart));
        assert!(parse("end 1 token").is_err());
        assert_eq!(
            parse("set 1 scale 2"),
            request(
                1,
                Request::Set {
                    setting: "scale".into(),
                    value: "2".into()
                }
            )
        );
        assert!(parse("set 1 scale").is_err());
        assert!(parse("set 1 scale 2 3").is_err());
    }

    #[test]
    fn serves_a_connection() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (send, events) = mpsc::sync_channel(16);
        thread::spawn(move || listen(listener, send));
        let mut player = TcpStream::connect(addr).unwrap();
        player
            .write_all(b"1 turn 1\n\nnonsense\n2 go 0.25\n")
            .unwrap();
        player.shutdown(std::net::Shutdown::Write).unwrap();
        let mut answers = String::new();
        player.read_to_string(&mut answers).unwrap();
        assert_eq!(answers, "ok\nerror: expected PLAYER CONTROL VALUE\nok\n");
        let got: Vec<Call> = events.try_iter().collect();
        assert_eq!(got.len(), 2);
        assert!(matches!(&got[1], Call::Input(i) if i.control == "go" && i.value == 0.25));
    }

    #[test]
    fn ends_a_connection_at_an_overlong_line() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (send, _events) = mpsc::sync_channel(16);
        thread::spawn(move || listen(listener, send));
        let mut player = TcpStream::connect(addr).unwrap();
        player.write_all(&[b'1'; MAX_LINE + 10]).unwrap();
        let mut answers = String::new();
        player.read_to_string(&mut answers).unwrap();
        assert!(answers.starts_with("error: line longer"), "{answers}");
    }
}
