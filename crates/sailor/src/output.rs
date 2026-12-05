//! The output loop: streaming broadsides to the display, round after round.
//!
//! Every connection streams all broadsides, each starting at a different
//! point of the round. So a connection the display refuses costs throughput,
//! but no pixel goes missing ([ADR 8], one connection per host may be all
//! there is).
//!
//! The broadsides come from a [`Fleet`]: when a sprite moves, a connection
//! goes on with the new broadsides at the same share of the round.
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
use crate::fleet::{Broadsides, Fleet};

/// Bytes handed to the socket per write. Small enough to notice a stop
/// request quickly, large enough that system calls do not dominate.
const CHUNK: usize = 64 * 1024;

/// Waiting after a failed connection, doubling up to [`MAX_BACKOFF`].
pub const MIN_BACKOFF: Duration = Duration::from_millis(100);
pub const MAX_BACKOFF: Duration = Duration::from_secs(5);

/// How often a connection with nothing to draw looks for new broadsides.
const IDLE: Duration = Duration::from_millis(10);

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
pub fn start_position(broadsides: &[Arc<Broadside>], index: usize, count: usize) -> Position {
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
pub fn line_start(broadsides: &[Arc<Broadside>], pos: Position) -> Position {
    let bytes = broadsides.get(pos.broadside).map_or(&[][..], |b| b.bytes());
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

/// The same share of the round in other broadsides: the same broadside, at
/// the same fraction of its bytes, moved forward to the start of a line.
pub fn remap(old: &[Arc<Broadside>], new: &[Arc<Broadside>], pos: Position) -> Position {
    if pos.broadside >= new.len() {
        return Position {
            broadside: 0,
            offset: 0,
        };
    }
    let old_len = old.get(pos.broadside).map_or(0, |b| b.bytes().len());
    let new_len = new[pos.broadside].bytes().len();
    let offset = if old_len == 0 {
        0
    } else {
        // In u128, as the product of two lengths may not fit.
        (pos.offset.min(old_len) as u128 * new_len as u128 / old_len as u128) as usize
    };
    line_start(
        new,
        Position {
            broadside: pos.broadside,
            offset,
        },
    )
}

/// What a connection fires and where in the round it is.
#[derive(Clone, Debug)]
pub struct Aim {
    generation: u64,
    broadsides: Broadsides,
    position: Position,
}

impl Aim {
    /// Aim of connection `index` of `count`, spread over the round as
    /// [`start_position`] says.
    pub fn new(fleet: &Fleet, index: usize, count: usize) -> Aim {
        let (generation, broadsides) = fleet.load();
        let position = start_position(&broadsides, index, count);
        Aim {
            generation,
            broadsides,
            position,
        }
    }

    pub fn position(&self) -> Position {
        self.position
    }

    /// Takes up the fleet's current broadsides, if they changed.
    fn follow(&mut self, fleet: &Fleet) {
        if fleet.generation() == self.generation {
            return;
        }
        let (generation, broadsides) = fleet.load();
        self.position = remap(&self.broadsides, &broadsides, self.position);
        self.generation = generation;
        self.broadsides = broadsides;
    }
}

/// Fires the fleet's broadsides at `out` round after round, from where `aim`
/// is, until `stop` is set or a write fails. New broadsides in the fleet are
/// taken up at the next write. `aim` is left where it got to.
pub fn fire(
    out: &mut impl Write,
    fleet: &Fleet,
    aim: &mut Aim,
    stop: &AtomicBool,
) -> io::Result<()> {
    while !stop.load(Ordering::Relaxed) {
        aim.follow(fleet);
        if aim.broadsides.iter().all(|b| b.is_empty()) {
            // Nothing to draw: wait instead of spinning.
            thread::sleep(IDLE);
            continue;
        }
        let pos = &mut aim.position;
        let bytes = aim.broadsides[pos.broadside].bytes();
        if pos.offset >= bytes.len() {
            *pos = Position {
                broadside: (pos.broadside + 1) % aim.broadsides.len(),
                offset: 0,
            };
            continue;
        }
        let end = (pos.offset + CHUNK).min(bytes.len());
        out.write_all(&bytes[pos.offset..end])?;
        pos.offset = end;
    }
    Ok(())
}

/// One connection to the display, kept up until `stop` is set: connects,
/// streams, and on failure waits and reconnects, going on at the next line.
///
/// `first` is an already open connection to start with, if any.
pub fn run_connection(
    display: &str,
    index: usize,
    fleet: &Fleet,
    mut aim: Aim,
    first: Option<TcpStream>,
    stop: &AtomicBool,
) {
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
        let Err(e) = fire(&mut stream, fleet, &mut aim, stop) else {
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
        aim.position = line_start(&aim.broadsides, aim.position);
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

    fn broadside(width: u32, height: u32, seed: u64) -> Arc<Broadside> {
        broadside_at(width, height, 0, seed)
    }

    fn broadside_at(width: u32, height: u32, x: i32, seed: u64) -> Arc<Broadside> {
        let sprite = Sprite::new(
            width,
            height,
            vec![Some(Color::from_u32(0xabcdef)); (width * height) as usize],
        )
        .unwrap();
        let mut b = Broadside::new();
        b.render(
            &sprite,
            x,
            0,
            (1000, 1000),
            &mut Xoshiro256PlusPlus::seed_from_u64(seed),
        );
        Arc::new(b)
    }

    fn is_line_start(broadsides: &[Arc<Broadside>], pos: Position) -> bool {
        pos.offset == 0 || broadsides[pos.broadside].bytes()[pos.offset - 1] == b'\n'
    }

    fn at(broadside: usize, offset: usize) -> Position {
        Position { broadside, offset }
    }

    #[test]
    fn first_connection_starts_at_the_beginning() {
        let fleet = [broadside(10, 10, 1), broadside(5, 5, 2)];
        assert_eq!(start_position(&fleet, 0, 3), at(0, 0));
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
        assert_eq!(line_start(&fleet, at(0, len - 2)), at(1, 0));
        assert_eq!(line_start(&fleet, at(1, len - 2)), at(0, 0));
    }

    #[test]
    fn remap_keeps_the_share_of_the_broadside() {
        let old = [broadside(10, 10, 1), broadside(10, 10, 2)];
        let new = [broadside(10, 10, 1), broadside(20, 20, 3)];
        let half = old[1].bytes().len() / 2;
        let pos = remap(&old, &new, line_start(&old, at(1, half)));
        assert_eq!(pos.broadside, 1);
        assert!(is_line_start(&new, pos));
        let share = pos.offset as f64 / new[1].bytes().len() as f64;
        assert!((share - 0.5).abs() < 0.02, "{share}");
    }

    #[test]
    fn remap_into_fewer_or_empty_broadsides() {
        let old = [broadside(4, 4, 1), broadside(4, 4, 2)];
        assert_eq!(remap(&old, &old[..1], at(1, 20)), at(0, 0));
        let empty = [Arc::new(Broadside::new()), old[1].clone()];
        // An empty broadside is fired as nothing: its start will do.
        assert_eq!(remap(&old, &empty, at(0, 20)), at(0, 0));
        assert_eq!(remap(&empty, &old, at(0, 0)), at(0, 0));
    }

    /// Accepts up to `limit` bytes, then fails like a closed connection.
    /// When `swap` is set, stores it in the fleet after `swap_after` bytes.
    struct Sink<'a> {
        written: Vec<u8>,
        limit: usize,
        swap: Option<(&'a Fleet, usize, Vec<Arc<Broadside>>)>,
    }

    impl<'a> Sink<'a> {
        fn new(limit: usize) -> Sink<'a> {
            Sink {
                written: Vec::new(),
                limit,
                swap: None,
            }
        }
    }

    impl Write for Sink<'_> {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let room = self.limit - self.written.len();
            if room == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let n = buf.len().min(room);
            self.written.extend_from_slice(&buf[..n]);
            if self
                .swap
                .as_ref()
                .is_some_and(|(_, after, _)| self.written.len() >= *after)
                && let Some((fleet, _, broadsides)) = self.swap.take()
            {
                fleet.store(broadsides);
            }
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn streams_rounds_of_all_broadsides_in_order() {
        let broadsides = vec![broadside(3, 3, 1), broadside(2, 2, 2)];
        let round: Vec<u8> = [broadsides[0].bytes(), broadsides[1].bytes()].concat();
        let fleet = Fleet::new(broadsides);
        let mut sink = Sink::new(round.len() * 2 + 10);
        let mut aim = Aim::new(&fleet, 0, 1);
        let result = fire(&mut sink, &fleet, &mut aim, &AtomicBool::new(false));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
        assert_eq!(&sink.written[..round.len()], round.as_slice());
        assert_eq!(
            &sink.written[round.len()..round.len() * 2],
            round.as_slice()
        );
    }

    #[test]
    fn stops_when_asked() {
        let fleet = Fleet::new(vec![broadside(1, 1, 1)]);
        let mut out = Vec::new();
        let mut aim = Aim::new(&fleet, 0, 1);
        assert!(fire(&mut out, &fleet, &mut aim, &AtomicBool::new(true)).is_ok());
        assert!(out.is_empty());
    }

    #[test]
    fn going_on_after_a_cut_starts_at_a_whole_line() {
        let fleet = Fleet::new(vec![broadside(4, 4, 1)]);
        let mut sink = Sink::new(25); // somewhere inside the second line
        let mut aim = Aim::new(&fleet, 0, 1);
        let _ = fire(&mut sink, &fleet, &mut aim, &AtomicBool::new(false));
        let (_, broadsides) = fleet.load();
        let next = line_start(&broadsides, aim.position());
        assert!(is_line_start(&broadsides, next));
        assert!(next.offset >= aim.position().offset);
    }

    #[test]
    fn new_broadsides_are_taken_up_at_the_next_write() {
        // Big enough for several writes per round.
        let old = broadside_at(100, 100, 0, 1);
        let new = broadside_at(100, 100, 500, 2);
        let round = old.bytes().len();
        let fleet = Fleet::new(vec![old.clone()]);
        let mut sink = Sink::new(round * 3);
        sink.swap = Some((&fleet, CHUNK, vec![new.clone()]));
        let mut aim = Aim::new(&fleet, 0, 1);
        let _ = fire(&mut sink, &fleet, &mut aim, &AtomicBool::new(false));
        // The first write is the old broadside's; the rest only the new
        // one's lines, going on at the same share of the round.
        assert_eq!(&sink.written[..CHUNK], &old.bytes()[..CHUNK]);
        let rest = &sink.written[CHUNK..];
        let lines: Vec<&[u8]> = rest.split(|&b| b == b'\n').collect();
        // The last one may be cut by the limit.
        for line in &lines[..lines.len() - 1] {
            let text = std::str::from_utf8(line).unwrap();
            let x: u32 = text.split(' ').nth(1).unwrap().parse().unwrap();
            assert!((500..600).contains(&x), "{text}");
        }
        let resumed = new.bytes().windows(64).position(|w| rest.starts_with(w));
        let share = resumed.unwrap() as f64 / new.bytes().len() as f64;
        let expected = CHUNK as f64 / round as f64;
        assert!((share - expected).abs() < 0.01, "{share} vs {expected}");
    }

    #[test]
    fn an_empty_fleet_waits_for_broadsides() {
        let fleet = Fleet::new(vec![Arc::new(Broadside::new())]);
        let line = broadside(1, 1, 1);
        let mut sink = Sink::new(1000);
        thread::scope(|scope| {
            scope.spawn(|| {
                thread::sleep(Duration::from_millis(50));
                fleet.store(vec![line.clone()]);
            });
            let mut aim = Aim::new(&fleet, 0, 1);
            // Ends when the sink is full.
            let result = fire(&mut sink, &fleet, &mut aim, &AtomicBool::new(false));
            assert!(result.is_err());
        });
        assert!(sink.written.starts_with(line.bytes()));
    }
}
