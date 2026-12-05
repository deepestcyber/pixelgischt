//! The output loop: streaming broadsides to the display, round after round.
//!
//! Every connection streams all broadsides, each starting at a different
//! point of the round. So a connection the display refuses costs throughput,
//! but no pixel goes missing ([ADR 8], one connection per host may be all
//! there is).
//!
//! [ADR 8]: ../../docs/adr/0008-plain-text-pixelflut-one-connection-per-host.md

use std::io::{self, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use pixelgischt::Broadside;

use crate::display;

/// Bytes handed to the socket per write. Small enough to notice a stop
/// request quickly, large enough that system calls do not dominate.
const CHUNK: usize = 64 * 1024;

/// Waiting after a failed connection, doubling up to [`MAX_BACKOFF`].
pub const MIN_BACKOFF: Duration = Duration::from_millis(100);
pub const MAX_BACKOFF: Duration = Duration::from_secs(5);

/// A connection that lasted this long counts as working: after it fails,
/// waiting starts over at [`MIN_BACKOFF`].
const HEALTHY: Duration = Duration::from_secs(1);

/// A position in a round: broadside index and byte offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position {
    pub broadside: usize,
    pub offset: usize,
}

/// Where connection `index` of `count` starts: at `index / count` of all
/// bytes, moved forward to the start of a line.
pub fn start_position(broadsides: &[Broadside], index: usize, count: usize) -> Position {
    let total: usize = broadsides.iter().map(|b| b.bytes().len()).sum();
    let mut target = total * index / count.max(1);
    for (i, b) in broadsides.iter().enumerate() {
        let len = b.bytes().len();
        if target < len {
            return line_start(
                broadsides,
                Position {
                    broadside: i,
                    offset: target,
                },
            );
        }
        target -= len;
    }
    Position {
        broadside: 0,
        offset: 0,
    }
}

/// The first line start at or after `pos`, wrapping to the next broadside.
pub fn line_start(broadsides: &[Broadside], pos: Position) -> Position {
    let bytes = broadsides
        .get(pos.broadside)
        .map_or(&[][..], Broadside::bytes);
    if pos.offset == 0 {
        return pos;
    }
    match bytes
        .get(pos.offset - 1..)
        .and_then(|rest| rest.iter().position(|b| *b == b'\n'))
    {
        Some(newline) if pos.offset + newline < bytes.len() => Position {
            broadside: pos.broadside,
            offset: pos.offset + newline,
        },
        _ => Position {
            broadside: (pos.broadside + 1) % broadsides.len().max(1),
            offset: 0,
        },
    }
}

/// Fires broadsides at `out` round after round from `start`, until `stop`
/// is set or a write fails. Returns where it got to.
pub fn fire(
    out: &mut impl Write,
    broadsides: &[Broadside],
    start: Position,
    stop: &AtomicBool,
) -> (Position, io::Result<()>) {
    let mut pos = start;
    if broadsides.iter().all(Broadside::is_empty) {
        // Nothing to draw: wait instead of spinning.
        while !stop.load(Ordering::Relaxed) {
            thread::sleep(MIN_BACKOFF);
        }
        return (pos, Ok(()));
    }
    while !stop.load(Ordering::Relaxed) {
        let bytes = broadsides[pos.broadside].bytes();
        if pos.offset >= bytes.len() {
            pos = Position {
                broadside: (pos.broadside + 1) % broadsides.len(),
                offset: 0,
            };
            continue;
        }
        let end = (pos.offset + CHUNK).min(bytes.len());
        if let Err(e) = out.write_all(&bytes[pos.offset..end]) {
            return (pos, Err(e));
        }
        pos.offset = end;
    }
    (pos, Ok(()))
}

/// One connection to the display, kept up until `stop` is set: connects,
/// streams, and on failure waits and reconnects, going on at the next line.
///
/// `first` is an already open connection to start with, if any.
pub fn run_connection(
    display: &str,
    index: usize,
    broadsides: &Arc<Vec<Broadside>>,
    start: Position,
    first: Option<TcpStream>,
    stop: &AtomicBool,
) {
    let mut pos = start;
    let mut backoff = MIN_BACKOFF;
    let mut next = first;
    while !stop.load(Ordering::Relaxed) {
        let mut stream = match next.take().map_or_else(|| display::connect(display), Ok) {
            Ok(stream) => stream,
            Err(e) => {
                eprintln!("sailor: connection {index}: connecting to {display}: {e}");
                thread::sleep(backoff);
                backoff = (backoff * 2).min(MAX_BACKOFF);
                continue;
            }
        };
        let connected = Instant::now();
        let (reached, result) = fire(&mut stream, broadsides, pos, stop);
        let Err(e) = result else {
            return;
        };
        // A refused connection still takes the first writes into the socket
        // buffer before it fails, so having written proves nothing; lasting
        // a while does.
        if connected.elapsed() >= HEALTHY {
            backoff = MIN_BACKOFF;
        }
        eprintln!("sailor: connection {index}: {e}");
        // The cut line is lost with the connection; go on at the next.
        pos = line_start(broadsides, reached);
        thread::sleep(backoff);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pixelgischt::{Color, Sprite};
    use rand::SeedableRng;
    use rand::rngs::Xoshiro256PlusPlus;

    fn broadside(width: u32, height: u32, seed: u64) -> Broadside {
        let sprite = Sprite::new(
            width,
            height,
            vec![Some(Color::from_u32(0xabcdef)); (width * height) as usize],
        )
        .unwrap();
        let mut b = Broadside::new();
        b.render(
            &sprite,
            0,
            0,
            (1000, 1000),
            &mut Xoshiro256PlusPlus::seed_from_u64(seed),
        );
        b
    }

    fn is_line_start(broadsides: &[Broadside], pos: Position) -> bool {
        pos.offset == 0 || broadsides[pos.broadside].bytes()[pos.offset - 1] == b'\n'
    }

    #[test]
    fn first_connection_starts_at_the_beginning() {
        let fleet = [broadside(10, 10, 1), broadside(5, 5, 2)];
        assert_eq!(
            start_position(&fleet, 0, 3),
            Position {
                broadside: 0,
                offset: 0
            }
        );
    }

    #[test]
    fn connections_start_spread_out_at_line_starts() {
        let fleet = [broadside(10, 10, 1), broadside(10, 10, 2)];
        let starts: Vec<_> = (0..4).map(|i| start_position(&fleet, i, 4)).collect();
        assert!(
            starts.iter().all(|&p| is_line_start(&fleet, p)),
            "{starts:?}"
        );
        // Two per broadside, the second in each in its middle.
        assert_eq!(starts[1].broadside, 0);
        assert_eq!(starts[2].broadside, 1);
        assert!(starts[1].offset > 0 && starts[3].offset > 0);
    }

    #[test]
    fn line_start_wraps_to_the_next_broadside() {
        let fleet = [broadside(2, 1, 1), broadside(2, 1, 2)];
        let len = fleet[0].bytes().len();
        let pos = line_start(
            &fleet,
            Position {
                broadside: 0,
                offset: len - 2,
            },
        );
        assert_eq!(
            pos,
            Position {
                broadside: 1,
                offset: 0
            }
        );
        let pos = line_start(
            &fleet,
            Position {
                broadside: 1,
                offset: len - 2,
            },
        );
        assert_eq!(
            pos,
            Position {
                broadside: 0,
                offset: 0
            }
        );
    }

    /// Accepts up to `limit` bytes, then fails like a closed connection.
    struct Sink {
        written: Vec<u8>,
        limit: usize,
    }

    impl Write for Sink {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let room = self.limit - self.written.len();
            if room == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let n = buf.len().min(room);
            self.written.extend_from_slice(&buf[..n]);
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn streams_rounds_of_all_broadsides_in_order() {
        let fleet = [broadside(3, 3, 1), broadside(2, 2, 2)];
        let round: Vec<u8> = [fleet[0].bytes(), fleet[1].bytes()].concat();
        let mut sink = Sink {
            written: Vec::new(),
            limit: round.len() * 2 + 10,
        };
        let stop = AtomicBool::new(false);
        let (_, result) = fire(&mut sink, &fleet, start_position(&fleet, 0, 1), &stop);
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(&sink.written[..round.len()], round.as_slice());
        assert_eq!(
            &sink.written[round.len()..round.len() * 2],
            round.as_slice()
        );
    }

    #[test]
    fn stops_when_asked() {
        let fleet = [broadside(1, 1, 1)];
        let stop = AtomicBool::new(true);
        let mut out = Vec::new();
        let (_, result) = fire(&mut out, &fleet, start_position(&fleet, 0, 1), &stop);
        assert!(result.is_ok());
        assert!(out.is_empty());
    }

    #[test]
    fn going_on_after_a_cut_starts_at_a_whole_line() {
        let fleet = [broadside(4, 4, 1)];
        let mut sink = Sink {
            written: Vec::new(),
            limit: 25, // somewhere inside the second line
        };
        let stop = AtomicBool::new(false);
        let (pos, _) = fire(&mut sink, &fleet, start_position(&fleet, 0, 1), &stop);
        let next = line_start(&fleet, pos);
        assert!(is_line_start(&fleet, next));
        assert!(next.offset >= pos.offset);
    }
}
